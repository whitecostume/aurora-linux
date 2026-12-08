#!/usr/bin/env bash
# Ed25519 policy manifests: a signed system manifest keeps its `system` tier,
# tampering invalidates it and forces the app back to `user`, and an unsigned
# manifest can never claim system tier. Launches record the signature state.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-appd

TMP="$(mktemp -d /tmp/aurora-policy-test.XXXXXX)"
trap 'rm -rf "$TMP"' EXIT

export HOME="$TMP/home"
export XDG_STATE_HOME="$TMP/state"
export XDG_CONFIG_HOME="$TMP/config"
export AURORA_APPD_NO_CGROUP=1
mkdir -p "$HOME" "$XDG_STATE_HOME" "$XDG_CONFIG_HOME"
POLICY_DIR="$TMP/policies"
mkdir -p "$POLICY_DIR"
export AURORA_POLICY_DIR="$POLICY_DIR"

# Deterministic development key (32-byte seed).
echo "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f" >"$TMP/seed"
export AURORA_POLICY_PUBKEY="$TMP/policy.pub"

MANIFEST="$POLICY_DIR/org.example.Signed.json"
cat >"$MANIFEST" <<'JSON'
{
  "tier": "system",
  "network": true,
  "wayland": true,
  "gpu": false,
  "memory_max_mb": 512,
  "pids_max": 128,
  "cpu_quota_percent": 100,
  "portals": false,
  "dbus_talk": []
}
JSON
"$CARGO_TARGET_DIR/debug/aurora-appd" sign-policy \
    --key "$TMP/seed" --policy "$MANIFEST" --public "$TMP/policy.pub" >/dev/null

report() {
    "$CARGO_TARGET_DIR/debug/aurora-appd" policy --id "$1" "${@:2}"
}

SIGNED=$(report org.example.Signed)
if ! grep -q '"tier": "system"' <<<"$SIGNED" \
    || ! grep -q '"policy_signature": "valid"' <<<"$SIGNED" \
    || ! grep -q '"tier_denied": false' <<<"$SIGNED"; then
    echo "Policy signature test failed: signed manifest was not honoured" >&2
    echo "$SIGNED" >&2
    exit 1
fi

# Flip one byte of the manifest: the signature must no longer verify, the
# whole manifest is ignored and the requested system tier is denied.
sed -i 's/"network": true/"network": false/' "$MANIFEST"
TAMPERED=$(report org.example.Signed)
if ! grep -q '"tier": "user"' <<<"$TAMPERED" \
    || ! grep -q '"policy_signature": "invalid' <<<"$TAMPERED" \
    || ! grep -q '"tier_denied": true' <<<"$TAMPERED" \
    || ! grep -q '"network": false' <<<"$TAMPERED"; then
    echo "Policy signature test failed: tampered manifest was trusted" >&2
    echo "$TAMPERED" >&2
    exit 1
fi

# Explicit manifests follow the same rule: no sibling signature, no system.
cat >"$TMP/unsigned.json" <<'JSON'
{"tier": "system", "network": false}
JSON
UNSIGNED=$(report org.example.Unsigned --policy "$TMP/unsigned.json")
if ! grep -q '"tier": "user"' <<<"$UNSIGNED" \
    || ! grep -q '"tier_denied": true' <<<"$UNSIGNED"; then
    echo "Policy signature test failed: unsigned manifest kept system tier" >&2
    echo "$UNSIGNED" >&2
    exit 1
fi

# Restore the signature and verify that a launch audits "valid".
"$CARGO_TARGET_DIR/debug/aurora-appd" sign-policy \
    --key "$TMP/seed" --policy "$MANIFEST" >/dev/null
"$CARGO_TARGET_DIR/debug/aurora-appd" run --id org.example.Signed -- /bin/true
AUDIT="$XDG_STATE_HOME/aurora/audit/apps.log"
if [[ ! -s "$AUDIT" ]] || ! grep -q '"policy_signature":"valid"' "$AUDIT"; then
    echo "Policy signature test failed: launch was not audited as signed" >&2
    cat "$AUDIT" >&2 || true
    exit 1
fi
if ! grep -q '"tier":"system"' "$AUDIT"; then
    echo "Policy signature test failed: audited policy lost the system tier" >&2
    cat "$AUDIT" >&2
    exit 1
fi

echo "Policy signature test passed: signed system tier, tampering rejected, audit recorded"