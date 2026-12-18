# Lumora Vault: agent guidance

- Rust workspace: `crates/vault-core` (engine library) and `crates/vault-server`
  (local HTTP API binary `lumora-vault-server`). The desktop app is the separate
  `lumora-vault-app` repository and depends on `vault-core` by git tag.
- Everything runs locally: Ollama for models, SQLite for metadata, LanceDB for
  vectors. Never add calls to cloud services.
- Code, comments and docs are in English. Commits follow Conventional Commits;
  releases are created by semantic-release after CI passes on `main`.
- Before finishing a change run `cargo fmt --all`,
  `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace`.
- Keep `vault-core` free of HTTP and UI code; add storage or model backends by
  implementing `VectorStore` or `LanguageModel`.
- Update `docs/api.md` when an endpoint or event changes.
