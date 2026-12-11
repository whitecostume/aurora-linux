#!/usr/bin/env bash
set -euo pipefail

tools_dir="${RUNNER_TEMP:?set RUNNER_TEMP}/aurora-tools"
mkdir -p "$tools_dir"
oras_archive="$RUNNER_TEMP/oras-linux-amd64.tar.gz"
curl -fsSL https://github.com/oras-project/oras/releases/download/v1.3.0/oras_1.3.0_linux_amd64.tar.gz \
    -o "$oras_archive"
echo "6cdc692f929100feb08aa8de584d02f7bcc30ec7d88bc2adc2054d782db57c64  $oras_archive" | sha256sum -c -
tar -xzf "$oras_archive" -C "$tools_dir" oras
curl -fsSL https://github.com/sigstore/cosign/releases/download/v3.1.6/cosign-linux-amd64 \
    -o "$tools_dir/cosign"
echo "318a99ade4156a0c4113aa983b46c0a0830fa7896a096c63121ee47b610a94c6  $tools_dir/cosign" | sha256sum -c -
chmod 0755 "$tools_dir/cosign"
echo "$tools_dir" >> "${GITHUB_PATH:?set GITHUB_PATH}"
