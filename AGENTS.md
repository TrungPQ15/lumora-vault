# Lumora Vault: agent guidance

Read [`docs/coding-rules.md`](docs/coding-rules.md) before changing code. When
this repository is opened inside the parent Lumora workspace, also follow
`../WORKSPACE_RULES.md`.

- Rust workspace: `crates/vault-core` (engine library) and `crates/vault-server`
  (local HTTP API binary `lumora-vault-server`). The desktop app is the separate
  `lumora-vault-app` repository and depends on `vault-core` by git tag.
- Everything runs locally: Ollama for models, SQLite for metadata, LanceDB for
  vectors. Never add calls to cloud services.
- Extension points are listed in [`docs/extending.md`](docs/extending.md):
  `LanguageModel`, `VectorStore`, `WorkflowDefinition`, file kinds, routes and
  migrations.
- Code, comments and docs are in English. Commits follow Conventional Commits.
- Branch flow: work branch → `develop` → `staging` → `main`, always by pull
  request. Never push to `develop`, `staging` or `main` directly.
- Before finishing a change run `cargo fmt --all`,
  `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace`.
- Update `docs/api.md` when an endpoint or event changes.
