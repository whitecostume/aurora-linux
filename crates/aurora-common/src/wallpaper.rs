//! Locate and cover-crop the Studio wallpapers for the desktop and lock screen.
//!
//! The compositor used to paint a procedural gradient. The redesign ships two
//! 4K PNGs, so the desktop now loads one of those and keeps the gradient only
//! as a fallback for the case where the file is missing or undecodable (a dev
//! box without the image installed, a corrupted download).
//!
//! Decoding a 3840×2160 PNG costs roughly 33 MB of RGBA. Callers cache the
//! result for the output size and wallpaper choice.

mod library;
use crate::settings::WallpaperFit;
pub use library::{Selection, gallery, import, remove};
use std::path::{Path, PathBuf};

pub fn supported(path: &Path) -> bool {
    matches!(
        image::ImageFormat::from_path(path),
        Ok(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP)
    )
}

/// Apply the same import policy from Files and the desktop image menu.
pub fn set_from_file(path: &Path) -> std::io::Result<()> {
    let name = import(path)?;
    crate::settings::Settings::edit(|s| {
        s.custom_wallpaper = Some(name);
        Ok(())
    })
}

/// Installed wallpaper location. `scripts/install-assets.sh` (and the image
/// build) put the Studio PNGs here.
pub const SYSTEM_DIR: &str = "/usr/share/backgrounds/aurora";

/// Legacy user overrides for the two Studio exports.
pub fn user_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .map(|base| base.join("aurora/backgrounds"))
}

/// The two design wallpapers, and the sizes they ship in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Studio {
    Dark,
    Light,
}

impl Studio {
    pub fn file_stem(self) -> &'static str {
        match self {
            Studio::Dark => "studio-dark",
            Studio::Light => "studio-light",
        }
    }
}

/// Candidate files for one wallpaper, best first.
///
/// The 4K export is preferred over the 16:10 one: cover-cropping down from 4K
/// keeps more detail than upscaling 2560×1600, and the decoder cost is paid
/// once per cache key rather than per frame.
pub fn candidates(studio: Studio) -> Vec<PathBuf> {
    let stem = studio.file_stem();
    let mut paths = Vec::new();
    if let Some(dir) = user_dir() {
        for size in ["3840x2160", "2560x1600"] {
            paths.push(dir.join(format!("{stem}-{size}.png")));
        }
    }
    for size in ["3840x2160", "2560x1600"] {
        paths.push(PathBuf::from(SYSTEM_DIR).join(format!("{stem}-{size}.png")));
    }
    paths
}

/// Cover-crop decoded RGBA into the requested size.
///
/// "Cover" means scale so the smaller ratio fills the target, then centre the
/// overflow — a 16:9 photo on a 16:10 screen loses a strip of width.
fn cover_crop(
    source: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    zoom: f32,
) -> Option<Vec<u8>> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return None;
    }
    if source.len() < (src_w as usize * src_h as usize * 4) {
        return None;
    }
    let scale = (dst_w as f32 / src_w as f32).max(dst_h as f32 / src_h as f32) * zoom;
    // Size of the source window that maps onto the target after scaling.
    let window_w = (dst_w as f32 / scale).min(src_w as f32);
    let window_h = (dst_h as f32 / scale).min(src_h as f32);
    let offset_x = (src_w as f32 - window_w) / 2.0;
    let offset_y = (src_h as f32 - window_h) / 2.0;

    let mut out = Vec::with_capacity((dst_w as usize * dst_h as usize * 4).max(4));
    // Nearest-neighbour sampling: the source is larger than the target in every
    // supported case, and a box filter costs 4× the memory traffic for a
    // difference the eye does not see under a translucent panel.
    for y in 0..dst_h {
        let sy = (offset_y + (y as f32 + 0.5) * window_h / dst_h as f32) as u32;
        let sy = sy.min(src_h - 1);
        for x in 0..dst_w {
            let sx = (offset_x + (x as f32 + 0.5) * window_w / dst_w as f32) as u32;
            let sx = sx.min(src_w - 1);
            let index = ((sy as usize * src_w as usize) + sx as usize) * 4;
            out.extend_from_slice(&source[index..index + 4]);
        }
    }
    Some(out)
}

/// Decoded wallpaper ready for upload.
///
/// The pixel buffer is already sized for the output, so there is no width or
/// height field: the caller uploaded it with the size it asked for, and a
/// second copy of that number would be a way to diverge.
pub struct Decoded {
    pub pixels: Vec<u8>,
    /// The file that was used, for the log line.
    pub source: Option<PathBuf>,
}

/// Load and cover-crop a wallpaper for one output size.
///
/// A zoom of 1.0 is a normal cover crop. Larger values zoom about the centre.
/// Returns `None` when no candidate file could be decoded, which the caller
/// answers with its procedural gradient. Errors are not fatal: a wallpaper is
/// decoration, and a session must still come up without it.
pub fn load(studio: Studio, width: i32, height: i32, zoom: f32) -> Option<Decoded> {
    if width <= 0 || height <= 0 || !zoom.is_finite() || zoom < 1.0 {
        return None;
    }
    for path in candidates(studio) {
        // `image::open` is used through `image`'s own reader so we do not need
        // the file to be seekable in a particular way; a missing or malformed
        // file falls through to the next candidate.
        let Ok(image) = image::open(&path) else {
            continue;
        };
        let rgba = image.to_rgba8();
        let (src_w, src_h) = rgba.dimensions();
        let Some(pixels) = cover_crop(
            rgba.as_raw(),
            src_w,
            src_h,
            width as u32,
            height as u32,
            zoom,
        ) else {
            continue;
        };
        return Some(Decoded {
            pixels,
            source: Some(path),
        });
    }
    None
}

/// Which Studio wallpaper a settings file asks for.
pub fn studio_for(settings: &crate::settings::Settings) -> Studio {
    if settings.wallpaper.is_dark(settings.dark) {
        Studio::Dark
    } else {
        Studio::Light
    }
}

#[cfg(test)]
mod tests;
