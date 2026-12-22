# Client scene and Wayland presentation probes

The default feature set records logical geometry, hit regions, semantics
and resolved theme colors. `Scene::edit` records a subtree by child index
path. Snapshots share unchanged branches and can outlive an edit. The
`skia` feature replays rectangles, gradients, strokes, raster icons and
SkParagraph labels, and links dynamically against
`out/skia-shared/libaurora-skia.so.159` (installed to
`/usr/lib/aurora/libaurora-skia.so.159` in the bootc image via
`$ORIGIN/../lib/aurora`). The `present` feature adds an xdg-toplevel
diagnostic client. Shell, compositor decorations and first-party
clients share SkParagraph through `aurora-text`. Clients can draw directly
to a Skia `RasterSurface` or replay a retained scene. `just image-layout`
checks dynamic linkage for each graphical binary.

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
Product design checks and IME remain separate. The Skia text tests cover
line limits, ellipsis, six weights and the shared single-line input painter.
Caret offsets in the LTR test are Unicode scalar indices converted to UTF-16
for SkParagraph.

`just skia-clock` runs the shell's ribbon layout with two languages, three
times and three text sizes. It checks the clock button anchor, line fit,
glyph availability and stable width across digit changes. Both renderers
use the same staged fonts. Inspect `out/skia-clock/{current,skia}.png` and
`metrics.json` for the 18 rows. `just skia-reference` also runs this test
and writes Chrome ink bounds and pixel differences to
`out/skia-clock/comparison.json`. These clock differences are diagnostic.
The one-pixel tolerance above applies only to the mixed-script probe.

`just skia-shell` checks and builds the default release `aurora-shell`
dynamically linked against `libaurora-skia.so.159` and saves it as
`out/skia-shell/aurora-shell`. It prefers the packaged fonts from
`/usr/share/fonts/aurora` (or `$XDG_DATA_DIRS/fonts/aurora`) once, falling
back to Skia's FontConfig manager on development hosts without staged fonts.
Skia raster wraps the ribbon buffer and composites gradients, controls, tinted
PNG masks and text, while the launcher records an `aurora-scene` tree and
composites a cached snapshot during open/close animations. The shared feedback
pass and Wayland submission still run after the ribbon surface is dropped.

`just skia-ribbon` stages the compositor and a test shell with
`skia-clock-test`. Only that test feature accepts a fixture time and
a staged font directory override. The headless scene captures the live Skia
clock, the fixed design time in both themes, four accents, reduced motion and
transparency, enlarged text, a calendar click, system FontConfig fallback, a
live title and a text-input-v3 composition in the launcher. Set
`AURORA_SKIA_FCITX=1` to also exercise the sandboxed Fcitx5 pinyin engine and
check its popup, commit and UTF-8 surrounding offsets. Check `out/skia-ribbon/`
for 1440 × 900 captures and layout logs. Run this separately from WSL suites
that reap compositors.

`just skia-launcher` captures the full `aurora-scene` + Skia launcher at
1440 × 900 across dark/light themes, four accents, reduced motion and
transparency, 125% and 150% text sizes, shipped 56 px PNG app icons, mock
text-input-v3 composition into the Ask AI card, system FontConfig fallback, and
optional sandboxed Fcitx5 pinyin (`AURORA_SKIA_FCITX=1`). It asserts the
exported scene layout JSON (`out/skia-launcher/*-scene.json`) directly.

`just skia-launcher-reference` runs `just skia-launcher`, then serves the
in-place design checkout's `prototype.html` over localhost to Linux Chrome for
Testing 159.0.8154.112 with the staged image fonts, captures 1440 × 900 dark
and light reference PNGs and DOM bounding boxes, and compares them against
`out/skia-launcher/{dark,light}-scene.json` and PNGs (reporting logical
geometry deltas at a 0.5 px threshold plus CIEDE2000 mean/P95/P99 and
difference heatmaps under `out/reference/skia-launcher-159.0.8154.112/`).

`just skia-shared` rebuilds `libaurora-skia.so.159` from the verified archive
(promoting `bindings.rs` hidden C++ symbols to `STV_DEFAULT` in temporary
unpacked archive copies and linking with `-Wl,-Bsymbolic`), checks SONAME,
relocations and exported C/C++ binding symbols, runs a C `dladdr` runtime
probe, builds and executes real Rust `aurora-scene` unit tests and default
`aurora-shell` dynamically linked against `libaurora-skia.so.159` via a
stub-archive tarball, and writes stripped static-Skia vs dynamic-Skia size
comparisons to `out/skia-shared/size-report.json`. `scripts/build-image.sh`
and `image/install-aurora.sh` package the stripped library into
`/usr/lib/aurora/libaurora-skia.so.159` with `$ORIGIN/../lib/aurora` RUNPATH.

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
  Use `AURORA_PERF_SCENE=dual-drag just perf-scenes` to isolate it. Inspect
  `drag_phases` for frames with a snap preview, the first frame after it
  disappears, and ordinary crossing frames. Check the sample counts before
  interpreting percentiles for these short phases.
- Each output is 1440 × 900 logical pixels. The secondary starts at
  (1440, 128). The three crossing runs use 1×, 1.5× and 2× on the secondary
  (`dual-drag`, `dual-150-drag`, `dual-200-drag`). The primary stays at 1×.
  The driver checks physical modes, connector position, scale, movement,
  cache hits and phase coverage. These debug llvmpipe runs use one virtual
  framebuffer at maximum density. Physical DRM uses each output's scale.
- `just mixed-drag` separately checks both mixed layouts. It samples the
  window on both sides of the seam, moves the preview between outputs,
  checks restoration after release and verifies the logical drop position.
  See `out/multi-output-150/` and `out/multi-output-200/` for screenshots.

Each directory in `out/perf-scenes/` retains logs, raw samples and
`results.json` with per-scene medians. The driver rejects missing workload,
unexpected damage area, and layout changes. Cache hits count texture lookups
across outputs. Painted pixels refer to offscreen window backings and exclude
final composition. Keep the existing `just perf` regression gate and
`just perf-hw` DRM measurements separate.
