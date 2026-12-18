//! The language-model boundary: embeddings, streamed chat and model listing.
//!
//! [`OllamaClient`] talks to a local Ollama runtime. [`FakeModel`] is a
//! deterministic stand-in for tests and demos that needs no runtime.

mod fake;
mod ollama;

pub use fake::FakeModel;
pub use ollama::OllamaClient;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::Result;

/// Who wrote a chat message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

impl Role {
    /// The role as stored in the database and sent to the runtime.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }

    /// Parse a stored role; unknown values are treated as user text.
    pub fn parse(value: &str) -> Self {
        match value {
            "system" => Self::System,
            "assistant" => Self::Assistant,
            _ => Self::User,
        }
    }
}

/// One message of a chat exchange.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: Role::System,
            content: content.into(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: content.into(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: Role::Assistant,
            content: content.into(),
        }
    }
}

/// A chat completion request.
#[derive(Debug, Clone)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    /// Sampling temperature; `None` keeps the model's default.
    pub temperature: Option<f32>,
}

/// A model installed in the runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub name: String,
    /// Size on disk in bytes.
    pub size: u64,
    /// Model family reported by the runtime, e.g. `qwen3`.
    pub family: Option<String>,
    /// Parameter count as reported by the runtime, e.g. `8.2B`.
    pub parameter_size: Option<String>,
    /// Whether the runtime describes the model as an embedding model.
    pub embedding: bool,
}

/// Callback that receives streamed answer text.
pub type TokenSink<'a> = &'a mut (dyn FnMut(&str) + Send);

/// A language-model runtime.
#[async_trait]
pub trait LanguageModel: Send + Sync {
    /// Embed `inputs` with `model`; one vector per input, in order.
    async fn embed(&self, model: &str, inputs: &[String]) -> Result<Vec<Vec<f32>>>;

    /// Run a chat completion, streaming text to `on_token`; returns the full text.
    async fn chat(&self, request: ChatRequest, on_token: TokenSink<'_>) -> Result<String>;

    /// Models installed in the runtime.
    async fn list_models(&self) -> Result<Vec<ModelInfo>>;
}
