# Claude Code guide: lumora-vault

@AGENTS.md

## Claude Code specifics

- Read `docs/coding-rules.md` before editing and `docs/extending.md` before
  adding a backend, workflow, file type or endpoint.
- `.github/instructions/agent-tooling.instructions.md` applies to Claude Code
  as well; it explains the installed tooling and its limits.

### Skills

Skills are installed under `.agents/skills/` for the skills installer and
Copilot. Claude Code does not discover that folder automatically. When a
task matches, read the skill's `SKILL.md` explicitly before working:

- [`writing-guidelines`](.agents/skills/writing-guidelines/SKILL.md): documentation and prose review

## Validation

Run the smallest relevant subset after code or configuration changes and
report the results. Documentation-only changes need no build.

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The first build compiles LanceDB and takes several minutes.

## Never without an explicit request

- `git commit`, `git push`, or opening and merging pull requests. Leave
  changes for human review.
- Pushing to `develop`, `staging` or `main` directly, or changing rulesets.
- Publishing releases or crates.
