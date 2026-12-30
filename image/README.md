# Building the Aurora image

Aurora ships as an OCI image that [bootc](https://bootc.dev) installs and
updates transactionally. `/usr` is the image; `/etc` and `/var` hold state.

## What is in the image

`image/install-aurora.sh` is the single source of truth for the layout, and
`image/install-aurora.sh --list` prints it. Everything is installed into
standard locations so systemd, D-Bus and polkit find it without extra
configuration:

| Path | Contents |
|---|---|
| `/usr/bin/aurora-*` | compositor, shell, settings, files, terminal, lock, notify, IME, picker, portal, appd, update CLI + service |
| `/usr/bin/aurora-session` | starts the compositor, user services and first-run wizard after PAM authentication |
| `/usr/bin/aurora-greeter` | starts the login screen under the Fedora greetd account |
| `/usr/lib/systemd/system/aurora-login@.service` | greetd template for tty1 through tty5 |
| `/usr/lib/systemd/user/aurora-shell.service` | desktop shell in the authenticated user's systemd manager |
| `/usr/lib/systemd/system/aurora-session@.service` | legacy session template used by existing installations |
| `/etc/pam.d/aurora` | registers the legacy session and live installer with logind |
| `/usr/lib/systemd/system/aurora-updated.service` | the only root-owned writer of system state |
| `/usr/share/dbus-1/system.d/org.aurora.Update1.conf` | system-bus ownership and call policy |
| `/usr/share/polkit-1/actions/org.aurora.update.policy` | `org.aurora.update.apply` |
| `/usr/share/polkit-1/actions/org.aurora.accounts.policy` | per-operation local account authorization for Update1 |
| `/usr/share/xdg-desktop-portal/portals/aurora.portal` | portal backend registration |
| `/usr/share/aurora/cosign.pub` | pinned release key used to verify updates |

`install-to-disk` creates the initial account, enables `aurora-login@tty1.service`
and masks the installer in the installed system. Logind starts additional greeters
on demand on tty2 through tty5. tty6 remains available for text recovery. The
compositor and shell run as the authenticated user with an owner-only runtime
directory. Systems updated from older installations retain their existing
`aurora-session@<account>.service` startup.

`build-iso.sh` currently uses bootc-image-builder's `--type iso`, which is a
Fedora **Anaconda installer** (Anaconda in `images/install.img`, the Aurora
image as the `/container` payload). It is not a live root running Aurora's
`aurora-installer`. The real live medium is built by
`scripts/build-live-iso.sh`: the image rootfs becomes `LiveOS/squashfs.img`,
`aurora-installer.service` is enabled for `graphical.target`, and the
unpacked OCI layout at `/var/lib/aurora-oci` is the `bootc install` source.

## Build

```bash
just image                                  # build the OCI image (podman/buildah)
just image-runtime                          # check Fedora libraries and login packages in local Podman storage
just image-lock                             # test two temporary users against the image's login PAM service
sudo ./scripts/build-live-iso.sh            # true live installer ISO, out/iso/aurora-live.iso
sudo ./scripts/build-iso.sh                 # Anaconda installer ISO, out/iso/install.iso
```

Set `AURORA_IMAGE` to the local tag used for the build when running these
checks. The lock test runs the shipped compositor headlessly inside a disposable,
network-isolated container. It exercises the desktop unlock path. Boot-time
greetd authentication, logind seat changes and GPU handoff need a booted guest.

`scripts/build-image.sh` builds the workspace in release mode, strips the
binaries into `image/aurora/`, and hands `image/Containerfile` to the container
builder. Set `AURORA_IMAGE` to change the tag. Both ISO scripts need root:
`build-iso.sh` mounts loop devices and reads the rootful
`/var/lib/containers/storage`; `build-live-iso.sh` exports the rootfs, runs
dracut in a chroot and assembles a GRUB ISO. A rootless image must be loaded
into rootful storage first (`podman save` + `sudo podman load`).

`AURORA_SKIP_FLATPAK_REPO=1` omits default Flatpak preinstallation in local
test builds, including the boot-time download. To install the defaults on a
test system later, connect to the network and run
`sudo /usr/bin/aurora-flatpak-preinstall`.

After a build, `scripts/clean-build.sh` removes the Cargo target, the live
rootfs, the OCI tarballs and the build images (it keeps `out/iso` unless
`--iso` is given). On Windows, `scripts/compact-wsl-vhdx.ps1` marks the WSL
VHDX sparse so the freed space returns to C:.

Without a container runtime you can still verify the layout:

```bash
just image-layout     # builds nothing new; runs install-aurora.sh into a temp root
```

That test checks the manifest, runs the real install script against the
host-built binaries, and asserts the resulting tree (permissions, unit wiring,
Containerfile references, missing-binary failure).

## NVIDIA image variants

| `AURORA_IMAGE_VARIANT` | Graphics stack | Stable channel | Beta channel |
| --- | --- | --- | --- |
| `generic` (default) | Fedora kernel graphics drivers and Mesa, including Nouveau | `latest` | `beta` |
| `nvidia-580` | NVIDIA R580 proprietary driver packaged by RPM Fusion for Pascal GeForce GTX 10 series | `latest-nvidia-580` | `beta-nvidia-580` |
| `nvidia-open` | NVIDIA Fedora `nvidia-open` packages for Turing and newer GPUs, including GTX 16 and RTX 20 series | `latest-nvidia-open` | `beta-nvidia-open` |

Build a local image with the same variant selector used by the release workflow.

```bash
AURORA_IMAGE_VARIANT=nvidia-580 AURORA_IMAGE=localhost/aurora:nvidia-580 just image
```

For a signed ISO, use the variant selector with `scripts/release.sh --push --iso --channel latest` or `--channel beta`. The ISO installs the corresponding update reference and the updater requires the matching channel signature on every deployment. Keep the last known-good image on that channel until the replacement passes validation. Use separate `AURORA_ISO_DIR` paths for local builds to retain multiple ISOs.

The NVIDIA image builds the kernel modules against the exact Fedora kernel it ships. If the base kernel's headers have rotated out, the build replaces the kernel and headers together. The Live ISO and installed deployment both carry the modules in their initramfs and load NVIDIA DRM early. Verify startup, update and boot-menu rollback on supported GPU hardware for each NVIDIA variant. To recover from a black screen after an update, press Esc at startup to open GRUB and select the previous deployment. The NVIDIA modules have no key enrolled for Secure Boot. Test these images with Secure Boot disabled.

## VirtualBox image (Guest Additions baked in)

`AURORA_IMAGE_VARIANT=virtualbox` adds `virtualbox-guest-additions` from RPM Fusion free (enabled only during the build; the key comes from Fedora's `distribution-gpg-keys`) and enables `vboxservice.service`. The kernel modules `vboxguest`, `vboxsf` and `vboxvideo` come with the Fedora kernel, and the build fails if they or `VBoxService`/`VBoxClient` are missing. Update channels are `latest-virtualbox` and `beta-virtualbox`, so an in-VM `bootc upgrade` keeps the additions.

```bash
AURORA_IMAGE_VARIANT=virtualbox AURORA_IMAGE=localhost/aurora:virtualbox just image
# load it into rootful storage if it was built rootless, then:
sudo -E AURORA_IMAGE=localhost/aurora:virtualbox just virtualbox
```

`scripts/build-virtualbox.sh` runs bootc-image-builder `--type vmdk` into `out/virtualbox/aurora-virtualbox.vmdk` (a stream-optimized disk that VirtualBox opens read-only, so import the OVA, or first run `VBoxManage clonemedium disk in.vmdk out.vdi --format VDI`) and creates the login account (`AURORA_VBOX_USER`, default `aurora`; a random password is written to `out/virtualbox/credentials.txt` unless `AURORA_VBOX_PASSWORD` is set). If `VBoxManage` is on `PATH` (or `AURORA_VBOXMANAGE` points to it, e.g. `VBoxManage.exe` under WSL) it also exports `aurora-virtualbox.ova` with 4 vCPUs, 6 GiB, EFI, VMSVGA, NAT, and bidirectional clipboard and drag-and-drop. The graphics controller must stay VMSVGA.

bootc-image-builder never runs `install-to-disk`, so the `virtualbox` variant enables `aurora-login@tty1.service` and the `autovt@tty2`–`tty5` greeters in the image itself (and masks `aurora-installer.service`). The clipboard bridge is the session's `aurora-vboxclient.service` user unit, which runs `VBoxClient --clipboard` outside any app space; the compositor lets `/usr/bin/VBoxClient` bind data-control (see `docs/security-model.md`), and the package's X11 autostart entry gets `NotShowIn=Aurora;`. The generic image leaves them off because the live ISO's tty1 belongs to the installer.

**GitHub release.** List `"virtualbox"` in `variants` of `releases/<tag>.json`. The release workflow then builds that variant with `release.sh --vbox`, installs VBoxManage on the runner, and pushes the OVA to the ISO repository as `<tag>-virtualbox` (artifact type `application/vnd.aurora.install.ova.v1`, media type `application/x-virtualbox-ova`). It is verified and listed in `SHA256SUMS.txt` like the ISOs. The published appliance uses the fixed account `aurora` / `aurora`, which the release notes tell users to change at once. Not yet verified on a VirtualBox host: Wayland clipboard/drag-and-drop and automatic resize with the Aurora compositor.

### VirtualBox performance samples

Keep the controller on VMSVGA. The exported VM starts with 3D acceleration
enabled, 256 MiB of video memory and HDA playback enabled. Recording is disabled.
For a fresh import, check that tty1 shows the greeter and Ctrl+Alt+F6 reaches
text login. Resize the host window at the greeter and again after login.
With guest auto-resize enabled, the desktop should follow within one second
after the last change. Check fullscreen transitions and the ribbon, Dock and
maximized window bounds. The compositor waits for 150 ms of quiet before
probing the preferred mode. A saved resolution or `--drm-mode` pins the size.
Changing only the output scale keeps automatic sizing enabled.

Beta builds (`aurora-common/development-image`) display a click-through
performance OSD in the bottom left of the primary display, including over
fullscreen clients and the lock screen. It refreshes once a second. CPU is
system-wide across all guest CPUs. RAM is used/total GiB, with used computed
as MemTotal minus MemAvailable. FPS counts compositor scene draws. It can
reach zero on a static desktop. The GPU percentage appears only when the
selected DRM device exposes a valid busy counter or a matching NVIDIA query
succeeds. Its absence says nothing about whether VirtualBox 3D is enabled.
The stable channel leaves the OSD and its samplers off.

From a terminal in the unlocked guest, collect the guest configuration and
two samples. Leave the desktop idle for the first run and drag a window
continuously during the second. Repeat with the same window and output size.

```sh
rpm -q virtualbox-guest-additions
systemctl is-active vboxservice.service vboxclient.service
systemctl --user is-active aurora-vboxclient.service
wpctl status
aurora-comp --perf-sample-ms 10000 > idle.json
aurora-comp --perf-sample-ms 10000 > drag.json
```

The command connects to the session's control socket. It accepts one sample
at a time, lasting 100–60000 ms. It does not request a redraw. Check that
`backend` is `drm` and `layout_changed` is false. Compare `outputs` and
`renderer` across runs. An idle sample can legitimately contain zero frames.

- `render_ms` measures elapsed time in the composite and submit path. GPU
  work may finish later. `frame_ms` measures intervals between actual render
  starts, including idle gaps. Neither metric measures presentation latency.
- `cpu_percent` covers the compositor process, with 100% equal to one CPU.
  `rss_kb` is current resident memory and `peak_rss_kb` is the process lifetime peak.
- On beta images, OSD-only redraws are excluded from FPS and frame timing
  samples. CPU measurements still include the cost of updating the OSD.
  Compare runs using the same build.

For the 3D comparison use 256 MiB of video memory in **both** runs and vary
only 3D acceleration with the VM powered off. Record the host GPU and driver,
VirtualBox version, guest package version and actual renderer. If both runs
show llvmpipe, the comparison did not exercise accelerated rendering.
Check bidirectional clipboard transfers with multiline Chinese and English
text. For video stalls, compare muted and audible playback of the same clip
and watch the ERR column in `pw-top` alongside a sample.

## Signing

The image is signed with cosign; `aurora-updated` verifies it against the
pinned key before staging anything. The image ships the pinned cosign release
binary (`ARG COSIGN_VERSION` in the Containerfile) so verification does not
depend on the host.

Create the release key pair once, outside the repository, and commit only the
public key:

```bash
mkdir -p ~/.config/aurora-release && chmod 700 ~/.config/aurora-release
(COSIGN_PASSWORD="$(openssl rand -base64 32 | tr -d '\n')" \
    cosign generate-key-pair --output-key-prefix ~/.config/aurora-release/cosign)
cp ~/.config/aurora-release/cosign.pub image/cosign.pub
```

Keep `cosign.key` and the password file private (0600, never committed). The
image embeds `image/cosign.pub` at `/usr/share/aurora/cosign.pub`; an empty
placeholder builds and boots but refuses updates, because an unsigned build
must not be able to update itself from an equally unsigned source.

Sign and verify by digest (the registry stores the signature next to it):

```bash
IMAGE=ghcr.io/whitecostume/aurora:1
podman push "$IMAGE"
cosign sign --key ~/.config/aurora-release/cosign.key \
    --yes "$(skopeo inspect --format '{{.Name}}@{{.Digest}}' "docker://$IMAGE")"
cosign verify --key image/cosign.pub "$IMAGE"
```

`bootc upgrade` follows the image reference the system was installed from.
`aurora-updated` reads the booted deployment's ostree origin
(`/ostree/deploy/<stateroot>/deploy/<checksum>.0.origin`,
`container-image-reference=`) and runs `cosign verify` on that reference, so
a mirror or a local registry is verified against the image bootc will
actually download. `bootc status --json` is only a fallback: on an
OCI-installed deployment its `image` field can report a synthetic
`ghcr.io/<machine-id>/...` reference. The environment overrides are
`AURORA_IMAGE_REF` (test/mirror), `AURORA_COSIGN_KEY`, `AURORA_COSIGN`, and
`AURORA_COSIGN_INSECURE` (test-only: adds `--allow-http-registry
--allow-insecure-registry` for a plain-HTTP local registry).

### Parallel system downloads (experimental)

Settings submits one system update at a time. On a standard OSTree install,
bootc 1.17.6 fetches missing layers in sequence. Administrators can opt a
signed release into [bootc unified storage](https://github.com/bootc-dev/bootc/blob/v1.17.6/docs/src/bootc-experimental-unified-storage.7.md).
Podman can then fetch several different layers at once. Podman controls the
limit. A single large layer still uses one download stream.

Try this on a test installation with room for an extra copy of the image.
The first pull can fetch the entire image even if OSTree already has most
of it. Import into OSTree also takes time. Wait for any active update to
finish before restarting the service.

```bash
sudo install -D -m 0644 /dev/stdin /etc/systemd/system/aurora-updated.service.d/parallel.conf <<'EOF'
[Service]
Environment=AURORA_UPDATE_PARALLEL=1
EOF
sudo systemctl daemon-reload
sudo systemctl restart aurora-updated
```

The next **Download** verifies the installed channel and its signature. If
the reference is missing from bootc's own store, the service seeds it with
`bootc image cmd pull`. A failed pull stops the update. On both a cache hit
and a fresh pull, `bootc upgrade --download-only` checks the registry again.
The service verifies the staged digest before it allows activation.

Removing the drop-in and reloading and restarting the service stops Aurora
from seeding new references. **The storage choice persists for cached
images.** bootc detects them automatically on subsequent upgrades. Cancellation
can also leave cached layers. This setting has no effect on Flatpak updates.

### Space after an OS update

OSTree normally keeps the new deployment and its immediate predecessor.
Explicit pins and deployments of other systems survive. On the first boot
of a matching staged version, the system updater records the booted and
rollback checksums in `/var/lib/aurora/update-cleanup.pending`. After
`multi-user.target` is active it rechecks both slots under the update lock
and runs `bootc internals cleanup` to collect unreferenced layers. This is
an internal interface. Revalidate it and the status JSON when changing
the bootc 1.17.6 image pin.

Inspect `sudo bootc status --json` and
`journalctl -b -u aurora-updated -g post-update` after upgrading twice.
Check that the previous boot is the rollback, no unpinned older deployment
of the same system remains, and the journal reports available bytes before
and after collection. Shared layers can mean no measurable change. A failed
collection leaves the marker for the next service start. The updater never
removes a deployment by index or prunes user container storage.

Run `just update-release` for the signed-channel flow with test backends
and `just update-parallel` for a local Podman transfer test. Verify the
complete upgrade on a booted test installation before rollout.

### Testing against a local registry

A VM can update from the host's registry at `10.0.2.2:5000` (VirtualBox NAT)
without publishing anything. The installed system needs two local `/etc`
changes, both preserved across upgrades:

```bash
sudo install -D /dev/stdin /etc/containers/registries.conf.d/local.conf <<'EOF'
[[registry]]
location = "10.0.2.2:5000"
insecure = true
EOF
sudo install -D /dev/stdin /etc/systemd/system/aurora-updated.service.d/local.conf <<'EOF'
[Service]
Environment=AURORA_COSIGN_INSECURE=1
EOF
sudo systemctl daemon-reload && sudo systemctl restart aurora-updated
```

Then `sudo aurora-update check`, `sudo aurora-update download`, and
`sudo aurora-update apply`. To exercise rollback, boot the new deployment,
verify it, then `sudo aurora-update rollback`. The service runs cosign with
`HOME=/var/cache/aurora` because its unit mounts `/root` read-only and would
otherwise block cosign's `.sigstore` trusted-root cache.
