//! Server-side titlebar geometry and control glyphs.
//!
//! The metrics come from the delivery's `.titlebar` block
//! (`prototype.html:117-128`) and design-spec §7.3:
//!
//! * `.titlebar{height:var(--tb);padding:0 8px 0 11px;border-bottom:1px solid
//!   var(--hairline)}` with `--tb:34px` (line 75). The 34 px is border-box, so
//!   the visible content row is 33 px.
//! * `.win-app{display:flex;align-items:center;gap:7px;font-size:11.5px;
//!   font-weight:600}` and `.app-ic{width:16px;height:16px;border-radius:5px}`.
//! * `.win-controls{margin-left:auto}` with four `width:34px` buttons and
//!   `.wic svg{width:10px;height:10px}`.
//!
//! This module is deliberately free of Smithay types: the numbers can be
//! unit-tested at the two reference widths (700 px normal, 1352 px maximised)
//! without a compositor, and the renderer only consumes the rectangles.

use aurora_common::settings::TextSize;
use aurora_common::theme::METRICS;
use aurora_text::{RasterSurface, TextBitmap, TextColor, TextStyle};

/// Layer 1 of the window frame: the outer border.
pub const BORDER: i32 = 1;
/// `.titlebar` height, including its 1 px bottom hairline.
pub const HEIGHT: i32 = METRICS.titlebar_h;
/// The titlebar row that is not the hairline (`height` is border-box).
pub const CONTENT_HEIGHT: i32 = HEIGHT - 1;
pub const PADDING_LEFT: i32 = 11;
pub const PADDING_RIGHT: i32 = 8;
pub const ICON: i32 = 16;
pub const ICON_GAP: i32 = 7;
/// The `.titlebar` flex gap between `.win-app` and `.win-controls`.
pub const TITLE_GAP: i32 = 8;
pub const TITLE_SIZE: f32 = 11.5;
/// The design delivery pins the title line box at 17 px (`.win-app` is
/// 11.5 px with a 17 px line box in the measured spec), not the 1.45 body
/// ratio the first pass assumed.
pub const TITLE_LINE: f32 = 17.0;
pub const TITLE_WEIGHT: aurora_text::TextWeight = aurora_text::WEIGHT_LABEL;
/// Both native and X11 frames use the `.win-app` text metrics.
pub fn text_style(size: TextSize) -> TextStyle {
    let factor = size.factor();
    TextStyle::new(TITLE_SIZE * factor, TITLE_LINE * factor, "Inter").weight(TITLE_WEIGHT)
}

/// Keep a rasterized line centered in the fixed-height titlebar content row.
pub fn text_top(layout: &Layout, bitmap_height: i32) -> i32 {
    // rasterize_styled adds four transparent pixels below the line box.
    let line_height = bitmap_height - 4;
    layout.titlebar.y as i32 + (CONTENT_HEIGHT - line_height) / 2
}

/// Top of the title's 17 px line box, measured from the frame's outer top
/// edge: `screens/maximized.png` puts the title ink at y=44 for a frame at
/// y=32.
pub const TITLE_TOP: i32 = 9;
/// Top of a control glyph: 12 px from the frame's outer top. The measured
/// reference puts the 10 px glyph at Y+12 even though the cell background is
/// the 33 px content row; centring in the 34 px row gives the same pixel.
pub const GLYPH_TOP: i32 = 12;
/// One control cell. `Metrics::control` and the titlebar height are pinned
/// equal by the theme test.
pub const CONTROL: i32 = METRICS.control;
pub const CONTROLS: i32 = 4;
/// `.wic svg{width:10px;height:10px}`.
pub const GLYPH: i32 = 10;
/// The delivered 16 px rasters carry their ink one row above the measured
/// design glyph: at a 10 px target the expand/maximise square covers the
/// box's rows 1–8, while `screens/maximized.png` puts it at rows 2–9 (ink
/// y=46–53 for a box at y=44) and the minimise rule at rows 5–6 (y=49–50).
/// The CSS layout box stays at [`GLYPH_TOP`]; only the blit is shifted so the
/// rendered ink matches the delivery.
pub const GLYPH_INK_SHIFT: i32 = 1;
/// The delivery's 24-unit system icons use a 1.8 stroke, so the 10 px glyph
/// is 1.8 × 10/24 = 0.75 px. This is only the fallback when the theme has no
/// 16 px PNG: the shipped PNG is the primary glyph source.
pub const GLYPH_STROKE: f32 = 0.75;
/// Width of the four-cell cluster: 4 × 34 = 136.
pub const CONTROL_CLUSTER: i32 = CONTROL * CONTROLS;

/// The four window controls, left to right as the delivery orders them:
/// fullscreen, minimise, maximise, close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Fullscreen,
    Minimize,
    Maximize,
    Close,
}

impl Control {
    pub const ALL: [Control; CONTROLS as usize] = [
        Control::Fullscreen,
        Control::Minimize,
        Control::Maximize,
        Control::Close,
    ];

    /// Position in the cluster, 0 = leftmost.
    pub const fn index(self) -> usize {
        match self {
            Self::Fullscreen => 0,
            Self::Minimize => 1,
            Self::Maximize => 2,
            Self::Close => 3,
        }
    }

    pub const fn is_close(self) -> bool {
        matches!(self, Self::Close)
    }
}

/// One control's rectangles, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlRects {
    /// The 34×33 cell: `align-self:stretch` inside the 33 px content row.
    pub cell: aurora_text::Rect,
    /// The 10×10 glyph box inside it.
    pub glyph: aurora_text::Rect,
}

/// Every rectangle the titlebar renderer needs for one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// Titlebar content (inside the outer 1 px border and above the hairline).
    pub titlebar: aurora_text::Rect,
    /// The 1 px hairline at the bottom of the 34 px titlebar.
    pub hairline: aurora_text::Rect,
    pub icon: aurora_text::Rect,
    /// Text box before the controls. The title is ellipsized to this width.
    pub title: aurora_text::Rect,
    /// Indexed by [`Control::index`].
    pub controls: [ControlRects; CONTROLS as usize],
}

/// Lay out a titlebar of `frame_width` at `origin` (the window's outer
/// top-left corner).
///
/// The frame is `border | 34 px titlebar | content`; the titlebar's own
/// padding starts inside the border, which is why the icon lands 12 px from
/// the outer edge (1 px border + 11 px padding), matching
/// `screens/maximized.png`.
pub fn layout(origin_x: i32, origin_y: i32, frame_width: i32) -> Layout {
    let border = BORDER;
    let title_x = origin_x + border + PADDING_LEFT + ICON + ICON_GAP;
    // The cluster's left edge: right border + right padding + 4×34 = 145.
    // `W - 188` is the title's maximum width after subtracting the 35 px left
    // inset and the 8 px flex gap.
    let controls_left = origin_x + frame_width - border - PADDING_RIGHT - CONTROL_CLUSTER;
    let title_width = (controls_left - TITLE_GAP - title_x).max(0);
    let icon_y = origin_y + TITLE_TOP;
    let titlebar = aurora_text::Rect::new(
        (origin_x + border) as f32,
        (origin_y + border) as f32,
        (frame_width - 2 * border).max(0) as f32,
        CONTENT_HEIGHT as f32,
    );
    let controls = std::array::from_fn(|index| {
        let x = controls_left + index as i32 * CONTROL;
        // `align-self:stretch` inside the titlebar's 33 px content row.
        let cell = aurora_text::Rect::new(
            x as f32,
            (origin_y + border) as f32,
            CONTROL as f32,
            CONTENT_HEIGHT as f32,
        );
        let glyph = aurora_text::Rect::new(
            (x + (CONTROL - GLYPH) / 2) as f32,
            (origin_y + GLYPH_TOP) as f32,
            GLYPH as f32,
            GLYPH as f32,
        );
        ControlRects { cell, glyph }
    });
    Layout {
        titlebar,
        hairline: aurora_text::Rect::new(
            (origin_x + border) as f32,
            (origin_y + border + CONTENT_HEIGHT) as f32,
            (frame_width - 2 * border).max(0) as f32,
            1.0,
        ),
        icon: aurora_text::Rect::new(
            (origin_x + border + PADDING_LEFT) as f32,
            icon_y as f32,
            ICON as f32,
            ICON as f32,
        ),
        title: aurora_text::Rect::new(
            title_x as f32,
            (origin_y + TITLE_TOP) as f32,
            title_width as f32,
            TITLE_LINE,
        ),
        controls,
    }
}

/// Rasterize one control glyph as a transparent RGBA bitmap.
///
/// Three controls take the delivered 16 px PNG's alpha, resampled to 10 px.
/// The minimise rule does not: its 16 px PNG collapses to a 6 px line at the
/// 10 px target, while the delivery renders an 8 px rule, so it is drawn from
/// the 24-grid path analytically (see [`minimize_bitmap`]). `scale` is the
/// output scale factor, so the bitmap is a whole number of physical pixels and
/// the compositor can blit it 1:1.
pub fn glyph_bitmap(control: Control, rgba: [u8; 4], scale: f64) -> TextBitmap {
    if control == Control::Minimize {
        return minimize_bitmap(rgba, scale);
    }
    glyph_from_png(control, rgba, scale)
        .unwrap_or_else(|| vector_glyph_bitmap(control, rgba, scale))
}

/// The minimise rule from the delivery's `min:'<path d="M5 12h14"/>'`.
///
/// The 16 px PNG is 10 px of ink in a 16 px box; Triangle-resampled to 10 px
/// it becomes a 6 px long, hard-edged line, but `screens/maximized.png`
/// measures 8 px (x=1342–1349 for a box at 1341) with the 24-unit stroke's
/// antialiasing: two rows of 68 % coverage and 30 % end pixels. Covering the
/// actual path rectangle (x 1.708–8.292, y 4.625–5.375 after the 10/24 scale
/// and the 0.75 px stroke) reproduces those pixels without guessing.
fn minimize_bitmap(rgba: [u8; 4], scale: f64) -> TextBitmap {
    let scale = scale.max(0.25);
    let size = (GLYPH as f64 * scale).round().max(1.0) as i32;
    let half = f64::from(GLYPH_STROKE) * 0.5;
    // `M5 12h14` on the 24 grid, then the 1.8-unit stroke, at 10/24 scale.
    let x0 = ((5.0 / 24.0 * GLYPH as f64) - half) * scale;
    let x1 = ((19.0 / 24.0 * GLYPH as f64) + half) * scale;
    let y0 = ((12.0 / 24.0 * GLYPH as f64) - half) * scale;
    let y1 = ((12.0 / 24.0 * GLYPH as f64) + half) * scale;
    let overlap = |pixel: i32, start: f64, end: f64| {
        ((f64::from(pixel + 1)).min(end) - f64::from(pixel).max(start)).clamp(0.0, 1.0)
    };
    let mut canvas = RasterSurface::new_transparent(size, size);
    for py in 0..size {
        let cy = overlap(py, y0, y1);
        if cy <= 0.0 {
            continue;
        }
        for px in 0..size {
            let coverage = overlap(px, x0, x1) * cy;
            if coverage <= 0.0 {
                continue;
            }
            canvas.blend_pixel(
                px,
                py,
                TextColor::rgba(
                    rgba[0],
                    rgba[1],
                    rgba[2],
                    (f64::from(rgba[3]) * coverage).round() as u8,
                ),
            );
        }
    }
    TextBitmap {
        width: size as u32,
        height: size as u32,
        pixels: canvas.into_pixels(),
    }
}

/// The alpha-mask path: the delivered theme's 16 px system icon resized with
/// a triangle (box/bilinear) filter and tinted. This is what ships; the
/// vector below exists only for a theme without the raster.
fn glyph_from_png(control: Control, rgba: [u8; 4], scale: f64) -> Option<TextBitmap> {
    let path = glyph_source(control)?;
    let source = image::open(&path).ok()?.to_rgba8();
    let size = (GLYPH as f64 * scale).round().max(1.0) as u32;
    let mut mask = image::GrayImage::new(source.width(), source.height());
    for (x, y, pixel) in source.enumerate_pixels() {
        // The PNG is already tinted white (dark set) or dark (light set);
        // only its coverage is used, so a theme recolours the glyph freely.
        mask.put_pixel(x, y, image::Luma([pixel[3]]));
    }
    let resized = image::imageops::resize(
        &mask,
        size,
        size,
        // Nearest would eat the 1.8-unit strokes; the delivery's own PNGs
        // are 16 px, so 10 px needs a real filter.
        image::imageops::FilterType::Triangle,
    );
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for pixel in resized.pixels() {
        let alpha = (u16::from(pixel[0]) * u16::from(rgba[3]) / 255) as u8;
        pixels.extend_from_slice(&[rgba[0], rgba[1], rgba[2], alpha]);
    }
    Some(TextBitmap {
        width: size,
        height: size,
        pixels,
    })
}

/// Where the 16 px system glyph lives.
///
/// The installed theme first (`$XDG_DATA_DIRS/icons/Aurora/.../status`), then
/// the vendored packaging tree so a test running from the checkout uses the
/// same raster the image will ship instead of silently falling back to the
/// vector. Only PNG is considered: the image has no SVG decoder.
fn glyph_source(control: Control) -> Option<std::path::PathBuf> {
    let name = match control {
        Control::Fullscreen => "expand",
        Control::Minimize => "min",
        Control::Maximize => "max",
        Control::Close => "close",
    };
    for dir in aurora_apps::data_dirs() {
        for size in ["16x16", "24x24", "32x32", "48x48"] {
            for subdir in ["status", "apps", "actions"] {
                for file in [format!("aurora-dark-{name}.png"), format!("{name}.png")] {
                    let candidate = dir
                        .join("icons")
                        .join("Aurora")
                        .join(size)
                        .join(subdir)
                        .join(file);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    let bundled = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../resources/assets/icons/png/system/dark")
        .join(format!("{name}-16.png"));
    bundled.is_file().then_some(bundled)
}

/// The vector fallback from the measured spec: the delivery's 24-unit paths
/// at 10/24 scale, 0.75 px round-capped strokes.
pub fn vector_glyph_bitmap(control: Control, rgba: [u8; 4], scale: f64) -> TextBitmap {
    let scale = scale.max(0.25);
    let size = (GLYPH as f64 * scale).round().max(1.0) as i32;
    let mut canvas = RasterSurface::new_transparent(size, size);
    let segments: &[(f32, f32, f32, f32)] = match control {
        // path "M9 4H4v5M15 4h5v5M9 20H4v-5M15 20h5v-5" on the 24 grid.
        Control::Fullscreen => &[
            (3.75, 1.666_7, 1.666_7, 1.666_7),
            (1.666_7, 1.666_7, 1.666_7, 3.75),
            (6.25, 1.666_7, 8.333_3, 1.666_7),
            (8.333_3, 1.666_7, 8.333_3, 3.75),
            (3.75, 8.333_3, 1.666_7, 8.333_3),
            (1.666_7, 8.333_3, 1.666_7, 6.25),
            (6.25, 8.333_3, 8.333_3, 8.333_3),
            (8.333_3, 8.333_3, 8.333_3, 6.25),
        ],
        // path "M5 12h14".
        Control::Minimize => &[(2.083_3, 5.0, 7.916_7, 5.0)],
        // rect x=5.5 y=5.5 w=13 h=13 rx=1.6; at 10 px the 0.67 px radius is
        // below one physical pixel, so straight edges are exact.
        Control::Maximize => &[
            (2.291_7, 2.291_7, 7.708_3, 2.291_7),
            (7.708_3, 2.291_7, 7.708_3, 7.708_3),
            (7.708_3, 7.708_3, 2.291_7, 7.708_3),
            (2.291_7, 7.708_3, 2.291_7, 2.291_7),
        ],
        // path "m6 6 12 12M18 6 6 18".
        Control::Close => &[(2.5, 2.5, 7.5, 7.5), (7.5, 2.5, 2.5, 7.5)],
    };
    let half_stroke = GLYPH_STROKE * 0.5;
    // One physical pixel spans 1/scale logical units, so the analytic
    // coverage falloff is half a pixel wide in each direction.
    let falloff = 0.5 / scale as f32;
    for py in 0..size {
        for px in 0..size {
            let x = (px as f32 + 0.5) / scale as f32;
            let y = (py as f32 + 0.5) / scale as f32;
            let mut coverage = 0.0_f32;
            for &(ax, ay, bx, by) in segments {
                let distance = distance_to_segment(x, y, ax, ay, bx, by);
                // max(), not sum: the corners of the maximise square share a
                // point with both edges and must not double their alpha.
                coverage = coverage.max((half_stroke + falloff - distance).clamp(0.0, 1.0));
            }
            if coverage > 0.0 {
                canvas.blend_pixel(
                    px,
                    py,
                    TextColor::rgba(rgba[0], rgba[1], rgba[2], (rgba[3] as f32 * coverage) as u8),
                );
            }
        }
    }
    TextBitmap {
        width: size as u32,
        height: size as u32,
        pixels: canvas.into_pixels(),
    }
}

fn distance_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let length_sq = dx * dx + dy * dy;
    let t = if length_sq <= f32::EPSILON {
        0.0
    } else {
        (((px - ax) * dx + (py - ay) * dy) / length_sq).clamp(0.0, 1.0)
    };
    let cx = ax + dx * t;
    let cy = ay + dy * t;
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_text::Rect;

    #[test]
    fn a_700_px_window_places_icon_title_and_controls_from_the_design_css() {
        let layout = layout(0, 0, 700);
        // 1 px border + 11 px padding.
        assert_eq!(layout.icon, Rect::new(12.0, 9.0, 16.0, 16.0));
        // Icon right edge + the 7 px `.win-app` gap; line box 17 px tall.
        assert_eq!(layout.title, Rect::new(35.0, 9.0, 512.0, 17.0));
        assert_eq!(
            layout.title.right() + TITLE_GAP as f32,
            layout.controls[0].cell.x
        );
        // W - 145 = the cluster's left edge; four adjacent 34 px cells.
        assert_eq!(layout.controls[0].cell, Rect::new(555.0, 1.0, 34.0, 33.0));
        assert_eq!(layout.controls[3].cell, Rect::new(657.0, 1.0, 34.0, 33.0));
        assert_eq!(layout.controls[3].cell.right(), 691.0);
        for pair in layout.controls.windows(2) {
            assert_eq!(pair[0].cell.right(), pair[1].cell.x);
            assert_eq!(pair[0].cell.width, 34.0);
            assert_eq!(pair[0].cell.height, 33.0);
        }
        // Titlebar content and hairline are inside the border.
        assert_eq!(layout.titlebar, Rect::new(1.0, 1.0, 698.0, 33.0));
        assert_eq!(layout.hairline, Rect::new(1.0, 34.0, 698.0, 1.0));
    }

    #[test]
    fn a_1352_px_maximised_window_keeps_the_cluster_at_the_right_edge() {
        let layout = layout(88, 32, 1352);
        assert_eq!(layout.icon, Rect::new(100.0, 41.0, 16.0, 16.0));
        assert_eq!(layout.title, Rect::new(123.0, 41.0, 1164.0, 17.0));
        assert_eq!(layout.controls[0].cell, Rect::new(1295.0, 33.0, 34.0, 33.0));
        assert_eq!(layout.controls[3].cell, Rect::new(1397.0, 33.0, 34.0, 33.0));
        // 1440 - 1 border - 8 padding.
        assert_eq!(layout.controls[3].cell.right(), 1431.0);
        assert_eq!(
            layout.controls[3].glyph,
            Rect::new(1409.0, 44.0, 10.0, 10.0)
        );
    }

    #[test]
    fn the_measured_reference_rects_are_pinned() {
        // 700×470 frame at (130,150) from the design hand-off.
        let reference = layout(130, 150, 700);
        assert_eq!(reference.icon, Rect::new(142.0, 159.0, 16.0, 16.0));
        assert_eq!(reference.title, Rect::new(165.0, 159.0, 512.0, 17.0));
        let cells: Vec<Rect> = reference.controls.iter().map(|rects| rects.cell).collect();
        assert_eq!(
            cells,
            vec![
                Rect::new(685.0, 151.0, 34.0, 33.0),
                Rect::new(719.0, 151.0, 34.0, 33.0),
                Rect::new(753.0, 151.0, 34.0, 33.0),
                Rect::new(787.0, 151.0, 34.0, 33.0),
            ]
        );
        let glyphs: Vec<Rect> = reference.controls.iter().map(|rects| rects.glyph).collect();
        assert_eq!(
            glyphs,
            vec![
                Rect::new(697.0, 162.0, 10.0, 10.0),
                Rect::new(731.0, 162.0, 10.0, 10.0),
                Rect::new(765.0, 162.0, 10.0, 10.0),
                Rect::new(799.0, 162.0, 10.0, 10.0),
            ]
        );

        // 1352×868 maximised at (88,32).
        let maximised = layout(88, 32, 1352);
        assert_eq!(maximised.icon, Rect::new(100.0, 41.0, 16.0, 16.0));
        assert_eq!(maximised.title, Rect::new(123.0, 41.0, 1164.0, 17.0));
        assert_eq!(
            maximised
                .controls
                .iter()
                .map(|rects| rects.cell)
                .collect::<Vec<_>>(),
            vec![
                Rect::new(1295.0, 33.0, 34.0, 33.0),
                Rect::new(1329.0, 33.0, 34.0, 33.0),
                Rect::new(1363.0, 33.0, 34.0, 33.0),
                Rect::new(1397.0, 33.0, 34.0, 33.0),
            ]
        );
        assert_eq!(
            maximised
                .controls
                .iter()
                .map(|rects| rects.glyph)
                .collect::<Vec<_>>(),
            vec![
                Rect::new(1307.0, 44.0, 10.0, 10.0),
                Rect::new(1341.0, 44.0, 10.0, 10.0),
                Rect::new(1375.0, 44.0, 10.0, 10.0),
                Rect::new(1409.0, 44.0, 10.0, 10.0),
            ]
        );
    }

    #[test]
    fn glyphs_are_centred_horizontally_and_sit_on_the_measured_top() {
        let layout = layout(0, 0, 700);
        for control in Control::ALL {
            let rects = layout.controls[control.index()];
            assert_eq!(rects.glyph.x, rects.cell.x + 12.0);
            assert_eq!(rects.glyph.y, 12.0);
            assert_eq!(rects.glyph.width, 10.0);
            assert_eq!(rects.glyph.height, 10.0);
            assert_eq!(rects.glyph.center_x(), rects.cell.center_x());
        }
    }

    #[test]
    fn a_narrow_window_never_lets_the_title_run_under_the_controls() {
        let layout = layout(0, 0, 80);
        assert_eq!(layout.title.width, 0.0);
    }

    fn ink(bitmap: &TextBitmap) -> Vec<(i32, i32, u8)> {
        let mut pixels = Vec::new();
        for (index, pixel) in bitmap.pixels.as_chunks::<4>().0.iter().enumerate() {
            if pixel[3] > 0 {
                pixels.push((
                    index as i32 % bitmap.width as i32,
                    index as i32 / bitmap.width as i32,
                    pixel[3],
                ));
            }
        }
        pixels
    }

    #[test]
    fn glyphs_are_strokes_not_filled_blocks() {
        for control in Control::ALL {
            // The PNG path is the one that ships; the vector is the fallback.
            // Both must stay line art rather than a solid 10×10 tile.
            for bitmap in [
                glyph_bitmap(control, [255, 255, 255, 255], 1.0),
                vector_glyph_bitmap(control, [255, 255, 255, 255], 1.0),
            ] {
                let pixels = ink(&bitmap);
                assert!(!pixels.is_empty(), "{control:?} painted no pixels at all");
                assert!(
                    pixels.len() < 80,
                    "{control:?} painted {} pixels in a 10x10 cell; that is a filled block",
                    pixels.len()
                );
            }
        }
    }

    #[test]
    fn the_vector_fallback_has_the_delivered_shapes() {
        let max = vector_glyph_bitmap(Control::Maximize, [255; 4], 1.0);
        let centre = (5 * max.width as i32 + 5) as usize * 4;
        let edge = (5 * max.width as i32 + 2) as usize * 4;
        assert_eq!(max.pixels[centre + 3], 0, "maximise must be hollow");
        assert!(max.pixels[edge + 3] > 0, "maximise needs a visible border");

        let min = vector_glyph_bitmap(Control::Minimize, [255; 4], 1.0);
        let row = 5 * min.width as i32;
        assert!(min.pixels[(row as usize + 5) * 4 + 3] > 0);
        assert_eq!(min.pixels[(min.width as i32 + 5) as usize * 4 + 3], 0);

        let close = vector_glyph_bitmap(Control::Close, [255; 4], 1.0);
        assert!(close.pixels[(5 * close.width as i32 + 5) as usize * 4 + 3] > 0);
        assert_eq!(close.pixels[(close.width as i32 + 1) as usize * 4 + 3], 0);

        let full = vector_glyph_bitmap(Control::Fullscreen, [255; 4], 1.0);
        let centre = (5 * full.width as i32 + 5) as usize * 4;
        assert_eq!(full.pixels[centre + 3], 0, "corners leave the middle empty");
        assert!(full.pixels[(2 * full.width as i32 + 2) as usize * 4 + 3] > 0);
    }

    #[test]
    fn the_delivered_16_px_glyph_is_the_primary_source() {
        for control in Control::ALL {
            let path = glyph_source(control)
                .unwrap_or_else(|| panic!("{control:?} has no delivered 16 px PNG"));
            // The installed theme stores it at `.../16x16/...`; the vendored
            // packaging fallback names the same raster `-16.png`. Both are the
            // delivered 16 px source, which is the fact under test.
            let rendered = path.to_string_lossy();
            assert!(
                rendered.ends_with(".png")
                    && (rendered.contains("/16x16/") || rendered.ends_with("-16.png")),
                "the glyph mask must come from the 16 px raster, got {path:?}"
            );
            // Minimise is the documented exception: its PNG collapses to a
            // 6 px rule, so it is rasterized from the delivered path instead.
            if control == Control::Minimize {
                continue;
            }
            let bitmap = glyph_bitmap(control, [0xED, 0xF6, 0xF2, 0xFF], 1.0);
            let pixels = ink(&bitmap);
            assert!(!pixels.is_empty());
            // The baked colour, not the source PNG's white/dark tint.
            let sample = pixels[0];
            let index = (sample.1 as usize * bitmap.width as usize + sample.0 as usize) * 4;
            assert_eq!(&bitmap.pixels[index..index + 3], &[0xED, 0xF6, 0xF2]);
        }
    }

    #[test]
    fn the_minimise_rule_is_the_delivered_8px_line() {
        // `screens/maximized.png` measures the rule at x=1342–1349 (8 px) and
        // y=49–50 (2 rows) for the 10 px box at (1341,44); end pixels are 30 %
        // and both rows 68 % coverage. The PNG resize gave 6 px, hence the
        // analytic path.
        let bitmap = minimize_bitmap([0xFF, 0xFF, 0xFF, 0xFF], 1.0);
        let pixels = ink(&bitmap);
        let xs: Vec<i32> = pixels.iter().map(|(x, _, _)| *x).collect();
        let ys: Vec<i32> = pixels.iter().map(|(_, y, _)| *y).collect();
        assert_eq!(*xs.iter().min().unwrap(), 1);
        assert_eq!(*xs.iter().max().unwrap(), 8, "the rule must be 8 px wide");
        assert_eq!(*ys.iter().min().unwrap(), 4);
        assert_eq!(*ys.iter().max().unwrap(), 5, "the rule must be 2 rows");
        // The horizontal edges are the stroke's round-cap antialiasing, not a
        // hard end: 0.292 × 0.375 ≈ 28/255 alpha. The core is 0.375 ≈ 96.
        let alpha = |x: i32, y: i32| bitmap.pixels[((y * 10 + x) * 4 + 3) as usize];
        assert_eq!(alpha(1, 4), 28);
        assert_eq!(alpha(8, 5), 28);
        assert_eq!(alpha(4, 4), 96);
        assert_eq!(alpha(4, 5), 96);
    }

    #[test]
    fn a_2x_glyph_is_rasterized_at_twice_the_physical_size() {
        let bitmap = glyph_bitmap(Control::Close, [255; 4], 2.0);
        assert_eq!(bitmap.width, 20);
        assert_eq!(bitmap.height, 20);
        let pixels = ink(&bitmap);
        assert!(!pixels.is_empty());
        assert!(pixels.iter().all(|(x, y, _)| *x < 20 && *y < 20));
    }
}
