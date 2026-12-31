//! The gallery owns copies, never references to the user's original images.
use super::*;
use crate::settings::{Settings, data};
use image::{ImageFormat, ImageReader, RgbaImage};
use std::{
    fs::{self, File},
    io::{self, Cursor, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::Path,
    time::SystemTime,
};

// desktop-v2.js file chooser limits. Bound the encoded stream even if it
// grows while being read, and validate the exact bytes that will be saved.
const MAX_FILE: u64 = 32 * 1024 * 1024;
const MAX_PIXELS: u64 = 32_000_000;

fn directory() -> io::Result<PathBuf> {
    let dir = data::directory()
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("missing data directory"))?
        .join("wallpapers");
    if dir.is_symlink() {
        return Err(io::Error::other("linked wallpaper directory"));
    }
    Ok(dir)
}

fn valid(name: &Path) -> bool {
    name.file_name() == Some(name.as_os_str())
        && name.to_str().is_some_and(|s| !s.starts_with('.'))
        && supported(name)
}

fn bytes(path: &Path) -> io::Result<Vec<u8>> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err(io::Error::other("unsupported image file"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(io::Error::other("image too large"));
    }
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Option<(RgbaImage, ImageFormat)> {
    let format = image::guess_format(bytes).ok()?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return None;
    }
    let reader = || {
        let mut r = ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(32768);
        limits.max_image_height = Some(32768);
        limits.max_alloc = Some(192 * 1024 * 1024);
        r.limits(limits);
        r
    };
    let (w, h) = reader().into_dimensions().ok()?;
    if !(1..=MAX_PIXELS).contains(&(u64::from(w) * u64::from(h))) {
        return None;
    }
    Some((reader().decode().ok()?.into_rgba8(), format))
}

pub fn import(source: &Path) -> io::Result<PathBuf> {
    import_into(source, &directory()?)
}

fn import_into(source: &Path, dir: &Path) -> io::Result<PathBuf> {
    let bytes = bytes(source)?;
    let (_, format) = decode(&bytes).ok_or_else(|| io::Error::other("invalid wallpaper"))?;
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.starts_with('.') && s.len() <= 220 && !s.chars().any(char::is_control))
        .unwrap_or("image");
    let ext = if ImageFormat::from_path(source).ok() == Some(format) {
        source
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or(format.extensions_str()[0])
    } else {
        format.extensions_str()[0]
    };
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    for i in 1..=1000 {
        let name = PathBuf::from(if i == 1 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem} ({i}).{ext}")
        });
        match temp.persist_noclobber(dir.join(&name)) {
            Ok(_) => {
                File::open(dir)?.sync_all()?;
                return Ok(name);
            }
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => temp = e.file,
            Err(e) => return Err(e.error),
        }
    }
    Err(io::Error::other("too many name collisions"))
}

pub fn gallery() -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(directory()?) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        other => other?,
    };
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let name = PathBuf::from(entry.file_name());
        if valid(&name)
            && let Ok(m) = entry.metadata()
            && m.is_file()
        {
            items.push((m.modified().ok(), name));
        }
    }
    items.sort_unstable_by(|a, b| b.cmp(a));
    Ok(items.into_iter().map(|(_, name)| name).collect())
}

pub fn remove(name: &Path) -> io::Result<()> {
    if !valid(name) {
        return Err(io::Error::other("invalid gallery name"));
    }
    let dir = directory()?;
    fs::remove_file(dir.join(name))?;
    File::open(dir)?.sync_all()
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Selection {
    pub studio: Studio,
    pub custom: Option<PathBuf>,
    pub fit: WallpaperFit,
}

impl Selection {
    pub fn new(settings: &Settings, lock: bool) -> Self {
        let follow = lock && !settings.lock_wallpaper_sync;
        let custom = if follow {
            None
        } else {
            settings.custom_wallpaper.clone()
        };
        let studio = if follow || custom.is_some() {
            if settings.dark {
                Studio::Dark
            } else {
                Studio::Light
            }
        } else {
            studio_for(settings)
        };
        Self {
            studio,
            custom,
            fit: if follow {
                WallpaperFit::Fill
            } else {
                settings.wallpaper_fit
            },
        }
    }

    fn path(&self) -> Option<PathBuf> {
        let name = self.custom.as_ref().filter(|p| valid(p))?;
        Some(directory().ok()?.join(name))
    }

    pub fn stamp(&self) -> Option<(u64, SystemTime)> {
        let meta = self.path()?.symlink_metadata().ok()?;
        Some((meta.ino(), meta.modified().ok()?))
    }

    /// Thumbnails need to distinguish an invalid gallery entry from a
    /// successful fallback. Center is illustrative at the preview scale.
    pub fn preview(&self, w: i32, h: i32) -> Option<Decoded> {
        if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > MAX_PIXELS as i64 {
            return None;
        }
        if self.custom.is_none() && self.fit != WallpaperFit::Center {
            return self.render(w, h, 1.);
        }
        let (image, path) = if self.custom.is_some() {
            let path = self.path()?;
            (decode(&bytes(&path).ok()?)?.0, path)
        } else {
            candidates(self.studio)
                .into_iter()
                .find_map(|path| Some((image::open(&path).ok()?.into_rgba8(), path)))?
        };
        if self.fit == WallpaperFit::Center {
            // desktop-v2.js: auto 80% for photos, auto 178% for Studio.
            let height = (h as f64 * if self.custom.is_some() { 0.8 } else { 1.78 })
                .round()
                .max(1.) as u32;
            let width = (image.width() as f64 * height as f64 / image.height() as f64)
                .round()
                .max(1.) as u32;
            return Some(Decoded {
                pixels: sample(&image, w as u32, h as u32, width, height),
                source: Some(path),
            });
        }
        render_image(image, path, w, h, self.fit, 1.)
    }

    pub fn render(&self, w: i32, h: i32, zoom: f32) -> Option<Decoded> {
        if w <= 0
            || h <= 0
            || !zoom.is_finite()
            || zoom < 1.0
            || i64::from(w) * i64::from(h) > 64_000_000
        {
            return None;
        }
        if let Some(path) = self.path()
            && let Some((image, _)) = bytes(&path).ok().and_then(|b| decode(&b))
        {
            return render_image(image, path, w, h, self.fit, zoom);
        }
        if self.fit == WallpaperFit::Fill || self.custom.is_some() {
            return load(self.studio, w, h, zoom);
        }
        candidates(self.studio).into_iter().find_map(|path| {
            let image = image::open(&path).ok()?.into_rgba8();
            render_image(image, path, w, h, self.fit, zoom)
        })
    }
}

fn render_image(
    image: RgbaImage,
    path: PathBuf,
    w: i32,
    h: i32,
    fit: WallpaperFit,
    zoom: f32,
) -> Option<Decoded> {
    let (sw, sh) = image.dimensions();
    let (dw, dh) = (w as u32, h as u32);
    let pixels = if fit == WallpaperFit::Fill {
        cover_crop(&image, sw, sh, dw, dh, zoom)?
    } else {
        // desktop-v2.css .paper-preview. Sample directly into the output:
        // no intermediate allocation proportional to the scaled source.
        let scale = (dw as f64 / sw as f64).min(dh as f64 / sh as f64);
        let (width, height) = match fit {
            WallpaperFit::Center => (sw, sh),
            WallpaperFit::Fit => (
                ((sw as f64 * scale).round() as u32).max(1),
                ((sh as f64 * scale).round() as u32).max(1),
            ),
            _ => (dw, dh),
        };
        sample(&image, dw, dh, width, height)
    };
    Some(Decoded {
        pixels,
        source: Some(path),
    })
}

fn sample(image: &RgbaImage, dw: u32, dh: u32, width: u32, height: u32) -> Vec<u8> {
    let (sw, sh) = image.dimensions();
    let mut out = RgbaImage::from_pixel(dw, dh, image::Rgba([4, 7, 10, 255]));
    let ox = (dw as i64 - width as i64).div_euclid(2);
    let oy = (dh as i64 - height as i64).div_euclid(2);
    for y in oy.max(0)..(oy + height as i64).min(dh as i64) {
        let sy = ((y - oy) * sh as i64 / height as i64) as u32;
        for x in ox.max(0)..(ox + width as i64).min(dw as i64) {
            let sx = ((x - ox) * sw as i64 / width as i64) as u32;
            out.put_pixel(x as u32, y as u32, *image.get_pixel(sx, sy));
        }
    }
    out.into_raw()
}

#[cfg(test)]
mod tests;
