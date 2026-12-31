#!/usr/bin/env bash
set -euo pipefail

BIN_DIR="${MILI_BIN_DIR:-$HOME/.local/bin}"
BIN_PATH="$BIN_DIR/mx"

if [[ ! -d "$BIN_DIR" ]]; then
  echo "error: binary directory does not exist: $BIN_DIR" >&2
  exit 1
fi

BACKUP_PATH="${1:-}"
if [[ -z "$BACKUP_PATH" ]]; then
  BACKUP_PATH="$(find "$BIN_DIR" -maxdepth 1 -type f -name 'mx.backup.*' -printf '%T@ %p\n' | sort -nr | head -n 1 | cut -d' ' -f2-)"
fi

if [[ -z "$BACKUP_PATH" || ! -x "$BACKUP_PATH" ]]; then
  echo "error: no executable backup found${BACKUP_PATH:+: $BACKUP_PATH}" >&2
  exit 1
fi

TMP_PATH="$(mktemp "$BIN_DIR/.mx.rollback.XXXXXX")"
trap 'rm -f "$TMP_PATH"' EXIT
install -m 755 "$BACKUP_PATH" "$TMP_PATH"

if [[ -e "$BIN_PATH" ]]; then
  CURRENT_BACKUP="$BIN_PATH.backup.pre-rollback.$(date +%Y%m%d%H%M%S)"
  cp -p "$BIN_PATH" "$CURRENT_BACKUP"
fi

mv -f "$TMP_PATH" "$BIN_PATH"
trap - EXIT

printf 'Rolled back to: %s\n' "$BACKUP_PATH"
"$BIN_PATH" --version
if [[ -n "${CURRENT_BACKUP:-}" ]]; then
  printf 'Previous active binary preserved: %s\n' "$CURRENT_BACKUP"
fi
printf 'The account login shell was not changed.\n'
