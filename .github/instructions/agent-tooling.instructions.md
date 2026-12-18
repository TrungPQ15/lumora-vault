---
description: "Project-local agent skills and checks for the Lumora Vault Rust workspace."
applyTo: "**/*.{rs,toml,sql,md,yml}"
---

# Agent tooling

Read [project rules](../../AGENTS.md) and [coding rules](../../docs/coding-rules.md)
first. These tools guide the agent; they are not application dependencies.

Load the relevant skill from [installed skills](../../.agents/skills/):

| Task                           | Skill folder         |
| ------------------------------ | -------------------- |
| Requested documentation review | `writing-guidelines` |

Validate with `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`
and `cargo test --workspace`. Tests use `FakeModel` and `MemoryStore`; do not
require Ollama or a network for them.

Do not upload private code, documents, prompts or screenshots to external
services. Do not upgrade dependencies or enable experimental features without
approval; when you do upgrade, use the latest release.

Upstream sources and hashes are recorded in [skills-lock.json](../../skills-lock.json).
From this project root, inspect with
`DISABLE_TELEMETRY=1 DO_NOT_TRACK=1 npx --yes skills@1.7.4 list`.
