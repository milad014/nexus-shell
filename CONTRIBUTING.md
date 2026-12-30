# Contributing to NEXUS

Thanks for your interest in NEXUS. The project is early-stage, so small, well-scoped contributions are especially helpful.

## Before opening a pull request

1. Open an issue for large features or architecture changes.
2. Keep changes focused and explain the problem they solve.
3. Add tests for behavior changes.
4. Update the relevant documentation.
5. Do not include local databases, model files, recordings, logs, tokens, or personal configuration.

## Development checks

~~~bash
cargo fmt --check
cargo test --locked
cargo build --release --locked
zsh -n shell/zsh/nexus.zsh
~~~

## Design guidelines

- Prefer local-first behavior and explicit data ownership.
- Do not add telemetry or cloud dependencies without an explicit design discussion.
- Never execute suggestions automatically.
- Keep speech audio and transcripts out of command memory by default.
- Preserve upstream licenses and attribution for vendored code and models.
- Keep the CLI output stable and provide JSON output for automation where practical.

## Pull request description

Include what changed and why, how it was tested, any security/privacy/migration/compatibility implications, and documentation updates.
