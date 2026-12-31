use super::*;
#[test]
fn wallpaper_import_validates_bytes_and_keeps_both_copies() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("wallpapers");
    let file = tmp.path().join("mountain.png");
    fs::write(&file, b"broken").unwrap();
    assert!(import_into(&file, &dir).is_err() && !dir.exists());
    File::create(&file).unwrap().set_len(MAX_FILE + 1).unwrap();
    assert!(import_into(&file, &dir).is_err() && !dir.exists());
    let link = tmp.path().join("link.png");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    assert!(bytes(&link).is_err());
    let img = image::RgbImage::new(5, 3);
    for extension in ["png", "jpg", "webp"] {
        let file = file.with_extension(extension);
        img.save(&file).unwrap();
        let name = import_into(&file, &dir).unwrap();
        let other = import_into(&file, &dir).unwrap();
        assert_ne!(other, name);
        fs::remove_file(&file).unwrap();
        assert_eq!(image::open(dir.join(name)).unwrap().width(), 5);
    }
    for name in [
        "..",
        "../a.png",
        "/home/a.png",
        "a/b.jpg",
        ".hidden.png",
        "a.gif",
    ] {
        assert!(!valid(Path::new(name)));
    }
}

#[test]
fn wallpaper_fit_modes_and_lock_override() {
    let settings = Settings {
        custom_wallpaper: Some("mine.png".into()),
        wallpaper_fit: WallpaperFit::Center,
        lock_wallpaper_sync: false,
        ..Default::default()
    };
    let lock = Selection::new(&settings, true);
    assert_eq!(lock.custom, None);
    assert_eq!(lock.fit, WallpaperFit::Fill);
    let image = RgbaImage::from_pixel(4, 2, image::Rgba([255; 4]));
    for (mode, count) in [
        (WallpaperFit::Fill, 36),
        (WallpaperFit::Fit, 18),
        (WallpaperFit::Stretch, 36),
        (WallpaperFit::Center, 8),
    ] {
        let out = render_image(image.clone(), "test".into(), 6, 6, mode, 1.).unwrap();
        assert_eq!(
            out.pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[0] == 255)
                .count(),
            count
        );
    }
}
