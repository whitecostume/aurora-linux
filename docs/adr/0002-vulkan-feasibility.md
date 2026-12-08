# ADR-0002: Vulkan rendering backend — feasibility decision (P5)

- Status: **rejected for 1.0**, revisited when a driver-level blocker clears
- Date: 2026-12-04
- Decision owner: P5 spike (plan §2 P5, item N18)

## Question

The plan asks whether Smithay 0.7 + `ash` can render the desktop with Vulkan
and scan out straight from GPU buffers, and what it would cost to abstract
`GlesRenderer` behind the `Renderer` trait. It explicitly does **not** commit
to a 4–8 week implementation.

## Answer

**Not now.** Three findings, in order of weight:

1. **The trait surface is ready; the drivers are not.** Smithay 0.7 exposes an
   unsealed `Renderer` / `RendererSuper` trait pair (associated types for
   texture, framebuffer and frame), so a third-party Vulkan renderer is
   *architecturally* possible. But a Vulkan renderer only wins if it can hand
   KMS a tiled dma-buf directly. That needs
   `VK_EXT_image_drm_format_modifier` on the device. The development host's
   Vulkan device (Mesa lavapipe) does **not** have it, and also lacks
   `VK_KHR_external_semaphore_fd` / `VK_KHR_external_fence_fd` and any dma-buf
   memory type — `aurora-comp --renderer-check` reports the device as
   *unusable*, not merely *render-only*.
2. **Without format modifiers the backend is a regression, not an
   improvement.** A Vulkan renderer that cannot describe its images for KMS
   has to render into linear memory and copy to a scan-out buffer. That is the
   GLES path we already have, plus a copy step, so it cannot be justified on
   performance.
3. **The abstraction cost is real but not the blocker.** The compositor has
   32 signatures naming `GlesRenderer`, 10 sites holding a `GlesTexProgram`
   (four custom programs: rounded corners, shadow, dual-Kawase blur, acrylic),
   46 shader-related lines, and two helpers already generic over
   `Frame<TextureId = GlesTexture>`. Generalising those to
   `R: Renderer<TextureId = …>` is mechanical but touches the whole render
   path, and the custom programs have no `Frame`-generic equivalent in 0.7 —
   they are `GlesTexProgram` by type. So the abstraction is roughly the
   `1–2 weeks` part of the plan's estimate, not the 4–8 weeks; the 4–8 weeks is
   writing the Vulkan renderer itself (swapchain-free present, dma-buf
   allocation with modifiers, sync-fd fences, shader porting, damage tracking,
   and a `Renderer` impl that satisfies every element type the desktop draws).

## What was built instead (and is shipped)

The plan's second bullet — a renderer-selection / failure-diagnosis framework
— is the durable part, and it is in:

- `crates/aurora-comp/src/vulkan_probe.rs` asks the driver directly, through
  `libvulkan.so.1` loaded with `dlopen` (no build-time Vulkan dependency; a
  machine without Vulkan reports "unavailable" instead of failing to load).
  It reads device properties, device extensions and memory types, then decides
  `ScanoutCapable` / `RenderOnly` / `Unusable`. The decision function is pure
  and unit tested for the three cases that matter: full extension set, the
  missing-format-modifier case, and no dma-buf memory at all.
- `aurora-comp --renderer-check` prints the verdict with the reason, so the
  answer on any machine is one command, not a guess:
  ```
  renderer backend: GLES (in use)
  vulkan device: llvmpipe (LLVM 20.1.2, 256 bits) (Vulkan 1.4.318, …) — unusable
    missing: VK_EXT_image_drm_format_modifier, VK_KHR_external_semaphore_fd, …
    dma-buf memory: no
  verdict: llvmpipe … cannot provide a Vulkan renderer.
  vulkan renderer: not worth building on this machine
  ```
- The probe's FFI layout is cross-checked by a test that asserts the reported
  device name is ASCII, the API version is `1.x` with a plausible minor, and
  the vendor id is non-zero — a wrong `VkPhysicalDeviceProperties` layout
  would garble those immediately.

## What would change the decision

- A real Intel/AMD/NVIDIA GPU whose `--renderer-check` says
  `scan-out capable`. That is the trigger to open the abstraction work.
- Smithay gaining a dma-buf/modifier-aware renderer helper, which would remove
  the "write the renderer yourself" half of the cost.
- A product need that GLES cannot meet at all (not a performance target — the
  8.3 ms p95 at 120 Hz is already a GLES regression gate on llvmpipe, and the
  plan's hardware numbers are a measurement, not a reason to switch APIs).

## Consequences

- `status.md` records P5 as answered: the spike is done, the implementation is
  not started, and the trigger is documented rather than left as "someday".
- The image ships no Vulkan loader dependency of its own; on a machine where
  `libvulkan.so.1` is absent the probe says so and the compositor runs GLES
  exactly as before.
- Re-evaluation is cheap: `--renderer-check` on a target machine answers in
  under a second.
