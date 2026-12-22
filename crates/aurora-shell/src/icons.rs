use super::*;

/// Fallback tile colours for apps without a usable icon. Fixed so the same app
/// keeps the same colour between runs.
pub(super) const TILE_TINTS: [(u8, u8, u8); 8] = [
    (0x40, 0x6E, 0xFF),
    (0x2E, 0xA0, 0x6E),
    (0xD6, 0x6E, 0x2E),
    (0x8B, 0x4E, 0xD6),
    (0xD6, 0x45, 0x74),
    (0x2E, 0x9E, 0xD6),
    (0xB0, 0x8E, 0x1E),
    (0x5E, 0x66, 0x80),
];

/// A stable fallback tint for a Dock cell whose icon is missing. Hashing the
/// name (not the position) keeps the colour when the Dock shrinks.
pub(super) fn icon_tint(name: &str) -> usize {
    name.bytes().fold(0usize, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(byte as usize)
    }) % TILE_TINTS.len()
}

/// A decoded RGBA icon for the scene renderer.
#[derive(Clone)]
pub(super) struct IconImage {
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) pixels: Vec<u8>,
}

pub(super) fn load_icon(path: &PathBuf, size: i32) -> Option<IconImage> {
    let image = if path.extension().is_some_and(|extension| extension == "svg") {
        load_svg_icon(path)?
    } else {
        image::open(path).ok()?.to_rgba8()
    };
    let extent = size.max(1) as u32;
    let fitted = image::DynamicImage::ImageRgba8(image)
        .resize(extent, extent, image::imageops::FilterType::Triangle)
        .into_rgba8();
    let mut tile = image::RgbaImage::new(extent, extent);
    image::imageops::replace(
        &mut tile,
        &fitted,
        i64::from((extent - fitted.width()) / 2),
        i64::from((extent - fitted.height()) / 2),
    );
    Some(IconImage {
        width: size,
        height: size,
        pixels: tile.into_raw(),
    })
}

fn load_svg_icon(path: &std::path::Path) -> Option<image::RgbaImage> {
    // App exports may come from the user. Parse bounded bytes without a
    // resources directory and decline every external or embedded image URI.
    use std::io::Read;
    pub(super) const MAX_BYTES: u64 = 1024 * 1024;
    const SIZE: u32 = 112;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_BYTES || bytes.starts_with(&[0x1f, 0x8b]) {
        return None;
    }
    let options = resvg::usvg::Options {
        image_href_resolver: resvg::usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_data(&bytes, &options).ok()?;
    let size = tree.size();
    let scale = SIZE as f32 / size.width().max(size.height());
    let width = (size.width() * scale).ceil() as u32;
    let height = (size.height() * scale).ceil() as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let pixels: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let pixel = pixel.demultiply();
            [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
        })
        .collect();
    image::RgbaImage::from_raw(width, height, pixels)
}

/// Load a PNG at exactly `size` with a smooth filter. Status glyphs are drawn
/// at 9–12 px from the 16 px raster; nearest-neighbour would eat the strokes.
fn load_scaled_icon(path: &PathBuf, size: i32) -> Option<IconImage> {
    let image = image::open(path).ok()?.to_rgba8();
    let image = image::imageops::resize(
        &image,
        size.max(1) as u32,
        size.max(1) as u32,
        image::imageops::FilterType::Triangle,
    );
    let mut pixels = Vec::with_capacity((size * size * 4).max(0) as usize);
    for pixel in image.pixels() {
        let [r, g, b, a] = pixel.0;
        // Scene images use straight RGBA.
        pixels.extend_from_slice(&[r, g, b, a]);
    }
    Some(IconImage {
        width: size,
        height: size,
        pixels,
    })
}

/// Resolve a media/status glyph in the installed Aurora theme's `status`
/// directory. Deliberately not `aurora_apps::icon_for_size`: that searches
/// `apps/` first, where `music` is a coloured application tile.
fn status_icon_path(name: &str, data_dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in data_dirs {
        for size in ["16x16", "24x24", "32x32", "48x48"] {
            let status = dir.join("icons/Aurora").join(size).join("status");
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

impl Shell {
    /// A media/status glyph at `size`, resolved only from the theme's
    /// `status` directory.
    ///
    /// The application icon search must not be used here: `music` also names
    /// the pink Music application tile in `apps/`, and the empty card wants
    /// the line note in `system/*/music-16.png`.
    pub(super) fn status_icon(&mut self, name: &'static str, size: i32) -> Option<IconImage> {
        if let Some(cached) = self.status_icons.get(name, size) {
            return cached;
        }
        let icon =
            status_icon_path(name, &self.data_dirs).and_then(|path| load_scaled_icon(&path, size));
        self.status_icons.insert(name, size, icon.clone());
        icon
    }
}
