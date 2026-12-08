#!/usr/bin/env bash
# Audit hash chain: two real launches, a clean verification, then an edited
# entry that must fail the check.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-appd

APPD="$CARGO_TARGET_DIR/debug/aurora-appd"
TMP="$(mktemp -d /tmp/aurora-audit-test.XXXXXX)"
cleanup() {
    rm -rf "$TMP"
}
trap cleanup EXIT

mkdir -p "$TMP/home"
export XDG_STATE_HOME="$TMP/state"
APP_ID="org.aurora.AuditTest"

for _ in 1 2; do
    env -u XDG_DATA_HOME HOME="$TMP/home" AURORA_APPD_NO_CGROUP=1 \
        "$APPD" run --id "$APP_ID" -- /bin/true >/dev/null 2>&1
done

LOG="$TMP/state/aurora/audit/apps.log"
[[ -s "$LOG" ]] || {
    echo "Audit test failed: no audit log at $LOG" >&2
    exit 1
}
entries="$(grep -c '"event":"launch"' "$LOG" || true)"
[[ "$entries" -ge 2 ]] || {
    echo "Audit test failed: only $entries launch entries" >&2
    exit 1
}

"$APPD" audit --path "$LOG" >"$TMP/verify.json"
grep -q '"ok": true' "$TMP/verify.json" || {
    echo "Audit test failed: a clean chain did not verify" >&2
    cat "$TMP/verify.json" >&2
    exit 1
}

# Editing an entry must break the chain at that line.
sed -i '0,/"event":"launch"/s//"event":"tampered"/' "$LOG"
if "$APPD" audit --path "$LOG" >"$TMP/tampered.json" 2>/dev/null; then
    echo "Audit test failed: an edited entry still verified" >&2
    cat "$TMP/tampered.json" >&2
    exit 1
fi
grep -q '"ok": false' "$TMP/tampered.json" || {
    echo "Audit test failed: the tamper report is missing ok:false" >&2
    cat "$TMP/tampered.json" >&2
    exit 1
}
grep -q '"broken_at": 1' "$TMP/tampered.json" || {
    echo "Audit test failed: the first edited entry is not the reported break" >&2
    cat "$TMP/tampered.json" >&2
    exit 1
}

echo "Audit-chain test passed: chained launch entries verify, an edit breaks at the edited line."