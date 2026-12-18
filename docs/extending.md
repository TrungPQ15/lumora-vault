# Extending Lumora Vault

The engine is built around a few small seams. Each one can be extended without
changing the others, and each has a test double you can copy.

| You want to…                      | Change                                   | Start from                         |
| --------------------------------- | ---------------------------------------- | ---------------------------------- |
| Use another model runtime         | implement `LanguageModel`                | `llm/ollama.rs`, `llm/fake.rs`     |
| Store vectors somewhere else      | implement `VectorStore`                  | `store/lance.rs`, `store/memory.rs`|
| Add a built-in agent workflow     | add a `WorkflowDefinition`               | `workflow.rs`                      |
| Read a new file type              | extend `FileKind` and `load`             | `ingest.rs`                        |
| Expose a feature over HTTP        | add a route in `vault-server`            | `vault-server/src/lib.rs`          |
| Store new data                    | add a migration                          | `vault-core/migrations/`           |

## A model runtime

`LanguageModel` has three methods: `embed`, `chat` (streaming text through a
callback) and `list_models`. A backend for llama.cpp, LM Studio or any
OpenAI-compatible local server only needs those.

```rust
use std::sync::Arc;
use vault_core::{LanceStore, Vault, VaultConfig};

let config = VaultConfig::new("./vault-data");
let llm = Arc::new(MyRuntime::new("http://127.0.0.1:8080"));
let store = Arc::new(LanceStore::open(&config.vectors_path()).await?);
let vault = Vault::open_with(&config, llm, store).await?;
```

Map transport failures to `VaultError::RuntimeUnavailable` and model errors to
`VaultError::Model`, so every host shows the same message. Test the backend
against a mock HTTP server with `wiremock`, like `llm/ollama.rs`.

## A vector store

`VectorStore` stores chunk embeddings per collection and returns the closest
ones. A PostgreSQL + pgvector store for a shared team server would implement
the same four methods. Run the store through the shared expectations in
`tests/vault.rs` by opening the vault with it.

## A workflow

A workflow is a list of `AgentStep`s; each step is one agent with a role, a goal
and instructions. Every step sees the request, the sources found in the chosen
collection and the output of the steps before it.

```rust
WorkflowDefinition {
    id: "incident".into(),
    name: "Incident review".into(),
    description: "From an incident report to causes, fixes and a summary.".into(),
    steps: vec![
        step("timeline", "Investigator", "Timeline", "Rebuild what happened and when."),
        step("causes", "Analyst", "Root causes", "Find the causes behind the timeline."),
        step("summary", "Writer", "Summary", "Write a short review for the team."),
    ],
}
```

Add it to `builtin_workflows()` with a test for its ids. Workflow ids are stored
with each run, so do not rename one that has shipped.

## A file type

Add the extension to `file_kind` and, when the file is not plain text, a branch
in `load` that turns it into text. Parsing must not panic on a damaged file:
return `VaultError::Document`, which the ingest report lists as a failure for
that file only.

## An HTTP endpoint

Add the route in `vault-server/src/lib.rs`, map errors through `ApiError`,
add a test in `tests/api.rs` and document it in [api.md](api.md). Streaming
endpoints send Server-Sent Events with the same event names as the engine.

## Stored data

Add a numbered SQL file in `crates/vault-core/migrations/`. Migrations run when
the vault opens and must never be edited after a release.
