use super::*;

fn solid(width: u32, height: u32, pixel: [u8; 4]) -> Vec<u8> {
    pixel
        .iter()
        .copied()
        .cycle()
        .take((width * height * 4) as usize)
        .collect()
}

#[test]
fn a_matching_aspect_ratio_copies_every_pixel() {
    let source = solid(4, 4, [1, 2, 3, 255]);
    let out = cover_crop(&source, 4, 4, 4, 4, 1.0).expect("valid input crops");
    assert_eq!(out.len(), 4 * 4 * 4);
    assert_eq!(out, source);
}

#[test]
fn a_wider_source_is_cropped_at_the_sides_not_letterboxed() {
    // 16:9 source (32×18) into a 16:10 target (10×10): the height fills,
    // so the window is 18*10/10 = 18 wide, centred at x=7.
    let mut source = vec![0u8; 32 * 18 * 4];
    // Paint a distinct left and right band so a wrong crop is visible.
    for y in 0..18 {
        for x in 0..32 {
            let index = ((y * 32 + x) * 4) as usize;
            let value = if !(7..25).contains(&x) { 255 } else { 10 };
            source[index..index + 4].copy_from_slice(&[value, value, value, 255]);
        }
    }
    let out = cover_crop(&source, 32, 18, 10, 10, 1.0).expect("valid input crops");
    assert_eq!(out.len(), 10 * 10 * 4);
    // The centre columns came from the middle of the source, so no pixel
    // may be the band value.
    for chunk in out.as_chunks::<4>().0 {
        assert_eq!(chunk[0], 10, "the crop must not include the side bands");
    }
}

#[test]
fn a_taller_source_is_cropped_at_the_top_and_bottom() {
    let mut source = vec![0u8; 18 * 32 * 4];
    for y in 0..32 {
        for x in 0..18 {
            let index = ((y * 18 + x) * 4) as usize;
            let value = if !(7..25).contains(&y) { 255 } else { 10 };
            source[index..index + 4].copy_from_slice(&[value, value, value, 255]);
        }
    }
    let out = cover_crop(&source, 18, 32, 10, 10, 1.0).expect("valid input crops");
    for chunk in out.as_chunks::<4>().0 {
        assert_eq!(
            chunk[0], 10,
            "the crop must not include the top/bottom bands"
        );
    }
}

#[test]
fn degenerate_sizes_are_refused_instead_of_panicking() {
    let source = solid(2, 2, [0, 0, 0, 255]);
    assert!(cover_crop(&source, 0, 2, 4, 4, 1.0).is_none());
    assert!(cover_crop(&source, 2, 2, 0, 4, 1.0).is_none());
    assert!(cover_crop(&source, 2, 2, 4, 0, 1.0).is_none());
    // A buffer shorter than the stated dimensions is a caller bug; return
    // rather than read out of bounds.
    assert!(cover_crop(&source[..4], 2, 2, 4, 4, 1.0).is_none());
}

#[test]
fn the_alpha_channel_survives_the_crop() {
    let source = solid(3, 3, [10, 20, 30, 128]);
    let out = cover_crop(&source, 3, 3, 2, 2, 1.0).expect("valid input crops");
    assert_eq!(out.len(), 2 * 2 * 4);
    for chunk in out.as_chunks::<4>().0 {
        assert_eq!(chunk, &[10, 20, 30, 128]);
    }
}

#[test]
fn candidates_prefer_the_user_directory_and_the_larger_export() {
    let list = candidates(Studio::Dark);
    assert!(!list.is_empty());
    // Never both: the loader stops at the first decodable file.
    let first = list.first().unwrap().to_string_lossy().to_string();
    assert!(first.contains("studio-dark"), "got {first}");
    assert!(first.ends_with("3840x2160.png"), "got {first}");
    assert!(
        list.iter()
            .all(|p| p.to_string_lossy().contains("studio-dark"))
    );
}

#[test]
fn the_settings_choice_selects_the_expected_wallpaper() {
    use crate::settings::{Settings, Wallpaper};

    let dark = Settings {
        dark: true,
        ..Default::default()
    };
    assert_eq!(studio_for(&dark), Studio::Dark, "auto follows a dark theme");
    let light = Settings {
        dark: false,
        ..Default::default()
    };
    assert_eq!(studio_for(&light), Studio::Light);

    // An explicit pick beats the theme in both directions.
    let light_on_dark = Settings {
        dark: true,
        wallpaper: Wallpaper::Light,
        ..Default::default()
    };
    assert_eq!(
        studio_for(&light_on_dark),
        Studio::Light,
        "an explicit pick beats the theme"
    );
    let dark_on_light = Settings {
        dark: false,
        wallpaper: Wallpaper::Dark,
        ..Default::default()
    };
    assert_eq!(studio_for(&dark_on_light), Studio::Dark);
}
