#!/usr/bin/env bash
# Trusted-binary signatures: the signing tool, the verifier, and the
# compositor refusing a trusted component whose digest does not match.
#
# Three compositor scenes:
#   good  - the shell is signed, the panel maps (trusted=true)
#   bad   - the manifest names a different file, the panel is rejected
#   keyless with AURORA_TRUST_REQUIRE=1 - rejected even though the path is right
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-appd -p aurora-comp -p aurora-shell

APPD="$CARGO_TARGET_DIR/debug/aurora-appd"
COMP="$CARGO_TARGET_DIR/debug/aurora-comp"
SHELL_BIN="$CARGO_TARGET_DIR/debug/aurora-shell"

TMP="$(mktemp -d /tmp/aurora-trust-test.XXXXXX)"
SHELL_PID=""
cleanup() {
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    rm -rf "$TMP"
}
trap cleanup EXIT

mkdir -p "$TMP/home" "$TMP/good" "$TMP/bad"
printf '%s\n' "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f" \
    >"$TMP/seed"
PUB="$TMP/trust.pub"

# A keyless development run keeps the path-only check; every run below sets a
# key, so a missing or wrong manifest must be refused.
"$APPD" sign-trust --key "$TMP/seed" --binary "$SHELL_BIN" --name aurora-shell \
    --out "$TMP/good/aurora-shell.trust" --public "$PUB" >/dev/null
"$APPD" verify-trust --public-key "$PUB" --name aurora-shell --binary "$SHELL_BIN" \
    --manifest "$TMP/good/aurora-shell.trust" >/dev/null

# A signature is bound to the name and the digest: both mismatches fail.
if "$APPD" verify-trust --public-key "$PUB" --name aurora-lock --binary "$SHELL_BIN" \
    --manifest "$TMP/good/aurora-shell.trust" >/dev/null 2>&1; then
    echo "Trust test failed: a manifest verified under the wrong name" >&2
    exit 1
fi
printf 'decoy\n' >"$TMP/decoy"
"$APPD" sign-trust --key "$TMP/seed" --binary "$TMP/decoy" --name aurora-shell \
    --out "$TMP/bad/aurora-shell.trust" >/dev/null
if "$APPD" verify-trust --public-key "$PUB" --name aurora-shell --binary "$SHELL_BIN" \
    --manifest "$TMP/bad/aurora-shell.trust" >/dev/null 2>&1; then
    echo "Trust test failed: a manifest for another file verified" >&2
    exit 1
fi

run_scene() {
    local trust_dir="$1" pubkey="$2" tag="$3" require="$4"
    local socket="wayland-trust-$tag-$$"
    local require_env=()
    if [[ -n "$require" ]]; then
        require_env=(env AURORA_TRUST_REQUIRE=1)
    fi
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        AURORA_TRUST_DIR="$trust_dir" AURORA_TRUST_PUBKEY="$pubkey" \
        "${require_env[@]}" \
        env -u XDG_CONFIG_HOME HOME="$TMP/home" \
        "$COMP" --backend headless --socket "$socket" --exit-after-ms 6500 \
        >"$TMP/$tag.log" 2>&1 &
    local comp_pid=$!
    sleep 0.4
    env -u XDG_CONFIG_HOME HOME="$TMP/home" WAYLAND_DISPLAY="$socket" \
        "$SHELL_BIN" >"$TMP/$tag-shell.log" 2>&1 &
    local shell_pid=$!
    SHELL_PID="$shell_pid"
    wait "$comp_pid" || true
    kill "$shell_pid" 2>/dev/null || true
    wait "$shell_pid" 2>/dev/null || true
    SHELL_PID=""
}

# tracing writes ANSI colour codes even to a file; strip them before matching
# the structured field (`trusted=true`).
strip_ansi() {
    sed 's/\x1b\[[0-9;]*m//g' "$1"
}

# Signed shell: the panel is trusted and mapped.
run_scene "$TMP/good" "$PUB" good ""
strip_ansi "$TMP/good.log" | grep -q "new layer surface" || {
    echo "Trust test failed: the signed shell never created a layer surface" >&2
    tail -20 "$TMP/good.log" >&2
    exit 1
}
strip_ansi "$TMP/good.log" | grep "new layer surface" | grep -q "trusted=true" || {
    echo "Trust test failed: the signed shell was not trusted" >&2
    strip_ansi "$TMP/good.log" | grep "layer surface" | tail -5 >&2
    exit 1
}

# A manifest for different content: the path is right, the digest is not. The
# shell binds acrylic first, so the rejection happens there and the client is
# disconnected before it ever creates a layer surface.
run_scene "$TMP/bad" "$PUB" bad ""
strip_ansi "$TMP/bad.log" | grep -q "trusted binary rejected" || {
    echo "Trust test failed: the compositor accepted a mismatched digest" >&2
    tail -20 "$TMP/bad.log" >&2
    exit 1
}
if strip_ansi "$TMP/bad.log" | grep "new layer surface" | grep -q "trusted=true"; then
    echo "Trust test failed: a mismatched digest was trusted" >&2
    exit 1
fi

# A build that requires signatures must not fall back when the key is missing.
run_scene "$TMP/good" "$TMP/missing.pub" no-key require
strip_ansi "$TMP/no-key.log" | grep -q "trusted-binary signing is required" || {
    echo "Trust test failed: a missing key did not block the trusted capability" >&2
    tail -20 "$TMP/no-key.log" >&2
    exit 1
}
if strip_ansi "$TMP/no-key.log" | grep "new layer surface" | grep -q "trusted=true"; then
    echo "Trust test failed: a missing key was treated as trusted" >&2
    exit 1
fi

echo "Trust-signature test passed: sign, verify, name/digest binding, and the compositor gate."
