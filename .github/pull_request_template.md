## What changed

<!-- A short description of the change and why it is needed. -->

## Branch flow

<!-- work branch -> develop -> staging -> main. The branch-flow check fails other directions. -->

- [ ] Targets the right branch (`develop` for changes, `staging` or `main` only to promote a release)
- [ ] Title follows Conventional Commits (`feat: …`, `fix: …`, `docs: …`)

## How it was tested

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] `docs/api.md` updated if an endpoint or event changed
