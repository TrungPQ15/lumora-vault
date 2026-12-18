//! API tests against an in-process router with the fake model.

use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use serde_json::{Value, json};
use tower::ServiceExt;
use vault_core::{FakeModel, MemoryStore, Vault, VaultConfig};
use vault_server::{AppState, is_event_stream, router};

struct Api {
    app: Router,
    docs: tempfile::TempDir,
    _data: tempfile::TempDir,
}

async fn api() -> Api {
    let data = tempfile::tempdir().unwrap();
    let vault = Vault::open_with(
        &VaultConfig::new(data.path()),
        Arc::new(FakeModel::new()),
        Arc::new(MemoryStore::new()),
    )
    .await
    .unwrap();
    Api {
        app: router(AppState {
            vault,
            extra_hosts: Vec::new(),
        }),
        docs: tempfile::tempdir().unwrap(),
        _data: data,
    }
}

impl Api {
    async fn call(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, String) {
        self.call_with_host(method, uri, body, "localhost:4319")
            .await
    }

    async fn call_with_host(
        &self,
        method: Method,
        uri: &str,
        body: Option<Value>,
        host: &str,
    ) -> (StatusCode, String) {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, host);
        let body = match body {
            Some(value) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                Body::from(value.to_string())
            }
            None => Body::empty(),
        };
        let response = self
            .app
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let streamed = is_event_stream(response.headers());
        let bytes = to_bytes(response.into_body(), 10 * 1024 * 1024)
            .await
            .unwrap();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        if streamed {
            assert!(text.contains("event:"), "SSE responses carry named events");
        }
        (status, text)
    }

    async fn json(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (status, text) = self.call(method, uri, body).await;
        let value = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap()
        };
        (status, value)
    }
}

/// The JSON payloads of the SSE events with the given name.
fn events(stream: &str, name: &str) -> Vec<Value> {
    stream
        .split("\n\n")
        .filter(|block| block.lines().any(|l| l == format!("event: {name}")))
        .filter_map(|block| block.lines().find_map(|l| l.strip_prefix("data: ")))
        .map(|data| serde_json::from_str(data).unwrap())
        .collect()
}

#[tokio::test]
async fn health_and_runtime_respond() {
    let api = api().await;
    let (status, body) = api.json(Method::GET, "/health", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");

    let (status, body) = api.json(Method::GET, "/api/runtime", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["reachable"], true);
}

#[tokio::test]
async fn foreign_host_names_are_refused() {
    let api = api().await;
    let (status, body) = api
        .call_with_host(Method::GET, "/api/collections", None, "attacker.example")
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(body.contains("forbidden_host"));
}

#[tokio::test]
async fn bodies_must_be_json() {
    let api = api().await;
    let response = api
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/collections")
                .header(header::HOST, "localhost")
                .header(header::CONTENT_TYPE, "text/plain")
                .body(Body::from(r#"{"name":"x"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

#[tokio::test]
async fn settings_round_trip_and_validate() {
    let api = api().await;
    let (_, mut settings) = api.json(Method::GET, "/api/settings", None).await;
    settings["top_k"] = json!(4);
    let (status, saved) = api
        .json(Method::PUT, "/api/settings", Some(settings.clone()))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["top_k"], 4);

    settings["temperature"] = json!(9.0);
    let (status, body) = api.json(Method::PUT, "/api/settings", Some(settings)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "invalid_input");
}

#[tokio::test]
async fn collections_documents_and_answers_work_end_to_end() {
    let api = api().await;
    std::fs::write(
        api.docs.path().join("leave.md"),
        "# Leave policy\n\nEvery employee gets 15 paid leave days per year.",
    )
    .unwrap();

    let (status, collection) = api
        .json(
            Method::POST,
            "/api/collections",
            Some(json!({ "name": "Handbook" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = collection["id"].as_str().unwrap().to_owned();

    let (status, report) = api
        .json(
            Method::POST,
            &format!("/api/collections/{id}/ingest"),
            Some(json!({ "path": api.docs.path() })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(report["added"], 1);

    let (_, documents) = api
        .json(
            Method::GET,
            &format!("/api/collections/{id}/documents"),
            None,
        )
        .await;
    assert_eq!(documents.as_array().unwrap().len(), 1);

    let (status, stream) = api
        .call(
            Method::POST,
            "/api/ask",
            Some(json!({ "question": "How many leave days?", "collection_id": id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(events(&stream, "sources").len(), 1);
    assert!(!events(&stream, "token").is_empty());
    let done = &events(&stream, "done")[0];
    assert_eq!(
        done["answer"]["message"]["citations"][0]["title"],
        "Leave policy"
    );
    let conversation_id = done["answer"]["conversation_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let (_, messages) = api
        .json(
            Method::GET,
            &format!("/api/conversations/{conversation_id}/messages"),
            None,
        )
        .await;
    assert_eq!(messages.as_array().unwrap().len(), 2);

    let (status, _) = api
        .call(Method::DELETE, &format!("/api/collections/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = api
        .json(Method::GET, &format!("/api/collections/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "not_found");
}

#[tokio::test]
async fn errors_during_a_stream_arrive_as_error_events() {
    let api = api().await;
    let (status, stream) = api
        .call(Method::POST, "/api/ask", Some(json!({ "question": "  " })))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(events(&stream, "error")[0]["code"], "invalid_input");
}

#[tokio::test]
async fn workflows_stream_and_are_saved() {
    let api = api().await;
    let (_, workflows) = api.json(Method::GET, "/api/workflows", None).await;
    assert_eq!(workflows.as_array().unwrap().len(), 2);

    let (status, stream) = api
        .call(
            Method::POST,
            "/api/workflows/runs",
            Some(json!({ "workflow_id": "brief", "input": "Summarise our leave rules" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(events(&stream, "step_started").len(), 3);
    let finished = &events(&stream, "run_finished")[0];
    assert_eq!(finished["status"], "completed");
    let run_id = finished["run_id"].as_str().unwrap().to_owned();

    let (_, run) = api
        .json(Method::GET, &format!("/api/workflows/runs/{run_id}"), None)
        .await;
    assert_eq!(run["steps"].as_array().unwrap().len(), 3);

    let (status, _) = api
        .call(
            Method::DELETE,
            &format!("/api/workflows/runs/{run_id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}
