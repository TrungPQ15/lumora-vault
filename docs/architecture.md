# Architecture

Lumora Vault is a single process. Everything it needs is either embedded in
it (storage) or running on the same computer (the model runtime).

```text
 Desktop app (Tauri + Leptos)        lumora-vault-server (axum, 127.0.0.1)
              │                                     │
              └──────────────┬──────────────────────┘
                             ▼
                        vault-core
   ┌──────────┬──────────────┬───────────────┬─────────────┐
   │  ingest  │   rag        │   workflow    │   vault     │
   │ discover │ prompts and  │ agent steps,  │ public API, │
   │ load     │ citations    │ built-ins     │ persistence │
   │ chunk    │              │               │             │
   └──────────┴──────────────┴───────────────┴─────────────┘
        │                │                         │
        ▼                ▼                         ▼
  LanguageModel     VectorStore                 SQLite
  (Ollama HTTP)     (LanceDB on disk)        (vault.db: collections,
                                              documents, conversations,
                                              workflow runs, settings)
```

## Crates

| Crate | Role |
| --- | --- |
| `vault-core` | The engine. No HTTP server, no UI; usable from any Rust host. |
| `vault-server` | The `lumora-vault-server` binary: a local HTTP API over `vault-core`. |

The desktop app depends on `vault-core` directly, so it runs the engine in
process and needs no server.

## Data flow

### Reading documents

1. `ingest::discover` walks the folder, skipping hidden folders and build
   output (`.git`, `node_modules`, `target`, …), and keeps supported files.
2. `ingest::load` reads each file (PDF text extraction runs on a blocking
   thread and is protected against parser panics), normalises line endings and
   computes a SHA-256 hash.
3. Unchanged files (same path and hash) are skipped.
4. `ingest::chunk` splits text into 600–1,200 character chunks with 150
   characters of overlap, following Markdown structure where possible.
5. Chunks are embedded in batches of 16 with the collection's embedding model
   and written to the collection's LanceDB table; the document row is saved in
   SQLite.
6. Documents whose files disappeared from the folder are removed.

A collection keeps the embedding model it was created with, because vectors
from different models cannot be compared.

### Answering

1. The question is embedded and the `top_k` closest chunks are retrieved
   (cosine similarity).
2. The sources are numbered in the system prompt; the last six messages of the
   conversation are added for follow-ups.
3. The answer streams token by token. Citations are the sources the answer
   refers to as `[n]`; when it cites none, all retrieved sources are returned so
   the user can still check them.
4. The question and the answer (with citations) are saved to the conversation.

### Workflows

A workflow is a fixed list of agent steps. Every step receives the request,
the sources found for it, and the output of all earlier steps (each truncated
to 8,000 characters), and writes its own section. Steps are saved as they
finish; if one fails, the run is marked failed and keeps the finished steps.

## Storage

| Path in the data folder | Content |
| --- | --- |
| `vault.db` | SQLite (WAL mode): collections, documents, conversations, messages, workflow runs and steps, settings. Migrations run on start. |
| `vectors/` | LanceDB tables, one per collection (`chunks_<collection id>`). |

`VectorStore` and `LanguageModel` are traits. Tests use `MemoryStore` and
`FakeModel`; a PostgreSQL + pgvector store for a shared server only needs to
implement `VectorStore`.

## Security model

- The engine only reads folders the user points it at, and stores everything in
  the data folder.
- The HTTP server listens on `127.0.0.1` by default and refuses requests whose
  `Host` header is not a loopback name, which blocks DNS-rebinding attacks.
  Bodies must be `application/json`, so web pages cannot post to it without a
  CORS preflight, which the server never approves.
- There is no sign-in yet: do not expose the server beyond the computer.
