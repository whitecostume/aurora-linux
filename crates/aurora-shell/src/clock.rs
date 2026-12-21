//! Optional SkParagraph renderer for the live ribbon clock.
use aurora_scene::text::SkiaTextRenderer;
use aurora_text::{TextBitmap, TextStyle};

pub struct Clock {
    engine: Option<SkiaTextRenderer>,
    last: Option<Run>,
}

struct Run {
    text: String,
    font_size: f32,
    color: [u8; 4],
    bitmap: Option<TextBitmap>,
}

impl Clock {
    pub fn new() -> Self {
        let dir = std::path::PathBuf::from("/usr/share/fonts/aurora");
        #[cfg(feature = "skia-clock-test")]
        let dir = std::env::var_os("AURORA_TEST_FONT_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or(dir);
        let engine = match SkiaTextRenderer::from_dir(&dir) {
            Ok(engine) => Some(engine),
            Err(error) => {
                eprintln!("Skia clock unavailable, using system text renderer: {error:#}");
                None
            }
        };
        Self { engine, last: None }
    }

    // A ribbon can repaint on every hover or animation frame. Only a new
    // minute, locale, text size or foreground needs a new clock bitmap.
    pub fn render(&mut self, text: &str, style: TextStyle, color: [u8; 4]) -> Option<&TextBitmap> {
        let engine = self.engine.as_ref()?;
        if !self.last.as_ref().is_some_and(|run| {
            run.text == text && run.font_size == style.font_size && run.color == color
        }) {
            let bitmap = engine.try_single_line(text, style, color);
            self.last = Some(Run {
                text: text.to_owned(),
                font_size: style.font_size,
                color,
                bitmap,
            });
        }
        self.last.as_ref()?.bitmap.as_ref()
    }
}
