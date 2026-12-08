# ADR-0001: Aurora desktop stack

- Status: accepted (M0)
- Date: 2026-12-02

## Context

Aurora is a new Linux desktop distribution. The differentiators are animation
quality, typography and a strict application permission model. The stack must
be commercially licensable, memory-safe where it matters most, and give us
control over every frame and every glyph.

## Decisions

### Compositor: Rust + Smithay + EGL/GLES

- Smithay is MIT, actively maintained, and provides DRM/winit backends plus the
  modern protocol set we need (xdg-shell, layer-shell, session-lock,
  fractional-scale, text-input/input-method, presentation, image-copy-capture,
  security-context, commit-timing/fifo).
- Rust removes a class of memory-safety bugs from the most privileged user
  process in the session. That is a product feature: an application must not be
  able to crash the desktop.
- GLES 3.0 is the widest-supported GPU baseline (Intel/AMD/NVIDIA, virtio-gpu,
  llvmpipe for CI). Custom shaders cover rounded corners, shadows, dual-Kawase
  blur, Mica/Acrylic and damage tracking.
- The nested winit backend is for development under WSLg; the DRM backend is
  the production path.

### UI: iced + wgpu, with a shared design-system crate

- iced is MIT, renders through wgpu (Vulkan/Metal/DX12) with a tiny-skia
  software fallback, and already uses cosmic-text for shaping/rasterization.
- Core apps (settings, files, terminal) use iced. The shell's per-frame
  surfaces (panel, launcher, notifications) use the same design tokens, with
  custom shader widgets where a stock widget is not enough.
- The compositor never embeds app UI; shell and apps are separate processes.

### Text: cosmic-text/HarfRust + swash, optional FreeType path

- cosmic-text uses HarfRust for shaping, does bidi/line breaking/fallback and
  exposes per-glyph rasterization through swash.
- Typography quality is a product requirement, so the rasterizer is a pluggable
  detail: a FreeType LCD/stem-darkening path is evaluated for 1x displays.
- Fonts: Inter (Latin UI), Noto Sans CJK SC (Chinese), JetBrains Mono (code),
  Noto Color Emoji. All OFL; no Segoe UI / SF Pro redistribution.
- Golden-image tests run on the CPU renderer for determinism.

### Sandbox: Flatpak/bubblewrap + Aurora policy layer

- Reusing the proven bubblewrap/portal runtime avoids reimplementing namespace
  and compatibility plumbing, while Aurora owns the default-deny policy,
  permission UI, audit log and trust tiers.
- Trust tiers: core services, signed system components (IME, virtual keyboard),
  first-party apps, third-party apps. High-risk capabilities (`input-method`,
  `layer-shell`, `screencopy`, `data-control`, `virtual-keyboard`) are only
  grantable to signed system components.
- Apps write only to their app space; `/usr`, `/etc`, `/boot` stay read-only;
  file access goes through portals; network is off by default.
- The only component allowed to write system state is `aurora-updated`, which
  runs as root and is called through a polkit-gated D-Bus interface.

### Update: bootc + cosign

- The OS is an OCI image; bootc provides transactional updates, staged reboots
  and rollback. Images are signed and verified before staging.
- `aurora-updated` exposes one D-Bus interface for OS and app updates; mutating
  calls from unprivileged callers are denied by bus policy and polkit.

### Input method: fcitx5 as a trusted system component

- fcitx5 (LGPL) provides mature Chinese/English engines. It runs in a dedicated
  bwrap profile with read-only system runtime, its own app space, a dedicated
  Wayland socket exposing input-method/popup globals, a filtered D-Bus proxy
  and no network by default.
- It is signed and image-baked; runtime plugin installation is disabled because
  an IME can observe keystrokes and must be treated as high-trust.

## Consequences

- More protocol work than forking an existing compositor, but full control over
  animation, typography and security policy.
- iced's layer-shell integration needs a spike in M3; fallback is a small
  sctk + wgpu presentation layer for the shell.
- Real-GPU/DRM validation requires a Linux VM or bare metal; WSLg is only a
  development display.