//! Client for the Ollama HTTP API (`/api/embed`, `/api/chat`, `/api/tags`).

use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{ChatMessage, ChatRequest, LanguageModel, ModelInfo, TokenSink};
use crate::error::{Result, VaultError};

/// Talks to an Ollama runtime over HTTP.
#[derive(Debug, Clone)]
pub struct OllamaClient {
    base_url: String,
    http: reqwest::Client,
}

impl OllamaClient {
    /// A client for the runtime at `base_url`, e.g. `http://127.0.0.1:11434`.
    pub fn new(base_url: impl Into<String>) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_default();
        Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            http,
        }
    }

    /// The runtime address this client uses.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    fn unavailable(&self, error: &reqwest::Error) -> VaultError {
        VaultError::RuntimeUnavailable {
            url: self.base_url.clone(),
            message: error.to_string(),
        }
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        let response = request.send().await.map_err(|e| self.unavailable(&e))?;
        if response.status().is_success() {
            return Ok(response);
        }
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        let message = serde_json::from_str::<ErrorBody>(&body)
            .map(|b| b.error)
            .unwrap_or(body);
        Err(VaultError::Model(format!("HTTP {status}: {message}")))
    }
}

#[derive(Deserialize)]
struct ErrorBody {
    error: String,
}

#[derive(Deserialize)]
struct EmbedResponse {
    embeddings: Vec<Vec<f32>>,
}

#[derive(Serialize)]
struct WireMessage<'a> {
    role: &'static str,
    content: &'a str,
}

impl<'a> From<&'a ChatMessage> for WireMessage<'a> {
    fn from(message: &'a ChatMessage) -> Self {
        Self {
            role: message.role.as_str(),
            content: &message.content,
        }
    }
}

#[derive(Deserialize)]
struct ChatChunk {
    #[serde(default)]
    message: Option<ChunkMessage>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
struct ChunkMessage {
    #[serde(default)]
    content: String,
}

#[derive(Deserialize)]
struct TagsResponse {
    #[serde(default)]
    models: Vec<TagModel>,
}

#[derive(Deserialize)]
struct TagModel {
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    details: Option<TagDetails>,
}

#[derive(Deserialize)]
struct TagDetails {
    #[serde(default)]
    family: Option<String>,
    #[serde(default)]
    families: Option<Vec<String>>,
    #[serde(default)]
    parameter_size: Option<String>,
}

/// Families and name fragments that identify embedding-only models.
const EMBEDDING_HINTS: [&str; 5] = ["embed", "bert", "minilm", "bge", "e5"];

fn looks_like_embedding(name: &str, details: Option<&TagDetails>) -> bool {
    let name = name.to_lowercase();
    let mut families: Vec<String> = Vec::new();
    if let Some(d) = details {
        families.extend(d.family.iter().cloned());
        families.extend(d.families.iter().flatten().cloned());
    }
    EMBEDDING_HINTS
        .iter()
        .any(|hint| name.contains(hint) || families.iter().any(|f| f.to_lowercase().contains(hint)))
}

#[async_trait]
impl LanguageModel for OllamaClient {
    async fn embed(&self, model: &str, inputs: &[String]) -> Result<Vec<Vec<f32>>> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        let request = self
            .http
            .post(self.url("/api/embed"))
            .json(&json!({ "model": model, "input": inputs }));
        let body: EmbedResponse = self
            .send(request)
            .await?
            .json()
            .await
            .map_err(|e| VaultError::Model(format!("unexpected embedding response: {e}")))?;
        if body.embeddings.len() != inputs.len() {
            return Err(VaultError::Model(format!(
                "expected {} embeddings, received {}",
                inputs.len(),
                body.embeddings.len()
            )));
        }
        Ok(body.embeddings)
    }

    async fn chat(&self, request: ChatRequest, on_token: TokenSink<'_>) -> Result<String> {
        let messages: Vec<WireMessage<'_>> = request.messages.iter().map(Into::into).collect();
        let mut body = json!({ "model": request.model, "messages": messages, "stream": true });
        if let Some(temperature) = request.temperature {
            body["options"] = json!({ "temperature": temperature });
        }
        let response = self
            .send(self.http.post(self.url("/api/chat")).json(&body))
            .await?;

        let mut stream = response.bytes_stream();
        let mut pending: Vec<u8> = Vec::new();
        let mut answer = String::new();
        while let Some(bytes) = stream.next().await {
            let bytes = bytes.map_err(|e| self.unavailable(&e))?;
            pending.extend_from_slice(&bytes);
            while let Some(end) = pending.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = pending.drain(..=end).collect();
                handle_line(&line, &mut answer, on_token)?;
            }
        }
        handle_line(&pending, &mut answer, on_token)?;
        Ok(answer)
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        let body: TagsResponse = self
            .send(self.http.get(self.url("/api/tags")))
            .await?
            .json()
            .await
            .map_err(|e| VaultError::Model(format!("unexpected model list: {e}")))?;
        let mut models: Vec<ModelInfo> = body
            .models
            .into_iter()
            .map(|m| ModelInfo {
                embedding: looks_like_embedding(&m.name, m.details.as_ref()),
                family: m.details.as_ref().and_then(|d| d.family.clone()),
                parameter_size: m.details.as_ref().and_then(|d| d.parameter_size.clone()),
                size: m.size,
                name: m.name,
            })
            .collect();
        models.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(models)
    }
}

/// Parse one NDJSON line of a streamed chat response.
fn handle_line(line: &[u8], answer: &mut String, on_token: TokenSink<'_>) -> Result<()> {
    let text = String::from_utf8_lossy(line);
    let text = text.trim();
    if text.is_empty() {
        return Ok(());
    }
    let chunk: ChatChunk = serde_json::from_str(text)
        .map_err(|e| VaultError::Model(format!("unexpected chat stream line: {e}")))?;
    if let Some(error) = chunk.error {
        return Err(VaultError::Model(error));
    }
    if let Some(message) = chunk.message
        && !message.content.is_empty()
    {
        answer.push_str(&message.content);
        on_token(&message.content);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::ChatMessage;
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn embeds_inputs_in_order() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/embed"))
            .and(body_partial_json(json!({ "model": "nomic-embed-text" })))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "embeddings": [[1.0, 0.0], [0.0, 1.0]] })),
            )
            .mount(&server)
            .await;

        let client = OllamaClient::new(server.uri());
        let vectors = client
            .embed("nomic-embed-text", &["a".into(), "b".into()])
            .await
            .unwrap();
        assert_eq!(vectors, vec![vec![1.0, 0.0], vec![0.0, 1.0]]);
    }

    #[tokio::test]
    async fn streams_chat_tokens() {
        let server = MockServer::start().await;
        let stream = concat!(
            "{\"message\":{\"role\":\"assistant\",\"content\":\"Hel\"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"lo\"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true}"
        );
        Mock::given(method("POST"))
            .and(path("/api/chat"))
            .respond_with(ResponseTemplate::new(200).set_body_string(stream))
            .mount(&server)
            .await;

        let client = OllamaClient::new(server.uri());
        let mut tokens = Vec::new();
        let answer = client
            .chat(
                ChatRequest {
                    model: "qwen3:8b".into(),
                    messages: vec![ChatMessage::user("hi")],
                    temperature: Some(0.2),
                },
                &mut |t| tokens.push(t.to_owned()),
            )
            .await
            .unwrap();
        assert_eq!(answer, "Hello");
        assert_eq!(tokens, vec!["Hel", "lo"]);
    }

    #[tokio::test]
    async fn reports_a_missing_model() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/chat"))
            .respond_with(
                ResponseTemplate::new(404).set_body_json(json!({ "error": "model not found" })),
            )
            .mount(&server)
            .await;

        let client = OllamaClient::new(server.uri());
        let error = client
            .chat(
                ChatRequest {
                    model: "missing".into(),
                    messages: vec![ChatMessage::user("hi")],
                    temperature: None,
                },
                &mut |_| {},
            )
            .await
            .unwrap_err();
        assert_eq!(error.code(), "model_error");
        assert!(error.to_string().contains("model not found"));
    }

    #[tokio::test]
    async fn reports_an_unreachable_runtime() {
        let client = OllamaClient::new("http://127.0.0.1:9");
        let error = client.list_models().await.unwrap_err();
        assert_eq!(error.code(), "runtime_unavailable");
    }

    #[tokio::test]
    async fn lists_models_and_flags_embedding_models() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/tags"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "models": [
                    { "name": "qwen3:8b", "size": 5, "details": { "family": "qwen3", "parameter_size": "8.2B" } },
                    { "name": "nomic-embed-text:latest", "size": 1, "details": { "family": "nomic-bert" } }
                ]
            })))
            .mount(&server)
            .await;

        let models = OllamaClient::new(server.uri()).list_models().await.unwrap();
        assert_eq!(models.len(), 2);
        assert!(
            models[0].embedding,
            "nomic-embed-text sorts first and is an embedding model"
        );
        assert!(!models[1].embedding);
        assert_eq!(models[1].parameter_size.as_deref(), Some("8.2B"));
    }
}
