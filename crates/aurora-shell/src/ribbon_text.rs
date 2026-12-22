//! Shared Skia typography for the live ribbon and launcher.
//! Installed images load the vendored faces from `/usr/share/fonts/aurora` so
//! metrics stay pinned to Chromium; development hosts without that directory
//! fall back to Skia's FontConfig manager.
use super::{Region, ribbon_canvas::RibbonCanvas};
use aurora_scene::text::SkiaTextRenderer;
use aurora_text::{TextBitmap, TextColor, TextRenderer, TextStyle};
use std::path::PathBuf;

pub struct RibbonText {
    engine: SkiaTextRenderer,
    packaged_fonts: bool,
    runs: std::collections::VecDeque<Run>,
}

struct Run {
    text: String,
    style: TextStyle,
    color: [u8; 4],
    bitmap: Option<TextBitmap>,
}

fn find_packaged_fonts() -> Option<SkiaTextRenderer> {
    #[cfg(feature = "skia-clock-test")]
    if let Some(dir) = std::env::var_os("AURORA_TEST_FONT_DIR") {
        let path = PathBuf::from(dir);
        return SkiaTextRenderer::from_dir(&path)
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
        if let Ok(engine) = SkiaTextRenderer::from_dir(dir) {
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
            None => (SkiaTextRenderer::from_system(), false),
        };
        Self {
            engine,
            packaged_fonts,
            runs: Default::default(),
        }
    }

    pub fn engine(&self) -> &SkiaTextRenderer {
        &self.engine
    }

    pub fn engine_mut(&mut self) -> &mut SkiaTextRenderer {
        &mut self.engine
    }

    pub fn backend_label(&self) -> &'static str {
        if self.packaged_fonts {
            "skia"
        } else {
            "skia-system"
        }
    }

    // The app title is untrusted. Cap retained strings and never allocate a
    // screen-spanning unbounded bitmap from a long client-supplied title.
    fn run(&mut self, text: &str, style: TextStyle, color: [u8; 4]) -> Option<&TextBitmap> {
        if text.is_empty() || text.len() > 512 {
            return None;
        }
        if let Some(i) = self
            .runs
            .iter()
            .position(|r| r.text == text && r.style == style && r.color == color)
        {
            return self.runs[i].bitmap.as_ref();
        }
        if self.runs.len() >= 32 {
            self.runs.pop_front();
        }
        self.runs.push_back(Run {
            text: text.into(),
            style,
            color,
            bitmap: self.engine.try_single_line(text, style, color),
        });
        self.runs.back()?.bitmap.as_ref()
    }

    pub fn input<'a>(
        &'a mut self,
        fallback: &'a mut TextRenderer,
        role: &str,
        text: &str,
        style: &aurora_text::InputStyle<'_>,
    ) -> &'a mut dyn aurora_text::InputRenderer {
        let text_style = TextStyle::new(style.font_size, style.line_height, "Inter");
        if self.engine.has_all_glyphs(text, text_style) {
            if aurora_text::LayoutDump::from_env().enabled() {
                println!("{role} backend={}", self.backend_label());
            }
            return &mut self.engine;
        }
        fallback
    }

    pub fn width(
        &mut self,
        fallback: &mut TextRenderer,
        text: &str,
        style: TextStyle,
        color: TextColor,
    ) -> i32 {
        self.run(text, style, color.as_rgba()).map_or_else(
            || fallback.measure_styled(text, style).ceil() as i32,
            |b| b.width as i32,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        fallback: &mut TextRenderer,
        canvas: &mut RibbonCanvas<'_>,
        role: &str,
        text: &str,
        style: TextStyle,
        color: TextColor,
        bounds: Region,
        center: bool,
    ) {
        let rgba = color.as_rgba();
        let width = bounds.width as f32;
        let label = self.backend_label();
        let run = self.run(text, style, rgba);
        if aurora_text::LayoutDump::from_env().enabled() {
            println!(
                "ribbon {role} backend={} width={width}",
                if run.is_some() { label } else { "current" }
            );
        }
        if let Some(bitmap) = run {
            let x = if center {
                bounds.x + ((bounds.width - bitmap.width as f64) * 0.5).max(0.)
            } else {
                bounds.x
            };
            let y = if center {
                bounds.y + (bounds.height - style.line_height as f64) * 0.5
            } else {
                bounds.y
            };
            if bitmap.width as f32 <= width {
                canvas.blend_bitmap(bitmap, x.round() as i32, y.round() as i32);
                return;
            }
            let clipped = self.engine.rasterize_styled(text, style, rgba, width);
            canvas.blend_bitmap(&clipped, x.round() as i32, y.round() as i32);
            return;
        }
        let (x, y, span) = if center {
            let rect = aurora_text::layout::text_rect(
                fallback,
                text,
                style,
                bounds.rect(),
                aurora_text::layout::Align::Center,
            );
            (rect.x as i32, rect.y as i32, width.max(rect.width))
        } else {
            (bounds.x as i32, bounds.y as i32, width)
        };
        let bitmap = fallback.rasterize_styled(text, style, rgba, span);
        canvas.blend_bitmap(&bitmap, x, y);
    }
}
