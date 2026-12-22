//! The lock screen's MPRIS side.
//!
//! The lock client paints at 4 fps when idle, so a blocking D-Bus query in the
//! paint path would be a visible hitch on every poll. The poller is the same
//! background watcher the shell uses; its answers arrive through a calloop
//! channel and only cause a redraw when the track or state actually changed.
//!
//! The design's `.lock-media` card has no artwork, only the gradient `.album`
//! tile, so there is no cover here. It does use the system `prev`/`play`/
//! `pause`/`next` icons, which are pre-rendered PNGs under the installed
//! Aurora theme; they are tinted at paint time because the source SVGs use
//! `currentColor`.

use std::{collections::HashMap, path::PathBuf};

use anyhow::{Context, Result};
use aurora_mpris::{Control, MediaSnapshot, WatchHandle};
use aurora_text::{RasterSurface, TextColor};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

/// The lock screen's current player and the poller behind it.
#[derive(Default)]
pub struct MediaState {
    pub snapshot: Option<MediaSnapshot>,
    /// Whether the first poll has been logged; the initial empty state must
    /// reach the test log even though it equals the default cache value.
    pub reported: bool,
    handle: Option<WatchHandle>,
}

impl MediaState {
    pub fn set_handle(&mut self, handle: WatchHandle) {
        self.handle = Some(handle);
    }

    /// Send a transport command for the player currently drawn.
    ///
    /// The lock screen is a security boundary, but MPRIS transport is not an
    /// escape: the call goes to the player's own bus name, and only a name
    /// already returned by `ListNames` can be in `snapshot.player`. The
    /// `Can*` check mirrors the shell's so a disabled button cannot be driven
    /// by a pointer event that raced the last poll.
    pub fn control(&self, action: Control) -> Result<()> {
        let snapshot = self
            .snapshot
            .as_ref()
            .context("no MPRIS player is on the lock card")?;
        if !snapshot.allows(action) {
            anyhow::bail!("the player does not allow {}", action.label());
        }
        let handle = self
            .handle
            .as_ref()
            .context("the MPRIS poller is not running")?;
        handle.control(&snapshot.player, action)
    }
}

/// Start the poller and report every changed snapshot to the lock's loop.
pub fn spawn(report: Sender<Option<MediaSnapshot>>) -> Result<WatchHandle> {
    aurora_mpris::spawn_watch(std::time::Duration::from_secs(1), move |snapshot| {
        let _ = report.send(snapshot);
    })
}

/// One decoded status icon, white with alpha.
#[derive(Clone)]
pub struct Glyph {
    width: i32,
    height: i32,
    pixels: Vec<u8>,
}

/// The four transport glyphs, decoded once per lock process.
///
/// The lock cannot borrow the shell's icon cache (separate process), and a
/// full desktop-entry registry would be a large dependency for four fixed
/// names. This searches only the installed Aurora theme's `status`
/// directory, which is where `scripts/install-assets.sh` puts them.
#[derive(Default)]
pub struct MediaIcons {
    glyphs: HashMap<(&'static str, i32), Option<Glyph>>,
}

impl MediaIcons {
    /// The glyph for `name` at `size`, decoded and scaled on first use.
    ///
    /// The design sets `.mctrl .sic svg` to 11 px and `.mctrl .play svg` to
    /// 9 px; the installed PNGs are 16 px, so the cache key includes the target
    /// because the same name is needed at both sizes. `None` is cached too: an
    /// image-less test host must not hit the filesystem every frame.
    pub fn glyph(&mut self, name: &'static str, size: i32) -> Option<Glyph> {
        if let Some(cached) = self.glyphs.get(&(name, size)) {
            return cached.clone();
        }
        let glyph = load_glyph(name, size);
        self.glyphs.insert((name, size), glyph.clone());
        glyph
    }
}

fn load_glyph(name: &str, size: i32) -> Option<Glyph> {
    let path = glyph_path(name)?;
    let image = image::open(path).ok()?.to_rgba8();
    let image = image::imageops::resize(
        &image,
        size.max(1) as u32,
        size.max(1) as u32,
        image::imageops::FilterType::Triangle,
    );
    let (width, height) = (image.width() as i32, image.height() as i32);
    let mut pixels = Vec::with_capacity((width * height * 4).max(0) as usize);
    for pixel in image.pixels() {
        let [r, g, b, a] = pixel.0;
        pixels.extend_from_slice(&[r, g, b, a]);
    }
    Some(Glyph {
        width,
        height,
        pixels,
    })
}

/// The first installed `aurora-dark-<name>.png` (or unqualified `<name>.png`).
///
/// The dark set is white with alpha, which is what the tint step expects in
/// both themes: the lock picks the final colour from its own tokens.
fn glyph_path(name: &str) -> Option<PathBuf> {
    let mut bases = Vec::new();
    if let Some(home) = std::env::var_os("XDG_DATA_HOME") {
        bases.push(PathBuf::from(home));
    }
    let data_dirs = std::env::var_os("XDG_DATA_DIRS")
        .map(|dirs| dirs.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());
    for base in data_dirs.split(':').filter(|base| !base.is_empty()) {
        bases.push(PathBuf::from(base));
    }
    for base in bases {
        for size in ["16x16", "24x24", "32x32", "48x48"] {
            let status = base.join("icons/Aurora").join(size).join("status");
            for file in [format!("aurora-dark-{name}.png"), format!("{name}.png")] {
                let candidate = status.join(file);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Paint a white-alpha glyph centred on `(center_x, center_y)`.
pub fn paint_glyph(
    canvas: &mut RasterSurface,
    glyph: &Glyph,
    center_x: f64,
    center_y: f64,
    tint: TextColor,
) {
    let [r, g, b, tint_alpha] = tint.as_rgba();
    let left = (center_x - f64::from(glyph.width) * 0.5).round() as i32;
    let top = (center_y - f64::from(glyph.height) * 0.5).round() as i32;
    for row in 0..glyph.height {
        for column in 0..glyph.width {
            let index = ((row * glyph.width + column) * 4) as usize;
            if index + 4 > glyph.pixels.len() {
                continue;
            }
            let alpha = glyph.pixels[index + 3] as u32 * tint_alpha as u32 / 255;
            if alpha == 0 {
                continue;
            }
            canvas.blend_pixel(
                left + column,
                top + row,
                TextColor::rgba(r, g, b, alpha as u8),
            );
        }
    }
}
