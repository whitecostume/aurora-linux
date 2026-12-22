//! The shell's MPRIS side: polling, transport and album art.
//!
//! The poller is a background thread owned by [`aurora_mpris::spawn_watch`], so
//! the drawer's 60 fps loop never waits on D-Bus. The same thread decodes the
//! 34 px cover when the track's `mpris:artUrl` changes: decoding a 3000 px JPEG
//! on the UI thread would drop frames, and the design only ever paints a 34 px
//! tile.
//!
//! Everything here degrades to the design's empty card: no session bus, no
//! player, a missing cover or an unsupported image all leave the gradient
//! album tile and the "no media playing" copy in place.

use std::{path::PathBuf, time::Duration};

use anyhow::{Context, Result};
use aurora_mpris::{Control, MediaSnapshot, WatchHandle};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

use crate::IconImage;

/// What the poller sends to the shell's event loop.
pub struct Event {
    /// The player the card should show, or `None` for the empty card.
    pub snapshot: Option<MediaSnapshot>,
    /// The decoded 34 px cover for this snapshot, when it had a usable
    /// `file://` art URL.
    pub art: Option<IconImage>,
}

/// The shell-side state of the media card.
#[derive(Default)]
pub struct MediaCache {
    pub snapshot: Option<MediaSnapshot>,
    pub art: Option<IconImage>,
    /// Whether the first poll has been logged. The empty card is the default,
    /// so an initial `None` would otherwise look unchanged and the integration
    /// test would have no line proving the card reached its empty state.
    pub reported: bool,
    handle: Option<WatchHandle>,
}

impl MediaCache {
    /// Attach the poller once it has started.
    pub fn set_handle(&mut self, handle: WatchHandle) {
        self.handle = Some(handle);
    }

    /// Send a transport command for the player currently on the card.
    ///
    /// The `Can*` check is repeated here because the snapshot the click was
    /// drawn from can be a second old: a player that stopped advertising
    /// `CanGoNext` in the meantime should not receive the call.
    pub fn control(&self, action: Control) -> Result<()> {
        let snapshot = self
            .snapshot
            .as_ref()
            .context("no MPRIS player is on the card")?;
        if !snapshot.allows(action) {
            anyhow::bail!("the player does not allow {}", action.label());
        }
        let handle = self
            .handle
            .as_ref()
            .context("the MPRIS poller is not running")?;
        handle.control(&snapshot.player, action)
    }

    /// Ask the player currently on the card to raise its main window.
    pub fn raise(&self) -> Result<()> {
        let snapshot = self
            .snapshot
            .as_ref()
            .context("no MPRIS player is on the card")?;
        if !snapshot.can_raise {
            anyhow::bail!("the player does not advertise CanRaise");
        }
        let handle = self
            .handle
            .as_ref()
            .context("the MPRIS poller is not running")?;
        handle.raise(&snapshot.player)
    }
}

/// Start the poller, decode art on its thread, and report changes.
pub fn spawn(report: Sender<Event>) -> Result<WatchHandle> {
    // The last art URL this closure decoded. `Some((url, None))` is a cache
    // miss as well: a broken cover must not be decoded on every poll.
    let mut art: Option<(String, Option<IconImage>)> = None;
    aurora_mpris::spawn_watch(Duration::from_secs(1), move |snapshot| {
        let url = snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.art_url.clone());
        if art.as_ref().map(|(cached, _)| cached.as_str()) != url.as_deref() {
            let decoded = url.as_deref().and_then(load_art);
            match (&url, &decoded) {
                (Some(url), Some(_)) => eprintln!("media art loaded: {url}"),
                (Some(url), None) => eprintln!("media art unavailable: {url}"),
                (None, _) => {}
            }
            art = url.map(|url| (url, decoded));
        }
        let cover = art.as_ref().and_then(|(_, art)| art.clone());
        let _ = report.send(Event {
            snapshot,
            art: cover,
        });
    })
}

/// Decode a cover for the design's 34 px `.album` tile.
///
/// `ImageReader` also accepts JPEG (the workspace enables that feature); a
/// player's `mpris:artUrl` is usually a JPEG in a cache directory. The image is
/// centre-cropped rather than letterboxed: an album cover is square and the
/// tile must be filled.
fn load_art(url: &str) -> Option<IconImage> {
    let path = file_uri_path(url)?;
    // A player can point `artUrl` at any file. Decode limits stop a
    // decompression bomb from turning one MPRIS property into a gigabyte of
    // shell memory; 8192 px and 64 MiB are far above any album cover.
    let mut reader = image::ImageReader::open(&path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader
        .decode()
        .ok()?
        .resize_to_fill(34, 34, image::imageops::FilterType::Triangle);
    let image = image.to_rgba8();
    let mut pixels = Vec::with_capacity(34 * 34 * 4);
    for pixel in image.pixels() {
        let [r, g, b, a] = pixel.0;
        pixels.extend_from_slice(&[r, g, b, a]);
    }
    Some(IconImage {
        width: 34,
        height: 34,
        pixels,
    })
}

/// Turn an MPRIS `file://` URL into a local path.
///
/// `artUrl` is a URI, not a path: a cover in `~/Music` arrives as
/// `file:///home/me/Music/%E5%B0%81%E9%9D%A2.png`. Decoding the escapes is
/// required for any non-ASCII title, which is the normal case for this
/// desktop's languages.
fn file_uri_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // `file://localhost/path` is the other spelling the URI specification
    // allows; every real player uses the empty-authority form.
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let mut bytes = Vec::with_capacity(rest.len());
    let mut input = rest.bytes();
    while let Some(byte) = input.next() {
        if byte == b'%' {
            let high = hex(input.next()?)?;
            let low = hex(input.next()?)?;
            bytes.push(high * 16 + low);
        } else {
            bytes.push(byte);
        }
    }
    Some(PathBuf::from(String::from_utf8_lossy(&bytes).into_owned()))
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// The decoded path, for the URI tests above.
#[cfg(test)]
fn decode_for_test(url: &str) -> Option<String> {
    file_uri_path(url).map(|path| path.display().to_string())
}

#[cfg(test)]
mod tests {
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
        let path =
            std::env::temp_dir().join(format!("aurora-mpris-art-{}.png", std::process::id()));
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
}
