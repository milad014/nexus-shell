#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${MILI_BIN_DIR:-$HOME/.local/bin}"
BIN_PATH="$BIN_DIR/mx"

cd "$ROOT_DIR"
command -v cargo >/dev/null 2>&1 || { echo 'error: cargo is required' >&2; exit 1; }
mkdir -p "$BIN_DIR"

cargo build --release --locked
TMP_PATH="$(mktemp "$BIN_DIR/.mx.new.XXXXXX")"
trap 'rm -f "$TMP_PATH"' EXIT
install -m 755 target/release/mx "$TMP_PATH"

BACKUP_PATH=''
if [[ -e "$BIN_PATH" ]]; then
  BACKUP_PATH="$BIN_PATH.backup.$(date +%Y%m%d%H%M%S)"
  cp -p "$BIN_PATH" "$BACKUP_PATH"
fi
# Same-filesystem rename replaces the active executable atomically.
mv -f "$TMP_PATH" "$BIN_PATH"
trap - EXIT

printf 'Installed: %s\n' "$BIN_PATH"
"$BIN_PATH" --version
if [[ -n "$BACKUP_PATH" ]]; then
  printf 'Previous binary backup: %s\n' "$BACKUP_PATH"
fi
printf 'The account login shell was not changed.\n'
