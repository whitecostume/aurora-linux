//! Shared Skia typography for the live ribbon and launcher.
//! Installed images load the vendored faces from `/usr/share/fonts/aurora` so
//! metrics stay pinned to Chromium; development hosts without that directory
//! fall back to Skia's FontConfig manager.

use aurora_text::{TextColor, TextStyle};
use std::path::PathBuf;

pub struct RibbonText {
    engine: aurora_text::TextRenderer,
    packaged_fonts: bool,
}

fn find_packaged_fonts() -> Option<aurora_text::TextRenderer> {
    #[cfg(feature = "skia-clock-test")]
    if let Some(dir) = std::env::var_os("AURORA_TEST_FONT_DIR") {
        let path = PathBuf::from(dir);
        return aurora_text::TextRenderer::from_dir(&path)
            .map_err(|err| {
                eprintln!(
                    "Skia packaged fonts unavailable at {}, using system FontConfig: {err:#}",
                    path.display()
                );
            })
            .ok();
    }

    let mut candidates = vec![PathBuf::from("/usr/share/fonts/aurora")];
    if let Some(dirs) = std::env::var_os("XDG_DATA_DIRS") {
        for dir in std::env::split_paths(&dirs) {
            let candidate = dir.join("fonts/aurora");
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
    }
    for dir in &candidates {
        if let Ok(engine) = aurora_text::TextRenderer::from_dir(dir) {
            return Some(engine);
        }
    }
    eprintln!(
        "Skia packaged fonts unavailable in /usr/share/fonts/aurora, using system FontConfig"
    );
    None
}

impl RibbonText {
    pub fn new() -> Self {
        let (engine, packaged_fonts) = match find_packaged_fonts() {
            Some(engine) => (engine, true),
            None => (aurora_text::TextRenderer::from_system(), false),
        };
        Self {
            engine,
            packaged_fonts,
        }
    }

    pub fn engine(&self) -> &aurora_text::TextRenderer {
        &self.engine
    }

    pub fn engine_mut(&mut self) -> &mut aurora_text::TextRenderer {
        &mut self.engine
    }

    pub fn backend_label(&self) -> &'static str {
        if self.packaged_fonts {
            "skia"
        } else {
            "skia-system"
        }
    }

    pub fn width(&mut self, text: &str, style: TextStyle, _color: TextColor) -> i32 {
        if text.is_empty() {
            return 0;
        }
        self.engine.measure_styled(text, style).ceil() as i32
    }
}
