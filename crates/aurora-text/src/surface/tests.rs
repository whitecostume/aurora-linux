use super::*;

#[test]
fn press_clips_to_the_frame_and_replaces_premultiplied_pixels() {
    let mut pixels = [7, 12, 31, 64].repeat(10 * 9);
    pixels[4 * 44..4 * 45].copy_from_slice(&[0, 0, 128, 128]);
    for row in pixels.as_chunks_mut::<40>().0 {
        row[36..].copy_from_slice(&[88, 0, 0, 255]);
    }
    shrink_region(&mut pixels, 10, 9, Rect::new(-1., -1., 10., 10.), 0.5);
    assert_eq!(&pixels[4 * 44..4 * 45], &[0, 0, 128, 128]);
    for row in pixels.as_chunks::<40>().0 {
        assert_eq!(&row[..4], &[7, 12, 31, 64]);
        assert_eq!(&row[32..36], &[7, 12, 31, 64]);
        assert_eq!(&row[36..], &[88, 0, 0, 255]);
    }
}

#[test]
fn gradient_weights_are_independent_of_aspect_ratio() {
    let mut page = RasterSurface::new_transparent(101, 11);
    let black = Color::rgb(0, 0, 0);
    let white = Color::rgb(255, 255, 255);
    page.fill_linear_gradient(
        Rect::new(0., 0., 101., 11.),
        0.,
        0.5,
        [(0., black), (0.5, white), (1., black)],
    );
    let pixels = page.into_pixels();
    let red = |x: usize, y: usize| pixels[4 * (101 * y + x)];
    assert_eq!(red(50, 5), 255);
    assert!(red(0, 10) > 240 && red(100, 0) > 240);
    assert!(red(0, 0) < 15 && red(100, 10) < 15);
}

#[test]
fn radial_gradient_restores_clip_and_transform() {
    let mut page = RasterSurface::new_transparent(32, 20);
    page.fill_radial_gradient(
        Rect::new(2., 2., 25., 15.),
        6.,
        (0.5, 0.5),
        (0.4, 0.4),
        [Color::rgb(255, 0, 0), Color::rgb(0, 0, 255)],
    );
    page.fill_rect(31, 19, 1, 1, Color::rgb(0, 255, 0));
    let pixels = page.into_pixels();
    let pixel = |x: usize, y: usize| {
        let i = 4 * (32 * y + x);
        &pixels[i..i + 4]
    };
    assert_eq!(pixel(2, 2), [0; 4]);
    assert_eq!(pixel(14, 9), [255, 0, 0, 255]);
    assert_eq!(pixel(14, 16), [0, 0, 255, 255]);
    assert_eq!(pixel(31, 19), [0, 255, 0, 255]);
}

#[test]
fn gradient_reaches_both_endpoints() {
    for h in [1, 2, 37] {
        let pixels = RasterSurface::new(1, h, Palette::DARK).into_pixels();
        let bottom = if h == 1 {
            Palette::DARK.background_top
        } else {
            Palette::DARK.background_bottom
        };
        assert_eq!(pixels[..4], Palette::DARK.background_top.as_rgba());
        assert_eq!(pixels[pixels.len() - 4..], bottom.as_rgba());
    }
}

#[test]
fn shm_is_premultiplied_bgra_and_never_writes_past_the_frame() {
    let mut page = RasterSurface::new_transparent(1, 1);
    page.fill_rect(0, 0, 1, 1, Color::rgba(255, 0, 0, 128));
    let mut output = [11; 8];
    assert!(page.write_argb8888(&mut output[..3]).is_err());
    page.write_argb8888(&mut output).unwrap();
    assert_eq!(output, [0, 0, 128, 128, 11, 11, 11, 11]);
    page.composite_argb8888(
        &mut output,
        (2, 1),
        (1, 0),
        1.,
        0.5,
        Color::rgba(0, 0, 0, 0),
    )
    .unwrap();
    assert_eq!(output, [0, 0, 0, 0, 0, 0, 64, 64]);
}
