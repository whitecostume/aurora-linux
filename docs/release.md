# Releasing Aurora

A release is three artifacts that must agree: a bootc image in a registry, a
cosign signature over that image's **manifest digest**, and a live
installation ISO built from the same digest. `scripts/release.sh` is the entry
point; `docs/status.md` records each acceptance run. A Chinese operations
guide (key recovery, build, publish, ISO) is [release-zh.md](release-zh.md).

## Prerequisites

- `podman` (or `buildah`) and `skopeo`, `cosign`, `python3`.
- The live ISO also needs root plus `grub-mkrescue`, `xorriso`, `mksquashfs`,
  `mtools` and `dosfstools`; `scripts/build-live-iso.sh` checks them.
- `podman login ghcr.io` with a token that can push to
  `ghcr.io/whitecostume/aurora`.
- The cosign private key **outside the repository**: the default is
  `~/.config/aurora-release/cosign.key` with a `password` file next to it
  (mode 0600). `image/cosign.pub` is the public key clients verify against and
  is committed.
- The **content-trust seed** (32 bytes, hex) at
  `~/.config/aurora-release/trust.seed` (mode 0600), also outside the
  repository. `scripts/build-image.sh` signs the five trusted components with
  it; without the seed the build warns and ships no manifests, which the
  compositor treats as "path and scope only". A release image must ship them,
  so treat a missing seed as a build failure even though the build succeeds.
- Network access to the base image (`quay.io/fedora/fedora-bootc:44`) and the
  Fedora package repositories.

## Registry credentials

`ghcr.io` authenticates with a GitHub personal access token, never with the
account password (2FA accounts included):

1. GitHub -> Settings -> Developer settings -> Personal access tokens
   (classic) -> Generate new token, scope `write:packages`. Add
   `delete:packages` only if you also want to remove published versions. A
   fine-grained token needs "Packages: read and write"; when organisation
   policy restricts fine-grained tokens, classic is the reliable choice.
2. Log in from the build host (the token is only echoed to the registry):

   ```bash
   podman login ghcr.io -u <github-user>
   # or non-interactively: echo "$TOKEN" | podman login ghcr.io -u <user> --password-stdin
   ```

   Credentials land in `~/.config/containers/auth.json` (mode 0600, outside
   the repository). A token without `write:packages` fails the push with
   `denied: permission_denied`.
3. The first push creates the package, private by default. Link it to the
   repository and change visibility in the package settings: a public package
   is readable without a token, a private one needs `read:packages`.

Verified with cosign v3.1.6 against a local htpasswd registry: an anonymous
push is refused, and after `podman login` both `podman push` and `cosign sign`
authenticate from `containers/auth.json` alone. One login therefore covers the
whole release script.

## Key handling

- Never commit the private key or its password. Only the public key is in the
  repository; `.gitignore` covers `image/cosign.key*`.
- Replace `image/cosign.pub` in the same commit that ships the first image
  signed by the new key, so the running image always verifies with the key it
  was built against (`aurora-updated` reads `/usr/share/aurora/cosign.pub`).
- Rotation: generate a new pair, publish the new image signed by it, and keep
  the old public key available for verifying older images (`cosign verify`
  accepts repeated `--key` flags). Old images stay installable but will only
  upgrade to images signed by the key baked into them.

## Build network

The image build installs the desktop stack from Fedora's repositories, and
dnf's metalink normally picks a mirror close to the build host. When that pick
is slow, pin one explicitly:

```bash
AURORA_DNF_MIRROR=https://mirrors.aliyun.com ./scripts/build-image.sh
```

`scripts/release.sh` forwards `AURORA_DNF_MIRROR` to the build. A rehearsal
here measured 5-20 KiB/s per package on the mirror metalink chose (185 ms
away) while other mirrors served the same metadata at 9-12 MiB/s; the pinned
build spent 5 s on `makecache`. Packages are GPG-checked either way, and an
empty default keeps Fedora's metalink. The pinned copies live in a build-only
reposdir (`/etc/aurora-build-repos`, removed after the install), so the image
still ships Fedora's own repository configuration.

## Steps

Build a developer image with `just image --development=true`. The launcher
adds **Open in Developer Mode**, which opens an Aurora Terminal window with
the launched application's stdout and stderr. The window stays open after
the application exits. Use `just image --development=false` for a regular
build. The release script sets this option to false explicitly and checks the
`org.aurora.development=false` image label before pushing, including when
using `--no-build`.

1. Build, push, sign and verify in one step:

   ```bash
   AURORA_RELEASE_IMAGE=ghcr.io/whitecostume/aurora:v1 \
       ./scripts/release.sh --push --record out/release
   ```

   The script builds the workspace and the image (`scripts/build-image.sh`),
   pushes it, resolves the manifest digest, signs that digest and verifies it
   with `image/cosign.pub`. It prints and records the digest. Add
   `--no-build` to publish the image already in local storage instead: pushing
   the same manifest keeps its digest, so a rehearsed image and an ISO built
   from it stay valid.
2. Pin the digest in the release notes. A tag can be moved; a digest cannot.
3. Check that the image carries its own trust data (X2), from inside the
   image or on a booted system:

   ```bash
   podman run --rm IMAGE@sha256:... \
       aurora-appd verify-trust --public-key /etc/aurora/trust.pub \
       --name aurora-shell --binary /usr/bin/aurora-shell \
       --manifest /usr/lib/aurora/trust/aurora-shell.trust
   ```

   Repeat for `aurora-portal`, `aurora-screencast`, `aurora-lock` and
   `aurora-ime`; each must print `trust ok`.
4. Rebuild the live ISO from the same image (needs root and rootful podman
   storage; the script copies the image over):

   ```bash
   AURORA_RELEASE_IMAGE=ghcr.io/whitecostume/aurora:v1 \
       ./scripts/release.sh --push --iso --record out/release
   ```

   This always rebuilds the ISO after the final image change (S18): an ISO
   built before the last image change ships a different updater/installer.
5. Acceptance: install from the ISO on an EFI and a BIOS VM, then exercise
   `aurora-update check`, `download`, `apply` and `rollback` against the
   published tag. `docs/status.md` has the exact acceptance record from the
   previous run and the environment limits (the local HTTP registry needs
   `AURORA_COSIGN_INSECURE` plus a `registries.conf.d` entry; a release
   registry uses HTTPS and neither).

## Local rehearsal

The same script against the local HTTP registry:

```bash
AURORA_RELEASE_IMAGE=localhost:5000/aurora:rehearsal \
    ./scripts/release.sh --push --insecure --iso --record out/release
```

`--insecure` passes `--tls-verify=false` to podman/skopeo and
`--allow-http-registry --allow-insecure-registry` to cosign. The resulting
signature only verifies with those flags, which is why a guest consuming the
local registry needs `AURORA_COSIGN_INSECURE`. A direct `podman run` against
the same registry needs `--tls-verify=false` too.

## CI

`.github/workflows/ci.yml` builds and tests public source. The private
`linux_public` workflow builds the pinned commit, signs the bootc image and
publishes the full Live ISO as an OCI artifact at
`ghcr.io/whitecostume/aurora-iso`. The public GitHub Release carries the
release notes, artifact digest and `SHA256SUMS.txt`. Users can download and
verify the ISO using the instructions on that release page.

## Do not

- Sign a tag after pushing a different image: the digest must be the one that
  is actually in the registry.
- Publish an image built without the trust seed: the release image must ship
  `/etc/aurora/trust.pub` and the five `.trust` manifests (X2), so a build that
  logged `no trust seed` is not releasable even though it succeeded.
- Reuse an acceptance ISO from before the final image (S18).
- Commit `image/cosign.key`, the password, or `out/release/` records that
  contain private paths.
