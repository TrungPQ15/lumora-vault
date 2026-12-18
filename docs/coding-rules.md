# Lumora Vault coding rules

Read [`../AGENTS.md`](../AGENTS.md) first. These rules apply to every change.

## Boundaries

- `vault-core` is the engine: documents, embeddings, storage, answers and
  workflows. It has no HTTP, UI or command-line code.
- `vault-server` is a thin host: routing, request validation, error mapping and
  streaming. Behaviour belongs in `vault-core`.
- Hosts depend on `vault-core`, never the other way round. The desktop app
  (`lumora-vault-app`) uses `vault-core` by git tag.
- New model runtimes and vector stores implement `LanguageModel` or
  `VectorStore`; see [extending.md](extending.md).

## Local first and privacy

- Everything runs on the user's computer. Do not add calls to cloud services,
  telemetry or update checks.
- Do not log document text, questions, answers or file contents. Log paths and
  counts at `debug` level at most.
- The server listens on loopback by default and refuses foreign `Host` headers;
  keep both protections.

## Rust

- Edition 2024, the latest stable Rust, `cargo fmt` formatting and no clippy
  warnings (`-D warnings` in CI).
- Return `vault_core::Result`; add a `VaultError` variant with a stable `code()`
  instead of passing strings around. Hosts translate codes, not messages.
- No `unwrap` or `expect` outside tests and start-up code that cannot recover.
- Public items have doc comments; `cargo doc` runs with `-D warnings` in CI.
- Use the latest version of a dependency, declared once in the workspace
  `Cargo.toml`.

## Tests

- Unit tests next to the code; integration tests in `crates/*/tests`.
- Use `FakeModel` and `MemoryStore` so tests run without Ollama or a network.
- A bug fix comes with a test that fails without it.

## Commits, branches and releases

- Conventional Commits; the version is computed from them.
- Work branch → `develop` → `staging` → `main`, always by pull request; see
  [CONTRIBUTING.md](../CONTRIBUTING.md#branch-flow).
- Never commit secrets, `.env` files or personal data. CI scans every pull
  request with gitleaks.
