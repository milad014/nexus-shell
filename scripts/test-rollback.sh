#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

BIN_DIR="$TMP_DIR/bin"
mkdir -p "$BIN_DIR"

cat > "$BIN_DIR/mx" <<'BIN'
#!/usr/bin/env sh
echo 'mx 0.10.2-current'
BIN
cat > "$BIN_DIR/mx.backup.20261231090000" <<'BIN'
#!/usr/bin/env sh
echo 'mx 0.10.0-oldest'
BIN
cat > "$BIN_DIR/mx.backup.20261231100000" <<'BIN'
#!/usr/bin/env sh
echo 'mx 0.10.1-newest'
BIN
chmod 755 "$BIN_DIR"/mx "$BIN_DIR"/mx.backup.*
touch -t 202612310900 "$BIN_DIR/mx.backup.20261231090000"
touch -t 202612311000 "$BIN_DIR/mx.backup.20261231100000"

MILI_BIN_DIR="$BIN_DIR" bash "$ROOT_DIR/scripts/rollback.sh" >/dev/null
[[ "$("$BIN_DIR/mx")" == 'mx 0.10.1-newest' ]]
[[ "$("$BIN_DIR/mx.backup.pre-rollback."*)" == 'mx 0.10.2-current' ]]

MILI_BIN_DIR="$BIN_DIR" bash "$ROOT_DIR/scripts/rollback.sh" "$BIN_DIR/mx.backup.20261231090000" >/dev/null
[[ "$("$BIN_DIR/mx")" == 'mx 0.10.0-oldest' ]]

printf 'Rollback tests passed.\n'
