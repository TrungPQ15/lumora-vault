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

## Branch flow

| Branch        | Holds                         | Receives pull requests from         |
| ------------- | ----------------------------- | ----------------------------------- |
| `develop`     | the next changes (default)    | work branches, and `main` merged back |
| `staging`     | the release candidate         | `develop` only                      |
| `main`        | released versions             | `staging` only                      |

1. Branch from `develop`: `feature/<topic>`, `fix/<topic>`, `docs/<topic>`,
   `chore/<topic>`.
2. Open a pull request into `develop`. Squash-merge it once the checks pass.
3. To release, open a pull request from `develop` into `staging`, try the
   release candidate built by `staging-cd`, then open one from `staging` into
   `main`. Use merge commits for these two, so the branches share history.
4. A new version stays a draft until the server for every platform is attached.
   If a build fails, rerun the failed jobs of `main-release`; the last job
   publishes it.
5. After a release, merge `main` back into `develop` if they differ.

The `branch-flow` check fails a pull request that skips a step.

## Pull requests

- Keep each pull request to one change, with tests.
- Write commit messages as [Conventional Commits](https://www.conventionalcommits.org):
  `feat: …`, `fix: …`, `perf: …`, `docs: …`, `refactor: …`, `test: …`,
  `ci: …`, `chore: …`. Versions are created from them automatically.
- Code, comments and documentation are written in English.
- Read [docs/coding-rules.md](docs/coding-rules.md) and, for new backends or
  workflows, [docs/extending.md](docs/extending.md).

## Branch rules

[`.github/rulesets`](.github/rulesets) holds one ruleset per long-lived branch.
A maintainer imports each file once under **Settings → Rules → Rulesets → New
ruleset → Import a ruleset**. Each one:

- blocks deleting the branch and force pushes;
- requires a pull request, with every review conversation resolved;
- requires the checks `Branch flow`, `checks / Build` and `checks / Tests`.

`develop` accepts squash and merge commits; `staging` and `main` accept merge
commits only.

## Design rules

- Everything runs on the user's computer. Do not add calls to external services.
- `vault-core` has no HTTP server or UI code; hosts (the server, the desktop app)
  depend on it, never the other way round.
- New storage or model backends implement the `VectorStore` or `LanguageModel`
  trait instead of changing the engine.
