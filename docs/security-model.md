# Aurora security model

[简体中文概览](security-model.zh-CN.md)

Aurora's third design pillar is that an application can only write its own app
space, cannot modify the system image, cannot take the session down, and every
privileged operation goes through a narrow, auditable interface.

This document describes the trust model and what is implemented today. Items
marked **(planned)** are not yet enforced.

## Trust tiers

| Tier | Examples | Writes | Reads | High-risk capabilities | Source |
|---|---|---|---|---|---|
| Core services | compositor, shell, session, portals, updater | own state dirs only; only the updater writes system state | system runtime | all / allow-list | signed image |
| Trusted components | input method (fcitx5), virtual keyboard, greeter | app space only | system runtime (read-only) | `input-method`, `layer-shell`, `virtual-keyboard` | signed image / admin approval |
| First-party apps | Settings, Files, Terminal | app space only | system runtime + user-selected files | `xdg-shell` + portals | image |
| Third-party apps | Flatpak/store apps | app space only | runtime + portal fds | `xdg-shell` + portals | store / user |

Capabilities such as `input-method`, `layer-shell`, `screencopy`,
`data-control`, `acrylic` and `virtual-keyboard` are trusted-only. A normal app
that binds those globals is refused, even if it names itself after a trusted
binary.

"App space only" means **writes** are restricted; reading `/usr`, fonts, the
locale, the dynamic loader and the Wayland socket is necessary for anything to
work at all. The host home directory and host `/tmp` are not readable.

## What is enforced now

### App space (`aurora-appd`)

- Layout: `~/.local/share/aurora/apps/<app-id>/{home,data,cache,config,runtime}`,
  all mode 0700.
- Inside the sandbox: `/app/home`, `/app/data`, `/app/cache`, `/app/config`,
  `/run/app`; `HOME` and `XDG_{DATA,CACHE,CONFIG}_HOME` point there.
- The host `$HOME` is never mounted; the only host runtime object is the
  compositor's Wayland socket (read-only bind into the app's runtime dir).
- An AppImage launch resolves its ID in the user's installed AppImage registry
  and binds that one regular file read-only at `/app/payload.AppImage`. Its
  extraction and execution take place inside the app's existing sandbox.
- The font installer reads a bounded regular TrueType file and writes only
  after confirmation, into `$XDG_DATA_HOME/fonts/aurora`. It publishes each
  font atomically under a content-derived name. Ordinary appd sandboxes can
  read that font directory through Fontconfig. The mount is read-only.
- The application installer is a fixed first-party binary, launched by Files via
  its sibling `aurora-open`, or by the exact system desktop entry. A user
  desktop entry with the same ID cannot escape appd. Opening the installer
  only inspects the file; confirmation is required before installation writes.
  The installer holds the inspected regular file descriptor with `O_NOFOLLOW`,
  parses Type 2 SquashFS metadata using the system `unsquashfs` (never running
  the downloaded ELF runtime), and accepts only regular desktop/PNG files
  canonically inside its private extraction directory. Reader time, memory,
  CPU, file-size and depth limits bound malformed metadata. Pending writes
  remain in a private staging directory, cancellation checks precede commit,
  and companion-file renames roll back on failure. Replacement requires a
  separate GUI confirmation. Ordinary application execution remains in appd.
- Files routes `.flatpakref` and `.flatpak` to the same installer. Its
  Flatpak backend holds the inspected reference bytes or the open bundle.
  After confirmation it runs a cancellable libflatpak transaction against
  the user installation. A stopped transaction can leave previously deployed
  dependencies in place. The reference points to a package whose permissions
  are set by the remote. The success action passes the user installation,
  architecture and branch to appd, which resolves policy by application ID.
- Wayland popup grabs are accepted only for the active toplevel and never
  while the session is locked. Entering session lock dismisses menu grabs and
  releases both keyboard and pointer grabs before focusing the lock client.
  `just xdg-popups` opens a grabbed menu, locks, and authenticates through the
  lock client to verify that application menus cannot retain password input.
- App-space directories are created 0700; symlinked app directories or
  subdirectories are refused rather than followed.
- The compositor's shell IPC socket is created mode 0600 inside the
  owner-only session runtime directory.
- The shell launches its own image-signed components (Settings, Files,
  Terminal, Store, Calendar) directly, not through appd. Calendar keeps
  editable events in the shared per-user settings store and reads local
  ICS files. It uses regular xdg-shell and text input. The Store is the one that
  handles network data and runs `flatpak`, so it is outside the app sandbox by
  design: appd's default policy has no network, and its seccomp profile denies
  `mount`/`unshare`, which Flatpak needs. The Store parses catalogue and Flatpak
  metadata as data. A user-session service owns the Store's install queue and
  validates application IDs, remote names and exact removal refs before
  invoking Flatpak. Its transactions target the unprivileged user installation.
- The shell shares the compositor's X11 socket directory while retaining its
  private temporary directory. Aurora publishes XWayland's allocated display
  number to the desktop activation environment and appd passes it to Flatpak.
  Flatpak's existing socket permissions govern which apps can connect.
- The PolicyKit authentication agent (`aurora-polkit-agent`) is a session
  service, not an app and not inside appd. It displays the prompt but never
  validates the password: the setuid `polkit-agent-helper-1` authenticates
  with PAM and reports the result to polkitd. The agent's user unit therefore
  keeps `NoNewPrivileges=no`; session units that do not need the setuid helper
  keep it on.

### Filesystem

- `/usr` read-only; `bin`, `sbin`, `lib`, `lib64` are normal merged-/usr
  symlinks.
- `/etc` is a private tmpfs containing only `ld.so.cache`, `fonts`,
  `localtime`, `passwd`, `group` and `nsswitch.conf`, then remounted read-only.
- The sandbox root is remounted read-only. `/tmp` is a private writable tmpfs;
  `/dev` is a minimal device set; `/dev/dri` is exposed only when the GPU
  policy is on and the device exists.
- Verified: writes to `/usr`, `/etc`, `/var` and `/` all fail with `EROFS`;
  `/etc/shadow` does not exist.

### Isolation

- User, PID, IPC, UTS and cgroup namespaces.
- `--new-session` (no TIOCSTI), `--die-with-parent`, all capabilities dropped.
- A seccomp deny-list is installed by the same binary just before exec:
  `mount`, `pivot_root`, `chroot`, `unshare`, `setns`, `ptrace`,
  `process_vm_readv/writev`, `bpf`, keyrings, `perf_event_open`, module
  load/unload, `kexec`, `reboot`, swap, `open_by_handle_at`,
  `name_to_handle_at` and `mknod` return `EPERM`.
- No session D-Bus by default (`DBUS_SESSION_BUS_ADDRESS` is absent).
- With `portals: true`, `xdg-dbus-proxy --filter` runs outside the sandbox and
  the app sees only its socket at `/run/app/bus`. The proxy exposes
  `org.freedesktop.portal.Desktop` plus any names listed in `dbus_talk`;
  everything else is hidden from `ListNames` and method calls are denied.
- The first backend interfaces are implemented: `aurora-portal` exposes
  `org.freedesktop.impl.portal.desktop.aurora` with
  `org.freedesktop.impl.portal.Notification` (forwarded to the session toast
  channel), `org.freedesktop.impl.portal.Screenshot` (the compositor captures
  over its 0600 `aurora-control.sock` and returns the PNG URI) and
  `org.freedesktop.impl.portal.FileChooser` (spawns `aurora-picker` and returns
  `file:///app/home/portal/<name>`; the host path never reaches the app).
- **FUSE document portal (implemented)**: when `/dev/fuse` and `fusermount3`
  are available, `aurora-portal` mounts one per-user `aurora-doc` filesystem
  at `$XDG_RUNTIME_DIR/aurora/doc`. `aurora-appd` looks up only
  `<mount>/<app-id>`, binds it over `/app/home/portal` and writes a 0600
  binding marker containing the mount id; the portal shares a file only when
  that marker matches its current mount. Documents added after the sandbox
  starts appear immediately because the whole FUSE mount is already visible.
- The trusted portal opens the selected original once with `O_NOFOLLOW`, pins
  that descriptor and serves `pread`/`pwrite` at the requested offsets. The
  sandbox never receives the host path and no copy is made, so random reads of
  files larger than 4 GiB work (verified with a 5 GiB sparse file) and writes
  reach the original inode directly. Directory mutation (create, unlink,
  rename), chmod and chown are refused; file names are sanitized, collisions
  get a numeric suffix, and returned URIs are percent-encoded. Read-only files
  are shared read-only and later write opens fail with `EACCES`.
- A previous portal that died without unmounting leaves a FUSE mount with
  `ENOTCONN`; startup detects it through `/proc/self/mountinfo` and detaches it
  with `fusermount3 -u -z` before mounting again. A 0600 `flock` in the
  runtime directory and a D-Bus name-owner check stop a second portal from
  touching a live mount. SIGTERM/SIGINT unmount cleanly and remove the
  readiness marker. Documents are capped at 1024 per session.
- **SaveFile**: the portal's SaveFile method runs the native picker in save
  mode (default name from `current_name`). The trusted portal canonicalizes
  the directory, rejects `.`/`..`/symlink targets, creates and truncates the
  chosen file with `O_NOFOLLOW` and mode 0600, and shares that descriptor as a
  writable document. The sandbox writes to `/app/home/portal/<name>`; the host
  file is created directly. The copy fallback creates an empty app-space file
  and the write-back watcher creates the host file on the first write.
- **Document lifecycle**: the appd binding marker has two lines (mount id,
  appd pid). A lifecycle thread in the portal checks every 250 ms; when the
  marker is removed (normal appd exit) or the pid is gone (SIGKILL), it closes
  every document for that app, drops the pinned descriptors and open handles,
  and invalidates the FUSE kernel dentries/inodes.
- **Per-document revocation**: the trusted `org.aurora.DocumentPortal1`
  interface at `/org/freedesktop/portal/desktop` exposes
  `ListDocuments -> a(ss)`, `RevokeDocument(app_id, name) -> b`,
  `CloseAppDocuments(app_id) -> u` and `MountPoint -> s`. Revoking removes the
  namespace entry, closes all handles, and sends FUSE cache invalidations, so
  subsequent path lookups fail and existing handles return `EBADF`; the host
  file itself is untouched.
- If FUSE is unavailable, or the app was launched without the document bind,
  the chooser falls back to a copy: it watches the app-space copy, writes
  through an `O_NOFOLLOW` handle to a temporary file and atomically renames it
  over the original, preserving permissions. Copies are streamed with a 4 GiB
  cap. If the app still holds a bind from a previous portal instance, the
  chooser refuses instead of returning a path hidden beneath the dead mount.
  Copy-fallback documents are outside the revocation interface. Two appd
  launches sharing one app id share a marker; the last launch to exit closes
  the app's FUSE documents **(known limitation)**.
- Network namespace by default. `network: true` in a policy opts out. The
  default Aurora session can prompt on the first outbound request as described
  below. An existing user policy takes precedence.
- Verified: inside the default sandbox there is exactly one network interface
  (`lo`), `unshare -m` fails even though the user namespace has CAP_SYS_ADMIN,
  and arguments/host paths are absent from the environment.

### Policies and audit

- Policy file: `~/.config/aurora/policies/<app-id>.json`:
  ```json
  {
    "network": false,
    "wayland": true,
    "gpu": true,
    "memory_max_mb": 2048,
    "pids_max": 512,
    "cpu_quota_percent": 200,
    "portals": false,
    "dbus_talk": []
  }
  ```
  Missing or unreadable files fall back to deny-by-default. Unknown fields are
  rejected by the parser.
- App IDs are validated: ASCII alphanumerics plus `.`, `-`, `_`; `..` and path
  separators are refused before any path is built.
- Every launch appends a JSON line to
  `~/.local/state/aurora/audit/apps.log` with timestamp, app id, app space,
  executable name and resolved policy. Arguments are deliberately not logged.
  Policy changes made through Settings append `{"event":"policy", ...}`
  entries.
- **Settings → Permissions** lists app spaces, network state and memory
  ceilings; each app has a network switch that writes the 0600 policy file
  immediately. The compositor picks the policy up on the next launch.
- Signed system policy manifests (`/usr/lib/aurora/policies`, Ed25519,
  `tier: system`) are enforced by appd; user policy cannot promote an app.
  See **Signed policy manifests** below.
- **Admin policy directory (X1)**: `/etc/aurora/policies` overrides the image
  manifest. The directory and file must be root-owned with no group/world
  write bits, or the manifest is ignored; it still needs a valid signature
  from `/etc/aurora/policy.pub`. `AURORA_ADMIN_POLICY_DIR` points development
  builds at a writable directory and skips the ownership check. Precedence is
  image, admin, then the user file (which still cannot promote the tier).
- **Tamper-evident audit (X1)**: every entry carries `seq`, `prev` and a
  SHA-256 `hash` over `prev` plus the entry without `hash`. Editing,
  removing, reordering or truncating entries is detectable, and a corrupt tail
  makes appd refuse to extend the chain rather than silently starting a new
  one. Each record is also forwarded, best effort, as a native journal
  datagram (`SYSLOG_IDENTIFIER=aurora-appd`, `AURORA_AUDIT=1`) so a local edit
  of the user-writable file does not hide the original. `aurora-appd audit
  [--path]` walks the chain and exits 1 at the first break.

### Trusted-only Wayland capabilities

- `wlr-layer-shell`: the compositor resolves the peer PID to `/proc/<pid>/exe`,
  canonicalizes it and compares it with the `aurora-shell` binary shipped next
  to the compositor. Anything else is logged and its surface is never added to
  the layer list, so it cannot draw or receive input. The global is also hidden
  at registry enumeration from clients in an app scope ("cgroup identity"
  below), so a sandboxed app does not see it at all.
- The shell IPC socket is `0600`; sandboxed apps never see the session runtime
  directory that contains it.
- Every trusted capability also checks the peer's cgroup. A client in an appd
  transient scope (`aurora-app-*.scope`) or a Flatpak scope
  (`app-flatpak-*.scope`) is refused, even when its executable is a signed
  Aurora binary. Those binaries are world-executable, so executable identity
  alone would let an app escalate by executing `aurora-shell` or `aurora-ime`
  itself; the scope cannot be changed from inside the sandbox.
- The shell, notification and control sockets add the same check at accept
  (`SO_PEERCRED` → `/proc/<pid>/cgroup`): a peer in an app scope is
  disconnected before it can send a command, so guessing a socket path hidden
  by the filesystem sandbox is useless.
- Verified by launching a renamed copy of the shell: it is rejected and the
  frame contains only the desktop background.
- This is a cgroup + executable identity check **plus a content signature
  when a trust key is installed**. A trust key at `/etc/aurora/trust.pub`
  makes the executable check also verify the file: `<name>.trust` in
  `/usr/lib/aurora/trust` pins the SHA-256 and an Ed25519 signature over
  `aurora-trust-v1\n<name>\n<sha256>\n`, so a signature cannot be moved
  between components. The digest is cached by (name, path, mtime, size); a
  bind never re-hashes a large binary. Without a key the path-only check
  applies (development builds and images that predate signing), and
  `AURORA_TRUST_REQUIRE=1` makes a missing key fatal. The release image must
  ship the key and manifests for `aurora-shell`, `aurora-portal`,
  `aurora-screencast`, `aurora-lock` and `aurora-ime`; fcitx5 remains
  distro-signed and is gated by path + scope. `aurora-appd sign-trust` and
  `aurora-appd verify-trust` are the build/verification tools.
  `scripts/build-image.sh` signs the five staged binaries when a trust seed is
  present outside the repository (`~/.config/aurora-release/trust.seed`),
  stages them into the image's `/usr/lib/aurora/trust` and installs the public
  key as `/etc/aurora/trust.pub`; an image built without the seed ships neither
  and runs the path + scope check, so a release build must fail review when the
  build log says the seed was missing.
- `zwp_input_method_manager_v2` and `zwp_virtual_keyboard_manager_v1` are
  gated the same way, but the check runs in the global's `bind` method rather
  than in a `can_view` filter (resolving peer credentials during registry
  enumeration deadlocks). The trusted executables are the `aurora-ime` binary
  shipped next to the compositor and the signed `/usr/bin/fcitx5`. An
  untrusted bind receives a protocol error and is disconnected; it never gets
  a manager object.
- `zwp_text_input_manager_v3` is advertised to every app. It only lets an app
  request text-input events for its own focused surface; it does not grant
  access to the input-method or virtual-keyboard globals.
- `zwlr_screencopy_manager_v1` is advertised but checked in `bind`: only the
  canonical `aurora-shell`, `aurora-portal` and `aurora-screencast`
  executables outside an app scope may bind it. `aurora-screencast` is the
  ScreenCast producer and is deliberately not in the clipboard list, so the
  capture helper cannot read or own the selection. The implementation reads
  the rendered framebuffer back through GLES and copies
  the region into the client's shm buffer (Argb8888/Xrgb8888 and their BGR
  variants, arbitrary stride and offset); the cursor is drawn only when the
  request asks for it. An untrusted bind receives a protocol error and is
  disconnected.
- `zwlr_data_control_manager_v1` is created with Smithay's `can_view` filter,
  so the global is **hidden** from every client that is not `aurora-shell` or
  `aurora-portal`, including a trusted binary running in an app scope and the
  `aurora-screencast` capture helper. The
  filter reads the executable path cached from
  `SO_PEERCRED` when the client connected; it never queries peer credentials
  during registry enumeration. Selection ownership and reading are wired into
  the same selection state used by `wl_data_device`, so the trusted shell can
  be a clipboard manager while an ordinary app cannot even see the global.
  History capture is opt-in and paused until the compositor confirms the
  session is unlocked. The watcher skips sensitive-marked selections, drops
  transfers when the capture interval changes, and applies per-entry limits
  before saving. Restoring an entry acquires the ordinary Wayland selection
  through the existing trusted connection so focused clients can paste it.
  Clipboard history remains local under the private state directory.
- `org_aurora_acrylic_manager_v1` is a private extension for live backdrop blur
  behind shell surfaces. It is advertised but checked in `bind`: only the
  canonical `aurora-shell` and `aurora-portal` executables outside an app
  scope may bind it. The
  client describes a surface-local rounded region and a tint; the compositor
  samples only the pixels already in its scene, so the capability never hands
  the client captured content. An untrusted bind receives a protocol error and
  is disconnected. Reduce-transparency disables the material independently of
  the client.
- `ext-session-lock-v1` is created with a `can_view` filter that only lets the
  canonical `aurora-lock` executable see the global; a client in an app scope
  is refused even if it runs that binary. The lock surface is
  special: while locked the compositor draws the lock surface and its pointer
  over an opaque black clear, and it routes pointer and keyboard
  events exclusively to that surface. No compositor shortcut is processed, and
  both in-flight and new `zwlr_screencopy_manager_v1` frames are failed, so a
  trusted capture component cannot read the desktop under the lock either. The
  `locked` confirmation is sent only after a cleared frame has been presented.
  Unlock is PAM authentication in the lock client (`login` by default). The
  compositor starts the desktop lock client so the shell can keep
  `NoNewPrivileges` while PAM uses the distribution's password helper. A debug
  build accepts `AURORA_LOCK_DEV_PASSWORD` for the integration test only.
  The compositor releases a timed-out request when no lock surface ever
  appeared. If a mapped lock client crashes, the session stays locked.
- Identity is resolved once at connect time from `SO_PEERCRED`: the PID gives
  `/proc/<pid>/exe` (canonicalized) and `/proc/<pid>/cgroup` (appd or Flatpak
  scope). Registry filters only read those cached values; querying peer
  credentials during enumeration deadlocks.
- Verified by `just capability-gate`: the shell captures the blue test client
  and round-trips `aurora-clipboard` through two data-control devices, while
  `aurora-test-client --try-trusted` observes `screencopy=rejected`,
  `acrylic=rejected`, `data-control=hidden` and `session-lock=hidden`, and the
  compositor logs the rejected binds. The same test starts a compositor with
  `--test-app-scope` (every peer treated as sandboxed) and proves that the
  signed shell binary loses screencopy, data-control, layer-shell and the
  control/notify sockets, and that the compositor logs each refusal.
  `just acrylic` separately proves the trusted path blurs the checkerboard
  behind the panel, and `just lock` proves the lock hides window content,
  refuses capture and restores the desktop after a password.

### RemoteDesktop portal

- `org.freedesktop.impl.portal.RemoteDesktop` is exported by `aurora-portal`
  on the session bus; `aurora.portal` lists it so xdg-desktop-portal selects
  this backend under `XDG_CURRENT_DESKTOP=Aurora`. Sessions are real
  `org.freedesktop.impl.portal.Session` objects at the handle path, so the
  frontend can close them without another round trip.
- The backend advertises keyboard (1) and pointer (2). `CreateSession`,
  `SelectDevices` and `Start` follow the impl contract; `Start` returns the
  selected `devices` bitmask and `clipboard_enabled=false` (the Clipboard
  portal is not implemented yet). An empty app-id is accepted: the frontend
  passes one for unconfined callers.
- `Start` shows `aurora-picker --confirm-remote` and returns response 1
  ("cancelled") unless the user clicks Allow or presses Enter. The
  `AURORA_PORTAL_AUTO_APPROVE` bypass exists only in debug builds for tests;
  a release build always prompts.
- `NotifyKeyboardKeycode`, `NotifyPointerMotion`, `NotifyPointerButton`,
  `NotifyPointerAxis` and `NotifyPointerAxisDiscrete` are forwarded to the
  compositor's control socket as `input.*` requests. The compositor resolves
  the peer executable from `SO_PEERCRED` and accepts input only from the
  canonical `aurora-portal`; an ordinary same-user process that guesses the
  socket path is rejected (and the attempt is logged). Injected input is also
  refused while the session is locked, so remote control cannot type into the
  lock screen.
- Not implemented in v1: touch injection, absolute pointer motion (needs a
  ScreenCast stream), keysym-to-keycode translation (apps should send evdev
  keycodes) and `ConnectToEIS`.
- Verified by `just remote-desktop`: direct backend calls create a session,
  select devices, start it with the debug approval, inject keys/motion/buttons/
  scroll and close it (post-close input is ignored). The same test drives the
  **real** xdg-desktop-portal frontend in a private bus session, proves an
  ordinary client's `input.key` is refused, and clicks Allow/Deny on the
  consent card.

### Clipboard portal

- `org.freedesktop.impl.portal.Clipboard` is exported next to RemoteDesktop.
  Clipboard access is only available to RemoteDesktop sessions: the frontend
  requires the impl RemoteDesktop interface to advertise version 2, so the
  backend reports version 2 (and exposes a `ConnectToEIS` stub that returns
  `NotSupported`). `RequestClipboard` before `Start` marks the session;
  `Start` then returns `clipboard_enabled=true` only when the data-control
  bridge is actually connected.
- The bridge is a dedicated thread in `aurora-portal` with a trusted
  `zwlr_data_control_manager_v1` connection: one device owns the selection on
  behalf of the session that called `SetSelection`, the other watches the
  selection and its mime types. The portal is in the compositor's trusted
  capability list, so this is a capability the frontend cannot obtain for an
  ordinary app directly.
- `SetSelection` installs a data-control source for the session's mime list;
  an empty list releases ownership. When the compositor asks that source for
  data, the bridge creates a pipe, emits `SelectionTransfer(session, mime,
  serial)`, and keeps the write end for `SelectionWrite(serial)`. The app
  writes into the returned fd; a copier thread feeds the compositor. Stale
  transfers are dropped after 10 s, which closes the pipe.
- `SelectionRead(mime)` is only served when another client owns the selection:
  it creates a pipe, asks the current offer to receive the mime, and returns
  the read end. Reading a selection the portal itself owns is refused. Owner
  changes are emitted to every clipboard-enabled session with the mime list
  and `session_is_owner`. Closing a session releases its ownership.
- The `mime_types` option is passed through verbatim, including
  `application/vnd.portal.filetransfer`; the FileTransfer portal itself is not
  implemented, so file-transfer payloads are delivered as opaque data.
- Verified by `just clipboard-portal`: a direct RemoteDesktop session requests
  clipboard access, Start reports it enabled, `SetSelection` makes the portal
  the owner, a data-control reader triggers a transfer that the test app
  answers through `SelectionWrite`, and `SelectionRead` returns bytes installed
  by a separate data-control holder. `just remote-desktop` additionally drives
  the real frontend's `RequestClipboard` + `Start` and checks
  `clipboard_enabled`.

### ScreenCast portal

- The packaged GNOME Network Displays sender uses the logged-in desktop's
  NetworkManager and Wi-Fi Direct interface. The shell starts the fixed image
  executable as the session user, with the X11 display removed. It requests
  frames through the same consented ScreenCast portal as other clients. In
  this flow the compositor reserves trusted screencopy for `aurora-screencast`.

- `org.freedesktop.impl.portal.ScreenCast` (version 4) is exported by
  `aurora-portal` and listed in `aurora.portal`. It advertises monitor sources
  (`AvailableSourceTypes=1`) and the hidden cursor (`AvailableCursorModes=1`);
  `SelectSources` rejects requests for windows, virtual monitors, multiple
  monitors or a visible/metadata cursor.
- `Start` shows `aurora-picker --confirm-screencast` (the same card as remote
  control, with a screen-sharing message); the debug auto-approve switch is
  the only bypass and never exists in release builds. On approval the portal
  spawns the trusted `aurora-screencast` helper, reads its
  `node-id <id> size <w>x<h>` line (5 s timeout), and returns
  `streams = [(node, {position, size, source_type=1})]`. The child belongs to
  the session and is killed on `Session.Close`; a failed helper kills itself
  and returns response 2.
- `aurora-screencast` is trusted for **screencopy only**: one Wayland
  connection captures the first output through wlr-screencopy, the other side
  exports a PipeWire `Stream/Output/Video` node. It is not in the clipboard
  list, so a compromised producer cannot read the selection. Frames are
  captured into shared memory and copied into PipeWire buffers (no DMA-BUF).
- `OpenPipeWireRemote` is handled by xdg-desktop-portal: it connects to the
  session PipeWire daemon, applies read/write/execute permissions to the
  returned node, hides every other node, and passes the stolen fd to the app.
  The backend only publishes a node id; a bogus id makes the frontend's
  permission update fail rather than exposing unrelated nodes.
- Verified by `just screencast`: a private PipeWire daemon, the real frontend,
  monitor selection, Start, `pw-cli ls Node` (the `aurora-screencast` video
  node), and a valid socket fd from `OpenPipeWireRemote`; the consent card is
  clicked Allow and Deny.

## Signed policy manifests

`aurora-appd` treats `/usr/lib/aurora/policies/<id>.json` as a **signed**
system manifest (`AURORA_POLICY_DIR`/`AURORA_POLICY_PUBKEY` override the paths
in development). The signature is Ed25519 over the exact manifest bytes and
lives in `<id>.sig` as 128 hex characters; the image key is a 64-hex-character
public key at `/etc/aurora/policy.pub`.

- A valid signature lets the manifest grant `tier: system`. A missing or
  invalid signature makes appd discard the whole manifest (deny-by-default)
  and force the tier back to `user`; the downgrade is recorded as
  `tier_denied` in `aurora-appd policy` output and the launch audit.
- `~/.config/aurora/policies/<id>.json` stays user-writable and may adjust
  ordinary permissions, but it can never grant `system` tier.
- `aurora-appd sign-policy --key seed.hex --policy manifest.json
  [--out file] [--public policy.pub]` is the build/development signing tool.
  The private seed must not be shipped in the image.
- Every launch audit entry includes `policy_signature: valid|unsigned|invalid:
  …`, so a denied system tier or an ignored manifest is visible after the
  fact. `just policy-signature` covers the valid, tampered, unsigned and
  audited-launch cases.

## Flatpak applications

Flatpak apps run through `aurora-appd flatpak --id <app>`:

- appd invokes `flatpak run --die-with-parent` and does **not** nest bwrap
  around it; Flatpak's own sandbox is the filesystem boundary.
- The resolved policy is translated to Flatpak's permission flags:
  `--share=network`/`--unshare=network` and
  `--socket=wayland`/`--nosocket=wayland`.
- The process is wrapped in the same transient systemd user scope as native
  apps (`MemoryMax`, `TasksMax`, `CPUQuota`) and the launch is audited against
  `~/.var/app/<app-id>` with the policy signature state.
- The compositor never treats the app as a trusted component: layer-shell,
  input-method, virtual-keyboard, screencopy and data-control remain
  unavailable because the app executable is not one of the signed system
  binaries. `just flatpak` checks the argument translation, the absence of
  nested bwrap, the audit entry and the network-policy switch.

### First outbound request

The Aurora session enables real-time consent for third-party launches without
a configured policy. Existing user and signed policies are resolved before
the broker is considered. Native, AppImage and Flatpak launches in this mode
get a private network namespace with a TAP interface and no forwarder. The
first outbound IPv4 TCP, UDP or ICMP packet opens the permission picker. The
broker discards pending packets and starts `slirp4netns` only on approval,
with host loopback disabled. The app can retry in the same process. This
isolated forwarding path supports IPv4.

On a managed Flatpak launch the original sandbox uses that private namespace,
but `/.flatpak-info` still records that network sharing is disabled. This
keeps subsandboxes created by the host Flatpak portal offline. The unfiltered
session bus and Flatpak host commands are unavailable during the launch.
Without a working isolation setup, appd falls back to the standard offline
sandbox. The trusted picker is a separate process and only its exit status
can settle the broker.

Allow once expires at process exit. Always allow and deny write the existing
user app policy atomically without replacing another decision. Closing the
dialog leaves the launch offline without saving a policy.

### Camera requests

Aurora registers `org.freedesktop.impl.portal.Access` for camera requests.
It validates the sender as the current desktop portal frontend, uses the
frontend's application ID, and cancels the picker if the request closes.
An explicit answer is stored per application by xdg-desktop-portal, which
also owns the camera's PipeWire connection. Dismissed requests add no decision.
This is the Camera portal entry point. Raw device access granted by a Flatpak
manifest and microphone access through an audio socket are separate paths.

## Input method

The input method is a trusted component, not a third-party app. The compositor
implements the protocol side today:

- Every app can bind `zwp_text_input_manager_v3`. The compositor tracks the
  focused surface, forwards `enter`/`leave`, content type, cursor rectangle,
  surrounding text, preedit, commit and delete events, and preserves the
  text-input serial handshake.
- A trusted IME can bind `zwp_input_method_manager_v2` and
  `zwp_virtual_keyboard_manager_v1`. It receives `activate`/`deactivate`,
  grabs the keyboard, and turns key events into preedit/commit requests. The
  keyboard grab automatically receives the seat's keys until it is released
  or the IME disconnects.
- Candidate windows use `zwp_input_popup_surface_v2`, positioned at the
  text-input cursor rectangle inside the parent window's content area. They
  are composited above normal windows and below shell layer surfaces; the IME
  does not need layer-shell.
- Trust: the manager globals accept binds only from the canonical `aurora-ime`
  next to the compositor or `/usr/bin/fcitx5`; everything else gets a protocol
  error. This is the same executable-identity model as layer-shell.
- A deterministic trusted test IME (`aurora-ime`), a text-input-v3 client
  (`aurora-text-input`) and `just ime` exercise preedit, commit, keyboard
  grab, popup rendering and the negative trust case.
- Real fcitx5 is verified by `just ime-fcitx`: fcitx5 loads its pinyin engine,
  binds both trusted globals, receives injected `nihao` + Space, commits
  `你好` through text-input-v3, and creates its candidate popup through the
  input-popup path. The test skips when fcitx5 is not installed.
- If the IME disconnects, the input-method instance is destroyed, its keyboard
  grab is unset and direct keyboard input continues.
- **Supervision and engine policy (X4)**: `aurora-ime.service` (a user unit
  pulled in by `aurora-session.target`) runs `/usr/bin/aurora-appd ime`,
  which starts fcitx5 in the filesystem/network sandbox but deliberately
  *not* in an `aurora-app-*.scope`: the compositor only grants the IME
  capability outside app scopes, and an application cannot start a user unit.
  The unit restarts on failure (`MemoryMax=1G`, `TasksMax=256`).
- **Signed engines**: the sandbox binds the image's `/usr/share/fcitx5/addon`
  read-only over `$XDG_DATA_HOME/fcitx5/addon` and sets
  `XDG_DATA_DIRS=/usr/share`, so only addon code from the signed, immutable
  image can load inside the trusted IME process. Configuration and
  dictionaries stay in the writable app space. `just ime-sandbox` plants an
  addon in the app data directory and proves it is invisible, that the
  process is not in an app scope, and that the network namespace is private.
- The real integration (`just ime-fcitx`) runs fcitx5 through `aurora-appd
  ime`: pinyin still commits 你好 and the candidate popup is rendered from
  inside the sandbox.
- Reads `/usr/share/fcitx5`, fonts, xkb and locale read-only; configuration,
  user dictionaries and caches belong in its app space. No network by default;
  cloud input requires a separate, explicit grant. Third-party plugins cannot
  be installed at runtime; engines are signed system packages.
- Audit records launch/network/permission events, never key contents.

## Stability and resource limits

- Apps run in their own process tree inside a transient systemd user scope
  (`aurora-app-<id>-<pid>.scope`). The compositor reads that scope from
  `/proc/<pid>/cgroup` and uses it as the app's trusted identity for capability
  gating; Flatpak's `app-flatpak-*.scope` is treated the same way.
- cgroup v2 limits are applied before exec: `MemoryMax` and
  `MemorySwapMax=0`, `TasksMax`, `CPUQuota`. Killing or OOMing an app only
  empties its own scope; the compositor and shell are never in it.
- `AURORA_APPD_NO_CGROUP=1` bypasses the scope for environments without a
  systemd user manager (the filesystem/network sandbox still applies).
- Verified by `just sandbox`: the transient scope reports the configured
  `MemoryMax`, `TasksMax` and `CPUQuota`.
- **OOM policy (X3)**: app processes carry `oom_score_adj=500`. The score is
  inherited across fork/exec and is set by appd's exec shims — `seccomp-exec`
  for native apps (after the sandbox is set up) and `oom-exec` for Flatpak,
  whose own bwrap must keep mount/unshare. `aurora-session@.service` sets
  `-900` for the compositor before dropping to the session user, so
  application memory pressure kills an app, not the session. (`OOMScoreAdjust`
  is not a scope property on systemd 255, which is why the shims exist.)
- **Seccomp tightening (X3)**: `io_uring_setup`, `io_uring_enter`,
  `io_uring_register` and `userfaultfd` join the deny-list with `EPERM`. Apps
  that probe io_uring fall back to epoll/threads. `just sandbox` proves the
  syscalls return EPERM and that the sandboxed process reports
  `oom_score_adj=500`.
- The remaining app-facing globals (compositor, shm, seat, xdg-shell,
  data-device, output) are not trusted capabilities: every app needs them to
  run. The cgroup identity filter applies to every global that is
  capability-shaped — layer-shell, data-control, screencopy, acrylic,
  session-lock, input-method, virtual-keyboard — and to the shell, notify and
  control sockets.

## Updates

- `org.aurora.Update1` is the only update interface:
  `GetStatus/Check/Download/Stage/Apply/ApplyApps/ApplyApp/GetAppUpdate/Rollback/Cancel`, with
  `StateChanged`/`Progress` signals. It runs on the system bus; only root may
  own the name (`resources/dbus/org.aurora.Update1.conf`).
- Read-only queries are open. Every mutating call checks polkit
  `org.aurora.update.apply` (`resources/polkit/org.aurora.update.policy`,
  `auth_admin_keep`) for the caller's PID and start-time and returns
  `AccessDenied` before running anything when authorization fails. A release
  build has no bypass; the `AURORA_UPDATE_ALLOW_DEV` escape hatch exists only
  in debug builds for the test harness.
- One operation at a time. `Download` runs `bootc upgrade` in the background,
  streams progress, persists state to `/var/lib/aurora/update-status.json`
  (0600, atomic rename) and ends in `staged`; `Apply` requires that state and
  reboots; `Rollback` runs `bootc rollback` and reboots; `Cancel` kills the
  child and returns to idle. Nothing is staged or rebooted by an unauthorized
  call.
- OS updates use bootc + cosign in the image: verify signature and digest,
  stage, reboot into the new deployment, roll back on failure. No partial
  updates.
- Official images pin the update reference in `/usr/share/aurora/update-ref`.
  The service checks that bootc follows that registry reference and requires a
  cosign signature for its channel (`latest` or `beta`). It verifies the staged
  digest before allowing bootc to activate it, since the tag may move during
  download. The image masks the upstream automatic bootc update timer so that
  normal system updates go through the Aurora service.
- Flatpak application/runtime updates are orchestrated by the same service.
  `Check` counts pending refs with `flatpak remote-ls --updates` for the
  system installation and the session user's installation; failures are
  reported in `flatpak_message` and never mask the OS state. `ApplyApps`
  (same polkit action) runs `flatpak update -y --noninteractive` in a worker:
  as root it updates the system installation directly and the per-user
  installation through `runuser -u <user> -- env HOME=... XDG_RUNTIME_DIR=...
  flatpak --user ...`; a development instance updates only its own user
  installation. Application updates never reboot. `Cancel` kills the current
  child. The session user comes from `AURORA_UPDATE_USER` in tests, otherwise
  logind's `ListSessions` (seat-preferred). The systemd unit keeps
  `ProtectHome=read-only` and grants `ReadWritePaths=/home` only because the
  `runuser` step writes the user's Flatpak store and cache inside the
  service's mount namespace. Verification runs with
  `HOME=/var/cache/aurora` (`CacheDirectory=aurora`) because cosign creates
  its `.sigstore` trusted-root cache under `$HOME` even for a key-based verify.
- The Store uses `ApplyApp` for a single validated application ref and an
  explicit installation scope. The same polkit action and operation gate
  apply. The user scope is resolved from the caller's D-Bus uid. Its
  `GetAppUpdate` result is scoped to that uid and separate from the OS staging
  state. The Store's batch action submits the displayed application refs in
  sequence. Each Flatpak transaction can resolve its own dependencies.
- **(planned)** The bootc `upgrade --check` exit-code contract still needs
  validation against the pinned bootc version on real hardware.

## Non-goals for v1

- Protection against a compromised GPU driver or kernel.
- Hiding the fact that an input method can observe keystrokes: that is its
  function, which is why only signed system components may hold the capability.
- A full X11 session; XWayland compatibility only.
- Network isolation from a malicious local root.

## Test matrix (current)

| Test | Asserts |
|---|---|
| `just sandbox` | app-space writes succeed; `/usr`, `/etc`, `/var`, `/` writes fail; host home and marker invisible; no session bus by default; only `lo`; `unshare` denied by seccomp; policy file override; filtered portal bus; cgroup limits applied; audit entry; path-traversal id rejected |
| `just sandbox-gui` | a Wayland client copied into its app space connects through the single bound socket, maps and renders |
| `just layer-trust` | renamed shell binary cannot create a layer surface; it is never rendered |
| `just settings-permissions` | the Permissions tab renders real app spaces, network grants, memory limits and recent audit entries |
| `just settings-policy` | clicking an app's network switch writes the policy file (0600) and appends a policy audit event |
| `just portal` | the D-Bus Notification portal backend forwards a real `AddNotification` call into a shell toast, and the Screenshot backend produces a 1280x800 PNG through the compositor control socket |
| `just picker` | the native picker lists a directory, accepts a click and writes the chosen path |
| `just remote-desktop` | a RemoteDesktop session is created through the backend and through the real xdg-desktop-portal frontend; devices start as keyboard+pointer; injected keys/motion/buttons/scroll reach the compositor; an ordinary client's `input.key` is refused by the portal-only control gate; the consent card allows and denies; the frontend's `RequestClipboard` makes Start report `clipboard_enabled` |
| `just clipboard-portal` | a RemoteDesktop session owns the selection through the Clipboard backend; a data-control reader triggers `SelectionTransfer`, the test app answers through `SelectionWrite` and receives the payload; `SelectionRead` returns a selection installed by a separate data-control holder |
| `just screencast` | the real frontend creates a monitor ScreenCast session, Start launches the trusted producer, the returned node appears in PipeWire as a video source, `OpenPipeWireRemote` returns a socket fd, and the consent card allows/denies |
| `just portal-file` | D-Bus `FileChooser.OpenFile` spawns the picker, a click selects a file, the backend copies it into the app space, returns `/app/home/portal/…`, mirrors app writes back to the original and refuses symlinked copies |
| `just portal-fuse` | the portal mounts a real FUSE filesystem; a sandbox only sees its own app directory; a 5 GiB sparse original is read at a far offset without copying; writes through the portal land in the original; the portal holds the original fd; the document is closed after the app exits; SIGTERM unmounts and removes the readiness marker |
| `just save-file` | SaveFile picker creates a host file; the sandbox writes through `/app/home/portal`; the host receives the bytes; no copy exists in the app space; the document is auto-closed when appd exits |
| `just doc-lifecycle` | `RevokeDocument` removes a live document while the app is still running, the app observes the FUSE path disappear, and the app table is cleaned after exit |
| `just ime` | text-input-v3 receives preedit/commit from a trusted test IME; the IME keyboard grab receives injected keys; the candidate popup is composited; a renamed IME binary is rejected and cannot bind the manager |
| `just ime-fcitx` | real fcitx5 + pinyin commits `你好` through text-input-v3 and creates a candidate popup via input-popup-surface (skipped when fcitx5 is absent) |
| `just lock` | `Super+L`-equivalent request reaches the trusted lock client; the locked frame contains no window pixels and does show the lock UI; the compositor confirms only after a cleared frame; a debug password unlocks through the real lock client and the desktop returns; an ordinary client cannot see `ext-session-lock-v1` |
| `just term` / `just term-input` | first-party terminal runs on a real PTY and receives synthetic compositor input |
| `just capability-gate` | the shell may bind screencopy/data-control and use them; an untrusted client sees them hidden or rejected, including `ext-session-lock-v1` |
| `just verify` | all of the above plus compositor, shell, settings, overview and golden-image scenes |
