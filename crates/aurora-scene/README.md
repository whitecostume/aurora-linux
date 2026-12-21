# Client scene and Wayland presentation probes

The default feature set records logical geometry, hit regions, semantics
and resolved theme colors. `Scene::edit` records a subtree by child index
path. Snapshots share unchanged branches and can outlive an edit. The
optional `skia` feature replays rectangles and SkParagraph labels. The
`present` feature adds an xdg-toplevel diagnostic client. No installed
client depends on this crate yet.

Run these recipes from the workspace root on x86_64 Linux with the normal
development packages installed.

```sh
just skia-fetch
just skia
just perf-skia
```

Only the first command needs the network. It fetches the locked Cargo
dependencies and checks the upstream archive against the SHA-256 pinned
in `scripts/skia.sh`. The default archive directory is `out/skia`.
Set `AURORA_SKIA_CACHE` to use a different directory for the Skia archive.
A checksum mismatch stops the build. Inspect the cache and the pinned release
before replacing a bad file. The check and benchmark verify it again,
set a local file URL and use frozen Cargo resolution. Direct all-feature
Cargo commands omit verification and are intentionally denied a default
network URL. Use the recipes for Skia builds.

`just skia` runs release Clippy and tests, including a SkParagraph test
with the packaged Noto Sans SC font. The Linux archive includes X11 and
SVG alongside GL, EGL, Wayland and text layout. It is a build input.
It does not add SVG assets or a runtime component to the image.

## Presentation and typography

`just skia-present` uses a private headless compositor, Mesa llvmpipe,
the image font staging script and ImageMagick. It captures the same
480 × 320 logical fixture at 1×, 1.25×, 1.5× and 2× on both paths.

- The raster path rotates three wl_shm buffers over nine frames. Each
  slot is repaired against its own previous snapshot and checked against
  a full repaint. Only changes since the last submission go into
  wl_surface.damage_buffer.
- Ganesh draws into a Wayland EGL window and swaps the entire back buffer.
  This probe assumes no buffer age and does not measure hardware GPU time.
- `out/skia-present/` contains the screenshots, logical JSON and comparison
  report. The test checks identical layout across paths and scales, the
  exact final tile and vacated strip, and a maximum RGB channel difference
  of four in the label crop.

`just skia-reference` also compares the mixed Inter and Noto Sans SC run
to Linux Chrome for Testing 159.0.8154.112. It needs unzip and downloads
the SHA-256 pinned headless shell on first use. See
`out/reference/skia-probe-159.0.8154.112/comparison.json` for ink bounds
and RGB differences. The vertical edges must match and horizontal edges
may differ by one physical pixel. This covers one diagnostic line only.
Product design checks, editable text and IME remain separate.

`just skia-shared` links a candidate shared object from the verified
archive, checks relocations and exported binding symbols, and records
the result in `out/skia-shared/`. The probe still links statically.

## Raster benchmark

`just perf-skia` saves each round and a median summary in `results.json`
under `out/perf-skia/`. It runs five rounds by default. Set
`AURORA_PERF_ROUNDS` to change the count (1 to 100). Each case warms up
60 times, then times 180 replays of two rectangles on a 1440 × 900
logical surface. Both cases alternate the same 64 × 64 tile. The full
case invalidates the buffer every frame. The partial case also times the
snapshot comparison. The metric excludes layout, text, buffer allocation,
Wayland presentation and GPU work.

## Compositor comparison

`just perf-scenes` uses the existing compositor, a private session bus,
XWayland, and the RemoteDesktop test portal. It requires a writable X11
socket directory. On WSLg use an isolated mount namespace for the scene.
The driver accepts `AURORA_PERF_ROUNDS` (default 5) and `AURORA_PERF_MS`
(default 3000 per round). A one-second warm-up precedes each group.

- X11 updates either a 64 × 64 tile or the whole 800 × 520 client at 60 Hz.
  The frame decoration can stay cached in both cases.
- The single-output and dual-output local runs use the same drag on the
  primary. The crossing run uses a wider sweep centered on the seam.
- Output geometry is 1440 × 900 at 1× per connector with a 128 px vertical
  offset on the secondary. These are debug llvmpipe measurements.

Each directory in `out/perf-scenes/` retains logs, raw samples and
`results.json` with per-scene medians. The driver rejects missing workload,
unexpected damage area, and layout changes. Cache hits count texture lookups
across outputs. Painted pixels refer to offscreen window backings and exclude
final composition. Keep the existing `just perf` regression gate and
`just perf-hw` DRM measurements separate.
