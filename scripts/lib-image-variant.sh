# Keep the build and release scripts on the same variant and channel mapping.
aurora_image_variant_valid() {
    case "$1" in
        generic|nvidia-580|nvidia-open|virtualbox) return 0 ;;
        *) echo "Unknown image variant: $1" >&2; return 2 ;;
    esac
}

aurora_check_nvidia_initramfs() {
    local variant="$1" listing module
    listing="$(cat)" || return
    for module in nvidia 'nvidia[-_]modeset' 'nvidia[-_]drm' 'nvidia[-_]uvm'; do
        if ! grep -E "/$module\.ko(\.|$)" <<< "$listing" >/dev/null; then
            echo "The $variant initramfs is missing the $module kernel module" >&2
            return 1
        fi
    done
    if grep -E '/nouveau\.ko(\.|$)' <<< "$listing" >/dev/null; then
        echo "The $variant initramfs includes Nouveau alongside NVIDIA" >&2
        return 1
    fi
    if [[ "$variant" == nvidia-open ]] &&
        ! grep -E '/gsp_[^[:space:]]+\.bin(\.|$)' <<< "$listing" >/dev/null; then
        echo "The $variant initramfs is missing NVIDIA GSP firmware" >&2
        return 1
    fi
}

aurora_image_channel() {
    local track="$1" variant="$2"
    case "$track" in
        latest|beta) ;;
        *) echo "Unknown update track: $track" >&2; return 2 ;;
    esac
    aurora_image_variant_valid "$variant" || return
    if [[ "$variant" == generic ]]; then
        printf '%s\n' "$track"
    else
        printf '%s-%s\n' "$track" "$variant"
    fi
}
