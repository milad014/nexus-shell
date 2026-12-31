#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

printf '\n== Formatting ==\n'
cargo fmt -- --check

printf '\n== Locked check ==\n'
cargo check --locked

printf '\n== Installer rollback ==\n'
bash scripts/test-rollback.sh

printf '\n== Tests ==\n'
cargo test --locked --all-targets

printf '\n== Clippy ==\n'
cargo clippy --locked --all-targets -- -D warnings

printf '\n== Release build ==\n'
cargo build --release --locked

printf '\nMILI verification passed.\n'
