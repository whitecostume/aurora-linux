#!/usr/bin/env bash
# Run a test recipe as an unprivileged user. The sandbox test asserts uid != 0
# inside the sandbox, which requires a non-root caller (the userns maps the
# caller, not root).
set -uo pipefail
RECIPE="${1:?usage: wsl-as-user.sh <recipe>}"
USER_NAME=aurora
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# Already unprivileged: nothing to switch, run the recipe in place.
if [[ "$(id -u)" -ne 0 ]]; then
    cd "$REPO" || exit 2
    exec "./scripts/$RECIPE"
fi

if ! id "$USER_NAME" >/dev/null 2>&1; then
    useradd -m -s /bin/bash "$USER_NAME"
    echo "$USER_NAME:aurora" | chpasswd
    usermod -aG sudo "$USER_NAME"
    echo "$USER_NAME ALL=(ALL) NOPASSWD:ALL" >/etc/sudoers.d/aurora
fi

# The unprivileged user needs the rust toolchain and target dir.
if [ ! -e "/home/$USER_NAME/.cargo" ]; then
    cp -a /root/.cargo "/home/$USER_NAME/.cargo"
    cp -a /root/.rustup "/home/$USER_NAME/.rustup" 2>/dev/null || true
    chown -R "$USER_NAME:$USER_NAME" "/home/$USER_NAME/.cargo" "/home/$USER_NAME/.rustup" 2>/dev/null || true
fi
mkdir -p "/home/$USER_NAME/aurora-target"
chown "$USER_NAME:$USER_NAME" "/home/$USER_NAME/aurora-target"

exec su - "$USER_NAME" -c "
set -e
export PATH=\$HOME/.cargo/bin:\$PATH
export CARGO_TARGET_DIR=\$HOME/aurora-target
export LIBCLANG_PATH=/usr/lib/llvm-18/lib
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe MESA_LOADER_DRIVER_OVERRIDE=llvmpipe
export XDG_RUNTIME_DIR=/tmp/aurora-user-rt
mkdir -p \$XDG_RUNTIME_DIR; chmod 700 \$XDG_RUNTIME_DIR
cd \"$REPO\"
eval \"\$(dbus-launch --sh-syntax)\"
./scripts/$RECIPE 2>&1 | tail -30
"
