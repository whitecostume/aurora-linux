#!/usr/bin/env bash
set -euo pipefail

release_temp="${RUNNER_TEMP:?set RUNNER_TEMP}"
release_env="${GITHUB_ENV:?set GITHUB_ENV}"

available_bytes() {
    df -B1 --output=avail -- "$1" | tail -n 1 | tr -d ' '
}

# Some GitHub-hosted Linux runners have a separate temporary volume at /mnt.
# Self-hosted runners can place RUNNER_TEMP on the desired build volume.
if [[ "${RUNNER_ENVIRONMENT:-}" == github-hosted ]] && mountpoint -q /mnt &&
    (( $(available_bytes /mnt) > $(available_bytes "$release_temp") )); then
    work_dir="$(sudo mktemp -d /mnt/aurora-release.XXXXXX)"
    sudo chown "$(id -u):$(id -g)" "$work_dir"
else
    work_dir="$(mktemp -d "$release_temp/aurora-release.XXXXXX")"
fi

mkdir -m 700 "$work_dir/tmp"
for mode in rootless rootful; do
    cat > "$work_dir/$mode-storage.conf" <<EOF
[storage]
driver = "overlay"
graphroot = "$work_dir/$mode-graph"
runroot = "$work_dir/$mode-run"
EOF
done
# Rootless Podman prefers this setting over the configured graphroot.
printf 'rootless_storage_path = "%s/rootless-graph"\n' "$work_dir" >> "$work_dir/rootless-storage.conf"

echo "AURORA_RELEASE_WORK_DIR=$work_dir" >> "$release_env"
df -h -- "$release_temp" "$work_dir"
