#!/usr/bin/env bash
# A fake `wpctl` for the quick-settings scene test.
#
# The test host has no PipeWire, so the shell's real call would fail and the
# slider would read "—" — which would prove nothing about the wiring. This
# stub keeps a level in a file and implements exactly the three subcommands
# `aurora-audio` uses, in the same output format as the real tool:
#
#   wpctl get-volume @DEFAULT_AUDIO_SINK@   ->  "Volume: 0.42" / "Volume: 0.42 [MUTED]"
#   wpctl set-volume @DEFAULT_AUDIO_SINK@ 0.50
#   wpctl set-mute   @DEFAULT_AUDIO_SINK@ 0|1|toggle
#
# State lives in $AURORA_FAKE_WPCTL_STATE so a test can seed a level and read
# the one the shell wrote back. Every invocation is appended to
# $AURORA_FAKE_WPCTL_LOG, which is how the test asserts the shell actually
# called the tool instead of only repainting.
set -euo pipefail

STATE="${AURORA_FAKE_WPCTL_STATE:?AURORA_FAKE_WPCTL_STATE must be set}"
LOG="${AURORA_FAKE_WPCTL_LOG:-/dev/null}"

# Seed 40 % on first use, mirroring a fresh sink.
if [[ ! -f "$STATE" ]]; then
    printf '0.40 0\n' >"$STATE"
fi
read -r level muted <"$STATE"

echo "$*" >>"$LOG"

case "${1:-}" in
    get-volume)
        if [[ "$muted" == "1" ]]; then
            printf 'Volume: %s [MUTED]\n' "$level"
        else
            printf 'Volume: %s\n' "$level"
        fi
        ;;
    set-volume)
        level="${3:?set-volume needs a fraction}"
        printf '%s %s\n' "$level" "$muted" >"$STATE"
        ;;
    set-mute)
        case "${3:-}" in
            1) muted=1 ;;
            0) muted=0 ;;
            toggle) muted=$((1 - muted)) ;;
            *) echo "set-mute: bad value" >&2; exit 2 ;;
        esac
        printf '%s %s\n' "$level" "$muted" >"$STATE"
        ;;
    *)
        echo "fake wpctl: unsupported subcommand ${1:-}" >&2
        exit 2
        ;;
esac
