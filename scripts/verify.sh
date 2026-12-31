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

RELEASE_BIN="$ROOT_DIR/target/release/mx"
printf '\n== Release smoke tests ==\n'
"$RELEASE_BIN" --version
actual="$("$RELEASE_BIN" -c 'if true; then printf stable; fi | tr a-z A-Z')"
[[ "$actual" == "STABLE" ]]
actual="$("$RELEASE_BIN" -c 'greet() { printf "%s\\n" "$1"; }; greet release | tr a-z A-Z')"
[[ "$actual" == "RELEASE" ]]
set +e
"$RELEASE_BIN" -c 'set -o pipefail; if true; then false; fi | cat' >/dev/null 2>&1
pipeline_status=$?
set -e
[[ "$pipeline_status" -eq 1 ]]
printf 'Release smoke tests passed.\n'

printf '\nMILI verification passed.\n'
