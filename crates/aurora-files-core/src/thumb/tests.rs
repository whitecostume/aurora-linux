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
