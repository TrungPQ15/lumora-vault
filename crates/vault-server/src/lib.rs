//! HTTP API for Lumora Vault.
//!
//! The API listens on the loopback interface only. Requests whose `Host`
//! header is not a loopback name are refused, which blocks DNS-rebinding
//! attacks from web pages, and bodies must be JSON, which forces browsers to
//! send a CORS preflight that this server never approves.

use std::convert::Infallible;
use std::path::PathBuf;

use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::Stream;
use serde::{Deserialize, Serialize};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::UnboundedReceiverStream;
use vault_core::{AskEvent, AskRequest, RunRequest, Settings, Vault, VaultError, WorkflowEvent};

/// Shared state of the API.
#[derive(Clone)]
pub struct AppState {
    pub vault: Vault,
    /// Host names accepted in the `Host` header, besides loopback names.
    pub extra_hosts: Vec<String>,
}

/// The API router.
pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/runtime", get(runtime))
        .route("/settings", get(get_settings).put(put_settings))
        .route(
            "/collections",
            get(list_collections).post(create_collection),
        )
        .route(
            "/collections/{id}",
            get(get_collection)
                .patch(rename_collection)
                .delete(delete_collection),
        )
        .route("/collections/{id}/documents", get(list_documents))
        .route(
            "/collections/{id}/documents/{document_id}",
            axum::routing::delete(delete_document),
        )
        .route("/collections/{id}/ingest", post(ingest))
        .route("/ask", post(ask))
        .route("/conversations", get(list_conversations))
        .route(
            "/conversations/{id}",
            get(get_conversation).delete(delete_conversation),
        )
        .route("/conversations/{id}/messages", get(list_messages))
        .route("/workflows", get(list_workflows))
        .route("/workflows/runs", get(list_runs).post(run_workflow))
        .route("/workflows/runs/{id}", get(get_run).delete(delete_run));

    Router::new()
        .route("/health", get(health))
        .nest("/api", api)
        .layer(middleware::from_fn_with_state(state.clone(), host_guard))
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .with_state(state)
}

/// Refuse requests addressed to a host name other than this computer.
async fn host_guard(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default();
    if is_allowed_host(host, &state.extra_hosts) {
        next.run(request).await
    } else {
        ApiError {
            status: StatusCode::FORBIDDEN,
            code: "forbidden_host",
            message: "this API only answers requests addressed to this computer".into(),
        }
        .into_response()
    }
}

/// Whether a `Host` header names this computer (or an explicitly allowed host).
pub fn is_allowed_host(host: &str, extra_hosts: &[String]) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default()
    } else {
        host.rsplit_once(':').map_or(host, |(name, _)| name)
    };
    let name = name.to_ascii_lowercase();
    matches!(name.as_str(), "localhost" | "127.0.0.1" | "::1")
        || extra_hosts.iter().any(|h| h.eq_ignore_ascii_case(&name))
}

// ----- errors ---------------------------------------------------------------------

/// An error as the API returns it: `{ "code": "...", "message": "..." }`.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

#[derive(Serialize)]
struct ErrorBody<'a> {
    code: &'a str,
    message: &'a str,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorBody {
                code: self.code,
                message: &self.message,
            }),
        )
            .into_response()
    }
}

impl From<VaultError> for ApiError {
    fn from(error: VaultError) -> Self {
        let status = match &error {
            VaultError::NotFound { .. } => StatusCode::NOT_FOUND,
            VaultError::InvalidInput(_) => StatusCode::BAD_REQUEST,
            VaultError::Document { .. } => StatusCode::UNPROCESSABLE_ENTITY,
            VaultError::RuntimeUnavailable { .. } => StatusCode::SERVICE_UNAVAILABLE,
            VaultError::Model(_) => StatusCode::BAD_GATEWAY,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!(%error, "request failed");
        }
        Self {
            status,
            code: error.code(),
            message: error.to_string(),
        }
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;

// ----- handlers -------------------------------------------------------------------

#[derive(Serialize)]
struct Health {
    status: &'static str,
    version: &'static str,
}

async fn health() -> Json<Health> {
    Json(Health {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

async fn runtime(State(state): State<AppState>) -> Json<vault_core::RuntimeStatus> {
    Json(state.vault.runtime_status().await)
}

async fn get_settings(State(state): State<AppState>) -> ApiResult<Settings> {
    Ok(Json(state.vault.settings().await?))
}

async fn put_settings(
    State(state): State<AppState>,
    Json(settings): Json<Settings>,
) -> ApiResult<Settings> {
    Ok(Json(state.vault.update_settings(settings).await?))
}

#[derive(Deserialize)]
struct NameBody {
    name: String,
}

async fn list_collections(
    State(state): State<AppState>,
) -> ApiResult<Vec<vault_core::CollectionSummary>> {
    Ok(Json(state.vault.list_collections().await?))
}

async fn create_collection(
    State(state): State<AppState>,
    Json(body): Json<NameBody>,
) -> Result<(StatusCode, Json<vault_core::Collection>), ApiError> {
    Ok((
        StatusCode::CREATED,
        Json(state.vault.create_collection(&body.name).await?),
    ))
}

async fn get_collection(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<vault_core::Collection> {
    Ok(Json(state.vault.collection(&id).await?))
}

async fn rename_collection(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<NameBody>,
) -> ApiResult<vault_core::Collection> {
    Ok(Json(state.vault.rename_collection(&id, &body.name).await?))
}

async fn delete_collection(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state.vault.delete_collection(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_documents(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Vec<vault_core::Document>> {
    Ok(Json(state.vault.list_documents(&id).await?))
}

async fn delete_document(
    State(state): State<AppState>,
    Path((id, document_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    state.vault.delete_document(&id, &document_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct IngestBody {
    path: PathBuf,
}

async fn ingest(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<IngestBody>,
) -> ApiResult<vault_core::IngestReport> {
    Ok(Json(
        state.vault.ingest(&id, &body.path, &mut |_| {}).await?,
    ))
}

async fn ask(
    State(state): State<AppState>,
    Json(request): Json<AskRequest>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    stream_events(move |tx| async move {
        let mut send = |event: AskEvent| {
            let _ = tx.send(to_event(ask_event_name(&event), &event));
        };
        if let Err(error) = state.vault.ask(request, &mut send).await {
            let _ = tx.send(error_event(&error));
        }
    })
}

async fn list_conversations(
    State(state): State<AppState>,
) -> ApiResult<Vec<vault_core::Conversation>> {
    Ok(Json(state.vault.list_conversations().await?))
}

async fn get_conversation(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<vault_core::Conversation> {
    Ok(Json(state.vault.conversation(&id).await?))
}

async fn delete_conversation(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state.vault.delete_conversation(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_messages(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Vec<vault_core::Message>> {
    Ok(Json(state.vault.messages(&id).await?))
}

async fn list_workflows(
    State(state): State<AppState>,
) -> Json<Vec<vault_core::WorkflowDefinition>> {
    Json(state.vault.workflows())
}

async fn list_runs(State(state): State<AppState>) -> ApiResult<Vec<vault_core::WorkflowRun>> {
    Ok(Json(state.vault.list_runs().await?))
}

async fn run_workflow(
    State(state): State<AppState>,
    Json(request): Json<RunRequest>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    stream_events(move |tx| async move {
        let mut send = |event: WorkflowEvent| {
            let _ = tx.send(to_event(workflow_event_name(&event), &event));
        };
        if let Err(error) = state.vault.run_workflow(request, &mut send).await {
            let _ = tx.send(error_event(&error));
        }
    })
}

async fn get_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<vault_core::WorkflowRun> {
    Ok(Json(state.vault.run(&id).await?))
}

async fn delete_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state.vault.delete_run(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ----- server-sent events ---------------------------------------------------------

type EventSender = tokio::sync::mpsc::UnboundedSender<Event>;

/// Run `work` in the background and stream the events it sends.
fn stream_events<F, Fut>(work: F) -> Sse<impl Stream<Item = Result<Event, Infallible>>>
where
    F: FnOnce(EventSender) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(work(tx));
    Sse::new(UnboundedReceiverStream::new(rx).map(Ok)).keep_alive(KeepAlive::default())
}

fn to_event<T: Serialize>(name: &'static str, payload: &T) -> Event {
    Event::default()
        .event(name)
        .json_data(payload)
        .unwrap_or_else(|_| Event::default().event("error").data("serialisation failed"))
}

fn error_event(error: &VaultError) -> Event {
    to_event(
        "error",
        &serde_json::json!({ "code": error.code(), "message": error.to_string() }),
    )
}

fn ask_event_name(event: &AskEvent) -> &'static str {
    match event {
        AskEvent::Sources { .. } => "sources",
        AskEvent::Token { .. } => "token",
        AskEvent::Done { .. } => "done",
    }
}

fn workflow_event_name(event: &WorkflowEvent) -> &'static str {
    match event {
        WorkflowEvent::RunStarted { .. } => "run_started",
        WorkflowEvent::StepStarted { .. } => "step_started",
        WorkflowEvent::Token { .. } => "token",
        WorkflowEvent::StepFinished { .. } => "step_finished",
        WorkflowEvent::RunFinished { .. } => "run_finished",
    }
}

/// Headers that mark an SSE response; exposed for tests.
pub fn is_event_stream(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/event-stream"))
}

#[cfg(test)]
mod tests {
    use super::is_allowed_host;

    #[test]
    fn only_loopback_hosts_are_allowed_by_default() {
        for host in [
            "localhost",
            "localhost:4319",
            "127.0.0.1:4319",
            "[::1]:4319",
            "LOCALHOST",
        ] {
            assert!(is_allowed_host(host, &[]), "{host}");
        }
        for host in [
            "",
            "evil.example",
            "evil.example:4319",
            "127.0.0.1.evil.example",
        ] {
            assert!(!is_allowed_host(host, &[]), "{host}");
        }
        assert!(is_allowed_host("vault.lan:4319", &["vault.lan".into()]));
    }
}
