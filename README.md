# Lumora Vault

[![develop-ci](https://github.com/TrungPQ15/lumora-vault/actions/workflows/develop-ci.yml/badge.svg?branch=develop)](https://github.com/TrungPQ15/lumora-vault/actions/workflows/develop-ci.yml)
[![main-release](https://github.com/TrungPQ15/lumora-vault/actions/workflows/main-release.yml/badge.svg)](https://github.com/TrungPQ15/lumora-vault/actions/workflows/main-release.yml)
[![Release](https://img.shields.io/github/v/release/TrungPQ15/lumora-vault?sort=semver)](https://github.com/TrungPQ15/lumora-vault/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Rust 2024](https://img.shields.io/badge/rust-2024_edition-orange.svg)

**A private AI workspace that runs entirely on your computer.** Point it at your
documents, ask questions and get answers with cited sources, and run multi-step
agent workflows on top of that knowledge. No cloud, no API keys, no account:
your files never leave your machine.

This repository holds the engine (`vault-core`) and a local HTTP API
(`lumora-vault-server`). The desktop app lives in
[lumora-vault-app](https://github.com/TrungPQ15/lumora-vault-app).

## Why

Many people and teams cannot put contracts, internal documents or source code
into cloud AI services because of privacy rules, compliance or cost. Lumora
Vault gives them the same everyday help (search and questions over their own
documents, and agents that draft from them) with everything running locally.

## Features

- **Collections**: group documents and read whole folders: Markdown, plain
  text, PDF and source code. Re-reading a folder only processes changed files
  and drops files that were deleted.
- **Answers with citations**: every answer is grounded in the closest passages
  of your documents and cites them as `[1]`, `[2]`, with the file and excerpt.
- **Conversations**: follow-up questions keep their context.
- **Agent workflows**: built-in multi-agent pipelines that pass their work from
  one agent to the next:
  - *Software delivery*: Business Analyst → Solution Architect → Tech Lead →
    Software Engineer → QA Engineer → Reviewer.
  - *Research brief*: Researcher → Writer → Editor.
- **Local by design**: models run in [Ollama](https://ollama.com); metadata
  in SQLite; vectors in [LanceDB](https://lancedb.com), embedded in the app.
  One process, no Docker, no database server.

## Quick start

1. Install [Ollama](https://ollama.com/download) and pull a chat model and an
   embedding model:

   ```sh
   ollama pull qwen3:8b
   ollama pull nomic-embed-text
   ```

2. Download `lumora-vault-server` for your system from the
   [releases page](https://github.com/TrungPQ15/lumora-vault/releases), or build
   it (Rust 1.100 or newer):

   ```sh
   cargo install --git https://github.com/TrungPQ15/lumora-vault vault-server
   ```

3. Start it:

   ```sh
   lumora-vault-server
   # Lumora Vault API is ready address=127.0.0.1:4319
   ```

4. Create a collection, read a folder and ask a question:

   ```sh
   curl -s localhost:4319/api/collections -H 'content-type: application/json' \
     -d '{"name":"Handbook"}'
   # {"id":"<collection-id>", ...}

   curl -s localhost:4319/api/collections/<collection-id>/ingest \
     -H 'content-type: application/json' -d '{"path":"/path/to/handbook"}'

   curl -N localhost:4319/api/ask -H 'content-type: application/json' \
     -d '{"question":"How many leave days do we get?","collection_id":"<collection-id>"}'
   ```

   Answers stream as [server-sent events](docs/api.md#streaming).

Most people will use the desktop app instead, which embeds the same engine and
needs no server at all.

## Configuration

| Flag | Environment variable | Default |
| --- | --- | --- |
| `--host` | `LUMORA_VAULT_HOST` | `127.0.0.1` |
| `--port` | `LUMORA_VAULT_PORT` | `4319` |
| `--data-dir` | `LUMORA_VAULT_DATA_DIR` | the system data folder + `lumora-vault` |
| `--ollama-url` | `LUMORA_VAULT_OLLAMA_URL` | `http://127.0.0.1:11434` |
| `--allow-host` | `LUMORA_VAULT_ALLOW_HOSTS` | none (loopback names only) |

Chat model, embedding model, number of sources and temperature are settings
saved in the vault (`GET`/`PUT /api/settings`).

## Use the engine as a library

```rust
use vault_core::{AskRequest, Vault, VaultConfig};

let vault = Vault::open(&VaultConfig::new("./vault-data")).await?;
let docs = vault.create_collection("Company handbook").await?;
vault.ingest(&docs.id, "./handbook".as_ref(), &mut |_| {}).await?;
let answer = vault
    .ask(
        AskRequest {
            question: "How many leave days do we get?".into(),
            collection_id: Some(docs.id.clone()),
            conversation_id: None,
        },
        &mut |event| println!("{event:?}"),
    )
    .await?;
```

```toml
[dependencies]
vault-core = { git = "https://github.com/TrungPQ15/lumora-vault", tag = "v1.0.0" }
```

## Documentation

- [Architecture](docs/architecture.md): how the pieces fit together.
- [HTTP API](docs/api.md): every endpoint and event.
- [Extending](docs/extending.md): add a model backend, a vector store, a
  workflow, an endpoint or a document type.
- [Coding rules](docs/coding-rules.md), [contributing](CONTRIBUTING.md) and
  [security policy](SECURITY.md).

## Branches and releases

Work goes from a branch to `develop`, then `staging`, then `main`, always by
pull request:

```text
feature/…  ──PR──▶  develop  ──PR──▶  staging  ──PR──▶  main  ──▶  vX.Y.Z
   fix/…                                                  │
                    develop  ◀─────────PR (merge back)────┘
```

| Workflow          | Runs on                              | Does                                                                    |
| ----------------- | ------------------------------------ | ----------------------------------------------------------------------- |
| `branch-flow.yml` | pull requests into the three branches | Fails a pull request that skips a step, such as a feature into `main`   |
| `develop-ci.yml`  | pull requests into and pushes to `develop` | `checks.yml`: format, clippy, docs, secret scan, tests on Linux and Windows |
| `main-pr-ci.yml`  | pull requests into `staging` and `main` | The same checks, as the release gate; into `main` the tests also run on macOS |
| `staging-cd.yml`  | pushes to `staging`                  | Builds a release candidate of the server for every platform (artifacts) and records a `staging` deployment |
| `main-release.yml`| pushes to `main`                     | semantic-release prepares `vX.Y.Z` as a draft, the server binaries are attached, and the `production` job then publishes it |

Versions follow [Conventional Commits](https://www.conventionalcommits.org):
`feat` raises the minor version, a breaking change the major, `fix` and `perf`
the patch. The rulesets in [`.github/rulesets`](.github/rulesets) protect the
three branches; see [CONTRIBUTING.md](CONTRIBUTING.md#branch-rules).

## Roadmap

- More document types (Word, Excel, slides) and OCR for scanned PDFs.
- Custom workflows defined by the user.
- Agent tools: read and write files in a chosen folder, with approval.
- Optional PostgreSQL + pgvector store for a shared team server, with sign-in.

## Support the project

[![Buy me a coffee](docs/buy-me-a-coffee.svg)](https://github.com/sponsors/TrungPQ15?frequency=one-time)

Lumora Vault is free and open source. If it is useful to you:

- buy me a coffee once, or
  [sponsor its development](https://github.com/sponsors/TrungPQ15) every month,
  to fund fixes, testing on every platform and new features;
- star the repository, or tell someone who needs a private AI workspace;
- report bugs and suggest ideas in the
  [issues](https://github.com/TrungPQ15/lumora-vault/issues).

## License

[MIT](LICENSE) © Pham Quoc Trung
