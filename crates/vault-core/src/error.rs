//! Error type shared by every part of the engine.

use thiserror::Error;

/// Result alias used across `vault-core`.
pub type Result<T, E = VaultError> = std::result::Result<T, E>;

/// Everything that can go wrong inside the vault.
///
/// Variants carry a short, user-presentable message; hosts map them to their
/// own error codes (see [`VaultError::code`]).
#[derive(Debug, Error)]
pub enum VaultError {
    /// The local model runtime (Ollama) could not be reached.
    #[error("the model runtime is not reachable at {url}: {message}")]
    RuntimeUnavailable { url: String, message: String },

    /// The model runtime answered with an error, e.g. a model that is not installed.
    #[error("the model runtime refused the request: {0}")]
    Model(String),

    /// A requested record does not exist.
    #[error("{entity} {id} was not found")]
    NotFound { entity: &'static str, id: String },

    /// The caller sent something the vault cannot accept.
    #[error("{0}")]
    InvalidInput(String),

    /// A file could not be read or parsed.
    #[error("could not read {path}: {message}")]
    Document { path: String, message: String },

    /// The vector store failed.
    #[error("vector store error: {0}")]
    VectorStore(String),

    /// The metadata database failed.
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    /// A database migration failed.
    #[error("database migration error: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),

    /// A file system operation failed.
    #[error("file system error: {0}")]
    Io(#[from] std::io::Error),

    /// JSON could not be encoded or decoded.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

impl VaultError {
    /// A stable, machine-readable code for hosts (HTTP API, desktop app).
    pub fn code(&self) -> &'static str {
        match self {
            Self::RuntimeUnavailable { .. } => "runtime_unavailable",
            Self::Model(_) => "model_error",
            Self::NotFound { .. } => "not_found",
            Self::InvalidInput(_) => "invalid_input",
            Self::Document { .. } => "document_error",
            Self::VectorStore(_) => "vector_store_error",
            Self::Database(_) | Self::Migration(_) => "database_error",
            Self::Io(_) => "io_error",
            Self::Json(_) => "json_error",
        }
    }

    pub(crate) fn not_found(entity: &'static str, id: impl Into<String>) -> Self {
        Self::NotFound {
            entity,
            id: id.into(),
        }
    }
}

impl From<lancedb::Error> for VaultError {
    fn from(error: lancedb::Error) -> Self {
        Self::VectorStore(error.to_string())
    }
}
