//! Records the vault stores and returns to hosts.

use serde::{Deserialize, Serialize};

use crate::config::{DEFAULT_CHAT_MODEL, DEFAULT_EMBEDDING_MODEL};
use crate::llm::Role;

/// A named set of documents that is searched together.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
pub struct Collection {
    pub id: String,
    pub name: String,
    /// Embedding model fixed when the collection was created; vectors from
    /// different models cannot be compared.
    pub embedding_model: String,
    pub created_at: String,
}

/// A collection with its document and chunk counts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
pub struct CollectionSummary {
    pub id: String,
    pub name: String,
    pub embedding_model: String,
    pub created_at: String,
    pub document_count: i64,
    pub chunk_count: i64,
}

/// A file that was read into a collection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
pub struct Document {
    pub id: String,
    pub collection_id: String,
    /// Absolute path of the file on this computer.
    pub path: String,
    pub title: String,
    pub sha256: String,
    pub bytes: i64,
    pub chunk_count: i64,
    pub ingested_at: String,
}

/// A chat thread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
pub struct Conversation {
    pub id: String,
    pub collection_id: Option<String>,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
}

/// A source quoted in an answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Citation {
    /// The number the answer uses, as in `[1]`.
    pub index: u32,
    pub document_id: String,
    pub title: String,
    pub path: String,
    pub excerpt: String,
    pub score: f32,
}

/// A message of a conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub conversation_id: String,
    pub role: Role,
    pub content: String,
    pub citations: Vec<Citation>,
    pub created_at: String,
}

/// User preferences that apply to the whole vault.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Model used for answers and workflows.
    pub chat_model: String,
    /// Model used for new collections.
    pub embedding_model: String,
    /// Number of chunks retrieved per question.
    pub top_k: u32,
    /// Sampling temperature for answers.
    pub temperature: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            chat_model: DEFAULT_CHAT_MODEL.into(),
            embedding_model: DEFAULT_EMBEDDING_MODEL.into(),
            top_k: 6,
            temperature: 0.2,
        }
    }
}

impl Settings {
    /// Reject values the engine cannot work with.
    pub fn validate(&self) -> crate::Result<()> {
        if self.chat_model.trim().is_empty() || self.embedding_model.trim().is_empty() {
            return Err(crate::VaultError::InvalidInput(
                "choose a chat model and an embedding model".into(),
            ));
        }
        if !(1..=20).contains(&self.top_k) {
            return Err(crate::VaultError::InvalidInput(
                "the number of sources must be between 1 and 20".into(),
            ));
        }
        if !(0.0..=2.0).contains(&self.temperature) {
            return Err(crate::VaultError::InvalidInput(
                "the temperature must be between 0 and 2".into(),
            ));
        }
        Ok(())
    }
}

/// Progress of a folder ingest, reported after each file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IngestProgress {
    pub total: usize,
    pub processed: usize,
    pub current: String,
}

/// A file that could not be ingested.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IngestFailure {
    pub path: String,
    pub reason: String,
}

/// Outcome of a folder ingest.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IngestReport {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    /// Documents removed because their files are gone from the folder.
    pub removed: usize,
    pub chunks: usize,
    pub failed: Vec<IngestFailure>,
}
