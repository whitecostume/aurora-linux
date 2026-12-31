set shell := ["bash", "-lc"]

# Debug scenes use sibling binaries. Installed release builds ignore this.
export AURORA_DEV_UNSIGNED := "1"

# The compositor and graphical clients link dynamically against out/skia-shared/libaurora-skia.so.<N>.
skia_shared := justfile_directory() / "out/skia-shared"
export AURORA_SKIA_SHARED_DIR := env("AURORA_SKIA_SHARED_DIR", skia_shared)
export SKIA_BINARIES_URL := env("SKIA_BINARIES_URL", "file://" + skia_shared + "/skia-binaries-stub.tar.gz")

default: check

# Install the Linux toolchain and development packages (Ubuntu 24.04).
setup:
    ./scripts/setup-dev.sh

# Fail if tracked text files use CRLF. Windows editors can rewrite scripts
# after checkout; a CRLF shebang makes the installed session fail with
# 203/EXEC. Run scripts/normalize-line-endings.sh to fix.
line-endings:
    ./scripts/test-line-endings.sh

# Verify Fluent catalogues across all nine languages and block new hard-coded UI strings.
i18n-check:
    ./scripts/test-i18n-catalogue.sh
    ./scripts/test-i18n-hardcoding.sh

ui-layout:
    python3 scripts/test-ui-layout.py

test-layout:
    python3 scripts/rust_test_layout.py

# Enforce non-increasing line-count budgets for refactored large files (A2).
line-budget:
    ./scripts/test-line-budget.sh

# Format, lint and test the whole workspace (production + test-hooks feature).
check: line-endings line-budget test-layout i18n-check ui-layout skia-shared-lib
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo clippy -p aurora-comp --features test-hooks --all-targets -- -D warnings
    cargo test --workspace
    cargo test -p aurora-comp --features test-hooks -- test_hooks

fmt:
    cargo fmt --all

# Run the nested compositor under WSLg/X11/Wayland with a demo terminal.
run:
    cargo run -p aurora-comp -- --spawn-demo

# Full interactive desktop in a nested WSLg window: compositor + shell panel
# + launcher + demo terminal.
demo-session:
    ./scripts/demo-session.sh

# Render a compositor frame to out/frame.png and exit.
shot:
    mkdir -p out
    cargo run -p aurora-comp -- --spawn-demo --screenshot out/frame.png --screenshot-frame 20 --exit-after-frames 40

# Render an offscreen frame without any display server (CI path).
headless:
    mkdir -p out
    cargo run -p aurora-comp -- --backend headless --spawn-demo --screenshot out/frame-headless.png --screenshot-frame 20 --exit-after-frames 40

# Run directly on the KMS output (real hardware / VM with a seat).
run-drm:
    cargo run -p aurora-comp -- --backend drm --spawn-demo

# Start/reuse the reproducible QEMU KMS desktop: Ubuntu cloud image,
# virtio-gpu, guest systemd session, window on the host.
vm-drm:
    ./scripts/vm/qemu-drm-demo.sh start

# Capture the guest KMS desktop to out/vm/drm-shot.png.
vm-drm-shot:
    ./scripts/vm/qemu-drm-demo.sh screenshot

# Stop the QEMU KMS guest.
vm-drm-stop:
    ./scripts/vm/qemu-drm-demo.sh stop

# Journal from the guest Aurora DRM session.
vm-drm-logs:
    ./scripts/vm/qemu-drm-demo.sh logs

# Guest keyboard/pointer end-to-end check through QEMU's emulated input.
vm-drm-input:
    ./scripts/vm/test-vm-input.sh

# WSL/CI: the DRM backend must fail with a clear message, not a panic.
drm:
    ./scripts/test-drm-missing.sh

# Real hardware or VM: initialise the connector and capture a desktop frame.
drm-host:
    ./scripts/check-drm-host.sh

# Deterministic server-side-decoration integration test.
ssd:
    ./scripts/test-ssd.sh

# Client-side-decoration rounding test.
csd:
    ./scripts/test-csd.sh

# Offset subsurfaces and unmapped windows.
surface-tree:
    bash scripts/test-surface-tree.sh

# High-rate, reversing drag with two real first-party clients.
app-resize:
    bash scripts/test-app-resize.sh

# Interactive edge-resize test.
resize:
    ./scripts/test-resize.sh

# Titlebar double-click maximize test.
double-click:
    ./scripts/test-double-click.sh

# Titlebar fidelity at 1440×900: geometry, icon, glyphs, hover, focus.
titlebar:
    ./scripts/test-titlebar.sh

# Software cursor test.
cursor:
    ./scripts/test-cursor.sh

# Resize-edge cursor shape test.
cursor-resize:
    ./scripts/test-cursor-resize.sh

# UF4 cursor transitions: arrow, hand pointer, I-beam, leave-reset, custom
# wl_surface with hotspot, hidden cursor, resize edge, and window drag.
uf4-cursor:
    ./scripts/test-uf4-cursor.sh

# Notification toast end-to-end test.
notify:
    ./scripts/test-notify.sh

# Toast stack: 336 px cards, 4.2 s lifetime, three at most, hover pause.
toast-stack:
    ./scripts/test-toast-stack.sh

# Volume/brightness OSD and the quick-settings pane.
osd:
    ./scripts/test-osd.sh

# Quick-settings sliders: real levels, a drag, and a media key.
quick-settings:
    ./scripts/test-quick-settings.sh

# The ribbon's calendar flyout: month grid, event dots, and the selected
# day's events from the shared settings file.
calendar:
    dbus-run-session -- bash scripts/test-calendar.sh

calendar-app:
    dbus-run-session -- bash scripts/test-calendar-app.sh

accessibility:
    dbus-run-session -- bash scripts/test-accessibility.sh

settings-accessibility:
    dbus-run-session -- bash scripts/test-settings-accessibility.sh

# The clipboard history popover: rows, kinds, the empty state, and the
# history file's 0600 mode (the store's rules are unit tested).
clipboard:
    dbus-run-session -- bash scripts/test-clipboard.sh

# File manager MVP: listing, keyboard navigation, detail panel.
files:
    ./scripts/test-files.sh

files-accessibility:
    dbus-run-session -- bash scripts/test-files-accessibility.sh

files-collections:
    bash ./scripts/test-files-collections.sh

# File manager operations (P2): sorting, columns, grid, multi-select.
files-ops:
    ./scripts/test-files-ops.sh

files-archive:
    bash scripts/test-files-archive.sh

files-storage: files-archive
    dbus-run-session -- bash scripts/test-files-storage.sh

# External drag-and-drop into Files: folder/current-directory highlight and copy.
files-drop:
    ./scripts/test-files-drop.sh

# Network (N13): the NetworkManager client against a fake daemon on a private
# bus — status, scan, join, forget, radio switch.
network:
    ./scripts/test-network.sh

# Network settings page: devices, radio switch, scan list, join and forget,
# rendered against the same fake daemon.
settings-network:
    ./scripts/test-settings-network.sh

# Bluetooth (N14): the BlueZ client against a fake daemon on a private bus —
# adapter power, discovery, agent pairing, connect failure, disconnect, forget.
bluetooth:
    ./scripts/test-bluetooth.sh

# Bluetooth settings page: adapter switch, scan and devices, rendered against
# the same fake daemon.
settings-bluetooth:
    ./scripts/test-settings-bluetooth.sh

# Pointer speed/acceleration (N15): the control request's clamping, the live
# settings-file reload, and the rendered slider.
pointer-settings:
    ./scripts/test-pointer-settings.sh

# Power policy (N16): fabricated idle time must blank the screen (a black
# frame), an inhibitor must block the suspend but not the blank.
power-settings:
    ./scripts/test-power-settings.sh

# Default applications: the type list, an expanded candidate row, and the
# mimeapps.list write that follows a pick.
defaults:
    ./scripts/test-defaults.sh

# Store (P4): the catalogue renders and filters, install/remove run the exact
# Flatpak commands against a fake flatpak, and an offline fetch falls back to
# the cache.
store:
    ./scripts/test-store.sh

store-accessibility:
    dbus-run-session -- bash scripts/test-store-accessibility.sh

# PolicyKit authentication agent: renders the password dialog headlessly. The
# helper conversation and identity parsing are unit tested; polkit
# registration needs a running image.
polkit-agent:
    ./scripts/test-polkit-agent.sh

# Vulkan feasibility (P5): the probe's FFI answer cross-checked against
# vulkaninfo. `aurora-comp --renderer-check` prints the verdict for any host.
renderer-check:
    ./scripts/test-renderer-check.sh

# Session restore: saved layout is applied when the same app-id maps again.
session:
    ./scripts/test-session.sh

# Authenticated desktop startup and teardown with an isolated user manager fixture.
session-startup:
    bash ./scripts/test-session-startup.sh

# XWayland: an X11 client (xeyes) is composited by the compositor.
xwayland:
    ./scripts/test-xwayland.sh

x11-workspaces:
    dbus-run-session -- bash ./scripts/test-x11-workspaces.sh

# X11 override-redirect popups: position, stacking and input.
x11-popups:
    ./scripts/test-x11-popups.sh
    ./scripts/test-x11-popups.sh --dialog

# Native Wayland browser menus and CSD window controls.
xdg-popups:
    bash ./scripts/test-xdg-popups.sh

# Settings Network/Sound tabs read real sysfs data.
settings-system:
    ./scripts/test-settings-system.sh

# Round 4 (UF38-UF41): sound CLI, Settings Sound page, and ribbon mic privacy dot.
sound:
    ./scripts/test-sound.sh

# Settings Display tab: arrangement map + per-output rows.
settings-display:
    ./scripts/test-settings-display.sh

# Runtime display configuration through the control socket.
display-config:
    ./scripts/test-display-config.sh

# Output attach/detach at runtime (the DRM hotplug path).
hotplug:
    ./scripts/test-hotplug.sh

# Requires a disposable container based on a local Aurora image.
account-service:
    bash ./scripts/test-account-service.sh

account-sessions:
    bash ./scripts/test-account-service.sh --systemd

settings-input-method:
    bash ./scripts/test-settings-input-method.sh

settings-accounts:
    bash ./scripts/test-settings-accounts.sh

# Settings Updates tab against a real org.aurora.Update1.
settings-updates:
    ./scripts/test-settings-updates.sh

settings-about-v2:
    ./scripts/test-settings-about-v2.sh

# Image layout: run the bootc install script against a temporary root.
image-layout: session-startup
    ./scripts/test-image.sh

# Validate Fedora's actual runtime packages in the locally built bootc image.
image-runtime:
    bash ./scripts/test-image-runtime.sh

# Use the packaged compositor, lock client and PAM stack in a disposable container.
image-lock:
    bash ./scripts/test-image-lock.sh

# Two unprivileged users in private mount and PID namespaces (root).
user-sessions:
    bash ./scripts/test-user-sessions.sh

user-apps:
    bash ./scripts/test-user-apps.sh

user-isolation: user-sessions user-apps

# The committed packaging images (icons + wallpapers), the theme tree the
# installer builds from them, and whether any wallpaper carries a seam. When
# the design repository is present it also compares the copy against its source.
design-assets:
    ./scripts/test-design-assets.sh

# Maximise and snap fill the work area, leaving the ribbon and Dock visible.
maximize-work-area:
    ./scripts/test-maximize-work-area.sh

# First-run wizard steps, plan application and installer handoff.
firstrun:
    ./scripts/test-firstrun.sh

# Live installer: disk filtering, account form, delegated bootc command.
installer:
    ./scripts/test-installer.sh

# Fullscreen toplevel: no titlebar, covers the whole output.
fullscreen:
    ./scripts/test-fullscreen.sh

# Fullscreen hides the ribbon and Dock, shows the control capsule, and restores
# both on exit.
fullscreen-chrome:
    ./scripts/test-fullscreen-chrome.sh

# Shared text input (N5): caret, masked typing, clipboard editing.
text-input:
    ./scripts/test-text-input.sh

# Boot splash (N4): 1440×900 scene, early boot configuration and VT handoff.
boot-splash:
    ./scripts/test-boot-splash.sh

# Frame-time, CPU and RSS gate for the headless compositor (llvmpipe).
perf:
    ./scripts/test-perf.sh

# Fetch once on a connected x86_64 Linux host, then verify and build offline.
skia-fetch:
    bash scripts/skia.sh fetch

skia-shared-lib:
    bash scripts/skia.sh ensure-shared

skia:
    bash scripts/skia.sh check

skia-present:
    bash scripts/skia.sh present

skia-clock:
    bash scripts/skia.sh clock

skia-shell:
    bash scripts/skia.sh shell

skia-ribbon:
    bash scripts/skia.sh ribbon

skia-launcher:
    bash scripts/skia.sh launcher

skia-shared:
    bash scripts/skia.sh shared

skia-reference: skia-present skia-clock
    bash scripts/skia-reference.sh

skia-launcher-reference: skia-launcher
    bash scripts/skia-launcher-reference.sh

fidelity-gallery: skia-shared-lib
    bash scripts/test-fidelity-gallery.sh

third-party-compat:
    ./scripts/test-third-party-compat.sh

perf-startup: skia-shared-lib
    cargo build -p aurora-comp
    cargo build --release -p aurora-settings -p aurora-files -p aurora-store -p aurora-term -p aurora-editor -p aurora-calendar -p aurora-lock -p aurora-polkit-agent -p aurora-installer -p aurora-firstrun -p aurora-picker -p aurora-app-installer
    bash scripts/perf-startup.sh

perf-skia:
    bash scripts/skia.sh perf

perf-scenes:
    bash scripts/test-perf-scenes.sh

# Release-optimised high-refresh (90/120/144 Hz & mixed 60+144 Hz) 2x seam drag
# suite with >=100 after_preview samples per scene.
perf-scenes-hr:
    AURORA_PERF_PROFILE=perf AURORA_PERF_GROUP=high-refresh bash scripts/test-perf-scenes.sh

# Guided release measurements in the current DRM desktop.
perf-hw:
    bash scripts/perf-hw.sh

# Idle frame skipping: an idle desktop draws nothing, a mapped panel draws.
frame-skip:
    ./scripts/test-frame-skip.sh

# Compare stable and beta compositors, including fullscreen and the lock surface.
perf-osd:
    bash scripts/test-perf-osd.sh

# Trusted-binary signatures: signing, verification and the compositor gate.
trust-signature:
    ./scripts/test-trust-signature.sh

# Audit hash chain: a clean log verifies, an edited entry breaks the chain.
audit-chain:
    ./scripts/test-audit-chain.sh

# Trusted IME sandbox: no app scope, engines pinned to the signed image.
ime-sandbox:
    ./scripts/test-ime-sandbox.sh

# Build, sign, verify and publish the image; flags pass through, e.g.
# `just release --push --iso`. See image/README.md for signing and ISO builds.
release *ARGS:
    ./scripts/release.sh {{ARGS}}

# Package the release keys for off-machine storage (the zip is not encrypted).
key-backup:
    ./scripts/make-release-key-backup.sh

# Build a bootable installation ISO (root; podman + bootc-image-builder).
iso:
    ./scripts/build-iso.sh

# Build the true Aurora live installer ISO (root; custom live root).
live-iso:
    ./scripts/build-live-iso.sh

# Verify the boot records and all OCI descriptors from the final medium.
verify-iso iso="out/iso/aurora-live.iso":
    python3 scripts/verify-live-iso.py "{{iso}}"

# Build a VirtualBox VMDK/OVA with the Guest Additions baked in (root).
# Build the image first: AURORA_IMAGE_VARIANT=virtualbox AURORA_IMAGE=localhost/aurora:virtualbox just image
virtualbox:
    ./scripts/build-virtualbox.sh

installer-finalize:
    bash scripts/test-installer-finalize.sh

# Build the bootc image (needs podman/buildah).
image *ARGS:
    ./scripts/build-image.sh {{ARGS}}

# Remove build artifacts; keeps out/iso (add --iso to remove it).
clean-build:
    ./scripts/clean-build.sh

# Multi-output layout and per-output scale.
multi-output:
    ./scripts/test-multi-output.sh

mixed-drag:
    dbus-run-session -- bash ./scripts/test-multi-output-interaction.sh 1.5
    dbus-run-session -- bash ./scripts/test-multi-output-interaction.sh 2

multi-output-interaction:
    dbus-run-session -- bash ./scripts/test-multi-output-interaction.sh

# xdg-desktop-portal Notification + Screenshot backend test.
portal:
    dbus-run-session -- bash ./scripts/test-portal.sh

# Native file picker test.
picker:
    ./scripts/test-picker.sh

# RemoteDesktop portal: sessions, injected input, portal-only gate, consent.
remote-desktop:
    ./scripts/test-remote-desktop.sh

# Clipboard portal: RemoteDesktop session + data-control selection bridge.
clipboard-portal:
    ./scripts/test-clipboard-portal.sh

# ScreenCast portal: screencopy -> PipeWire node -> frontend remote fd.
screencast:
    ./scripts/test-screencast.sh

# FileChooser portal end-to-end test.
portal-file:
    ./scripts/test-portal-file.sh

# Downloaded files through the real OpenURI frontend and Aurora AppChooser.
portal-open-uri:
    bash scripts/test-portal-open-uri.sh

# FUSE document portal: original-fd reads, far offsets, write-through.
portal-fuse:
    ./scripts/test-portal-fuse.sh

# SaveFile: picker destination, host file created, sandbox writes through.
save-file:
    ./scripts/test-save-file.sh

# Per-document RevokeDocument and auto-close when the sandbox exits.
doc-lifecycle:
    ./scripts/test-doc-lifecycle.sh

# Everything touching document portals / FileChooser / SaveFile / lifecycle.
doc-portal: portal-file portal-fuse save-file doc-lifecycle

# .desktop discovery + launch-in-sandbox test.
desktop-app:
    ./scripts/test-desktop-app.sh

# Compare the deterministic SSD scene with the golden baseline.
golden:
    ./scripts/test-golden.sh

# Window frame opacity: opaque titlebar and sharp checkerboard outside it.
mica:
    ./scripts/test-mica.sh

# Acrylic: the shell panel blurs the checkerboard behind it.
acrylic:
    ./scripts/test-acrylic.sh

# Three-finger workspace swipe (1:1 follow + threshold commit).
touch-swipe:
    ./scripts/test-touch-swipe.sh

# Touchpad gestures: pinch/hold forwarding and a three-finger workspace swipe.
touchpad-gestures:
    ./scripts/test-touchpad-gestures.sh

# End-to-end synthetic pointer/click test.
pointer:
    ./scripts/test-pointer.sh

# Snap-layout drag test.
snap:
    ./scripts/test-snap.sh

# Pointer feedback, release and reduced motion across shell and client surfaces.
ui-feedback:
    dbus-run-session -- bash scripts/test-ui-feedback.sh

# Layer-shell panel test.
shell:
    ./scripts/test-shell.sh

# UF48: physical output scale rendering (1.25x / 1.5x / 2x) for aurora-shell.
shell-scale:
    ./scripts/test-shell-scale.sh

# UF46: native screenshot & screen-recording overlay toolbar, clipboard, toast & MP4.
capture:
    dbus-run-session -- bash ./scripts/test-capture.sh

# Typed control socket protocol: handshake, errors, authorization and recovery.
control-protocol:
    ./scripts/test-control-protocol.sh

# Test-hooks isolation: production aurora-comp has zero test hooks.
test-hooks:
    ./scripts/test-test-hooks.sh

shell-restart:
    bash scripts/test-shell-restart.sh

# Smart centre drawer: three panes, the veil, and the saved notification history.
smart-centre:
    ./scripts/test-smart-centre.sh

quick-switches:
    bash ./scripts/test-quick-switches.sh

# Launcher overlay test.
launcher:
    ./scripts/test-launcher.sh

# Application grid (N6): fullscreen tiles, icons, AppImage entries and search.
app-grid:
    ./scripts/test-app-grid.sh

steam-shortcuts:
    dbus-run-session -- bash scripts/test-steam-shortcuts.sh

font-installer:
    bash scripts/test-font-installer.sh

# Default handlers, Open With, and the sandboxed launch command (N9).
open-with:
    ./scripts/test-open-with.sh

# AppImage installer (N11): extract metadata, install, list and remove.
appimage:
    ./scripts/test-appimage.sh

appimage-ui:
    bash ./scripts/test-appimage-ui.sh

wallpaper:
    dbus-run-session -- bash ./scripts/test-wallpaper.sh

desktop-drop:
    dbus-run-session -- bash ./scripts/test-desktop-drop.sh

desktop-icons:
    dbus-run-session -- bash ./scripts/test-desktop-icons.sh

desktop-interaction:
    dbus-run-session -- bash ./scripts/test-desktop-interaction.sh

# Closing an Editor window through the Dock must preserve unsaved work.
dock-unsaved:
    dbus-run-session -- bash ./scripts/test-dock-unsaved.sh

# UF1 terminal scrollbar, top/bottom edge auto-scroll, and cross-screen drag select.
term-scroll:
    ./scripts/test-term-scroll.sh

# Native text editor (N8): window, gutter, save round trip, text/plain default.
editor:
    ./scripts/test-editor.sh

# UF21 includes the UF2 picker cancellation and tab preservation checks.
editor-uf2:
    ./scripts/test-editor-uf2.sh

# Regenerate only after reviewing a Studio design change.
editor-metrics:
    bash scripts/editor-reference.sh --write

# Fail on CSS drift or missing/shifted components at any output scale.
editor-reference: skia-shared-lib
    bash scripts/editor-reference.sh

editor-accessibility:
    dbus-run-session -- bash scripts/test-editor-accessibility.sh

# Flatpak installer (N10): .flatpakref/.flatpak summary, permissions, progress.
flatpak-installer:
    ./scripts/test-flatpak-installer.sh

# Flatpak font extension (D8): build the extension and its first-boot install.
flatpak-fonts:
    ./scripts/test-flatpak-fonts.sh

# Build Auroras Flatpak font extension from the host font packages.
flatpak-fonts-build:
    ./scripts/build-font-extension.sh

# Local Flatpak repository (N7): --check the plan, or build it (needs network).
flatpak-local:
    ./scripts/test-flatpak-local.sh

# Build the local Flatpak repository with Chromium and the default apps.
flatpak-repo:
    ./scripts/build-local-flatpak-repo.sh

# Workspace switching test.
workspace:
    ./scripts/test-workspace.sh

# B20 dynamic workspaces (1..9), naming, deletion migration, ribbon menu & multi-output focus.
workspaces-b20:
    dbus-run-session -- bash ./scripts/test-workspaces-b20.sh

# Launcher keyboard focus/Escape test.
launcher-keyboard:
    ./scripts/test-launcher-keyboard.sh

# Launcher search + Enter launch test.
launcher-search:
    ./scripts/test-launcher-search.sh

# Global search across applications, settings and files.
launcher-global:
    ./scripts/test-launcher-global.sh

# Large text, focus, and grouped search through the real keyboard path.
launcher-accessibility:
    bash ./scripts/test-launcher-accessibility.sh

# Real keyboard, large type and clipped body in the smart centre.
quick-accessibility:
    bash ./scripts/test-quick-accessibility.sh

notification-accessibility:
    bash ./scripts/test-notification-accessibility.sh

# AI service protocol: socket, approval nonce, audit chain.
ai-protocol:
    ./scripts/test-ai-protocol.sh

# AI tab + 520 px permission modal on the headless compositor.
ai-ui:
    ./scripts/test-ai-ui.sh

ai-accessibility:
    bash ./scripts/test-ai-accessibility.sh

# Minimize via the SSD button.
minimize:
    ./scripts/test-minimize.sh

# Check both directions on an offset output, including a moved Dock pin.
dock-motion:
    bash ./scripts/test-dock-motion.sh

# Minimize then restore from the Dock.
restore:
    ./scripts/test-restore.sh

# Window switcher overlay.
switcher:
    ./scripts/test-switcher.sh

# Settings app smoke test.
settings:
    ./scripts/test-settings.sh

# Live theme/accent/reduce-motion reload test.
settings-live:
    ./scripts/test-settings-live.sh

# Settings language page: Chinese render, switch to English, persist.
i18n:
    ./scripts/test-i18n.sh

# File manager captures in the five acceptance languages plus en-XA: sidebar
# groups and places, toolbar, column headers and status line.
files-i18n:
    ./scripts/test-files-i18n.sh

# Editor chrome (titlebar, tabs, rail, status bar) in all nine languages plus
# en-XA; a capture identical to English fails the run.
editor-i18n:
    ./scripts/test-editor-i18n.sh

# Terminal window title and Store chrome in the nine languages.
term-store-i18n:
    ./scripts/test-term-store-i18n.sh

# Every Settings page body in five languages, plus the language page's
# dark/light, selected/hover/focus, 800x600 and en-XA states.
settings-i18n:
    ./scripts/test-settings-i18n.sh

# Cross-window/application drag and drop: Files source, Editor/Terminal targets,
# Escape cancel, and the in-window drag regression guard.
dnd:
    ./scripts/test-dnd.sh

# UF42: Dock trash & Dock app icon drop targets (hover ring, 400 ms raise,
# safe trash validation, icon state switch, and app launch).
dnd-dock:
    ./scripts/test-dnd-dock.sh

# UF43: Sandboxed third-party drag-and-drop via FileTransfer portal and
# aurora-portal FUSE /app/home/portal/ (zero hover leak + audit chain).
dnd-sandbox:
    ./scripts/test-dnd-sandbox.sh

# UF44: Bidirectional Wayland <-> XWayland (XDND v5) drag-and-drop bridge.
dnd-xwayland:
    ./scripts/test-dnd-xwayland.sh

# UF45: Comprehensive 6-path cross-application drag-and-drop matrix.
dnd-matrix:
    ./scripts/test-dnd-matrix.sh

# MPRIS media card: empty/playing/paused, transport buttons, lock card.
mpris:
    ./scripts/test-mpris.sh

# SNI third-party system tray: ribbon icons, left-click activate, right-click
# DBusMenu, overflow collapse (1440x900 + 800x600), and light/opaque states.
sni:
    ./scripts/test-sni.sh

# Session lock: ext-session-lock-v1 UI, no content leak, PAM unlock.
lock:
    ./scripts/test-lock.sh

# Lock surfaces, focus, blanking and hotplug across two virtual outputs.
lock-outputs:
    bash ./scripts/test-lock-outputs.sh

greeter:
    bash ./scripts/test-greeter.sh

# A private mount namespace, test bus and mock greetd. No host logins.
login-handoff:
    bash ./scripts/test-login-handoff.sh

lock-accessibility:
    bash ./scripts/test-lock-accessibility.sh

# Ribbon avatar menu and power confirmations at the Studio reference size.
session-menu:
    bash ./scripts/test-session-menu.sh

app-crash:
    dbus-run-session -- bash ./scripts/test-app-crash.sh

developer-launch:
    dbus-run-session -- bash ./scripts/test-developer-launch.sh

# Settings Permissions tab with real app spaces and audit data.
settings-permissions:
    ./scripts/test-settings-permissions.sh

# Clicking a network switch persists the policy and audits the change.
settings-policy:
    ./scripts/test-settings-policy.sh

# Trusted input method: text-input-v3, IME keyboard grab, popup, trust gate.
ime-guard:
    bash scripts/test-ime-guard.sh

ime:
    ./scripts/test-ime.sh

# IM2 third-party engine sandbox/fault-tolerance + IM3 scene-tree candidate panel.
ime-im2-im3:
    ./scripts/test-ime-im2-im3.sh

ime-round6:
    ./scripts/test-ime-round6.sh

# Trusted-only screencopy/data-control: real capture/clipboard probes plus an
# untrusted client that must be denied.
capability-gate:
    ./scripts/test-capability-gate.sh

# Ed25519-signed policy manifests, tier downgrade and signed-launch audit.
policy-signature:
    ./scripts/test-policy-signature.sh

# Flatpak launch path: network policy, cgroup scope and app-space audit.
flatpak:
    ./scripts/test-flatpak.sh

# Outbound application consent scene and live forwarding checks.
network-consent:
    bash ./scripts/test-network-consent.sh

# org.aurora.Update1: denied without polkit, then check/download/apply/rollback.
update:
    ./scripts/test-update.sh

# Official update channel and staged digest checks in a private mount namespace.
update-release:
    bash ./scripts/test-update-release.sh

# A disposable loopback registry and throwaway Cosign keys.
update-signed:
    bash ./scripts/test-update-signed.sh

# Measure overlapping layer requests with Podman and a loopback registry.
update-parallel:
    bash ./scripts/test-update-parallel.sh

# Real fcitx5 pinyin integration (skipped when fcitx5 is not installed).
ime-fcitx:
    ./scripts/test-ime-fcitx.sh

# Terminal emulator smoke test (real PTY + shell prompt).
term:
    ./scripts/test-term.sh

# Terminal keyboard-input test (synthetic keystrokes through the compositor).
term-input:
    ./scripts/test-term-input.sh

# Terminal font and PTY reflow at 125% and 150%.
term-accessibility:
    dbus-run-session -- bash scripts/test-term-accessibility.sh

# Scaled-window overview (Exposé) test.
overview:
    ./scripts/test-overview.sh

# App-space sandbox + policy + audit test.
sandbox:
    ./scripts/test-sandbox.sh

# GUI client running inside the sandbox through the bound Wayland socket.
sandbox-gui:
    ./scripts/test-sandbox-gui.sh

# Only the signed shell may create layer-shell surfaces.
layer-trust:
    ./scripts/test-layer-trust.sh

# Fast day-to-day gate: fmt/clippy/unit tests + one scene per pillar.
# Use `just <feature>` or `just doc-portal` for the area being developed.
verify: check smoke

# High-value smoke scenes: animation/typography, terminal input, shell,
# sandbox, trusted capabilities, document portal, input method.
smoke: golden mica acrylic drm term-input dnd mpris files-drop shell sandbox layer-trust portal-fuse remote-desktop clipboard-portal screencast ime capability-gate policy-signature flatpak update touch-swipe touchpad-gestures lock osd session xwayland x11-workspaces x11-popups xdg-popups settings-system settings-display multi-output display-config hotplug settings-updates image-layout firstrun installer fullscreen text-input boot-splash app-grid open-with appimage appimage-ui editor flatpak-installer flatpak-fonts flatpak-local perf frame-skip trust-signature audit-chain ime-sandbox

# Full regression before a release. `golden` already runs the SSD scene, and
# the portal/picker/notify/terminal smoke scenes are covered by the focused
# tests above, so those duplicates are intentionally not listed.
verify-all: check ui-feedback golden mica drm csd surface-tree resize app-resize double-click titlebar cursor cursor-resize portal portal-file portal-open-uri portal-fuse remote-desktop clipboard-portal screencast save-file doc-lifecycle desktop-app pointer snap shell shell-restart launcher app-grid steam-shortcuts open-with appimage appimage-ui editor editor-accessibility flatpak-installer flatpak-fonts flatpak-local workspace launcher-keyboard launcher-search launcher-global launcher-accessibility ai-protocol ai-ui ai-accessibility minimize restore dock-motion desktop-icons desktop-drop wallpaper desktop-interaction dock-unsaved switcher settings settings-accounts settings-input-method settings-live accessibility settings-accessibility settings-permissions settings-policy lock lock-outputs lock-accessibility greeter login-handoff osd files files-accessibility files-collections files-ops files-drop network settings-network session xwayland x11-workspaces x11-popups xdg-popups settings-system settings-display multi-output multi-output-interaction display-config hotplug settings-updates store-accessibility image-layout firstrun installer fullscreen text-input boot-splash ime ime-guard ime-fcitx capability-gate policy-signature flatpak update term-input term-accessibility dnd mpris quick-switches quick-accessibility notification-accessibility overview calendar calendar-app clipboard sandbox sandbox-gui layer-trust touch-swipe touchpad-gestures perf frame-skip trust-signature audit-chain ime-sandbox polkit-agent

# Render typography specimens at 1x/1.5x/2x.
type:
    mkdir -p out
    cargo run -p aurora-text --bin type-specimen -- --out-dir out

demo: shot type
