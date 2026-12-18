//! Engine configuration.

use std::path::PathBuf;

/// Default address of a local Ollama runtime.
pub const DEFAULT_OLLAMA_URL: &str = "http://127.0.0.1:11434";
/// Chat model suggested on first start. Users can pick any installed model.
pub const DEFAULT_CHAT_MODEL: &str = "qwen3:8b";
/// Embedding model suggested on first start.
pub const DEFAULT_EMBEDDING_MODEL: &str = "nomic-embed-text";

/// Where the vault keeps its data and which runtime it talks to.
#[derive(Debug, Clone)]
pub struct VaultConfig {
    /// Folder that holds `vault.db` (metadata) and `vectors/` (LanceDB).
    pub data_dir: PathBuf,
    /// Base URL of the Ollama runtime.
    pub ollama_url: String,
}

impl VaultConfig {
    /// Configuration rooted at `data_dir`, talking to the default Ollama address.
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            ollama_url: DEFAULT_OLLAMA_URL.to_owned(),
        }
    }

    /// Use another Ollama address.
    pub fn with_ollama_url(mut self, url: impl Into<String>) -> Self {
        self.ollama_url = url.into();
        self
    }

    /// Path of the SQLite metadata database.
    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join("vault.db")
    }

    /// Path of the LanceDB vector database.
    pub fn vectors_path(&self) -> PathBuf {
        self.data_dir.join("vectors")
    }
}
