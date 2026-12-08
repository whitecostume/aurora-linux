#!/usr/bin/env bash
# Reproducible QEMU KMS desktop: Ubuntu cloud image + virtio-gpu + Aurora's DRM
# backend running as a guest systemd service.
#
#   just vm-drm              # start (or reuse) the VM and the demo session
#   just vm-drm-shot         # capture the KMS desktop to out/vm/drm-shot.png
#   just vm-drm-stop         # shut the guest down
#
# Everything lives under out/vm (git-ignored scratch space): the cloud image,
# a qcow2 overlay, the cloud-init seed, the SSH key and the serial log.
#
# Environment:
#   AURORA_VM_DIR        scratch directory (default: out/vm)
#   AURORA_VM_SSH_PORT   host port for guest SSH (default: 2223)
#   AURORA_DRM_MODE      guest DRM mode (default: 1280x768@60)
#   AURORA_VM_DISPLAY    QEMU display (default: gtk,zoom-to-fit=on; use none
#                        on a headless host)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

VM_DIR="${AURORA_VM_DIR:-$ROOT/out/vm}"
IMAGE="$VM_DIR/noble-base.img"
DISK="$VM_DIR/disk-qemu.qcow2"
SEED="$VM_DIR/seed.iso"
SERIAL="$VM_DIR/serial-qemu.log"
QEMU_LOG="$VM_DIR/qemu.log"
PIDFILE="$VM_DIR/qemu.pid"
MONITOR="${AURORA_VM_MONITOR:-/tmp/aurora-vm-$UID-monitor.sock}"
IMAGE_URL="https://cloud-images.ubuntu.com/noble/current/noble-server-cloudimg-amd64.img"
SSH_PORT="${AURORA_VM_SSH_PORT:-2223}"
DRM_MODE="${AURORA_DRM_MODE:-1280x768@60}"
DISPLAY_OPT="${AURORA_VM_DISPLAY:-gtk,zoom-to-fit=on}"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}/debug"
GUEST_BINS=(aurora-comp aurora-shell aurora-term aurora-test-client aurora-lock aurora-settings aurora-files)

mkdir -p "$VM_DIR"
if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    KEY_DIR="$XDG_RUNTIME_DIR/aurora-vm"
else
    KEY_DIR="/tmp/aurora-vm-$UID"
fi
mkdir -p "$KEY_DIR"
chmod 700 "$KEY_DIR"
PRIVATE_KEY="$KEY_DIR/id_ed25519"

need() {
    if ! command -v "$1" >/dev/null 2>&1; then
        echo "missing $1; install: sudo apt-get install qemu-system-x86 qemu-utils cloud-image-utils" >&2
        exit 1
    fi
}
need qemu-system-x86_64
need qemu-img
need cloud-localds
need ssh
need scp

ensure_assets() {
    if [[ ! -s "$IMAGE" ]]; then
        echo "downloading Ubuntu 24.04 cloud image (~600 MiB)..."
        curl -fL -o "$IMAGE.part" "$IMAGE_URL"
        mv "$IMAGE.part" "$IMAGE"
    fi
    if [[ ! -s "$VM_DIR/id_ed25519" ]]; then
        ssh-keygen -q -t ed25519 -N "" -f "$VM_DIR/id_ed25519"
    fi
    install -m600 "$VM_DIR/id_ed25519" "$PRIVATE_KEY"
    if [[ ! -s "$SEED" ]]; then
        local pub
        pub="$(cat "$VM_DIR/id_ed25519.pub")"
        cat >"$VM_DIR/user-data" <<EOF
#cloud-config
hostname: aurora-drm-test
users:
  - name: aurora
    shell: /bin/bash
    sudo: ALL=(ALL) NOPASSWD:ALL
    groups: [sudo, video, input, render]
    ssh_authorized_keys:
      - $pub
ssh_pwauth: false
package_update: true
packages:
  - libegl1
  - libegl-mesa0
  - libgles2
  - libgl1-mesa-dri
  - libgbm1
  - libdrm2
  - libseat1
  - libinput10
  - libudev1
  - libxkbcommon0
  - libwayland-server0
  - libwayland-client0
  - libfontconfig1
  - fonts-inter
  - fonts-noto-cjk
  - mesa-utils
  - dbus
runcmd:
  - [ sh, -c, "install -d -m 0755 /run/aurora-vm && echo ready > /home/aurora/ready && chown aurora:aurora /home/aurora/ready" ]
EOF
        cat >"$VM_DIR/meta-data" <<EOF
instance-id: aurora-drm-test-1
local-hostname: aurora-drm-test
EOF
        cloud-localds "$SEED" "$VM_DIR/user-data" "$VM_DIR/meta-data"
    fi
    if [[ ! -s "$DISK" ]]; then
        echo "creating the writable overlay..."
        qemu-img create -q -f qcow2 -F qcow2 -b "$IMAGE" "$DISK" 12G
    fi
}

ssh_opts=(
    -i "$PRIVATE_KEY"
    -p "$SSH_PORT"
    -o StrictHostKeyChecking=no
    -o UserKnownHostsFile=/dev/null
    -o ConnectTimeout=5
    -o BatchMode=yes
    -o LogLevel=ERROR
)
scp_opts=(
    -i "$PRIVATE_KEY"
    -P "$SSH_PORT"
    -o StrictHostKeyChecking=no
    -o UserKnownHostsFile=/dev/null
    -o ConnectTimeout=5
    -o LogLevel=ERROR
    -q
)
guest() {
    ssh "${ssh_opts[@]}" aurora@127.0.0.1 "$@"
}
guest_sudo() {
    # Run the whole command line as root, not just its first word, so
    # `a && b > /etc/...` keeps root for every step.
    local encoded
    encoded=$(printf '%s' "$*" | base64 -w0)
    ssh "${ssh_opts[@]}" aurora@127.0.0.1 "echo $encoded | base64 -d | sudo sh"
}

qemu_running() {
    [[ -s "$PIDFILE" ]] && kill -0 "$(cat "$PIDFILE")" 2>/dev/null
}

wait_ssh() {
    local tries="${1:-60}"
    for _ in $(seq 1 "$tries"); do
        if ssh "${ssh_opts[@]}" aurora@127.0.0.1 true 2>/dev/null; then
            return 0
        fi
        sleep 2
    done
    echo "guest SSH did not come up; see $SERIAL" >&2
    return 1
}

wait_cloud_init() {
    # SSH is available before cloud-init finishes installing the graphics
    # libraries; wait for the final stage on the first boot.
    guest "command -v cloud-init >/dev/null 2>&1 && sudo cloud-init status --wait >/dev/null 2>&1 || true"
}

start_qemu() {
    ensure_assets
    if qemu_running; then
        echo "reusing QEMU pid $(cat "$PIDFILE")"
        return 0
    fi
    if ss -ltn 2>/dev/null | grep -q ":$SSH_PORT "; then
        echo "port $SSH_PORT is already in use; stop the existing VM or set AURORA_VM_SSH_PORT" >&2
        exit 1
    fi
    local accel=()
    if [[ -r /dev/kvm && -w /dev/kvm ]]; then
        accel=(-enable-kvm -cpu host)
    else
        echo "warning: /dev/kvm is not writable; falling back to TCG (slow)" >&2
        accel=(-accel tcg,thread=multi)
    fi
    rm -f "$QEMU_LOG" "$SERIAL" "$MONITOR"
    setsid qemu-system-x86_64 \
        "${accel[@]}" \
        -m 4096 -smp 4 \
        -drive "file=$DISK,if=virtio,format=qcow2" \
        -drive "file=$SEED,if=virtio,format=raw,readonly=on" \
        -vga none -device virtio-vga \
        -device virtio-keyboard-pci -device virtio-tablet-pci \
        -display "$DISPLAY_OPT" \
        -name "Aurora KMS test" \
        -serial "file:$SERIAL" \
        -monitor "unix:$MONITOR,server,nowait" \
        -netdev "user,id=net0,hostfwd=tcp::$SSH_PORT-:22" \
        -device virtio-net-pci,netdev=net0 \
        -no-reboot \
        </dev/null >"$QEMU_LOG" 2>&1 &
    echo $! >"$PIDFILE"
    sleep 2
    if ! qemu_running; then
        echo "QEMU exited during startup; see $QEMU_LOG / $SERIAL" >&2
        exit 1
    fi
    echo "QEMU pid $(cat "$PIDFILE"), display '$DISPLAY_OPT'"
}

sync_guest() {
    local changed=()
    for binary in "${GUEST_BINS[@]}"; do
        local path="$TARGET_DIR/$binary"
        if [[ ! -x "$path" ]]; then
            echo "missing $path; run: cargo build -p aurora-comp -p aurora-shell -p aurora-term -p aurora-test-client -p aurora-lock" >&2
            exit 1
        fi
        local local_size remote_size
        local_size=$(stat -c %s "$path")
        remote_size=$(guest "stat -c %s /usr/local/bin/$binary 2>/dev/null || echo 0" | tr -d '\r')
        if [[ "$local_size" != "$remote_size" ]]; then
            changed+=("$path")
        fi
    done
    if ((${#changed[@]})); then
        echo "copying ${#changed[@]} binary/binaries into the guest..."
        scp "${scp_opts[@]}" "${changed[@]}" aurora@127.0.0.1:/tmp/
        local names=()
        for path in "${changed[@]}"; do
            names+=("/tmp/$(basename "$path")")
        done
        guest_sudo "install -m755 ${names[*]} /usr/local/bin/"
    fi

    scp "${scp_opts[@]}" \
        "$ROOT/scripts/vm/aurora-drm-session.sh" \
        "$ROOT/scripts/vm/aurora-vm-shot.sh" \
        "$ROOT/scripts/vm/aurora-drm-demo.service" \
        aurora@127.0.0.1:/tmp/ >/dev/null
    guest_sudo "install -m755 /tmp/aurora-drm-session.sh /usr/local/bin/aurora-drm-session && \
        install -m755 /tmp/aurora-vm-shot.sh /usr/local/bin/aurora-vm-shot && \
        rm -f /usr/local/bin/aurora-drm-session.sh /usr/local/bin/aurora-vm-shot.sh && \
        install -m644 /tmp/aurora-drm-demo.service /etc/systemd/system/ && \
        install -d -m755 /etc/aurora && \
        printf 'AURORA_DRM_MODE=%s\n' '$DRM_MODE' >/etc/aurora/drm-demo.env"
    guest_sudo "systemctl daemon-reload && systemctl enable aurora-drm-demo.service" >/dev/null 2>&1 || true
    guest_sudo "systemctl reset-failed aurora-drm-demo.service 2>/dev/null || true"
    guest_sudo "systemctl restart aurora-drm-demo.service"
    for _ in $(seq 1 100); do
        if guest "test -S /run/aurora-vm/wayland-vm" 2>/dev/null; then
            break
        fi
        sleep 0.2
    done
    sleep 3
}

start() {
    cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-term -p aurora-test-client -p aurora-lock -p aurora-files
    start_qemu
    wait_ssh
    wait_cloud_init
    sync_guest
    echo "guest desktop started in mode $DRM_MODE"
    status
}

stop() {
    if ! qemu_running; then
        echo "VM is not running"
        rm -f "$PIDFILE"
        return 0
    fi
    if ssh "${ssh_opts[@]}" aurora@127.0.0.1 "sudo poweroff" 2>/dev/null; then
        :
    else
        echo "SSH unavailable; killing QEMU" >&2
        kill "$(cat "$PIDFILE")" 2>/dev/null || true
    fi
    for _ in $(seq 1 40); do
        if ! qemu_running; then
            rm -f "$PIDFILE"
            echo "VM stopped"
            return 0
        fi
        sleep 0.5
    done
    echo "VM did not stop cleanly; killing pid $(cat "$PIDFILE")" >&2
    kill "$(cat "$PIDFILE")" 2>/dev/null || true
    rm -f "$PIDFILE"
}

fps_line() {
    guest "sudo journalctl -u aurora-drm-demo --no-pager 2>/dev/null | grep 'DRM frame statistics' | tail -1" || true
}

status() {
    if qemu_running; then
        echo "qemu:     running (pid $(cat "$PIDFILE"))"
    else
        echo "qemu:     stopped"
        return 0
    fi
    if wait_ssh 30; then
        echo "guest:    $(guest 'systemctl is-active aurora-drm-demo.service' || true)"
        local active_mode
        active_mode=$(guest "sed -n 's/^AURORA_DRM_MODE=//p' /etc/aurora/drm-demo.env 2>/dev/null" | tr -d '\r')
        echo "mode:     ${active_mode:-$DRM_MODE}"
        local fps
        fps=$(fps_line)
        [[ -n "$fps" ]] && echo "fps:      ${fps##*: }"
        echo "window:   QEMU display '$DISPLAY_OPT' (KMS scanout)"
        echo "logs:     just vm-drm-logs"
    fi
}

screenshot() {
    local out="${1:-$VM_DIR/drm-shot.png}"
    if ! qemu_running; then
        echo "VM is not running; run: just vm-drm" >&2
        exit 1
    fi
    wait_ssh 30
    rm -f "$out"
    guest_sudo "/usr/local/bin/aurora-vm-shot /home/aurora/drm-shot.png" >/dev/null
    scp "${scp_opts[@]}" aurora@127.0.0.1:/home/aurora/drm-shot.png "$out" >/dev/null
    if [[ ! -s "$out" ]]; then
        echo "screenshot was not written" >&2
        exit 1
    fi
    if command -v identify >/dev/null 2>&1; then
        local width height deviation
        read -r width height deviation <<<"$(identify -format '%w %h %[fx:standard_deviation]\n' "$out" | head -1)"
        echo "screenshot: $out (${width}x${height}, deviation $deviation)"
        if awk "BEGIN { exit !($deviation < 0.005) }"; then
            echo "screenshot looks uniform; the desktop may not have rendered" >&2
            exit 1
        fi
    else
        echo "screenshot: $out"
    fi
    fps_line
}

logs() {
    wait_ssh 30
    guest "sudo journalctl -u aurora-drm-demo --no-pager -n 120" || true
}

case "${1:-start}" in
    start) start ;;
    stop) stop ;;
    restart) stop; start ;;
    status) status ;;
    screenshot|shot) screenshot "${2:-}" ;;
    logs) logs ;;
    setup) ensure_assets; echo "VM assets ready in $VM_DIR" ;;
    *) echo "usage: $0 {start|stop|restart|status|screenshot|logs|setup}" >&2; exit 2 ;;
esac