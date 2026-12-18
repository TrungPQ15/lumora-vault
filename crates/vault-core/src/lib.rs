//! # Lumora Vault core
//!
//! A private knowledge base and agent engine that runs entirely on one
//! computer. It reads documents into collections, answers questions with
//! cited sources, and runs multi-step agent workflows, using a local model
//! runtime ([Ollama](https://ollama.com)) and embedded storage (SQLite for
//! metadata, LanceDB for vectors). Nothing leaves the machine.
//!
//! ```no_run
//! use vault_core::{AskRequest, Vault, VaultConfig};
//!
//! # async fn demo() -> vault_core::Result<()> {
//! let vault = Vault::open(&VaultConfig::new("./vault-data")).await?;
//! let docs = vault.create_collection("Company handbook").await?;
//! vault.ingest(&docs.id, "./handbook".as_ref(), &mut |_| {}).await?;
//! let answer = vault
//!     .ask(
//!         AskRequest {
//!             question: "How many leave days do we get?".into(),
//!             collection_id: Some(docs.id.clone()),
//!             conversation_id: None,
//!         },
//!         &mut |_| {},
//!     )
//!     .await?;
//! println!("{}", answer.message.content);
//! # Ok(())
//! # }
//! ```

pub mod config;
mod db;
pub mod error;
pub mod ingest;
pub mod llm;
pub mod model;
pub mod rag;
pub mod store;
mod vault;
pub mod workflow;

pub use config::VaultConfig;
pub use error::{Result, VaultError};
pub use llm::{ChatMessage, FakeModel, LanguageModel, ModelInfo, OllamaClient, Role};
pub use model::{
    Citation, Collection, CollectionSummary, Conversation, Document, IngestFailure, IngestProgress,
    IngestReport, Message, Settings,
};
pub use store::{LanceStore, MemoryStore, VectorStore};
pub use vault::{Answer, AskEvent, AskRequest, RunRequest, RuntimeStatus, Vault};
pub use workflow::{RunStatus, StepResult, WorkflowDefinition, WorkflowEvent, WorkflowRun};
