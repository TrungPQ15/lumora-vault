//! The [`Vault`]: one entry point for collections, answers and workflows.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use crate::config::VaultConfig;
use crate::db::{self, new_id, now};
use crate::error::{Result, VaultError};
use crate::ingest;
use crate::llm::{ChatMessage, ChatRequest, LanguageModel, ModelInfo, OllamaClient, Role};
use crate::model::{
    Citation, Collection, CollectionSummary, Conversation, Document, IngestFailure, IngestProgress,
    IngestReport, Message, Settings,
};
use crate::rag::{self, Source};
use crate::store::{ChunkRecord, LanceStore, VectorStore};
use crate::workflow::{
    self, RunStatus, StepResult, WorkflowDefinition, WorkflowEvent, WorkflowRun,
};

/// Chunks embedded per request to the runtime.
const EMBED_BATCH: usize = 16;
/// Earlier messages sent with a follow-up question.
const HISTORY_MESSAGES: i64 = 6;
/// Longest accepted question or workflow request, in characters.
const MAX_INPUT_CHARS: usize = 16_000;
const SETTINGS_KEY: &str = "settings";

/// Whether the model runtime answers, and what it has installed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeStatus {
    pub reachable: bool,
    pub url: String,
    pub models: Vec<ModelInfo>,
    pub error: Option<String>,
}

/// A question to answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AskRequest {
    pub question: String,
    /// Search this collection; `None` asks the model without documents.
    #[serde(default)]
    pub collection_id: Option<String>,
    /// Continue this conversation; `None` starts a new one.
    #[serde(default)]
    pub conversation_id: Option<String>,
}

/// What happens while a question is answered, in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AskEvent {
    /// The sources found for the question, before the answer starts.
    Sources { citations: Vec<Citation> },
    /// A piece of the answer.
    Token { text: String },
    /// The answer is complete and saved.
    Done { answer: Answer },
}

/// A saved answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub conversation_id: String,
    pub message: Message,
}

/// A workflow to run.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunRequest {
    pub workflow_id: String,
    pub input: String,
    #[serde(default)]
    pub collection_id: Option<String>,
}

/// The vault engine. Cheap to clone; clones share the same storage.
#[derive(Clone)]
pub struct Vault {
    pool: SqlitePool,
    llm: Arc<dyn LanguageModel>,
    store: Arc<dyn VectorStore>,
    runtime_url: String,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault")
            .field("runtime_url", &self.runtime_url)
            .finish_non_exhaustive()
    }
}

impl Vault {
    /// Open the vault in `config.data_dir`, using Ollama and LanceDB.
    pub async fn open(config: &VaultConfig) -> Result<Self> {
        let store = LanceStore::open(&config.vectors_path()).await?;
        let llm = OllamaClient::new(config.ollama_url.clone());
        Self::open_with(config, Arc::new(llm), Arc::new(store)).await
    }

    /// Open the vault with a custom model runtime and vector store.
    pub async fn open_with(
        config: &VaultConfig,
        llm: Arc<dyn LanguageModel>,
        store: Arc<dyn VectorStore>,
    ) -> Result<Self> {
        let pool = db::open(&config.database_path()).await?;
        Ok(Self {
            pool,
            llm,
            store,
            runtime_url: config.ollama_url.clone(),
        })
    }

    // ----- settings and runtime -------------------------------------------------

    /// Current settings, or the defaults when none were saved.
    pub async fn settings(&self) -> Result<Settings> {
        let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(SETTINGS_KEY)
            .fetch_optional(&self.pool)
            .await?;
        Ok(match value {
            Some(json) => serde_json::from_str(&json).unwrap_or_default(),
            None => Settings::default(),
        })
    }

    /// Save settings after validating them.
    pub async fn update_settings(&self, settings: Settings) -> Result<Settings> {
        settings.validate()?;
        sqlx::query(
            "INSERT INTO settings (key, value) VALUES (?, ?)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        )
        .bind(SETTINGS_KEY)
        .bind(serde_json::to_string(&settings)?)
        .execute(&self.pool)
        .await?;
        Ok(settings)
    }

    /// Whether the runtime answers, with its installed models.
    pub async fn runtime_status(&self) -> RuntimeStatus {
        match self.llm.list_models().await {
            Ok(models) => RuntimeStatus {
                reachable: true,
                url: self.runtime_url.clone(),
                models,
                error: None,
            },
            Err(error) => RuntimeStatus {
                reachable: false,
                url: self.runtime_url.clone(),
                models: Vec::new(),
                error: Some(error.to_string()),
            },
        }
    }

    // ----- collections ----------------------------------------------------------

    /// Create a collection that uses the current embedding model.
    pub async fn create_collection(&self, name: &str) -> Result<Collection> {
        let name = clean_name(name)?;
        let collection = Collection {
            id: new_id(),
            name,
            embedding_model: self.settings().await?.embedding_model,
            created_at: now(),
        };
        sqlx::query(
            "INSERT INTO collections (id, name, embedding_model, created_at) VALUES (?, ?, ?, ?)",
        )
        .bind(&collection.id)
        .bind(&collection.name)
        .bind(&collection.embedding_model)
        .bind(&collection.created_at)
        .execute(&self.pool)
        .await?;
        Ok(collection)
    }

    /// Rename a collection.
    pub async fn rename_collection(&self, id: &str, name: &str) -> Result<Collection> {
        let name = clean_name(name)?;
        let updated = sqlx::query("UPDATE collections SET name = ? WHERE id = ?")
            .bind(&name)
            .bind(id)
            .execute(&self.pool)
            .await?;
        if updated.rows_affected() == 0 {
            return Err(VaultError::not_found("collection", id));
        }
        self.collection(id).await
    }

    /// One collection.
    pub async fn collection(&self, id: &str) -> Result<Collection> {
        sqlx::query_as::<_, Collection>("SELECT * FROM collections WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| VaultError::not_found("collection", id))
    }

    /// Every collection with its counts, newest first.
    pub async fn list_collections(&self) -> Result<Vec<CollectionSummary>> {
        Ok(sqlx::query_as::<_, CollectionSummary>(
            "SELECT c.id, c.name, c.embedding_model, c.created_at,
                    COUNT(d.id) AS document_count,
                    COALESCE(SUM(d.chunk_count), 0) AS chunk_count
             FROM collections c LEFT JOIN documents d ON d.collection_id = c.id
             GROUP BY c.id ORDER BY c.created_at DESC",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    /// Delete a collection, its documents and its vectors.
    pub async fn delete_collection(&self, id: &str) -> Result<()> {
        self.collection(id).await?;
        self.store.delete_collection(id).await?;
        sqlx::query("DELETE FROM collections WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    // ----- documents ------------------------------------------------------------

    /// Documents of a collection, by path.
    pub async fn list_documents(&self, collection_id: &str) -> Result<Vec<Document>> {
        self.collection(collection_id).await?;
        Ok(sqlx::query_as::<_, Document>(
            "SELECT * FROM documents WHERE collection_id = ? ORDER BY path",
        )
        .bind(collection_id)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Remove one document and its vectors from a collection.
    pub async fn delete_document(&self, collection_id: &str, document_id: &str) -> Result<()> {
        let deleted = sqlx::query("DELETE FROM documents WHERE id = ? AND collection_id = ?")
            .bind(document_id)
            .bind(collection_id)
            .execute(&self.pool)
            .await?;
        if deleted.rows_affected() == 0 {
            return Err(VaultError::not_found("document", document_id));
        }
        self.store.delete_document(collection_id, document_id).await
    }

    /// Read every supported file under `path` into a collection.
    ///
    /// Unchanged files are skipped, changed files are re-read, and documents
    /// whose files disappeared from the folder are removed.
    pub async fn ingest(
        &self,
        collection_id: &str,
        path: &Path,
        on_progress: &mut (dyn FnMut(IngestProgress) + Send),
    ) -> Result<IngestReport> {
        let collection = self.collection(collection_id).await?;
        let root = std::fs::canonicalize(path).map_err(|_| {
            VaultError::InvalidInput(format!("{} was not found on this computer", path.display()))
        })?;
        let files = {
            let root = root.clone();
            tokio::task::spawn_blocking(move || ingest::discover(&root))
                .await
                .map_err(|e| VaultError::InvalidInput(e.to_string()))??
        };

        let mut report = IngestReport::default();
        let total = files.len();
        for (index, file) in files.iter().enumerate() {
            let display = file.display().to_string();
            match self.ingest_file(&collection, file).await {
                Ok(FileOutcome::Added(chunks)) => {
                    report.added += 1;
                    report.chunks += chunks;
                }
                Ok(FileOutcome::Updated(chunks)) => {
                    report.updated += 1;
                    report.chunks += chunks;
                }
                Ok(FileOutcome::Unchanged) => report.unchanged += 1,
                Err(error @ VaultError::RuntimeUnavailable { .. }) => return Err(error),
                Err(error) => report.failed.push(IngestFailure {
                    path: display.clone(),
                    reason: error.to_string(),
                }),
            }
            on_progress(IngestProgress {
                total,
                processed: index + 1,
                current: display,
            });
        }

        if root.is_dir() {
            report.removed = self.remove_missing(&collection.id, &root, &files).await?;
        }
        Ok(report)
    }

    async fn ingest_file(&self, collection: &Collection, file: &Path) -> Result<FileOutcome> {
        let path = file.display().to_string();
        let loaded = {
            let file = file.to_path_buf();
            tokio::task::spawn_blocking(move || ingest::load(&file))
                .await
                .map_err(|e| VaultError::Document {
                    path: path.clone(),
                    message: e.to_string(),
                })??
        };

        let existing: Option<(String, String)> =
            sqlx::query_as("SELECT id, sha256 FROM documents WHERE collection_id = ? AND path = ?")
                .bind(&collection.id)
                .bind(&path)
                .fetch_optional(&self.pool)
                .await?;
        if let Some((_, sha)) = &existing
            && *sha == loaded.sha256
        {
            return Ok(FileOutcome::Unchanged);
        }

        let document_id = existing.as_ref().map_or_else(new_id, |(id, _)| id.clone());
        let texts = ingest::chunk(&loaded.text, loaded.kind);
        let mut records = Vec::with_capacity(texts.len());
        for (batch_index, batch) in texts.chunks(EMBED_BATCH).enumerate() {
            let vectors = self.llm.embed(&collection.embedding_model, batch).await?;
            for (offset, (text, embedding)) in batch.iter().zip(vectors).enumerate() {
                records.push(ChunkRecord {
                    id: new_id(),
                    document_id: document_id.clone(),
                    ordinal: u32::try_from(batch_index * EMBED_BATCH + offset).unwrap_or(u32::MAX),
                    text: text.clone(),
                    embedding,
                });
            }
        }

        self.store
            .delete_document(&collection.id, &document_id)
            .await?;
        let chunk_count = records.len();
        self.store.upsert(&collection.id, records).await?;
        sqlx::query(
            "INSERT INTO documents (id, collection_id, path, title, sha256, bytes, chunk_count, ingested_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (collection_id, path) DO UPDATE SET
                title = excluded.title, sha256 = excluded.sha256, bytes = excluded.bytes,
                chunk_count = excluded.chunk_count, ingested_at = excluded.ingested_at",
        )
        .bind(&document_id)
        .bind(&collection.id)
        .bind(&path)
        .bind(ingest::title_for(file, &loaded.text, loaded.kind))
        .bind(&loaded.sha256)
        .bind(i64::try_from(loaded.bytes).unwrap_or(i64::MAX))
        .bind(i64::try_from(chunk_count).unwrap_or(i64::MAX))
        .bind(now())
        .execute(&self.pool)
        .await?;

        Ok(if existing.is_some() {
            FileOutcome::Updated(chunk_count)
        } else {
            FileOutcome::Added(chunk_count)
        })
    }

    async fn remove_missing(
        &self,
        collection_id: &str,
        root: &Path,
        present: &[PathBuf],
    ) -> Result<usize> {
        let documents: Vec<(String, String)> =
            sqlx::query_as("SELECT id, path FROM documents WHERE collection_id = ?")
                .bind(collection_id)
                .fetch_all(&self.pool)
                .await?;
        let present: std::collections::HashSet<String> =
            present.iter().map(|p| p.display().to_string()).collect();
        let mut removed = 0;
        for (id, path) in documents {
            if Path::new(&path).starts_with(root) && !present.contains(&path) {
                self.delete_document(collection_id, &id).await?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    // ----- answers --------------------------------------------------------------

    /// Answer a question, streaming events, and save it to its conversation.
    pub async fn ask(
        &self,
        request: AskRequest,
        on_event: &mut (dyn FnMut(AskEvent) + Send),
    ) -> Result<Answer> {
        let question = clean_input(&request.question, "question")?;
        let settings = self.settings().await?;

        let conversation = match &request.conversation_id {
            Some(id) => Some(self.conversation(id).await?),
            None => None,
        };
        let collection_id = request
            .collection_id
            .clone()
            .or_else(|| conversation.as_ref().and_then(|c| c.collection_id.clone()));
        let collection = match &collection_id {
            Some(id) => Some(self.collection(id).await?),
            None => None,
        };

        let sources = match &collection {
            Some(collection) => self.retrieve(collection, &question, settings.top_k).await?,
            None => Vec::new(),
        };
        on_event(AskEvent::Sources {
            citations: rag::citations_for("", &sources),
        });

        let history = match &conversation {
            Some(c) => self.recent_history(&c.id).await?,
            None => Vec::new(),
        };
        let messages = rag::build_messages(&sources, &history, &question, collection.is_some());
        let text = self
            .llm
            .chat(
                ChatRequest {
                    model: settings.chat_model.clone(),
                    messages,
                    temperature: Some(settings.temperature),
                },
                &mut |token| {
                    on_event(AskEvent::Token {
                        text: token.to_owned(),
                    })
                },
            )
            .await?;
        let citations = if collection.is_some() {
            rag::citations_for(&text, &sources)
        } else {
            Vec::new()
        };

        let conversation_id = match conversation {
            Some(c) => c.id,
            None => {
                self.create_conversation(collection_id.as_deref(), &question)
                    .await?
            }
        };
        self.save_message(&conversation_id, Role::User, &question, &[])
            .await?;
        let message = self
            .save_message(&conversation_id, Role::Assistant, &text, &citations)
            .await?;
        let answer = Answer {
            conversation_id,
            message,
        };
        on_event(AskEvent::Done {
            answer: answer.clone(),
        });
        Ok(answer)
    }

    async fn retrieve(
        &self,
        collection: &Collection,
        query: &str,
        top_k: u32,
    ) -> Result<Vec<Source>> {
        let vector = self
            .llm
            .embed(&collection.embedding_model, &[query.to_owned()])
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| VaultError::Model("the runtime returned no embedding".into()))?;
        let hits = self
            .store
            .search(&collection.id, &vector, top_k as usize)
            .await?;

        let mut documents: HashMap<String, (String, String)> = HashMap::new();
        let mut sources = Vec::with_capacity(hits.len());
        for hit in hits {
            if !documents.contains_key(&hit.document_id) {
                let row = sqlx::query("SELECT title, path FROM documents WHERE id = ?")
                    .bind(&hit.document_id)
                    .fetch_optional(&self.pool)
                    .await?;
                // Vectors of a deleted document can briefly outlive its row; skip them.
                let Some(row) = row else { continue };
                documents.insert(hit.document_id.clone(), (row.get("title"), row.get("path")));
            }
            let (title, path) = documents[&hit.document_id].clone();
            sources.push(Source {
                document_id: hit.document_id,
                title,
                path,
                text: hit.text,
                score: hit.score,
            });
        }
        Ok(sources)
    }

    // ----- conversations --------------------------------------------------------

    /// Conversations, most recently active first.
    pub async fn list_conversations(&self) -> Result<Vec<Conversation>> {
        Ok(sqlx::query_as::<_, Conversation>(
            "SELECT * FROM conversations ORDER BY updated_at DESC",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    /// One conversation.
    pub async fn conversation(&self, id: &str) -> Result<Conversation> {
        sqlx::query_as::<_, Conversation>("SELECT * FROM conversations WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| VaultError::not_found("conversation", id))
    }

    /// Messages of a conversation, oldest first.
    pub async fn messages(&self, conversation_id: &str) -> Result<Vec<Message>> {
        self.conversation(conversation_id).await?;
        let rows = sqlx::query(
            "SELECT id, conversation_id, role, content, citations, created_at
             FROM messages WHERE conversation_id = ? ORDER BY created_at, rowid",
        )
        .bind(conversation_id)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(message_from_row).collect()
    }

    /// Delete a conversation and its messages.
    pub async fn delete_conversation(&self, id: &str) -> Result<()> {
        let deleted = sqlx::query("DELETE FROM conversations WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        if deleted.rows_affected() == 0 {
            return Err(VaultError::not_found("conversation", id));
        }
        Ok(())
    }

    async fn create_conversation(
        &self,
        collection_id: Option<&str>,
        question: &str,
    ) -> Result<String> {
        let id = new_id();
        let at = now();
        sqlx::query(
            "INSERT INTO conversations (id, collection_id, title, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(collection_id)
        .bind(rag::title_from(question))
        .bind(&at)
        .bind(&at)
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    async fn recent_history(&self, conversation_id: &str) -> Result<Vec<ChatMessage>> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT role, content FROM (
                 SELECT role, content, created_at, rowid FROM messages
                 WHERE conversation_id = ? ORDER BY created_at DESC, rowid DESC LIMIT ?
             ) ORDER BY created_at, rowid",
        )
        .bind(conversation_id)
        .bind(HISTORY_MESSAGES)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(role, content)| ChatMessage {
                role: Role::parse(&role),
                content,
            })
            .collect())
    }

    async fn save_message(
        &self,
        conversation_id: &str,
        role: Role,
        content: &str,
        citations: &[Citation],
    ) -> Result<Message> {
        let message = Message {
            id: new_id(),
            conversation_id: conversation_id.to_owned(),
            role,
            content: content.to_owned(),
            citations: citations.to_vec(),
            created_at: now(),
        };
        sqlx::query(
            "INSERT INTO messages (id, conversation_id, role, content, citations, created_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(&message.id)
        .bind(&message.conversation_id)
        .bind(role.as_str())
        .bind(&message.content)
        .bind(serde_json::to_string(&message.citations)?)
        .bind(&message.created_at)
        .execute(&self.pool)
        .await?;
        sqlx::query("UPDATE conversations SET updated_at = ? WHERE id = ?")
            .bind(&message.created_at)
            .bind(conversation_id)
            .execute(&self.pool)
            .await?;
        Ok(message)
    }

    // ----- workflows ------------------------------------------------------------

    /// The built-in workflows.
    pub fn workflows(&self) -> Vec<WorkflowDefinition> {
        workflow::builtin_workflows()
    }

    /// Run a workflow step by step, streaming events, and save every step.
    ///
    /// A step that fails ends the run with [`RunStatus::Failed`]; the run and
    /// the steps finished before it are still returned and saved.
    pub async fn run_workflow(
        &self,
        request: RunRequest,
        on_event: &mut (dyn FnMut(WorkflowEvent) + Send),
    ) -> Result<WorkflowRun> {
        let definition = workflow::find_workflow(&request.workflow_id)
            .ok_or_else(|| VaultError::not_found("workflow", &request.workflow_id))?;
        let input = clean_input(&request.input, "request")?;
        let settings = self.settings().await?;
        let collection = match &request.collection_id {
            Some(id) => Some(self.collection(id).await?),
            None => None,
        };
        let sources = match &collection {
            Some(c) => rag::format_sources(&self.retrieve(c, &input, settings.top_k).await?),
            None => String::new(),
        };

        let mut run = WorkflowRun {
            id: new_id(),
            workflow_id: definition.id.clone(),
            collection_id: request.collection_id.clone(),
            input,
            model: settings.chat_model.clone(),
            status: RunStatus::Running,
            error: None,
            created_at: now(),
            finished_at: None,
            steps: Vec::new(),
        };
        sqlx::query(
            "INSERT INTO workflow_runs (id, workflow_id, collection_id, input, model, status, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&run.id)
        .bind(&run.workflow_id)
        .bind(&run.collection_id)
        .bind(&run.input)
        .bind(&run.model)
        .bind(run.status.as_str())
        .bind(&run.created_at)
        .execute(&self.pool)
        .await?;
        on_event(WorkflowEvent::RunStarted {
            run_id: run.id.clone(),
            steps: definition.steps.len(),
        });

        for (index, step) in definition.steps.iter().enumerate() {
            on_event(WorkflowEvent::StepStarted {
                index,
                step_id: step.id.clone(),
                role: step.role.clone(),
            });
            let messages = workflow::step_messages(step, &run.input, &sources, &run.steps);
            let output = self
                .llm
                .chat(
                    ChatRequest {
                        model: settings.chat_model.clone(),
                        messages,
                        temperature: Some(settings.temperature),
                    },
                    &mut |token| {
                        on_event(WorkflowEvent::Token {
                            index,
                            text: token.to_owned(),
                        })
                    },
                )
                .await;
            let output = match output {
                Ok(output) => output,
                Err(error) => {
                    run.status = RunStatus::Failed;
                    run.error = Some(error.to_string());
                    break;
                }
            };
            sqlx::query(
                "INSERT INTO workflow_steps (run_id, ordinal, step_id, role, output, finished_at)
                 VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(&run.id)
            .bind(i64::try_from(index).unwrap_or(i64::MAX))
            .bind(&step.id)
            .bind(&step.role)
            .bind(&output)
            .bind(now())
            .execute(&self.pool)
            .await?;
            run.steps.push(StepResult {
                index,
                step_id: step.id.clone(),
                role: step.role.clone(),
                output,
            });
            on_event(WorkflowEvent::StepFinished {
                index,
                step_id: step.id.clone(),
            });
        }

        if run.status == RunStatus::Running {
            run.status = RunStatus::Completed;
        }
        run.finished_at = Some(now());
        sqlx::query("UPDATE workflow_runs SET status = ?, error = ?, finished_at = ? WHERE id = ?")
            .bind(run.status.as_str())
            .bind(&run.error)
            .bind(&run.finished_at)
            .bind(&run.id)
            .execute(&self.pool)
            .await?;
        on_event(WorkflowEvent::RunFinished {
            run_id: run.id.clone(),
            status: run.status,
            error: run.error.clone(),
        });
        Ok(run)
    }

    /// Workflow runs, newest first, without step outputs.
    pub async fn list_runs(&self) -> Result<Vec<WorkflowRun>> {
        let rows = sqlx::query("SELECT * FROM workflow_runs ORDER BY created_at DESC")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.into_iter().map(run_from_row).collect())
    }

    /// One workflow run with its step outputs.
    pub async fn run(&self, id: &str) -> Result<WorkflowRun> {
        let row = sqlx::query("SELECT * FROM workflow_runs WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| VaultError::not_found("workflow run", id))?;
        let mut run = run_from_row(row);
        let steps: Vec<(i64, String, String, String)> = sqlx::query_as(
            "SELECT ordinal, step_id, role, output FROM workflow_steps WHERE run_id = ? ORDER BY ordinal",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        run.steps = steps
            .into_iter()
            .map(|(ordinal, step_id, role, output)| StepResult {
                index: usize::try_from(ordinal).unwrap_or_default(),
                step_id,
                role,
                output,
            })
            .collect();
        Ok(run)
    }

    /// Delete a workflow run.
    pub async fn delete_run(&self, id: &str) -> Result<()> {
        let deleted = sqlx::query("DELETE FROM workflow_runs WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        if deleted.rows_affected() == 0 {
            return Err(VaultError::not_found("workflow run", id));
        }
        Ok(())
    }
}

enum FileOutcome {
    Added(usize),
    Updated(usize),
    Unchanged,
}

fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err(VaultError::InvalidInput(
            "a collection name needs 1 to 80 characters".into(),
        ));
    }
    Ok(name.to_owned())
}

fn clean_input(text: &str, what: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(VaultError::InvalidInput(format!("the {what} is empty")));
    }
    if text.chars().count() > MAX_INPUT_CHARS {
        return Err(VaultError::InvalidInput(format!(
            "the {what} is longer than {MAX_INPUT_CHARS} characters"
        )));
    }
    Ok(text.to_owned())
}

fn message_from_row(row: sqlx::sqlite::SqliteRow) -> Result<Message> {
    let citations: String = row.get("citations");
    Ok(Message {
        id: row.get("id"),
        conversation_id: row.get("conversation_id"),
        role: Role::parse(row.get::<&str, _>("role")),
        content: row.get("content"),
        citations: serde_json::from_str(&citations)?,
        created_at: row.get("created_at"),
    })
}

fn run_from_row(row: sqlx::sqlite::SqliteRow) -> WorkflowRun {
    WorkflowRun {
        id: row.get("id"),
        workflow_id: row.get("workflow_id"),
        collection_id: row.get("collection_id"),
        input: row.get("input"),
        model: row.get("model"),
        status: RunStatus::parse(row.get::<&str, _>("status")),
        error: row.get("error"),
        created_at: row.get("created_at"),
        finished_at: row.get("finished_at"),
        steps: Vec::new(),
    }
}
