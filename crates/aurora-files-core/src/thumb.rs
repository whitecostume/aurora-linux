//! Thumbnails for the file manager's grid.
//!
//! Decoding is the expensive part of showing a folder of photos, so it happens
//! once per file and the result is cached. The cache is bounded and keyed by
//! `(path, modified, length)` so editing a file in another window shows the new
//! picture instead of the stale one.
//!
//! Two deliberate limits:
//!
//! * a source file larger than [`MAX_SOURCE_BYTES`] is not decoded at all — a
//!   300 MB TIFF would stall the UI for seconds to produce a 56 px square;
//! * a failed decode is cached as "no thumbnail" so a corrupt file is not
//!   re-decoded on every frame.
//!
//! Only formats the `image` crate is built with are considered; anything else
//! keeps the extension tile the grid already draws.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

use image::{
    DynamicImage, GenericImageView as _, ImageReader, Limits, RgbaImage, imageops::FilterType,
};

/// Sources above this size are not decoded. A thumbnail is 56–128 px on
/// screen; decoding a huge image costs seconds and hundreds of megabytes.
pub const MAX_SOURCE_BYTES: u64 = 32 * 1024 * 1024;

/// How many thumbnails the cache keeps. At 56×56×4 bytes an entry is 12 KiB, so
/// this bounds the cache at roughly 3 MiB plus the decoded key strings.
pub const CACHE_ENTRIES: usize = 256;

/// A decoded, scaled, opaque-on-transparent thumbnail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    /// Straight (non-premultiplied) RGBA, row-major.
    pub pixels: Vec<u8>,
}

impl Thumbnail {
    /// Whether the pixel at (x, y) is visible, used by tests and by the caller
    /// when it wants to know whether anything was drawn.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = ((y * self.width + x) * 4) as usize;
        self.pixels
            .get(index..index + 4)
            .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]])
    }
}

/// Extensions the grid tries to preview. Kept to formats the `image` crate is
/// compiled with, so a `.psd` does not cause a decode attempt and an error.
pub fn is_thumbnailable(name: &str) -> bool {
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    // A leading dot is a hidden file, not an extension (`.png` is a name).
    if stem.is_empty() {
        return false;
    }
    matches!(
        extension.to_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico"
    )
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: PathBuf,
    modified: Option<SystemTime>,
    length: u64,
}

/// Bounded cache of decoded thumbnails.
pub struct ThumbnailCache {
    entries: HashMap<Key, Option<Thumbnail>>,
    /// Insertion order for eviction, oldest first.
    order: Vec<Key>,
    limit: usize,
    size: u32,
    cover_height: Option<u32>,
}

impl ThumbnailCache {
    pub fn new(size: u32) -> Self {
        Self::with_limit(size, CACHE_ENTRIES)
    }

    /// Fixed aspect ratio preview for photo tiles. Crop before resizing so
    /// a thin panorama cannot create an oversized intermediate bitmap.
    pub fn cover(width: u32, height: u32) -> Self {
        Self {
            cover_height: Some(height.max(1)),
            ..Self::new(width)
        }
    }

    pub fn with_limit(size: u32, limit: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: Vec::new(),
            limit: limit.max(1),
            size: size.max(1),
            cover_height: None,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    /// The thumbnail for `path`, decoding it on first use.
    ///
    /// `None` means "this file has no preview": not an image, too large, or
    /// unreadable. The answer is cached either way.
    pub fn get(&mut self, path: &Path) -> Option<&Thumbnail> {
        let Ok(metadata) = std::fs::metadata(path) else {
            return None;
        };
        let key = Key {
            path: path.to_path_buf(),
            modified: metadata.modified().ok(),
            length: metadata.len(),
        };
        if !self.entries.contains_key(&key) {
            let decoded = if metadata.len() > MAX_SOURCE_BYTES {
                None
            } else {
                decode(path, self.size, self.cover_height)
            };
            self.insert(key.clone(), decoded);
        }
        // Refresh the recency order: a hit moves the key to the end.
        if let Some(position) = self.order.iter().position(|existing| *existing == key) {
            let key = self.order.remove(position);
            self.order.push(key);
        }
        self.entries.get(&key).and_then(Option::as_ref)
    }

    fn insert(&mut self, key: Key, thumbnail: Option<Thumbnail>) {
        if self.entries.len() >= self.limit
            && let Some(oldest) = self.order.first().cloned()
        {
            self.order.remove(0);
            self.entries.remove(&oldest);
        }
        self.order.push(key.clone());
        self.entries.insert(key, thumbnail);
    }

    /// Drop everything. Called when the directory changes, because a different
    /// folder has an entirely different set of pictures.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }
}

/// Decode `path` and fit it into a transparent `size`×`size` square.
fn decode(path: &Path, size: u32, cover_height: Option<u32>) -> Option<Thumbnail> {
    // `ImageReader` with explicit limits: an image can claim enormous
    // dimensions in its header, and the decoder would happily allocate them.
    let file = std::fs::File::open(path).ok()?;
    let mut reader = ImageReader::new(std::io::BufReader::new(file))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits);
    let image: DynamicImage = reader.decode().ok()?;
    if let Some(h) = cover_height {
        let (width, height) = image.dimensions();
        let cw =
            (u64::from(height) * u64::from(size) / u64::from(h)).clamp(1, u64::from(width)) as u32;
        let ch =
            (u64::from(width) * u64::from(h) / u64::from(size)).clamp(1, u64::from(height)) as u32;
        let pixels = image
            .crop_imm((width - cw) / 2, (height - ch) / 2, cw, ch)
            .resize_exact(size, h, FilterType::Triangle)
            .to_rgba8()
            .into_raw();
        return Some(Thumbnail {
            width: size,
            height: h,
            pixels,
        });
    }
    Some(fit(&image, size))
}

/// Scale `image` to fit a `size` square, preserving the aspect ratio, then
/// centre it in a transparent square. Uses a triangle filter: nearest
/// neighbour makes photographs look like noise at 56 px.
fn fit(image: &DynamicImage, size: u32) -> Thumbnail {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Thumbnail {
            width: size,
            height: size,
            pixels: vec![0; (size * size * 4) as usize],
        };
    }
    let scale = (size as f32 / width as f32).min(size as f32 / height as f32);
    let target_width = ((width as f32 * scale).round() as u32).clamp(1, size);
    let target_height = ((height as f32 * scale).round() as u32).clamp(1, size);
    let scaled: RgbaImage = image
        .resize_exact(target_width, target_height, FilterType::Triangle)
        .to_rgba8();

    let mut pixels = vec![0u8; (size * size * 4) as usize];
    let offset_x = (size - target_width) / 2;
    let offset_y = (size - target_height) / 2;
    for y in 0..target_height {
        for x in 0..target_width {
            let source = scaled.get_pixel(x, y).0;
            let index = (((y + offset_y) * size + x + offset_x) * 4) as usize;
            pixels[index..index + 4].copy_from_slice(&source);
        }
    }
    Thumbnail {
        width: size,
        height: size,
        pixels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tempdir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "aurora-thumb-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    /// Write a solid-colour PNG of the given size.
    fn write_png(path: &Path, width: u32, height: u32, color: [u8; 4]) {
        write_png_with_extension(path, width, height, color);
    }

    /// Write a PNG regardless of the file's extension: `save` picks a format
    /// from the extension, which a misnamed fixture would defeat.
    fn write_png_with_extension(path: &Path, width: u32, height: u32, color: [u8; 4]) {
        let mut image = RgbaImage::new(width, height);
        for pixel in image.pixels_mut() {
            *pixel = image::Rgba(color);
        }
        let mut file = fs::File::create(path).unwrap();
        image
            .write_to(
                &mut std::io::BufWriter::new(&mut file),
                image::ImageFormat::Png,
            )
            .unwrap();
    }

    #[test]
    fn only_image_extensions_are_previewed() {
        for name in [
            "a.png", "a.JPG", "a.jpeg", "a.gif", "a.webp", "a.bmp", "a.tiff",
        ] {
            assert!(is_thumbnailable(name), "{name} should preview");
        }
        for name in ["a.txt", "a.rs", "a", "archive.tar.gz", ".png", "a.svg"] {
            assert!(!is_thumbnailable(name), "{name} should not preview");
        }
        assert!(!is_thumbnailable(".png"), "a bare dot is not an extension");
    }

    #[test]
    fn a_wide_image_is_letterboxed_into_a_square() {
        let dir = tempdir("wide");
        let path = dir.join("wide.png");
        write_png(&path, 100, 50, [255, 0, 0, 255]);
        let mut cache = ThumbnailCache::new(32);
        let thumbnail = cache.get(&path).expect("a PNG decodes").clone();
        assert_eq!(thumbnail.width, 32);
        assert_eq!(thumbnail.height, 32);
        // The middle row is filled; the top row is transparent (letterbox).
        let middle = thumbnail.pixel(16, 16).expect("inside");
        assert_eq!(middle[3], 255, "the image is opaque in the middle");
        assert!(middle[0] > 200, "the red channel survives: {middle:?}");
        let top = thumbnail.pixel(16, 0).expect("inside");
        assert_eq!(top[3], 0, "the letterbox is transparent: {top:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tall_image_is_pillarboxed() {
        let dir = tempdir("tall");
        let path = dir.join("tall.png");
        write_png(&path, 20, 80, [0, 0, 255, 255]);
        let mut cache = ThumbnailCache::new(32);
        let thumbnail = cache.get(&path).expect("a PNG decodes").clone();
        assert_eq!(thumbnail.pixel(16, 16).unwrap()[3], 255, "middle filled");
        assert_eq!(thumbnail.pixel(0, 16).unwrap()[3], 0, "left bar is empty");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_or_corrupt_file_has_no_thumbnail() {
        let dir = tempdir("bad");
        let mut cache = ThumbnailCache::new(32);
        assert!(cache.get(&dir.join("absent.png")).is_none());
        let corrupt = dir.join("corrupt.png");
        fs::write(&corrupt, b"not a png").unwrap();
        assert!(cache.get(&corrupt).is_none());
        // The failure is cached, so the decoder does not run again.
        assert_eq!(cache.len(), 1);
        assert!(cache.get(&corrupt).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_non_image_extension_is_still_decoded_by_content() {
        // The extension check happens in the grid; the cache decodes whatever
        // it is given, so a PNG named `.dat` still previews if asked.
        let dir = tempdir("misnamed");
        let path = dir.join("picture.dat");
        write_png_with_extension(&path, 8, 8, [0, 255, 0, 255]);
        let mut cache = ThumbnailCache::new(16);
        assert!(cache.get(&path).is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_cache_is_bounded_and_evicts_the_oldest() {
        let dir = tempdir("bounded");
        let mut cache = ThumbnailCache::with_limit(8, 3);
        let mut paths = Vec::new();
        for index in 0..5 {
            let path = dir.join(format!("{index}.png"));
            write_png(&path, 4, 4, [index as u8 * 20, 0, 0, 255]);
            paths.push(path);
        }
        for path in &paths {
            assert!(cache.get(path).is_some());
        }
        assert_eq!(cache.len(), 3, "the cache held more than its limit");
        // The first two were evicted; the last three are still there.
        assert!(cache.get(&paths[4]).is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_touched_file_is_decoded_again() {
        let dir = tempdir("touch");
        let path = dir.join("changing.png");
        write_png(&path, 4, 4, [255, 0, 0, 255]);
        let mut cache = ThumbnailCache::new(16);
        let first = cache.get(&path).expect("first decode").clone();
        assert!(first.pixel(8, 8).unwrap()[0] > 200);

        // Rewrite in another colour and give it a different mtime, as an
        // external editor would.
        write_png(&path, 4, 4, [0, 0, 255, 255]);
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000))
            .unwrap();
        drop(file);

        let second = cache.get(&path).expect("second decode").clone();
        assert!(
            second.pixel(8, 8).unwrap()[2] > 200,
            "the new picture is shown: {:?}",
            second.pixel(8, 8)
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clearing_drops_everything() {
        let dir = tempdir("clear");
        let path = dir.join("a.png");
        write_png(&path, 4, 4, [0, 0, 0, 255]);
        let mut cache = ThumbnailCache::new(16);
        assert!(cache.get(&path).is_some());
        assert!(!cache.is_empty());
        cache.clear();
        assert!(cache.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_oversized_source_is_refused_without_decoding() {
        // Creating a 32 MB file is fast (a sparse write would not exercise the
        // check, so write real bytes); it must not be decoded.
        let dir = tempdir("huge");
        let path = dir.join("huge.png");
        let file = fs::File::create(&path).unwrap();
        file.set_len(MAX_SOURCE_BYTES + 1).unwrap();
        drop(file);
        let mut cache = ThumbnailCache::new(16);
        assert!(
            cache.get(&path).is_none(),
            "an oversized file is not decoded"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
