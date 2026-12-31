use super::*;
use std::thread;

#[test]
fn plain_file_urls_become_paths() {
    assert_eq!(
        decode_for_test("file:///home/aurora/Music/cover.png").as_deref(),
        Some("/home/aurora/Music/cover.png")
    );
}

#[test]
fn percent_escapes_are_decoded() {
    assert_eq!(
        decode_for_test("file:///tmp/%E5%B0%81%E9%9D%A2.png").as_deref(),
        Some("/tmp/封面.png")
    );
    // A literal space and a plus sign are not form encoding.
    assert_eq!(
        decode_for_test("file:///tmp/a%20b+c.png").as_deref(),
        Some("/tmp/a b+c.png")
    );
}

#[test]
fn localhost_authority_is_accepted() {
    assert_eq!(
        decode_for_test("file://localhost/tmp/cover.png").as_deref(),
        Some("/tmp/cover.png")
    );
}

#[test]
fn non_file_and_malformed_urls_are_rejected() {
    assert_eq!(decode_for_test("https://example.com/cover.png"), None);
    assert_eq!(decode_for_test("file://relative/cover.png"), None);
    assert_eq!(decode_for_test("file:///tmp/bad%zz.png"), None);
    assert_eq!(decode_for_test("file:///tmp/short%2"), None);
}

#[test]
fn a_missing_art_file_is_none_not_a_panic() {
    assert!(load_art("file:///definitely/not/a/cover.png").is_none());
    assert!(load_art("not-a-url").is_none());
}

#[test]
fn a_real_png_cover_is_centre_cropped_to_the_design_tile() {
    let path = std::env::temp_dir().join(format!("aurora-mpris-art-{}.png", std::process::id()));
    // Not square: `resize_to_fill` must crop rather than letterbox.
    image::RgbaImage::from_pixel(60, 20, image::Rgba([255, 0, 170, 255]))
        .save(&path)
        .expect("writing the cover fixture");
    let art = load_art(&format!("file://{}", path.display())).expect("a decodable cover");
    assert_eq!((art.width, art.height), (34, 34));
    let centre = ((17 * 34 + 17) * 4) as usize;
    assert_eq!(&art.pixels[centre..centre + 4], &[255, 0, 170, 255]);
    let _ = std::fs::remove_file(path);
}

#[test]
fn the_poller_is_a_background_thread() {
    // The shell must never wait on a bus from its paint path. This is a
    // cheap guard against a refactor that calls `MprisClient::snapshot`
    // inline: `spawn` returns immediately even with an unreachable bus.
    let started = std::time::Instant::now();
    let (tx, _rx) = std::sync::mpsc::channel();
    let handle = aurora_mpris::spawn_watch(Duration::from_millis(100), move |_| {
        let _ = tx.send(());
    })
    .expect("the poller thread starts");
    assert!(started.elapsed() < Duration::from_secs(1));
    drop(handle);
    // The test process ends with the detached poller; nothing to join.
    thread::sleep(Duration::from_millis(10));
}
