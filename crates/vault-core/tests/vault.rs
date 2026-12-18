//! End-to-end tests of the vault with the fake model, on both vector stores.

use std::path::Path;
use std::sync::Arc;

use vault_core::{
    AskEvent, AskRequest, FakeModel, LanceStore, MemoryStore, RunRequest, RunStatus, Settings,
    Vault, VaultConfig, VaultError, VectorStore, WorkflowEvent,
};

struct Fixture {
    vault: Vault,
    model: Arc<FakeModel>,
    docs: tempfile::TempDir,
    _data: tempfile::TempDir,
}

async fn fixture_with(store: Option<Arc<dyn VectorStore>>) -> Fixture {
    let data = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let config = VaultConfig::new(data.path());
    let store = match store {
        Some(store) => store,
        None => Arc::new(LanceStore::open(&config.vectors_path()).await.unwrap()),
    };
    let model = Arc::new(FakeModel::new());
    let vault = Vault::open_with(&config, model.clone(), store)
        .await
        .unwrap();
    Fixture {
        vault,
        model,
        docs,
        _data: data,
    }
}

async fn fixture() -> Fixture {
    fixture_with(Some(Arc::new(MemoryStore::new()))).await
}

fn write(root: &Path, name: &str, text: &str) {
    let path = root.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn seed(root: &Path) {
    write(
        root,
        "handbook/leave.md",
        "# Leave policy\n\nEvery employee gets 15 paid leave days per year. Unused leave days carry over to March.",
    );
    write(
        root,
        "handbook/expenses.txt",
        "Expenses: submit receipts within 30 days. Travel expenses need manager approval.",
    );
    write(root, "handbook/logo.png", "not a document");
}

#[tokio::test]
async fn settings_default_validate_and_persist() {
    let f = fixture().await;
    assert_eq!(f.vault.settings().await.unwrap(), Settings::default());

    let settings = Settings {
        top_k: 0,
        ..Settings::default()
    };
    let error = f.vault.update_settings(settings).await.unwrap_err();
    assert_eq!(error.code(), "invalid_input");

    let settings = Settings {
        chat_model: "fake-chat".into(),
        embedding_model: "fake-embed".into(),
        top_k: 3,
        temperature: 0.5,
    };
    f.vault.update_settings(settings.clone()).await.unwrap();
    assert_eq!(f.vault.settings().await.unwrap(), settings);
}

#[tokio::test]
async fn runtime_status_lists_models() {
    let f = fixture().await;
    let status = f.vault.runtime_status().await;
    assert!(status.reachable);
    assert_eq!(status.models.len(), 2);
}

#[tokio::test]
async fn collections_can_be_created_renamed_and_deleted() {
    let f = fixture().await;
    assert_eq!(
        f.vault.create_collection("   ").await.unwrap_err().code(),
        "invalid_input"
    );
    let collection = f.vault.create_collection("  Handbook ").await.unwrap();
    assert_eq!(collection.name, "Handbook");
    assert_eq!(
        collection.embedding_model,
        Settings::default().embedding_model
    );

    let renamed = f
        .vault
        .rename_collection(&collection.id, "HR handbook")
        .await
        .unwrap();
    assert_eq!(renamed.name, "HR handbook");
    assert_eq!(f.vault.list_collections().await.unwrap().len(), 1);

    f.vault.delete_collection(&collection.id).await.unwrap();
    assert!(f.vault.list_collections().await.unwrap().is_empty());
    assert!(matches!(
        f.vault.delete_collection(&collection.id).await,
        Err(VaultError::NotFound { .. })
    ));
}

#[tokio::test]
async fn ingest_reads_new_files_skips_unchanged_and_removes_missing() {
    let f = fixture().await;
    seed(f.docs.path());
    let collection = f.vault.create_collection("Handbook").await.unwrap();

    let mut progress = Vec::new();
    let report = f
        .vault
        .ingest(&collection.id, f.docs.path(), &mut |p| progress.push(p))
        .await
        .unwrap();
    assert_eq!(report.added, 2);
    assert_eq!(report.unchanged, 0);
    assert!(report.chunks >= 2);
    assert!(report.failed.is_empty());
    assert_eq!(progress.len(), 2);
    assert_eq!(progress.last().unwrap().processed, 2);

    let documents = f.vault.list_documents(&collection.id).await.unwrap();
    assert_eq!(documents.len(), 2);
    assert!(documents.iter().any(|d| d.title == "Leave policy"));

    let again = f
        .vault
        .ingest(&collection.id, f.docs.path(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(again.unchanged, 2);
    assert_eq!(again.added + again.updated, 0);

    write(
        f.docs.path(),
        "handbook/leave.md",
        "# Leave policy\n\nEvery employee gets 18 paid leave days per year.",
    );
    std::fs::remove_file(f.docs.path().join("handbook/expenses.txt")).unwrap();
    let changed = f
        .vault
        .ingest(&collection.id, f.docs.path(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(changed.updated, 1);
    assert_eq!(changed.removed, 1);
    assert_eq!(
        f.vault.list_documents(&collection.id).await.unwrap().len(),
        1
    );

    let summary = &f.vault.list_collections().await.unwrap()[0];
    assert_eq!(summary.document_count, 1);
    assert!(summary.chunk_count >= 1);
}

#[tokio::test]
async fn ingest_reports_unreadable_files_and_missing_folders() {
    let f = fixture().await;
    write(f.docs.path(), "good.md", "# Good\n\nReadable text.");
    write(f.docs.path(), "empty.txt", "   ");
    let collection = f.vault.create_collection("Mixed").await.unwrap();
    let report = f
        .vault
        .ingest(&collection.id, f.docs.path(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(report.added, 1);
    assert_eq!(report.failed.len(), 1);
    assert!(report.failed[0].path.ends_with("empty.txt"));

    let missing = f
        .vault
        .ingest(&collection.id, Path::new("/no/such/folder"), &mut |_| {})
        .await
        .unwrap_err();
    assert_eq!(missing.code(), "invalid_input");
}

#[tokio::test]
async fn answers_cite_sources_and_continue_conversations() {
    let f = fixture().await;
    seed(f.docs.path());
    let collection = f.vault.create_collection("Handbook").await.unwrap();
    f.vault
        .ingest(&collection.id, f.docs.path(), &mut |_| {})
        .await
        .unwrap();

    let mut events = Vec::new();
    let answer = f
        .vault
        .ask(
            AskRequest {
                question: "How many paid leave days per year?".into(),
                collection_id: Some(collection.id.clone()),
                conversation_id: None,
            },
            &mut |e| events.push(e),
        )
        .await
        .unwrap();

    assert!(
        matches!(events.first(), Some(AskEvent::Sources { citations }) if !citations.is_empty())
    );
    assert!(events.iter().any(|e| matches!(e, AskEvent::Token { .. })));
    assert!(matches!(events.last(), Some(AskEvent::Done { .. })));
    assert_eq!(
        answer.message.citations.len(),
        1,
        "the fake model cites [1]"
    );
    assert_eq!(answer.message.citations[0].title, "Leave policy");

    let prompt = &f.model.requests()[0].messages[0].content;
    assert!(
        prompt.contains("15 paid leave days"),
        "the best source is in the prompt"
    );

    let follow_up = f
        .vault
        .ask(
            AskRequest {
                question: "And do they carry over?".into(),
                collection_id: None,
                conversation_id: Some(answer.conversation_id.clone()),
            },
            &mut |_| {},
        )
        .await
        .unwrap();
    assert_eq!(follow_up.conversation_id, answer.conversation_id);
    let second = &f.model.requests()[1];
    assert_eq!(
        second.messages.len(),
        4,
        "system, earlier question and answer, new question"
    );

    let messages = f.vault.messages(&answer.conversation_id).await.unwrap();
    assert_eq!(messages.len(), 4);
    let conversations = f.vault.list_conversations().await.unwrap();
    assert_eq!(conversations.len(), 1);
    assert_eq!(conversations[0].title, "How many paid leave days per year?");
    assert_eq!(
        conversations[0].collection_id.as_deref(),
        Some(collection.id.as_str())
    );

    f.vault
        .delete_conversation(&answer.conversation_id)
        .await
        .unwrap();
    assert!(f.vault.list_conversations().await.unwrap().is_empty());
}

#[tokio::test]
async fn general_questions_work_without_a_collection() {
    let f = fixture().await;
    let answer = f
        .vault
        .ask(
            AskRequest {
                question: "Hello".into(),
                ..AskRequest::default()
            },
            &mut |_| {},
        )
        .await
        .unwrap();
    assert!(answer.message.citations.is_empty());
    assert_eq!(
        f.vault
            .ask(AskRequest::default(), &mut |_| {})
            .await
            .unwrap_err()
            .code(),
        "invalid_input"
    );
}

#[tokio::test]
async fn workflows_run_every_step_and_are_saved() {
    let f = fixture().await;
    seed(f.docs.path());
    let collection = f.vault.create_collection("Handbook").await.unwrap();
    f.vault
        .ingest(&collection.id, f.docs.path(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(f.vault.workflows().len(), 2);

    let mut events = Vec::new();
    let run = f
        .vault
        .run_workflow(
            RunRequest {
                workflow_id: "sdlc".into(),
                input: "A leave request app for the handbook rules".into(),
                collection_id: Some(collection.id.clone()),
            },
            &mut |e| events.push(e),
        )
        .await
        .unwrap();

    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(run.steps.len(), 6);
    assert!(matches!(
        events.first(),
        Some(WorkflowEvent::RunStarted { steps: 6, .. })
    ));
    assert!(matches!(
        events.last(),
        Some(WorkflowEvent::RunFinished {
            status: RunStatus::Completed,
            ..
        })
    ));
    let started = events
        .iter()
        .filter(|e| matches!(e, WorkflowEvent::StepStarted { .. }))
        .count();
    assert_eq!(started, 6);

    let requests = f.model.requests();
    let last_prompt = &requests.last().unwrap().messages[1].content;
    assert!(last_prompt.contains("## Business Analyst (requirements)"));
    assert!(last_prompt.contains("## Sources"));

    let saved = f.vault.run(&run.id).await.unwrap();
    assert_eq!(saved.steps.len(), 6);
    assert_eq!(saved.steps[5].role, "Reviewer");
    assert_eq!(f.vault.list_runs().await.unwrap().len(), 1);

    f.vault.delete_run(&run.id).await.unwrap();
    assert!(f.vault.list_runs().await.unwrap().is_empty());

    let unknown = f
        .vault
        .run_workflow(
            RunRequest {
                workflow_id: "nope".into(),
                input: "x".into(),
                collection_id: None,
            },
            &mut |_| {},
        )
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), "not_found");
}

#[tokio::test]
async fn the_full_flow_works_on_lancedb() {
    let f = fixture_with(None).await;
    seed(f.docs.path());
    let collection = f.vault.create_collection("Handbook").await.unwrap();
    let report = f
        .vault
        .ingest(&collection.id, f.docs.path(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(report.added, 2);

    let answer = f
        .vault
        .ask(
            AskRequest {
                question: "Expenses receipts deadline".into(),
                collection_id: Some(collection.id.clone()),
                conversation_id: None,
            },
            &mut |_| {},
        )
        .await
        .unwrap();
    assert_eq!(answer.message.citations[0].title, "expenses.txt");

    f.vault.delete_collection(&collection.id).await.unwrap();
}
