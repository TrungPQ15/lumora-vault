# Contributing

Thank you for helping improve Lumora Vault.

## Development

You need Rust 1.100 or newer (`rustup update stable`). Ollama is only needed
to try the app for real; the tests use a fake model.

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The first build compiles LanceDB and takes several minutes.

## Pull requests

- Keep each pull request to one change, with tests.
- Write commit messages as [Conventional Commits](https://www.conventionalcommits.org):
  `feat: …`, `fix: …`, `docs: …`, `refactor: …`, `test: …`, `ci: …`, `chore: …`.
  Releases and version numbers are created from them automatically.
- Code, comments and documentation are written in English.

## Design rules

- Everything runs on the user's computer. Do not add calls to external services.
- `vault-core` has no HTTP server or UI code; hosts (the server, the desktop app)
  depend on it, never the other way round.
- New storage or model backends implement the `VectorStore` or `LanguageModel`
  trait instead of changing the engine.
