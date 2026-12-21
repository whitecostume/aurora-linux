//! Shared typography for the live ribbon. The fallback always measures
//! the same run it paints, including when a packaged face lacks a glyph.
use super::{Region, ribbon_canvas::RibbonCanvas};
use aurora_text::{TextBitmap, TextColor, TextRenderer, TextStyle};

#[cfg(feature = "skia-ribbon")]
use aurora_scene::text::SkiaTextRenderer;

pub struct RibbonText {
    #[cfg(feature = "skia-ribbon")]
    engine: Option<SkiaTextRenderer>,
    #[cfg(feature = "skia-ribbon")]
    runs: std::collections::VecDeque<Run>,
}

#[cfg(feature = "skia-ribbon")]
struct Run {
    text: String,
    style: TextStyle,
    color: [u8; 4],
    bitmap: Option<TextBitmap>,
}

impl RibbonText {
    pub fn new() -> Self {
        #[cfg(feature = "skia-ribbon")]
        let engine = {
            let dir = std::path::PathBuf::from("/usr/share/fonts/aurora");
            #[cfg(feature = "skia-clock-test")]
            let dir = std::env::var_os("AURORA_TEST_FONT_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or(dir);
            SkiaTextRenderer::from_dir(&dir)
                .map_err(|err| {
                    eprintln!("Skia ribbon unavailable, using system text renderer: {err:#}");
                })
                .ok()
        };
        Self {
            #[cfg(feature = "skia-ribbon")]
            engine,
            #[cfg(feature = "skia-ribbon")]
            runs: Default::default(),
        }
    }

    // The app title is untrusted. Cap retained strings and never allocate a
    // screen-spanning unbounded bitmap from a long client-supplied title.
    #[cfg(feature = "skia-ribbon")]
    fn run(&mut self, text: &str, style: TextStyle, color: [u8; 4]) -> Option<&TextBitmap> {
        let engine = self.engine.as_ref()?;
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
            bitmap: engine.try_single_line(text, style, color),
        });
        self.runs.back()?.bitmap.as_ref()
    }

    #[cfg(not(feature = "skia-ribbon"))]
    fn run(&mut self, _: &str, _: TextStyle, _: [u8; 4]) -> Option<&TextBitmap> {
        None
    }

    pub fn input<'a>(
        &'a mut self,
        fallback: &'a mut TextRenderer,
        text: &str,
        style: &aurora_text::InputStyle<'_>,
    ) -> &'a mut dyn aurora_text::InputRenderer {
        #[cfg(feature = "skia-ribbon")]
        if let Some(engine) = &mut self.engine {
            let mut run = engine.layout(
                text,
                TextStyle::new(style.font_size, style.line_height, "Inter"),
                [0; 4],
                f32::INFINITY,
                false,
            );
            if run.unresolved_glyphs() == Some(0) {
                if aurora_text::LayoutDump::from_env().enabled() {
                    println!("launcher search backend=skia");
                }
                return engine;
            }
        }
        #[cfg(not(feature = "skia-ribbon"))]
        let _ = (text, style);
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
        let run = self.run(text, style, rgba);
        if aurora_text::LayoutDump::from_env().enabled() {
            println!(
                "ribbon {role} backend={} width={width}",
                if run.is_some() { "skia" } else { "current" }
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
            #[cfg(feature = "skia-ribbon")]
            if let Some(engine) = &self.engine {
                let clipped = engine.rasterize_styled(text, style, rgba, width);
                canvas.blend_bitmap(&clipped, x.round() as i32, y.round() as i32);
                return;
            }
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
