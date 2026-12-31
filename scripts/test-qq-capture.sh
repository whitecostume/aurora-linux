#!/usr/bin/env bash
# Regression fixture only. Never launch the messaging client or use its profile.
set -euo pipefail
exec bash "$(dirname "$0")/test-capture-compat.sh" flatpak com.qq.QQ
