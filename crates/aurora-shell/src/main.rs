//! Aurora's first shell process.
//!
//! A wlr-layer-shell panel with the Aurora wordmark, taskbar buttons and a
//! clock. It talks to the compositor over a small JSON socket so a shell crash
//! cannot take down the compositor or the applications.

mod ai_client;
mod calendar;
mod chrome;
mod clipboard_watch;
mod dock_windows;
mod media;
mod pacing;
mod probe;
mod quick_settings;
mod ribbon_canvas;
mod ribbon_text;
mod search_ime;
mod session_menu;

use aurora_ai::{AiAction, AiHistoryEntry, AiPlan, AiRequest, AiResponse};
use aurora_mpris::Control as MediaControl;
use chrome::{Region, TOOLTIP_SPACE, ribbon_layout};
use chrono::Datelike;
// The launcher's chips are the registry's categories: the shell paints them and
// `aurora-apps` decides what they contain, so both name the same enum.
use aurora_apps::launcher::Category;

/// Aurora's private acrylic-backdrop protocol (client side).
mod acrylic_protocol {
    #[allow(unused_imports, clippy::single_component_path_imports)]
    use wayland_client;
    #[allow(unused_imports)]
    use wayland_client::protocol::*;

    pub mod __interfaces {
        #[allow(unused_imports, clippy::single_component_path_imports)]
        use wayland_backend;
        #[allow(unused_imports)]
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../../resources/protocols/aurora-acrylic-v1.xml");
    }
    #[allow(unused_imports)]
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../../resources/protocols/aurora-acrylic-v1.xml");
}

use acrylic_protocol::org_aurora_acrylic_manager_v1::OrgAuroraAcrylicManagerV1;
use acrylic_protocol::org_aurora_acrylic_v1::OrgAuroraAcrylicV1;

use std::{
    collections::BTreeMap,
    env, fs,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use aurora_common::{
    i18n::{self, TextKey},
    ipc::{SHELL_SOCKET_NAME, ShellCommand, ShellEvent, WindowInfo, WorkArea},
    pages,
    settings::Settings,
    theme::METRICS,
};
use aurora_motion::{Spring, SpringConfig};
use aurora_text::{
    Canvas, InputRect, InputStyle, TextColor, TextInput, TextRenderer, TextStyle, TextWeight,
    WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_STRONG, WEIGHT_TITLE, draw_text_input,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::EventLoop,
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Dispatch, Proxy, QueueHandle,
            globals::registry_queue_init,
            protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};

/// Fallback size for the ribbon before the compositor's first configure. The
/// surface is anchored left+right, so the real width is the output's.
const RIBBON_FALLBACK_WIDTH: u32 = 1440;

struct ShellPalette {
    accent: TextColor,
    panel_bg: TextColor,
    launcher_bg: TextColor,
    text: TextColor,
    secondary: TextColor,
    tertiary: TextColor,
    on_accent: TextColor,
    hairline: TextColor,
    glass_border: TextColor,
    /// Opaque base under the glass, so the Dock reads as a surface over a
    /// dark wallpaper whether or not the compositor granted a blur.
    pill_base: TextColor,
    button: TextColor,
    button_dim: TextColor,
    card: TextColor,
    search_bg: TextColor,
    danger: TextColor,
    /// `--win`: the surface colour under a window. The media card's play
    /// button inverts text and surface, exactly as `.mctrl .play` does.
    win: TextColor,
}

#[derive(Clone)]
enum LauncherAction {
    /// A registry entry, by index into `Registry::entries`.
    ///
    /// This is the only way to launch an application now: the launcher lists
    /// whatever the registry found, and the Dock resolves a pinned id to an
    /// index first. There are no hardcoded Terminal/Files rows any more.
    Desktop(usize),
    Settings,
    /// A settings page, by index into `aurora_common::pages::PAGES`. Opens
    /// `aurora-settings --<flag>` so the window starts on the matched page.
    SettingPage(usize),
    /// A file found by global search. Opened through `aurora-open`, like a
    /// recent card.
    OpenFile(PathBuf),
    Window(u64),
    /// Control-centre actions. They update the panel in place instead of
    /// closing it.
    ToggleDark,
    ToggleMotion,
    ToggleTransparency,
    LockNow,
    OpenSettings,
    /// Grid paging. The value is the direction (-1 / +1).
    Page(i32),
    /// A category chip, by index into `Category::CHOICES`.
    Category(usize),
    /// A recent card, by index into the shell's `recent_items`.
    Recent(usize),
    /// The "hand this to Aurora AI" card.
    AskAi,
}

/// A click on the Dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DockAction {
    /// The launcher orb.
    Launcher,
    /// One of the pinned or running applications in the current Dock model.
    App(usize),
    Settings,
    Trash,
}

struct AppMenu {
    feedback: aurora_ui::Feedback,
    surface: LayerSurface,
    pool: SlotPool,
    acrylic: Option<OrgAuroraAcrylicV1>,
    id: String,
    launcher: bool,
    dock_source: Option<(wl_output::WlOutput, DockAction, Region)>,
    removal: Option<String>,
    region: Region,
    size: (u32, u32),
    scale: f32,
    selected: Option<usize>,
    keyboard_focus: bool,
    configured: bool,
}

impl AppMenu {
    fn row_count(&self) -> usize {
        2 + usize::from(self.removal.is_some()) + usize::from(self.has_develop())
    }

    fn has_develop(&self) -> bool {
        self.launcher && aurora_common::DEVELOPMENT_IMAGE
    }
}

/// A click on the ribbon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RibbonAction {
    Workspace(u32),
    Search,
    Overview,
    Clock,
    Ai,
    Wifi,
    Volume,
    Battery,
    Notifications,
    Avatar,
}

/// Fallback tile colours for apps without a usable icon. Fixed so the same app
/// keeps the same colour between runs.
const TILE_TINTS: [(u8, u8, u8); 8] = [
    (0x40, 0x6E, 0xFF),
    (0x2E, 0xA0, 0x6E),
    (0xD6, 0x6E, 0x2E),
    (0x8B, 0x4E, 0xD6),
    (0xD6, 0x45, 0x74),
    (0x2E, 0x9E, 0xD6),
    (0xB0, 0x8E, 0x1E),
    (0x5E, 0x66, 0x80),
];

/// A stable fallback tint for a Dock cell whose icon is missing. Hashing the
/// name (not the position) keeps the colour when the Dock shrinks.
fn icon_tint(name: &str) -> usize {
    name.bytes().fold(0usize, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(byte as usize)
    }) % TILE_TINTS.len()
}

/// A decoded RGBA icon ready to blit into a `Canvas`.
#[derive(Clone)]
struct IconImage {
    width: i32,
    height: i32,
    pixels: Vec<u8>,
}

fn load_icon(path: &PathBuf, size: i32) -> Option<IconImage> {
    let image = if path.extension().is_some_and(|extension| extension == "svg") {
        load_svg_icon(path)?
    } else {
        image::open(path).ok()?.to_rgba8()
    };
    let extent = size.max(1) as u32;
    let fitted = image::DynamicImage::ImageRgba8(image)
        .resize(extent, extent, image::imageops::FilterType::Triangle)
        .into_rgba8();
    let mut tile = image::RgbaImage::new(extent, extent);
    image::imageops::replace(
        &mut tile,
        &fitted,
        i64::from((extent - fitted.width()) / 2),
        i64::from((extent - fitted.height()) / 2),
    );
    Some(IconImage {
        width: size,
        height: size,
        pixels: tile.into_raw(),
    })
}

fn load_svg_icon(path: &std::path::Path) -> Option<image::RgbaImage> {
    // App exports may come from the user. Parse bounded bytes without a
    // resources directory and decline every external or embedded image URI.
    use std::io::Read;
    const MAX_BYTES: u64 = 1024 * 1024;
    const SIZE: u32 = 112;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_BYTES || bytes.starts_with(&[0x1f, 0x8b]) {
        return None;
    }
    let options = resvg::usvg::Options {
        image_href_resolver: resvg::usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_data(&bytes, &options).ok()?;
    let size = tree.size();
    let scale = SIZE as f32 / size.width().max(size.height());
    let width = (size.width() * scale).ceil() as u32;
    let height = (size.height() * scale).ceil() as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let pixels: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let pixel = pixel.demultiply();
            [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
        })
        .collect();
    image::RgbaImage::from_raw(width, height, pixels)
}

/// Nearest-neighbour resize to a square box, keeping the aspect ratio (icons
/// are usually square already; a non-square one is centred).
fn resize_icon(icon: &IconImage, width: i32, height: i32) -> IconImage {
    let mut pixels = vec![0u8; (width * height * 4).max(0) as usize];
    if icon.width <= 0 || icon.height <= 0 {
        return IconImage {
            width,
            height,
            pixels,
        };
    }
    let scale = (width as f32 / icon.width as f32).min(height as f32 / icon.height as f32);
    let target_w = ((icon.width as f32 * scale).round() as i32).max(1);
    let target_h = ((icon.height as f32 * scale).round() as i32).max(1);
    let offset_x = (width - target_w) / 2;
    let offset_y = (height - target_h) / 2;
    for y in 0..target_h {
        let source_y = (y as f32 / target_h as f32 * icon.height as f32) as i32;
        for x in 0..target_w {
            let source_x = (x as f32 / target_w as f32 * icon.width as f32) as i32;
            let source = ((source_y.min(icon.height - 1) * icon.width
                + source_x.min(icon.width - 1))
                * 4) as usize;
            let target = (((y + offset_y) * width + (x + offset_x)) * 4) as usize;
            if source + 4 <= icon.pixels.len() && target + 4 <= pixels.len() {
                pixels[target..target + 4].copy_from_slice(&icon.pixels[source..source + 4]);
            }
        }
    }
    IconImage {
        width,
        height,
        pixels,
    }
}

/// A 1 px dashed rounded outline, for the design's `.media-empty` strip.
///
/// `Canvas` only has a solid stroke; the empty state's border is the one place
/// the design asks for a dash. Straight edges and arcs share a 3-on/3-off
/// rhythm, which reads the same at 1 px as the CSS `dashed`.
fn stroke_dashed_rounded_rect(canvas: &mut Canvas, rect: Region, radius: f32, color: TextColor) {
    let x = rect.x as f32;
    let y = rect.y as f32;
    // The border is inside the box (`border-box`): the right and bottom rows
    // are the last pixel of the rectangle, not the first pixel past it.
    let right = x + rect.width as f32 - 1.0;
    let bottom = y + rect.height as f32 - 1.0;
    let radius = radius
        .min((rect.width as f32 - 1.0) * 0.5)
        .min((rect.height as f32 - 1.0) * 0.5);
    dashed_line(canvas, (x + radius, y), (right - radius, y), color);
    dashed_line(canvas, (right, y + radius), (right, bottom - radius), color);
    dashed_line(
        canvas,
        (right - radius, bottom),
        (x + radius, bottom),
        color,
    );
    dashed_line(canvas, (x, bottom - radius), (x, y + radius), color);
    dashed_arc(
        canvas,
        x + radius,
        y + radius,
        radius,
        std::f32::consts::PI,
        1.5 * std::f32::consts::PI,
        color,
    );
    dashed_arc(
        canvas,
        right - radius,
        y + radius,
        radius,
        1.5 * std::f32::consts::PI,
        2.0 * std::f32::consts::PI,
        color,
    );
    dashed_arc(
        canvas,
        right - radius,
        bottom - radius,
        radius,
        0.0,
        0.5 * std::f32::consts::PI,
        color,
    );
    dashed_arc(
        canvas,
        x + radius,
        bottom - radius,
        radius,
        0.5 * std::f32::consts::PI,
        std::f32::consts::PI,
        color,
    );
}

/// One straight run of the dashed border. The 3-on/3-off phase is measured in
/// whole pixels so the dash length is stable at any rectangle size.
fn dashed_line(canvas: &mut Canvas, from: (f32, f32), to: (f32, f32), color: TextColor) {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let length = (dx * dx + dy * dy).sqrt().max(1.0);
    let mut step = 0.0;
    while step <= length {
        if (step as i32).rem_euclid(6) < 3 {
            let px = (from.0 + dx * step / length).round() as i32;
            let py = (from.1 + dy * step / length).round() as i32;
            canvas.blend_pixel(px, py, color);
        }
        step += 1.0;
    }
}

/// One quarter of the dashed border.
fn dashed_arc(
    canvas: &mut Canvas,
    cx: f32,
    cy: f32,
    radius: f32,
    start: f32,
    end: f32,
    color: TextColor,
) {
    let length = radius * (end - start);
    let mut step = 0.0;
    while step <= length {
        if (step as i32).rem_euclid(6) < 3 {
            let angle = start + step / radius.max(1.0);
            let px = (cx + radius * angle.cos()).round() as i32;
            let py = (cy + radius * angle.sin()).round() as i32;
            canvas.blend_pixel(px, py, color);
        }
        step += 1.0;
    }
}

/// Load a PNG at exactly `size` with a smooth filter. Status glyphs are drawn
/// at 9–12 px from the 16 px raster; nearest-neighbour would eat the strokes.
fn load_scaled_icon(path: &PathBuf, size: i32) -> Option<IconImage> {
    let image = image::open(path).ok()?.to_rgba8();
    let image = image::imageops::resize(
        &image,
        size.max(1) as u32,
        size.max(1) as u32,
        image::imageops::FilterType::Triangle,
    );
    let mut pixels = Vec::with_capacity((size * size * 4).max(0) as usize);
    for pixel in image.pixels() {
        let [r, g, b, a] = pixel.0;
        // Straight alpha: `blit_rgba` blends each pixel through the canvas.
        pixels.extend_from_slice(&[r, g, b, a]);
    }
    Some(IconImage {
        width: size,
        height: size,
        pixels,
    })
}

/// Resolve a media/status glyph in the installed Aurora theme's `status`
/// directory. Deliberately not `aurora_apps::icon_for_size`: that searches
/// `apps/` first, where `music` is a coloured application tile.
fn status_icon_path(name: &str, data_dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in data_dirs {
        for size in ["16x16", "24x24", "32x32", "48x48"] {
            let status = dir.join("icons/Aurora").join(size).join("status");
            for file in [format!("aurora-dark-{name}.png"), format!("{name}.png")] {
                let candidate = status.join(file);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Composite a white-alpha glyph in `tint`, centred in `cell`.
fn paint_tinted_icon(canvas: &mut Canvas, image: &IconImage, cell: Region, tint: TextColor) {
    // The status icons are white with alpha, so a tinted copy is a multiply.
    let [r, g, b, a] = tint.as_rgba();
    let mut pixels = image.pixels.clone();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = pixel[3] as u32 * a as u32 / 255;
        pixel[0] = (r as u32 * alpha / 255) as u8;
        pixel[1] = (g as u32 * alpha / 255) as u8;
        pixel[2] = (b as u32 * alpha / 255) as u8;
        pixel[3] = alpha as u8;
    }
    let tinted = IconImage {
        width: image.width,
        height: image.height,
        pixels,
    };
    let x = cell.x as i32 + (cell.width as i32 - tinted.width) / 2;
    let y = cell.y as i32 + (cell.height as i32 - tinted.height) / 2;
    blit_rgba(canvas, &tinted, x, y, tinted.width, tinted.height);
}

/// Paint the design's `.album` placeholder: the 135° gradient, its inset top
/// highlight and the `::after` radial sheen.
///
/// Used only when MPRIS has no decodable cover. A real cover is painted by
/// [`blit_cover`] and must not get this treatment.
fn paint_album_placeholder(canvas: &mut Canvas, album: Region, radius: f32) {
    canvas.fill_rounded_rect_with(
        album.x as f32,
        album.y as f32,
        album.width as f32,
        album.height as f32,
        radius,
        |px, py| {
            // `.album` is a 135° gradient; the diagonal form keeps the violet
            // band running corner to corner as the design does.
            let t = ((px - album.x as f32 + py - album.y as f32)
                / (album.width as f32 + album.height as f32))
                .clamp(0.0, 1.0);
            let (a, b, u) = if t < 0.55 {
                ((0x40u8, 0x6Eu8, 0xFFu8), (0x8Bu8, 0x5Cu8, 0xF6u8), t / 0.55)
            } else {
                (
                    (0x8Bu8, 0x5Cu8, 0xF6u8),
                    (0x22u8, 0xC5u8, 0x8Au8),
                    (t - 0.55) / 0.45,
                )
            };
            let mix = |p: u8, q: u8| (p as f32 + (q as f32 - p as f32) * u).round() as u8;
            TextColor::rgba(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2), 255)
        },
    );
    // `::after{background:radial-gradient(60% 60% at 30% 20%,rgba(255,255,255,.4),transparent 70%)}`.
    let focus_x = album.x as f32 + album.width as f32 * 0.30;
    let focus_y = album.y as f32 + album.height as f32 * 0.20;
    let radius_x = (album.width as f32 * 0.60).max(1.0);
    let radius_y = (album.height as f32 * 0.60).max(1.0);
    for py in album.y as i32..(album.y as i32 + album.height as i32) {
        for px in album.x as i32..(album.x as i32 + album.width as i32) {
            if !rounded_pixel_inside(px, py, album, radius) {
                continue;
            }
            let dx = (px as f32 + 0.5 - focus_x) / radius_x;
            let dy = (py as f32 + 0.5 - focus_y) / radius_y;
            let distance = (dx * dx + dy * dy).sqrt();
            let falloff = (1.0 - distance / 0.7).clamp(0.0, 1.0);
            let alpha = (0.4 * 255.0 * falloff).round() as u8;
            if alpha > 0 {
                canvas.blend_pixel(px, py, TextColor::rgba(255, 255, 255, alpha));
            }
        }
    }
    // `box-shadow:inset 0 1px 0 rgba(255,255,255,.25)`: the top pixel row,
    // clipped to the rounded shape.
    for px in album.x as i32..(album.x as i32 + album.width as i32) {
        let py = album.y as i32;
        if rounded_pixel_inside(px, py, album, radius) {
            canvas.blend_pixel(px, py, TextColor::rgba(255, 255, 255, 64));
        }
    }
}

/// Whether the centre of pixel `(px, py)` is inside the rounded rectangle.
fn rounded_pixel_inside(px: i32, py: i32, rect: Region, radius: f32) -> bool {
    let x = px as f32 + 0.5;
    let y = py as f32 + 0.5;
    let radius = radius
        .min(rect.width as f32 * 0.5)
        .min(rect.height as f32 * 0.5);
    let cx = x.clamp(
        rect.x as f32 + radius,
        rect.x as f32 + rect.width as f32 - radius,
    );
    let cy = y.clamp(
        rect.y as f32 + radius,
        rect.y as f32 + rect.height as f32 - radius,
    );
    (x - cx).powi(2) + (y - cy).powi(2) <= radius * radius
}

/// Composite an RGBA icon into the canvas, scaling alpha like the other blits.
fn blit_rgba(canvas: &mut Canvas, icon: &IconImage, x: i32, y: i32, width: i32, height: i32) {
    if icon.width != width || icon.height != height {
        return;
    }
    for row in 0..height {
        for column in 0..width {
            let index = ((row * width + column) * 4) as usize;
            let pixel = &icon.pixels[index..index + 4];
            if pixel[3] == 0 {
                continue;
            }
            canvas.blend_pixel(
                x + column,
                y + row,
                TextColor::rgba(pixel[0], pixel[1], pixel[2], pixel[3]),
            );
        }
    }
}

/// Composite an album cover with the design's rounded `.album` clip.
///
/// `blit_rgba` writes a rectangle. The card's 34 px tile has an 8 px radius,
/// and a square cover behind a square corner would look like a different
/// component from the gradient placeholder it replaces.
fn blit_cover(canvas: &mut Canvas, icon: &IconImage, x: i32, y: i32, size: i32, radius: f32) {
    if icon.width != size || icon.height != size {
        return;
    }
    let radius = radius.min(size as f32 * 0.5);
    for row in 0..size {
        for column in 0..size {
            // Distance to the nearest point of the inner rectangle; inside the
            // straight edges this is zero, and in a corner it is the radial
            // distance from the arc's centre.
            let px = column as f32 + 0.5;
            let py = row as f32 + 0.5;
            let cx = px.clamp(radius, size as f32 - radius);
            let cy = py.clamp(radius, size as f32 - radius);
            let distance = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            // A one-pixel coverage ramp on the arc, so the cover's corner does
            // not read as a stair-step against the card's own antialiased fill.
            let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
            if coverage <= 0.0 {
                continue;
            }
            let index = ((row * size + column) * 4) as usize;
            let pixel = &icon.pixels[index..index + 4];
            let alpha = pixel[3] as f32 * coverage;
            if alpha < 0.5 {
                continue;
            }
            canvas.blend_pixel(
                x + column,
                y + row,
                TextColor::rgba(pixel[0], pixel[1], pixel[2], alpha.round() as u8),
            );
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OverlayMode {
    Apps,
    Windows,
    Control,
}

/// One application as the launcher shows it.
///
/// A flattened view of `AppEntry`: the shell paints it, but the index back into
/// the registry is what launching needs.
struct LauncherResult {
    index: usize,
    name: String,
    description: String,
    tile_index: u8,
    initial: String,
}

/// Move through a one-dimensional list; left/right do nothing.
fn list_neighbour(index: usize, count: usize, delta_y: i32) -> usize {
    if delta_y < 0 {
        index.saturating_sub(delta_y.unsigned_abs() as usize)
    } else if delta_y > 0 {
        (index + delta_y as usize).min(count.saturating_sub(1))
    } else {
        index
    }
}

/// A compact relative timestamp for an AI history row.
fn ai_age_label(time: u64) -> String {
    i18n::relative_time(aurora_ai::now().saturating_sub(time))
}

/// The launcher chip label for a category, in the current language.
///
/// `aurora_apps` owns what a category contains; the words are the shell's
/// because they are interface text, not code.
fn category_label(category: Category) -> &'static str {
    match category {
        Category::All => i18n::t(TextKey::CategoryAll),
        Category::Frequent => i18n::t(TextKey::CategoryFrequent),
        Category::Productivity => i18n::t(TextKey::CategoryProductivity),
        Category::Creative => i18n::t(TextKey::CategoryCreative),
        Category::System => i18n::t(TextKey::CategorySystem),
    }
}

/// The clipboard row's kind word, in the current language.
fn clip_kind_label(kind: aurora_clipboard::Kind) -> &'static str {
    match kind {
        aurora_clipboard::Kind::Text => i18n::t(TextKey::ClipText),
        aurora_clipboard::Kind::Link => i18n::t(TextKey::ClipLink),
        aurora_clipboard::Kind::Command => i18n::t(TextKey::ClipCommand),
        aurora_clipboard::Kind::Path => i18n::t(TextKey::ClipPath),
        aurora_clipboard::Kind::Image => i18n::t(TextKey::ClipImage),
    }
}

/// The app tile a notification row shows. The protocol carries an app name,
/// not an icon, so this maps the first-party names and falls back to a bell.
fn notice_icon(app: &str) -> &'static str {
    let app = app.to_lowercase();
    if app.contains("store") {
        "store"
    } else if app.contains("file") {
        "files"
    } else if app.contains("calendar") {
        "calendar"
    } else if app.contains("photos") || app.contains("image") {
        "photos"
    } else if app.contains("terminal") || app.contains("term") {
        "terminal"
    } else {
        "bell"
    }
}

/// The section heading over a group of search hits.
fn source_label(source: aurora_search::Source) -> &'static str {
    match source {
        aurora_search::Source::App => i18n::t(TextKey::SourceApps),
        aurora_search::Source::Setting => i18n::t(TextKey::SourceSettings),
        aurora_search::Source::File => i18n::t(TextKey::SourceFiles),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LauncherFocus {
    Search,
    Category(usize),
    Recent(usize),
    Result,
    Page(i32),
}

/// The launcher action a search hit activates.
fn search_action(hit: &aurora_search::Hit) -> LauncherAction {
    match &hit.target {
        aurora_search::Target::App(index) => LauncherAction::Desktop(*index),
        aurora_search::Target::Setting(index) => LauncherAction::SettingPage(*index),
        aurora_search::Target::File(path) => LauncherAction::OpenFile(path.clone()),
    }
}

struct Launcher {
    feedback: aurora_ui::Feedback,
    output: Option<wl_output::WlOutput>,
    surface: LayerSurface,
    pool: SlotPool,
    width: u32,
    height: u32,
    buttons: Vec<(Region, LauncherAction)>,
    close: Region,
    search_region: Region,
    /// The search field is the shared text widget, so the launcher gets a
    /// caret, selection and clipboard editing like every other field.
    search: TextInput,
    focus: LauncherFocus,
    selected: usize,
    offset: usize,
    /// Which category chip is active.
    category: Category,
    /// Global-search sections for the current query and chip. Empty while the
    /// search field is empty, where the design's application grid is shown.
    hits: Vec<aurora_search::Group>,
    /// The query and chip `hits` was built for, so typing does not rebuild the
    /// list on every frame.
    hits_query: String,
    hits_category: Option<Category>,
    /// The file half of the search, scanned on the first multi-character
    /// query. Rebuilt on every launcher open.
    file_index: Option<aurora_search::FileIndex>,
    mode: OverlayMode,
    acrylic: Option<OrgAuroraAcrylicV1>,
    appear: Spring,
    closing: bool,
}

/// One notification toast.
///
/// Toasts stack bottom-up from the bottom-right corner: each is its own layer
/// surface because the acrylic backdrop is one rounded region per surface, so
/// a single stack surface would blur the gaps between the cards too. The stack
/// position is a bottom margin, which layer-shell applies on every commit —
/// that is also what lets the open animation move the whole card.
struct Toast {
    feedback: aurora_ui::Feedback,
    surface: LayerSurface,
    pool: SlotPool,
    width: u32,
    height: u32,
    /// Height of the card, excluding the shadow padding around it.
    card_height: i32,
    title: String,
    body: String,
    acrylic: Option<OrgAuroraAcrylicV1>,
    appear: Spring,
    closing: bool,
    /// When the toast is due to leave. While `paused` this is stale and
    /// `held` is what remains.
    expires: Instant,
    /// The pointer is over this toast, so the countdown is frozen.
    paused: bool,
    /// Time left when the pointer entered.
    held: Duration,
    /// Last painted step of the countdown bar, so the bar only repaints when
    /// a whole step elapsed instead of every frame.
    life_step: i32,
    /// The close button, in surface-local coordinates.
    close: Region,
    /// No buffer may be attached before the first configure.
    configured: bool,
}

/// A focusable control in the calendar flyout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CalendarControl {
    Previous,
    Next,
    Day(u32),
    Events,
    Open,
}

/// The calendar flyout under the ribbon's clock.
///
/// The design (`prototype.html`'s `.cal`) is a 324 px popover, not a drawer
/// page: it has its own surface so it floats over whatever is beneath it. It
/// shows one month at a time and the events of the selected day; the events
/// come from the same agenda as the standalone calendar.
struct CalendarFlyout {
    feedback: aurora_ui::Feedback,
    surface: LayerSurface,
    pool: SlotPool,
    width: u32,
    height: u32,
    /// The month on screen, 1..=12.
    year: i32,
    month: u32,
    /// The day whose events are listed, even when viewing another month.
    selected: u32,
    /// Day cells and the two month arrows, in surface-local coordinates.
    days: Vec<(Region, Option<u32>)>,
    previous: Region,
    next: Region,
    open_app: Region,
    events: Region,
    event_scroll: i32,
    event_scroll_max: i32,
    focus: Option<CalendarControl>,
    appear: Spring,
    closing: bool,
    configured: bool,
}

/// The clipboard history popover.
///
/// The design's `.clip` is a 460 px centred card: a head with an orb, a title
/// and 清空, one row per entry, and a note that the contents never leave the
/// machine. It is its own surface because it has to sit over whatever is
/// beneath it and take the keyboard (Escape closes, arrow keys move, Return
/// puts an entry back on the clipboard).
struct ClipPopover {
    feedback: aurora_ui::Feedback,
    surface: LayerSurface,
    acrylic: Option<OrgAuroraAcrylicV1>,
    pool: SlotPool,
    width: u32,
    height: u32,
    /// Row hit rectangles, built by `draw_clipboard`.
    rows: Vec<Region>,
    clear: Region,
    enable: Region,
    disable: Region,
    card: Region,
    first: usize,
    visible: usize,
    focus: Option<ClipAction>,
    hover: Option<ClipAction>,
    appear: Spring,
    closing: bool,
    /// No buffer may be attached before the first configure.
    configured: bool,
}

impl Drop for ClipPopover {
    fn drop(&mut self) {
        Shell::destroy_overlay_acrylic(self.acrylic.take());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClipAction {
    Entry(usize),
    Enable,
    Disable,
    Clear,
}

impl ClipPopover {
    fn action_at(&self, x: f64, y: f64) -> Option<ClipAction> {
        if self.enable.contains(x, y) {
            Some(ClipAction::Enable)
        } else if self.disable.contains(x, y) {
            Some(ClipAction::Disable)
        } else if self.clear.contains(x, y) {
            Some(ClipAction::Clear)
        } else {
            self.rows
                .iter()
                .position(|row| row.contains(x, y))
                .map(|index| ClipAction::Entry(index + self.first))
        }
    }
}

fn paint_control_highlight(
    canvas: &mut Canvas,
    region: Region,
    radius: f32,
    hover: bool,
    focus: bool,
    focus_color: TextColor,
    palette: &ShellPalette,
) {
    let (x, y, w, h) = (
        region.x as f32,
        region.y as f32,
        region.width as f32,
        region.height as f32,
    );
    if hover {
        canvas.fill_rounded_rect(x, y, w, h, radius, palette.card);
    }
    if focus {
        canvas.stroke_rounded_rect(x, y, w, h, radius, focus_color);
        canvas.stroke_rounded_rect(
            x + 1.0,
            y + 1.0,
            w - 2.0,
            h - 2.0,
            radius - 1.0,
            focus_color,
        );
    }
}

fn clip_disabled(color: TextColor) -> TextColor {
    let [red, green, blue, _] = color.as_rgba();
    TextColor::rgba(red, green, blue, 107)
}

fn dump_region(name: &str, region: Region) {
    aurora_text::layout::dump_rect(
        name,
        aurora_text::layout::Rect::new(
            region.x as f32,
            region.y as f32,
            region.width as f32,
            region.height as f32,
        ),
    );
}

/// Transient on-screen display for volume/brightness/mute. It is centred near
/// the bottom of the output, above the panel.
struct Osd {
    surface: LayerSurface,
    pool: SlotPool,
    width: u32,
    height: u32,
    kind: String,
    value: u8,
    acrylic: Option<OrgAuroraAcrylicV1>,
    appear: Spring,
    closing: bool,
    expires: Instant,
}

/// Acrylic material tint. The compositor mixes this into the blurred backdrop;
/// the shell's own background stays translucent on top.
fn acrylic_tint(settings: &Settings) -> (f64, f64, f64, f64) {
    if settings.dark {
        (0.10, 0.12, 0.17, 0.38)
    } else {
        (0.96, 0.97, 1.0, 0.38)
    }
}

/// How long a toast stays up. The design's 4.2 s: long enough to read two
/// lines, short enough that a burst of notifications does not pile up.
const TOAST_LIFETIME: Duration = Duration::from_millis(4200);
/// The design caps the stack at three; a fourth evicts the oldest.
const TOAST_STACK_MAX: usize = 3;
/// Resolution of the countdown bar. The bar repaints only when its step
/// changes, which is what keeps a quiet stack off the frame budget.
const TOAST_LIFE_STEPS: i32 = 24;
/// Transparent padding around the card where the soft shadow is painted. The
/// layer surface has to be larger than the card for the shadow to exist at
/// all, and the acrylic backdrop is inset by exactly this much.
const TOAST_SHADOW: i32 = 6;
/// The calendar flyout's shadow ring. Larger than a toast's because the
/// design's `.cal` uses the panel shadow (`0 20px 60px`), not the card one.
const CALENDAR_SHADOW: i32 = 12;

// The clipboard popover, from the design's `.clip`: a 460 px centred card, a
// 52 px row per entry, 16 px padding.
const CLIP_W: i32 = 460;
const CLIP_PAD: i32 = 16;
const CLIP_RADIUS: f32 = 18.0;
const CLIP_ROW: i32 = 52;
const CLIP_HEAD: i32 = 40; // `.clip-head`: 30 px plus 10 px margin.
const CLIP_FOOT: i32 = 21; // `.clip .set-note`: 13 px line plus 8 px margin.
/// At most this many rows are drawn; the rest are scrolled out. 50 entries at
/// 52 px would be 2.6 screens tall.
const CLIP_VISIBLE: usize = 4;
const TOAST_TITLE_FONT: f32 = 10.0;
const TOAST_TITLE_LINE: f32 = 13.0;
const TOAST_BODY_FONT: f32 = 8.5;
const TOAST_BODY_LINE: f32 = 12.0;
/// The fullscreen capsule's app name: the design's `.app-fs-chip b` at 10 px.
const CHIP_TITLE_FONT: f32 = 10.0;
const CHIP_TITLE_LINE: f32 = 13.0;

/// `localization.md` §5: English, Japanese and Brazilian Portuguese start the
/// week on Sunday; every other interface language starts on Monday.
///
/// Known design inconsistency: the same paragraph says Settings can override
/// the week start, but settings.html has no such row and `Settings` has no
/// field. Until the design delivers the control, the calendar follows the
/// interface language only; this is a recorded deviation, not an invented
/// Settings row.
fn week_starts_sunday(language: i18n::Language) -> bool {
    matches!(
        language,
        i18n::Language::En | i18n::Language::Ja | i18n::Language::PtBr
    )
}

/// The month grid in the language's week order.
///
/// `calendar::month_grid` builds a Monday-first grid (its `weekday` is
/// documented as 0 = Monday). For the Sunday-first languages the leading
/// blanks move: a Friday/Saturday beginning gains one blank at the front, and
/// a Sunday first moves six blanks from the front to the back. The total
/// length stays a multiple of seven, so the rows and panel height are
/// unchanged.
fn calendar_month_grid(
    year: i32,
    month: u32,
    today: Option<(i32, u32, u32)>,
    events: &[u32],
) -> calendar::Month {
    if !week_starts_sunday(i18n::language()) {
        return calendar::month_grid(year, month, today, events);
    }
    // Rebuild rather than rotate the Monday-first grid: a 28-day February
    // that starts on Monday has no trailing blank to borrow, so shifting the
    // vector would drop a day. Sunday-first leading blanks are
    // `(Monday_index + 1) % 7`.
    let leading = (calendar::weekday(year, month, 1) as usize + 1) % 7;
    let count = calendar::days_in_month(year, month);
    let blank = calendar::Day {
        day: None,
        today: false,
        has_event: false,
    };
    let mut days = Vec::with_capacity((leading + count as usize).div_ceil(7) * 7);
    for _ in 0..leading {
        days.push(blank);
    }
    for day in 1..=count {
        days.push(calendar::Day {
            day: Some(day),
            today: today == Some((year, month, day)),
            has_event: events.contains(&day),
        });
    }
    while days.len() % 7 != 0 {
        days.push(blank);
    }
    calendar::Month { year, month, days }
}

fn main() -> Result<()> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    if arguments
        .iter()
        .any(|argument| argument == "--probe-screencopy")
    {
        return probe::run_screencopy(&arguments);
    }
    if arguments
        .iter()
        .any(|argument| argument == "--probe-data-control")
    {
        return probe::run_data_control(&arguments);
    }
    if arguments
        .iter()
        .any(|argument| argument == "--probe-data-control-read")
    {
        return probe::run_data_control_read(&arguments);
    }
    if arguments
        .iter()
        .any(|argument| argument == "--probe-data-control-hold")
    {
        return probe::run_data_control_hold(&arguments);
    }

    let conn = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();

    let mut event_loop: EventLoop<Shell> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(conn.clone(), event_queue).insert(loop_handle)?;

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let layer_shell = LayerShell::bind(&globals, &qh).context("wlr-layer-shell")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;
    // Optional: an older compositor may not offer the acrylic extension.
    let acrylic_manager = globals
        .bind::<OrgAuroraAcrylicManagerV1, _, _>(&qh, 1..=2, ())
        .map_err(|err| eprintln!("acrylic manager unavailable: {err}"))
        .ok();

    // Two persistent surfaces, one per design band.
    //
    // The ribbon is anchored to the top *and both sides*, so the compositor
    // assigns it the whole output width; it declares a 32 px exclusive zone so
    // the work area the compositor derives on its own already excludes it.
    // The Dock is anchored top+left at (14, 76), 62 px wide and as tall as its
    // cells need — it reserves nothing horizontally, because the work area
    // starts at 88 regardless of how tall the Dock happens to be.
    //
    // Neither surface takes keyboard focus: the launcher and the windows do.
    // Ribbons are created per output in `new_output`; see `add_ribbon`.

    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);

    let settings = Settings::load();
    // The shell renders every string from this process-wide language; the
    // settings file poll below switches it live.
    i18n::set_language(settings.language);
    let mut shell = Shell {
        pacing: pacing::Pacing::new(&event_loop)?,
        registry_state: RegistryState::new(&globals),
        wayland: conn.clone(),
        compositor_state: compositor,
        output_state,
        seat_state,
        search_ime: search_ime::SearchIme::new(&globals, &qh),
        layer_shell,
        shm,
        ribbons: Vec::new(),
        docks: Vec::new(),
        dock_apps: chrome::PINNED_APPS
            .iter()
            .map(|(id, _, _)| (*id).to_owned())
            .collect(),
        app_menu: None,
        dock_windows: None,
        fullscreen_outputs: BTreeMap::new(),
        maximized_outputs: Vec::new(),
        dock_edge: None,
        dock_corridor: None,
        calendar: None,
        clipboard: if settings.clipboard_history {
            aurora_clipboard::History::load()
        } else {
            aurora_clipboard::History::default()
        },
        clip_popover: None,
        session_menu: None,
        pending_app_crashes: Default::default(),
        clip_restore: None,
        clip_status: None,
        clip_locked: true,
        clip_generation: 0,
        drawer: None,
        veil: None,
        history: aurora_common::notifications::History::load(),
        dnd: settings.dnd,
        dnd_switch: aurora_ui::Switches::default(),
        chrome_input_enabled: Vec::new(),
        acrylic_manager,
        configured: false,
        exit: false,
        text: TextRenderer::new(),
        ribbon_text: ribbon_text::RibbonText::new(),
        clock: clock_string(),
        last_tick: Instant::now(),
        socket: None,
        socket_tx: Vec::new(),
        socket_rx: Vec::new(),
        windows: Vec::new(),
        active: None,
        workspace: 0,
        workspace_count: 1,
        output_workspaces: Vec::new(),
        work_areas: Vec::new(),
        published_work_areas: Vec::new(),
        dock_targets: Vec::new(),
        dirty: false,
        dock_icons: DockIconCache::default(),
        status_icons: DockIconCache::default(),
        pointer: None,
        keyboard: None,
        modifiers: Modifiers::default(),
        launcher: None,
        apps: aurora_apps::Registry::load(),
        icon_cache: std::collections::HashMap::new(),
        screen_size: (1280, 800),
        toasts: Vec::new(),
        osd: None,
        overlay_request: None,
        drawer_request: None,
        settings,
        settings_mtime: Settings::mtime(),
        quick_settings: quick_settings::Snapshot::default(),
        quick_settings_tx: None,
        quick_switch_pending: false,
        volume_cache: VolumeCache::default(),
        brightness_cache: BrightnessCache::default(),
        slider_drag: None,
        data_dirs: aurora_apps::data_dirs(),
        recent_items: Vec::new(),
        ai: AiUi {
            client: None,
            input: TextInput::new().with_max_chars(500),
            pending: None,
            run: None,
            undo: None,
            error: None,
            history: Vec::new(),
            history_requested: false,
            show_all_history: false,
            modal: None,
        },
        media: media::MediaCache::default(),
    };

    // The Wayland clipboard connection and transfers run off the paint loop.
    let (clip_tx, clip_channel) = smithay_client_toolkit::reexports::calloop::channel::channel();
    shell.clip_restore = clipboard_watch::spawn(clip_tx)
        .inspect_err(|err| eprintln!("clipboard watcher not started: {err:#}"))
        .ok();
    let _clip_source = event_loop.handle().insert_source(clip_channel, {
        let qh = qh.clone();
        move |event, _, shell: &mut Shell| {
            if let smithay_client_toolkit::reexports::calloop::channel::Event::Msg(event) = event {
                shell.clipboard_event(event, &qh);
            }
        }
    });

    // The AI service is a separate trusted process. The reader thread turns
    // its JSON lines into calloop channel messages so the panel never blocks
    // on a plan or an execution.
    let (ai_tx, ai_channel) =
        smithay_client_toolkit::reexports::calloop::channel::channel::<ai_client::Event>();
    let _ai_source =
        event_loop
            .handle()
            .insert_source(ai_channel, |event, _, shell: &mut Shell| {
                if let smithay_client_toolkit::reexports::calloop::channel::Event::Msg(event) =
                    event
                {
                    shell.handle_ai_event(event, &qh);
                }
            });
    match ai_client::Client::connect(ai_tx) {
        Ok(client) => shell.ai.client = Some(client),
        Err(error) => {
            eprintln!("aurora-ai unavailable: {error:#}");
            shell.ai.error = Some(i18n::error(TextKey::AiServiceUnavailable, error));
        }
    }

    // MPRIS on its own thread: `GetAll` is a blocking round-trip per player,
    // and a hung player must never delay a frame. The thread also decodes the
    // 34 px cover, so a large JPEG is not decoded inside `draw`.
    let (media_tx, media_channel) = smithay_client_toolkit::reexports::calloop::channel::channel();
    let _media_source =
        event_loop
            .handle()
            .insert_source(media_channel, |event, _, shell: &mut Shell| {
                if let smithay_client_toolkit::reexports::calloop::channel::Event::Msg(event) =
                    event
                {
                    shell.handle_media_event(event);
                }
            });
    match media::spawn(media_tx) {
        Ok(handle) => shell.media.set_handle(handle),
        Err(error) => eprintln!("MPRIS poller not started: {error:#}"),
    }

    let (quick_tx, quick_channel) = smithay_client_toolkit::reexports::calloop::channel::channel();
    let quick_qh = qh.clone();
    event_loop
        .handle()
        .insert_source(quick_channel, move |event, _, shell: &mut Shell| {
            if let smithay_client_toolkit::reexports::calloop::channel::Event::Msg(event) = event {
                shell.update_quick_settings(event, &quick_qh);
            }
        })
        .map_err(|err| anyhow::anyhow!("registering quick settings: {err}"))?;
    match quick_settings::spawn(quick_tx) {
        Ok(sender) => shell.quick_settings_tx = Some(sender),
        Err(err) => eprintln!("quick settings worker not started: {err}"),
    }

    // Development-only scene hooks for the AI tab. They are compiled out of
    // the release shell; the headless tests use them because they cannot click
    // a drawer tab before the first frame.
    #[cfg(debug_assertions)]
    {
        if std::env::var_os("AURORA_AI_TAB").is_some() {
            shell.drawer_request = Some(chrome::DrawerTab::Ai);
        }
        // The other two panes have no keyboard shortcut, so a scene test can
        // only reach them before the first frame through this hook.
        if let Ok(tab) = std::env::var("AURORA_DRAWER_TAB") {
            shell.drawer_request = Some(match tab.as_str() {
                "notifications" => chrome::DrawerTab::Notifications,
                "quick" => chrome::DrawerTab::Quick,
                _ => chrome::DrawerTab::Ai,
            });
        }
    }
    #[cfg(debug_assertions)]
    let mut debug_ai_prompt_sent = false;
    #[cfg(debug_assertions)]
    let mut debug_ai_allow_sent = false;
    #[cfg(debug_assertions)]
    let mut debug_ai_cancel_run_sent = false;
    #[cfg(debug_assertions)]
    let mut debug_ai_background_sent = false;
    #[cfg(debug_assertions)]
    let mut debug_ai_undo_sent = false;

    let mut open_calendar_fixture = std::env::var_os("AURORA_CALENDAR_OPEN").is_some();
    let mut open_clipboard_fixture = std::env::var_os("AURORA_CLIPBOARD_OPEN").is_some();
    while !shell.exit {
        let animating = shell
            .launcher
            .as_ref()
            .is_some_and(|launcher| !launcher.appear.is_settled())
            || shell.toasts.iter().any(|toast| !toast.appear.is_settled())
            || shell.drawer_animating()
            || shell.fullscreen_animating()
            || shell.osd.as_ref().is_some_and(|o| !o.appear.is_settled())
            || shell
                .feedback_surfaces()
                .any(|(_, feedback)| feedback.animating())
            || shell.clipboard_animating()
            || shell.session_menu_animating()
            || shell.calendar_animating()
            || shell.docks.iter().any(|dock| !dock.reveal.is_settled());
        let timeout = shell.next_dispatch(animating, &qh);
        let timeout = shell
            .dock_windows
            .as_ref()
            .and_then(|menu| menu.leave_delay(Instant::now()))
            .map_or(timeout, |delay| timeout.min(delay));
        event_loop.dispatch(timeout, &mut shell)?;
        shell.pacing.drain()?;
        shell.poll_ipc(&qh);
        // Handle input and IPC immediately, but do not advance the springs
        // more often than the compositor grants animation frames.
        if animating && shell.pacing.waiting() && !shell.dirty {
            continue;
        }

        let now = Instant::now();
        // A newly opened surface must not inherit the preceding idle wait.
        let dt = (now - shell.last_tick).as_secs_f32();
        let dt = if animating { dt } else { dt.min(1. / 60.) };
        shell.last_tick = now;
        let mut launcher_animating = shell
            .launcher
            .as_ref()
            .is_some_and(|l| l.feedback.animating());
        let mut launcher_finished = false;
        if let Some(launcher) = shell.launcher.as_mut() {
            if !launcher.appear.is_settled() {
                launcher.appear.step(dt);
                launcher_animating = true;
            }
            if launcher.closing && launcher.appear.is_settled() {
                launcher_finished = true;
            }
        }
        if launcher_finished && let Some(launcher) = shell.launcher.take() {
            Shell::destroy_overlay_acrylic(launcher.acrylic);
            eprintln!("launcher closed");
        }

        let reduce_motion = shell.settings.reduce_motion;
        // Toasts advance as a stack: springs, expiry (frozen while hovered),
        // the countdown bar and the eviction of finished cards.
        let toast_redraw = shell.tick_toasts(dt, reduce_motion);

        let mut osd_animating = false;
        let mut osd_finished = false;
        if let Some(osd) = shell.osd.as_mut() {
            if !osd.closing && Instant::now() >= osd.expires {
                osd.closing = true;
                osd.appear.set_target(0.0);
                if reduce_motion {
                    osd.appear.snap_to(0.0);
                }
            }
            if !osd.appear.is_settled() {
                osd.appear.step(dt);
                osd_animating = true;
            }
            if osd.closing && osd.appear.is_settled() {
                osd_finished = true;
            }
        }
        if osd_finished && let Some(osd) = shell.osd.take() {
            Shell::destroy_overlay_acrylic(osd.acrylic);
            eprintln!("osd hidden");
        }

        if shell.launcher.is_none() && shell.pacing.apps_dirty {
            shell.reload_apps();
        }
        shell.tick_session_menu(&qh);
        shell.show_pending_app_crash(&qh);
        let settings_mtime = if shell.pacing.settings_changed() {
            Settings::mtime()
        } else {
            shell.settings_mtime
        };
        let settings_mtime_changed = settings_mtime != shell.settings_mtime;
        if settings_mtime_changed {
            let was_enabled = shell.settings.clipboard_history;
            shell.settings = Settings::load();
            shell.dnd = shell.settings.dnd;
            shell.settings_mtime = settings_mtime;
            i18n::set_language(shell.settings.language);
            shell.update_acrylic();
            shell.redraw_session_menu(&qh);
            if was_enabled != shell.settings.clipboard_history {
                shell.update_clipboard_capture();
            }
            for chip in shell
                .fullscreen_outputs
                .values_mut()
                .filter_map(|output| output.chip.as_mut())
                .filter(|chip| chip.summoned)
            {
                chip.dirty = true;
            }
            shell.dirty = true;
        }
        if let Some(mode) = shell.overlay_request.take()
            && let Err(err) = shell.toggle_launcher(mode, &qh)
        {
            eprintln!("overlay toggle failed: {err:?}");
        }
        // `AURORA_CALENDAR_OPEN=1` opens the flyout before the first frame,
        // which is how the scene test captures it: the ribbon's clock is a
        // pointer target, and a headless compositor has no pointer to press.
        if open_calendar_fixture && shell.configured && !shell.clip_locked {
            open_calendar_fixture = false;
            if let Err(err) = shell.open_calendar(&qh) {
                eprintln!("calendar open failed: {err:?}");
            }
        }
        // `AURORA_CLIPBOARD_OPEN=1` opens the popover before the first frame.
        // A headless compositor has no Super+V, so this is how the scene test
        // captures the panel.
        if open_clipboard_fixture && shell.configured && !shell.clip_locked {
            open_clipboard_fixture = false;
            if let Err(err) = shell.toggle_clipboard(&qh) {
                eprintln!("clipboard open failed: {err:?}");
            }
        }
        if let Some(tab) = shell.drawer_request.take() {
            // A second press of the same shortcut closes the drawer, which is
            // what makes Super+A a toggle rather than an "open only".
            let already = shell
                .drawer
                .as_ref()
                .is_some_and(|drawer| drawer.tab == tab && !drawer.closing);
            if already {
                shell.close_drawer();
            } else if let Err(err) = shell.open_drawer(tab, &qh) {
                eprintln!("drawer open failed: {err:?}");
            }
        }
        #[cfg(debug_assertions)]
        {
            if !debug_ai_prompt_sent
                && shell.drawer.is_some()
                && let Some(prompt) = std::env::var_os("AURORA_AI_PROMPT")
            {
                shell.submit_ai(prompt.to_string_lossy().into_owned());
                debug_ai_prompt_sent = true;
            }
            if !debug_ai_allow_sent
                && shell.ai.modal.is_some()
                && std::env::var_os("AURORA_AI_ALLOW").is_some()
            {
                shell.allow_ai();
                debug_ai_allow_sent = true;
            }
            // The progress card's two buttons and the history row's undo are
            // pointer targets; a headless scene test has no pointer, so these
            // hooks call exactly what a click does, at the first frame where
            // the control exists.
            if !debug_ai_cancel_run_sent
                && shell
                    .ai
                    .run
                    .as_ref()
                    .is_some_and(|run| !run.background && run.done > 0)
                && std::env::var_os("AURORA_AI_CANCEL_RUN").is_some()
            {
                shell.cancel_ai_run();
                debug_ai_cancel_run_sent = true;
            }
            if !debug_ai_background_sent
                && shell.ai.run.as_ref().is_some_and(|run| !run.background)
                && std::env::var_os("AURORA_AI_BACKGROUND").is_some()
            {
                shell.background_ai_run();
                debug_ai_background_sent = true;
            }
            if !debug_ai_undo_sent
                && shell.ai_undo_row().is_some()
                && std::env::var_os("AURORA_AI_UNDO").is_some()
            {
                shell.undo_ai();
                debug_ai_undo_sent = true;
            }
        }
        shell.tick_dock_windows(now, &qh)?;
        // Advance the fullscreen chrome fade. The target is set where the
        // compositor's FullscreenChanged arrives; this only drives the spring.
        // The input regions are not touched here: they flip when fullscreen is
        // entered or left, not when the animation happens to finish.
        let mut chrome_animating = shell.tick_dock_reveal(now, dt);
        chrome_animating |= shell.tick_fullscreen(dt);
        let clock = clock_string();
        let clock_changed = clock != shell.clock;
        if clock_changed {
            shell.clock = clock;
        }
        if shell
            .session_menu
            .as_ref()
            .is_some_and(|p| p.feedback.animating())
        {
            shell.redraw_session_menu(&qh);
        }
        if shell
            .app_menu
            .as_ref()
            .is_some_and(|p| p.feedback.animating())
        {
            shell.draw_app_menu()?;
        }
        if shell
            .ai
            .modal
            .as_ref()
            .is_some_and(|p| p.feedback.animating())
        {
            shell.draw_ai_modal()?;
        }
        shell.dirty |= shell.docks.iter().any(|p| p.feedback.animating())
            || shell.ribbons.iter().any(|p| p.feedback.animating());
        if shell.configured && (shell.dirty || clock_changed || chrome_animating) {
            shell.dirty = false;
            if let Err(err) = shell.draw(&qh) {
                eprintln!("chrome draw failed: {err:?}");
                shell.exit = true;
            }
        }
        // The smart centre's own animation. It is separate from the chrome fade
        // because the drawer slides and fades independently of fullscreen.
        if shell.drawer_animating() {
            shell.tick_drawer(dt);
            if let Err(err) = shell.draw_veil() {
                eprintln!("veil draw failed: {err:?}");
            }
            if let Err(err) = shell.draw_drawer() {
                eprintln!("drawer animation draw failed: {err:?}");
            }
        } else if shell.drawer.is_some() {
            // The spring can be settled on the very first frame (reduce_motion,
            // or a re-open) while the surface has not painted its final buffer
            // yet. Draw once more so the drawer is never left invisible.
            if let Err(err) = shell.draw_drawer() {
                eprintln!("drawer draw failed: {err:?}");
            }
        }
        // The calendar flyout's own fade-and-drop. A closing flyout draws its
        // last frame at alpha 0 and is then dropped; an opening one settles and
        // stays. Both paths need a paint, or the popover would be committed
        // once and never show its animation.
        if shell.calendar_animating() {
            shell.tick_calendar(dt);
            if let Err(err) = shell.draw_calendar() {
                eprintln!("calendar animation draw failed: {err:?}");
            }
        } else if shell.calendar.is_some()
            && let Err(err) = shell.draw_calendar()
        {
            eprintln!("calendar draw failed: {err:?}");
        }
        // The clipboard popover's fade. A closing popover paints its last
        // frame and is then dropped; an opening one settles and stays.
        if shell.clipboard_animating() {
            shell.tick_clipboard(dt);
            if let Err(err) = shell.draw_clipboard() {
                eprintln!("clipboard animation draw failed: {err:?}");
            }
        } else if shell.clip_popover.is_some()
            && let Err(err) = shell.draw_clipboard()
        {
            eprintln!("clipboard draw failed: {err:?}");
        }
        if (launcher_animating || settings_mtime_changed)
            && shell.launcher.is_some()
            && let Err(err) = shell.draw_launcher()
        {
            eprintln!("launcher draw failed: {err:?}");
        }
        for index in toast_redraw {
            if let Err(err) = shell.draw_toast(index) {
                eprintln!("toast draw failed: {err:?}");
            }
        }
        if osd_animating && let Err(err) = shell.draw_osd() {
            eprintln!("osd animation draw failed: {err:?}");
        }
    }

    Ok(())
}

/// The right-hand drawer from design-spec §7.5.
struct SmartCentre {
    feedback: aurora_ui::Feedback,
    surface: LayerSurface,
    pool: SlotPool,
    width: u32,
    height: u32,
    tab: chrome::DrawerTab,
    /// Click targets on the drawer's fixed chrome (tabs, close).
    chrome_regions: Vec<(Region, DrawerAction)>,
    /// Click targets inside the active pane.
    pane_regions: Vec<(Region, DrawerAction)>,
    focus: Option<DrawerAction>,
    scrollable: DrawerScroll,
    pointer: Option<(f64, f64)>,
    acrylic: Option<OrgAuroraAcrylicV1>,
    /// 0 -> hidden, 1 -> open. The drawer slides in 26 px while it fades.
    appear: Spring,
    closing: bool,
    /// The compositor has sent its size; see `Veil::configured`.
    configured: bool,
}

#[derive(Default)]
struct DrawerScroll {
    data: Option<DrawerScrollContent>,
    scroll: i32,
}

struct DrawerScrollContent {
    viewport: Region,
    max_scroll: i32,
    tracks: Option<[Region; 2]>,
    /// Keep off-screen targets in tab order. Pointer hits also check the viewport.
    controls: Vec<(Region, DrawerAction)>,
}

#[derive(Clone, Copy)]
struct NotificationPaint {
    scale: f32,
    now: u64,
    focus: Option<DrawerAction>,
    pointer: Option<(f64, f64)>,
}

fn notification_dismiss_region(row: Region, scale: f32) -> Region {
    // `prototype.html .notif .x`: reserve this column even when hidden.
    let side = chrome::drawer_px(26, scale);
    Region::new(
        (row.x + row.width) as i32 - 5 - side,
        row.y as i32 + (row.height as i32 - side) / 2,
        side,
        side,
    )
}

fn notification_controls(
    layout: &chrome::NotificationLayout,
    groups: &[Vec<usize>; 2],
    scale: f32,
) -> Vec<(Region, DrawerAction)> {
    let mut controls = vec![(layout.dnd, DrawerAction::Dnd)];
    for (rows, indices) in layout.rows.iter().zip(groups) {
        for (&row, &index) in rows.iter().zip(indices) {
            controls.push((row, DrawerAction::Notice(index)));
            controls.push((
                notification_dismiss_region(row, scale),
                DrawerAction::DismissNotice(index),
            ));
        }
    }
    controls
}

fn drawer_reveal(region: Region, viewport: Region, scroll: i32, max_scroll: i32) -> i32 {
    if region.height > viewport.height {
        return scroll;
    }
    let delta = if region.y < viewport.y {
        (region.y - viewport.y).floor()
    } else {
        (region.y + region.height - viewport.y - viewport.height)
            .max(0.0)
            .ceil()
    };
    (scroll + delta as i32).clamp(0, max_scroll)
}

fn blend_drawer_body(canvas: &mut Canvas, body: Canvas, width: i32, height: i32, viewport: Region) {
    let rows = (viewport.height as i32).min((height - viewport.y as i32).max(0)) as u32;
    if rows > 0 {
        let pixels = body.into_pixels();
        let start = viewport.y as usize * width as usize * 4;
        canvas.blend_rgba(&pixels[start..], width as u32, rows, 0, viewport.y as i32);
    }
}

/// The shell's AI tab state and the socket client behind it.
struct AiUi {
    client: Option<ai_client::Client>,
    input: TextInput,
    /// A plan waiting for the user's confirmation.
    pending: Option<AiPending>,
    /// The approved plan the service is executing, if any.
    run: Option<AiRun>,
    /// The newest completed plan the service said can be reversed. The drawer
    /// turns that row's time into the design's undo control.
    undo: Option<AiUndo>,
    /// The service's last error, shown in the tab instead of a fake success.
    error: Option<String>,
    history: Vec<AiHistoryEntry>,
    /// A history request is in flight; do not ask on every redraw.
    history_requested: bool,
    /// The footer button toggles between the design's three rows and the
    /// fuller local history.
    show_all_history: bool,
    /// The 520 px permission modal, when a plan is waiting.
    modal: Option<AiModal>,
}

struct AiPending {
    plan: AiPlan,
    nonce: String,
}

/// One execution in flight.
///
/// The plan is kept after approval because the progress card needs the
/// summary and the next action's real path; `pending` is taken by
/// [`Shell::allow_ai`] and cannot serve that purpose.
struct AiRun {
    plan: AiPlan,
    /// The newest completed action details from the service, newest last.
    /// Two are kept so a burst between frames cannot lose the completed line;
    /// the card paints the newest one.
    recent: Vec<String>,
    done: usize,
    total: usize,
    /// 后台运行: the plan keeps going, but Progress must not resurrect the
    /// card on a later frame or a reopened tab.
    background: bool,
}

impl AiRun {
    fn new(plan: AiPlan) -> Self {
        let total = plan.actions.len();
        Self {
            plan,
            recent: Vec::new(),
            done: 0,
            total,
            background: false,
        }
    }

    /// The service returns one `MoveFiles` action per file for the tidy plan,
    /// so `done` / `total` are a file count. Other plans keep the generic
    /// "steps" line.
    fn is_move_plan(&self) -> bool {
        !self.plan.actions.is_empty()
            && self
                .plan
                .actions
                .iter()
                .all(|action| matches!(action, AiAction::MoveFiles { .. }))
    }

    /// The last completed action's detail, exactly as the service sent it.
    fn completed_detail(&self) -> Option<&str> {
        self.recent.last().map(String::as_str)
    }

    /// The action that is running now, derived from the approved plan.
    ///
    /// The service reports `Progress` after an action succeeds, so its newest
    /// detail is always a completed action; the next one is the one in flight.
    /// Reading the path from the plan is real data, not an invented filename.
    fn current_detail(&self) -> Option<String> {
        let action = self.plan.actions.get(self.done)?;
        match action {
            AiAction::MoveFiles { items, .. } => {
                let name = items.first()?.file_name()?.to_string_lossy().to_string();
                Some(i18n::one(TextKey::AiMoving, name))
            }
            AiAction::RenameFile { path, .. } => {
                let name = path.file_name()?.to_string_lossy().to_string();
                Some(i18n::one(TextKey::AiRenaming, name))
            }
            // Other action kinds have no per-file line in the delivery; the
            // generic executing label is honest about not naming a target.
            _ => Some(i18n::t(TextKey::AiExecuting).to_string()),
        }
    }
}

/// A completed plan whose typed undo record the service still holds.
struct AiUndo {
    plan_id: String,
    /// Done arrived at this instant; the design only offers undo for the
    /// newest plan and the service's own record is session state.
    at: Instant,
}

/// How long the history row keeps its undo control. The service keeps the
/// typed record until it is used or the session ends; five minutes is the
/// UI's own promise, matching the plan TTL.
const AI_UNDO_WINDOW: Duration = Duration::from_secs(300);

struct AiModal {
    feedback: aurora_ui::Feedback,
    surface: LayerSurface,
    pool: SlotPool,
    width: u32,
    height: u32,
    plan: AiPlan,
    regions: Vec<(Region, AiModalAction)>,
    /// The card rectangle; a click on the scrim outside it cancels.
    card: Region,
    focus: AiModalAction,
    configured: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AiModalAction {
    Allow,
    Cancel,
    Close,
}

/// The dimming layer behind the drawer.
struct Veil {
    surface: LayerSurface,
    pool: SlotPool,
    width: u32,
    height: u32,
    appear: Spring,
    closing: bool,
    /// The compositor has sent its size. A buffer must not be attached before
    /// that, or the connection is dropped for a protocol error.
    configured: bool,
}

// prototype.html .q-tile uses the same outline for the card and its feedback.
const QUICK_TILE_RADIUS: f32 = 11.0;

/// A click in the smart centre or on its veil.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DrawerAction {
    Close,
    Tab(usize),
    /// Toggle do-not-disturb.
    Dnd,
    /// Toggle the dark theme from the quick-settings tile.
    Dark,
    Switch(quick_settings::Control),
    Miracast,
    /// Open the full Settings window.
    OpenSettings,
    /// The two quick-settings links to Settings occupy distinct focus stops.
    QuickConnection(usize),
    /// Lock the session.
    Lock,
    /// Clear the notification history.
    ClearAll,
    /// Mark a notification as read, using its index in the stored history.
    Notice(usize),
    DismissNotice(usize),
    /// A press on a quick-settings slider: begins a drag at that position.
    Slider(SliderKind),
    /// The AI tab's send button.
    AiSend,
    /// A suggestion chip, by index into the tab's prompt list.
    AiPrompt(usize),
    /// The AI prompt field (keyboard focus is already exclusive).
    AiFocus,
    /// Toggle between the three latest AI rows and the fuller history.
    AiShowHistory,
    /// The progress card's rollback button: cancel the running plan.
    AiCancelRun,
    /// The progress card's 后台运行 button.
    AiBackgroundRun,
    /// The newest history row's 撤销 text button.
    AiUndo,
    /// A transport button on the quick-settings media card.
    Media(MediaControl),
}

/// The AI tab's three prompt chips, in the design's order.
fn ai_suggestions() -> [TextKey; 3] {
    [
        TextKey::AiSuggestionArchive,
        TextKey::AiSuggestionDisplay,
        TextKey::AiSuggestionScreenshot,
    ]
}

/// The context card's three prompts, in the design's order.
fn ai_context_prompts() -> [TextKey; 3] {
    [
        TextKey::AiSuggestionSummarize,
        TextKey::AiSuggestionDuplicates,
        TextKey::AiSuggestionOrganize,
    ]
}

#[derive(Clone, Copy)]
enum AiChipStyle {
    Suggestion,
    Context,
}

impl AiChipStyle {
    // `.ai-chips button` and `.ctx-card .ai-chips button`.
    fn metrics(self) -> (i32, i32, f32, f32) {
        match self {
            Self::Suggestion => (22, 7, 8.5, 6.0),
            Self::Context => (20, 6, 8.0, 5.0),
        }
    }
}

/// Which footer promise the permission modal makes.
///
/// The delivery's own ai-plan screen shows `~/下载 → ~/文稿/项目` while its
/// footer says the plan only touches the App Space. A plan that moves or
/// renames real files must say where those files actually go; only
/// settings-only plans keep the delivered App Space line.
fn ai_modal_scope_key(plan: &AiPlan) -> TextKey {
    if plan.actions.iter().any(|action| {
        matches!(
            action,
            AiAction::MoveFiles { .. } | AiAction::RenameFile { .. }
        )
    }) {
        TextKey::AiModalScopeFiles
    } else {
        TextKey::AiModalScope
    }
}

/// Debug-only barrier between a progress repaint and a scene-test screenshot.
///
/// The compositor dispatches clients before it polls the control socket, so a
/// completed `snapshot` round-trip after the drawer commit proves the commit is
/// in the compositor's scene; the request it sends next will capture the new
/// count rather than the previous frame. Production never calls this.
#[cfg(debug_assertions)]
fn debug_sync_drawer() {
    use std::io::{BufRead, BufReader};

    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let path = PathBuf::from(runtime).join(aurora_common::ipc::CONTROL_SOCKET_NAME);
    let Ok(mut stream) = UnixStream::connect(path) else {
        return;
    };
    if stream
        .write_all(b"{\"kind\":\"snapshot\"}\n")
        .and_then(|()| stream.flush())
        .is_err()
    {
        return;
    }
    let mut response = String::new();
    let _ = BufReader::new(stream).read_line(&mut response);
}

/// One slider's identity in the quick-settings pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SliderKind {
    Brightness,
    Volume,
}

/// A slider drag in progress.
struct SliderDrag {
    kind: SliderKind,
    /// The track the drag started on, in drawer-surface coordinates.
    track: Region,
    /// The level most recently committed, so a motion event that does not
    /// change the whole percent does not spawn another process.
    last: u8,
}

/// One 32 px top ribbon, one per output.
///
/// Each ribbon owns its surface, buffer pool, acrylic
/// backdrop and hit regions, so pointer routing and the redraw of one output
/// never touch another's.
struct Ribbon {
    feedback: aurora_ui::Feedback,
    /// The output this ribbon is anchored to, so a pointer event can be
    /// matched back to it.
    output: wl_output::WlOutput,
    /// The compositor's index for work-area and workspace messages.
    output_index: u32,
    surface: LayerSurface,
    pool: SlotPool,
    width: u32,
    acrylic: Option<OrgAuroraAcrylicV1>,
    configured: bool,
    /// Click targets on this ribbon.
    regions: Vec<(Region, RibbonAction)>,
    /// Workspace chip hit areas. Kept separate from `regions` because the
    /// overview also switches workspaces and reads this list.
    workspace_regions: Vec<(Region, u32)>,
}

/// One .dock surface per wl_output. Pins and app status are shared, while
/// scroll position, hover and input regions belong to the local surface.
struct Dock {
    feedback: aurora_ui::Feedback,
    output: wl_output::WlOutput,
    output_index: u32,
    size: (u32, u32),
    surface: LayerSurface,
    pool: SlotPool,
    layout: chrome::DockLayout,
    height: i32,
    offset: usize,
    acrylic: Option<OrgAuroraAcrylicV1>,
    configured: bool,
    input_enabled: bool,
    reveal: Spring,
    reveal_at: Option<Instant>,
    auto_hidden: bool,
    hover: Option<DockAction>,
    regions: Vec<(Region, DockAction)>,
}

impl Dock {
    fn at_reveal_edge(&self, edge: Option<(u32, i32)>) -> bool {
        // prototype.html .dock: the pill starts at dock_top and its contents
        // determine its height. Use the configured size after pins or scale change.
        edge.is_some_and(|(output, y)| {
            output == self.output_index
                && (METRICS.dock_top..METRICS.dock_top + self.height).contains(&y)
        })
    }
}

struct FullscreenWindow {
    id: u64,
    app_id: String,
    title: String,
}

struct FullscreenOutput {
    window: Option<FullscreenWindow>,
    /// Keep the spring through exit so this output's own chrome fades back.
    chrome_fade: Spring,
    chip: Option<FullscreenChip>,
}

struct Shell {
    registry_state: RegistryState,
    /// The Wayland connection, so a surface redraw outside the calloop
    /// dispatch (an AI progress repaint) can flush its commit immediately.
    wayland: Connection,
    /// Kept alive for the layer surfaces.
    #[allow(dead_code)]
    compositor_state: CompositorState,
    output_state: OutputState,
    seat_state: SeatState,
    search_ime: search_ime::SearchIme,
    layer_shell: LayerShell,
    shm: Shm,

    /// One 32 px ribbon per output, in the compositor's output order.
    ribbons: Vec<Ribbon>,

    docks: Vec<Dock>,
    dock_apps: Vec<String>,
    app_menu: Option<AppMenu>,
    dock_windows: Option<dock_windows::DockWindows>,

    /// Connector names also identify the Wayland layer surfaces. A detached
    /// output must not close the capsule on a surviving output that takes its index.
    fullscreen_outputs: BTreeMap<String, FullscreenOutput>,
    maximized_outputs: Vec<u32>,
    dock_edge: Option<(u32, i32)>,
    dock_corridor: Option<u32>,
    /// The calendar flyout under the ribbon's clock, when it is open.
    calendar: Option<CalendarFlyout>,
    /// The clipboard history, loaded at startup and written when it changes.
    clipboard: aurora_clipboard::History,
    /// The clipboard popover, when it is open.
    clip_popover: Option<ClipPopover>,
    session_menu: Option<session_menu::SessionMenu>,
    pending_app_crashes: std::collections::VecDeque<aurora_common::ipc::AppCrash>,
    clip_restore: Option<
        smithay_client_toolkit::reexports::calloop::channel::Sender<clipboard_watch::Command>,
    >,
    clip_status: Option<TextKey>,
    clip_locked: bool,
    clip_generation: u64,
    /// The smart centre drawer, when it is open.
    drawer: Option<SmartCentre>,
    /// The dimming veil behind the drawer. It is a separate surface because
    /// the design dims the *whole desktop* while the drawer covers only the
    /// right 402 px, and a click anywhere on it closes the drawer.
    veil: Option<Veil>,
    /// Notification history, loaded at startup and written when it changes.
    history: aurora_common::notifications::History,
    /// Do not disturb, mirrored from `settings.dnd` so the drawer can toggle
    /// it without reloading the settings file on every frame.
    dnd: bool,
    dnd_switch: aurora_ui::Switches<()>,
    /// Which outputs currently accept chrome input, indexed like `ribbons`.
    /// Tracked so regions are only rewritten when a state actually changes.
    chrome_input_enabled: Vec<bool>,
    acrylic_manager: Option<OrgAuroraAcrylicManagerV1>,
    /// True once both surfaces have been configured at least once.
    configured: bool,
    exit: bool,
    text: TextRenderer,
    ribbon_text: ribbon_text::RibbonText,
    clock: String,
    last_tick: Instant,

    socket: Option<UnixStream>,
    socket_tx: Vec<u8>,
    socket_rx: Vec<u8>,

    windows: Vec<WindowInfo>,
    active: Option<u64>,
    workspace: u32,
    workspace_count: u32,
    output_workspaces: Vec<u32>,
    /// The usable area of each output, published to the compositor because
    /// only the shell knows the ribbon and Dock geometry.
    work_areas: Vec<aurora_common::ipc::WorkArea>,
    /// The areas last handed to the compositor, so an unchanged set is not
    /// re-sent on every output event.
    published_work_areas: Vec<aurora_common::ipc::WorkArea>,
    dock_targets: Vec<aurora_common::ipc::DockTarget>,
    dirty: bool,

    /// Dock icons, decoded once per size. A miss is cached too, so a missing
    /// icon is not looked up on every frame.
    dock_icons: DockIconCache,
    /// Media/status glyphs. Kept separate from `dock_icons` because the media
    /// card must resolve `music`, `prev`, `play` … in the theme's `status`
    /// directory, never in `apps` (`music` is also the pink Music app icon).
    status_icons: DockIconCache,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    modifiers: Modifiers,
    launcher: Option<Launcher>,
    apps: aurora_apps::Registry,
    pacing: pacing::Pacing,
    /// Decoded launcher icons, keyed by desktop id.
    icon_cache: std::collections::HashMap<(String, i32), Option<IconImage>>,
    /// Logical size of the output the shell is on. The launcher and overview
    /// are fullscreen overlays, so they need the real screen size.
    screen_size: (u32, u32),
    /// The toast stack, oldest first. The design caps it at three: a fourth
    /// notification evicts the oldest card instead of growing past the corner.
    toasts: Vec<Toast>,
    osd: Option<Osd>,
    overlay_request: Option<OverlayMode>,
    /// A drawer tab to open once the event queue has drained. The IPC handler
    /// cannot open a surface itself (it has no `QueueHandle`), so it records
    /// the request and the main loop acts on it.
    drawer_request: Option<chrome::DrawerTab>,
    settings: Settings,
    settings_mtime: Option<std::time::SystemTime>,
    quick_settings: quick_settings::Snapshot,
    quick_settings_tx: Option<std::sync::mpsc::Sender<quick_settings::Control>>,
    quick_switch_pending: bool,
    /// The default sink's level, shown and changed by the quick-settings slider.
    volume_cache: VolumeCache,
    /// The panel's backlight, shown and changed by the same pane.
    brightness_cache: BrightnessCache,
    /// A slider drag in progress: which one, and the last level committed.
    ///
    /// Dragging commits on every step *change* rather than per motion event:
    /// a `wpctl` or logind call per pixel would be hundreds of processes per
    /// drag. One call per whole percent is still finer than the eye can see.
    slider_drag: Option<SliderDrag>,
    /// XDG data directories, captured once. The Dock resolves status icons
    /// itself rather than through the app registry, which indexes desktop
    /// entries and would not find `wifi` or `battery`.
    data_dirs: Vec<PathBuf>,
    /// Recent files as of the last launcher open. Read once per open rather
    /// than per frame: `recently-used.xbel` is a whole file and the list only
    /// changes when something opens a document.
    recent_items: Vec<aurora_apps::launcher::RecentItem>,
    ai: AiUi,
    /// The MPRIS player on the quick-settings card, its decoded cover and the
    /// background poller behind both.
    media: media::MediaCache,
}

/// The fullscreen control capsule.
///
/// The design's `.app-fs-chip`: a 32 px glass chip at the top right with the
/// app's 18 px tile, its name, a "全屏" sub-label, an `Esc 退出全屏` button, a
/// separator and the AI button. It is not permanently visible: it fades in
/// when the pointer reaches the top edge of the screen and fades out three
/// seconds after the pointer last moved, so a fullscreen app gets the whole
/// screen back.
struct FullscreenChip {
    feedback: aurora_ui::Feedback,
    surface: LayerSurface,
    pool: SlotPool,
    width: u32,
    height: u32,
    configured: bool,
    dirty: bool,
    buttons: Vec<(Region, ChipAction)>,
    /// 0 -> hidden, 1 -> shown. The capsule's own spring, separate from the
    /// chrome fade: the chrome fades out on entering fullscreen, but the
    /// capsule must be able to come and go repeatedly while fullscreen.
    appear: Spring,
    /// `Instant` of the last pointer motion, or the moment it was shown.
    /// Past `FS_HIDE_AFTER_MS` the capsule starts hiding.
    shown_at: Instant,
    /// True once the pointer has summoned it and it has not yet timed out.
    summoned: bool,
    /// The input region is enabled only while the capsule is actually shown, so
    /// a hidden capsule cannot eat a click meant for the app under it.
    input_enabled: bool,
}

/// A click on the fullscreen capsule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChipAction {
    Exit,
    Ai,
}

/// Decoded Dock icons by application name, at the two sizes the Dock draws.
///
/// A `None` is cached as well: a missing icon must not send the shell back to
/// the filesystem on every frame, and the initial-letter fallback is stable.
#[derive(Default)]
struct DockIconCache {
    entries: std::collections::HashMap<(&'static str, i32), Option<IconImage>>,
}

impl DockIconCache {
    fn get(&self, name: &'static str, size: i32) -> Option<Option<IconImage>> {
        self.entries.get(&(name, size)).cloned()
    }

    fn insert(&mut self, name: &'static str, size: i32, icon: Option<IconImage>) {
        self.entries.insert((name, size), icon);
    }
}

impl Shell {
    // Keep animation state on the owning surface. A closed flyout or a
    // disconnected output takes its pending pointer feedback with it.
    fn feedback_surfaces(
        &mut self,
    ) -> impl Iterator<Item = (&wl_surface::WlSurface, &mut aurora_ui::Feedback)> {
        [
            self.launcher
                .as_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
            self.drawer
                .as_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
            self.calendar
                .as_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
            self.clip_popover
                .as_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
            self.ai
                .modal
                .as_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
            self.session_menu
                .as_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
            self.app_menu
                .as_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
        ]
        .into_iter()
        .flatten()
        .chain(
            self.fullscreen_outputs
                .values_mut()
                .filter_map(|output| output.chip.as_mut())
                .map(|chip| (chip.surface.wl_surface(), &mut chip.feedback)),
        )
        .chain(
            self.docks
                .iter_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
        )
        .chain(
            self.ribbons
                .iter_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
        )
        .chain(
            self.toasts
                .iter_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
        )
    }

    /// Drop a launcher/toast surface and its acrylic object together.
    fn destroy_overlay_acrylic(acrylic: Option<OrgAuroraAcrylicV1>) {
        if let Some(acrylic) = acrylic {
            acrylic.destroy();
        }
    }

    /// Move the ribbon's blur region to the width the compositor assigned.
    ///
    /// The surface is created before the first configure, when only the
    /// fallback width is known; without this the blur would stop at 1440 on a
    /// wider output.
    fn resize_ribbon_acrylic(&self, index: usize) {
        let Some(ribbon) = self.ribbons.get(index) else {
            return;
        };
        if let Some(acrylic) = ribbon.acrylic.as_ref() {
            acrylic.set_region(0.0, 0.0, ribbon.width as f64, METRICS.topbar_h as f64);
        }
    }

    /// Ask the compositor for a live blur behind a rounded region of `surface`.
    #[allow(clippy::too_many_arguments)]
    fn create_acrylic(
        &self,
        surface: &wl_surface::WlSurface,
        qh: &QueueHandle<Self>,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        radius: f64,
    ) -> Option<OrgAuroraAcrylicV1> {
        let manager = self.acrylic_manager.as_ref()?;
        let acrylic = manager.get_acrylic(surface, qh, ());
        acrylic.set_region(x, y, width, height);
        acrylic.set_corner_radius(radius);
        let (r, g, b, a) = acrylic_tint(&self.settings);
        acrylic.set_tint(r, g, b, a);
        acrylic.set_enabled(if self.settings.opaque_panels() { 0 } else { 1 });
        Some(acrylic)
    }

    /// Re-apply the material tint after the appearance settings changed.
    fn update_acrylic(&self) {
        let (r, g, b, a) = acrylic_tint(&self.settings);
        let enabled = if self.settings.opaque_panels() { 0 } else { 1 };
        let surfaces = self
            .ribbons
            .iter()
            .filter_map(|ribbon| ribbon.acrylic.as_ref())
            .chain(self.docks.iter().filter_map(|dock| dock.acrylic.as_ref()))
            .chain(
                self.launcher
                    .as_ref()
                    .and_then(|launcher| launcher.acrylic.as_ref()),
            )
            .chain(
                self.toasts
                    .iter()
                    .filter_map(|toast| toast.acrylic.as_ref()),
            );
        for acrylic in surfaces {
            acrylic.set_tint(r, g, b, a);
            acrylic.set_enabled(enabled);
        }
        // The chrome's own blur follows the fullscreen fade, not the
        // transparency preference: a faded surface must not leave its blurred
        // backdrop behind, which is what a screenshot caught.
        self.set_chrome_acrylic_enabled();
    }

    /// Enable or disable the ribbon's and Dock's blur together.
    ///
    /// The acrylic backdrop is a separate quad the *compositor* draws; fading
    /// the surface's own buffer does not touch it. Without this a fullscreen
    /// app still showed a blurred Dock-shaped rectangle over its content.
    fn set_chrome_acrylic_enabled(&self) {
        for ribbon in &self.ribbons {
            if let Some(acrylic) = &ribbon.acrylic {
                acrylic.set_enabled(i32::from(
                    !self.settings.opaque_panels() && !self.output_is_fullscreen(&ribbon.output),
                ));
            }
        }
        for dock in &self.docks {
            if let Some(acrylic) = &dock.acrylic {
                acrylic.set_enabled(i32::from(
                    !self.settings.opaque_panels()
                        && !self.output_is_fullscreen(&dock.output)
                        && (!dock.auto_hidden || dock.reveal.target() > 0.0),
                ));
            }
        }
    }

    fn palette(&self) -> ShellPalette {
        // P0: the ribbon, Dock, launcher and panels all paint from the shared
        // token table. `reduce_transparency` arrives already folded into the
        // glass alpha by `Theme::from`, so there is no second switch here.
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let color = |c: [u8; 4]| TextColor::rgba(c[0], c[1], c[2], c[3]);
        // Overlay tints are the hairline colour at different strengths: dark
        // panels lift with white, light panels sink with ink, and the result
        // stays neutral so only real state uses the accent.
        let overlay = |alpha: u8| {
            if theme.high_contrast {
                return color(theme.card());
            }
            TextColor::rgba(
                theme.hairline[0],
                theme.hairline[1],
                theme.hairline[2],
                alpha,
            )
        };
        ShellPalette {
            accent: color(theme.accent),
            panel_bg: color(theme.glass),
            launcher_bg: color(theme.glass_strong),
            text: color(theme.text),
            secondary: color(theme.text_2),
            tertiary: color(theme.text_3),
            on_accent: color(theme.on_accent),
            hairline: color(theme.hairline),
            glass_border: color(theme.hairline),
            // A dark theme's pill base is deep ink; a light theme's is its own
            // surface. Semi-transparent so the glass hue still dominates — an
            // opaque base turned the pill almost black over a dark wallpaper.
            pill_base: if theme.high_contrast {
                color(theme.sidebar)
            } else if theme.dark {
                color([0x04, 0x07, 0x0A, 0x66])
            } else {
                color([0xF2, 0xF6, 0xF4, 0x66])
            },
            button: overlay(20),
            button_dim: overlay(10),
            card: overlay(14),
            search_bg: overlay(14),
            danger: color(theme.danger),
            win: color(theme.surface),
        }
    }

    fn socket_path() -> Option<std::path::PathBuf> {
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .map(|dir| dir.join(SHELL_SOCKET_NAME))
    }

    fn connect_if_needed(&mut self) {
        if self.socket.is_some() {
            return;
        }
        let Some(path) = Self::socket_path() else {
            return;
        };
        if let Ok(stream) = UnixStream::connect(path) {
            let _ = stream.set_nonblocking(true);
            if self.pacing.peers.register(&stream).is_err() {
                return;
            }
            self.socket = Some(stream);
            self.dock_targets.clear();
            self.dirty = true;
        }
    }

    fn poll_ipc(&mut self, qh: &QueueHandle<Self>) {
        self.connect_if_needed();

        if let Some(stream) = self.socket.as_mut() {
            let mut buffer = [0u8; 4096];
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) => {
                        self.socket = None;
                        self.windows.clear();
                        self.active = None;
                        self.dirty = true;
                        break;
                    }
                    Ok(n) => self.socket_rx.extend_from_slice(&buffer[..n]),
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => {
                        self.socket = None;
                        break;
                    }
                }
            }
        }

        while let Some(position) = self.socket_rx.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.socket_rx.drain(..=position).collect();
            match serde_json::from_slice::<ShellEvent>(&line[..line.len() - 1]) {
                Ok(ShellEvent::Snapshot {
                    windows,
                    active,
                    workspace,
                    workspace_count,
                    output_workspaces,
                    maximized_outputs,
                }) => {
                    let windows_changed = windows != self.windows;
                    let changed = maximized_outputs != self.maximized_outputs
                        || output_workspaces != self.output_workspaces
                        || windows_changed
                        || active != self.active
                        || workspace != self.workspace
                        || workspace_count != self.workspace_count;
                    if changed {
                        let minimized = windows.iter().filter(|window| window.minimized).count();
                        eprintln!(
                            "snapshot windows={} active={:?} workspace={} minimized={} output_workspaces={:?}",
                            windows.len(),
                            active,
                            workspace,
                            minimized,
                            output_workspaces
                        );
                        if windows_changed {
                            self.invalidate_dock_window_rows();
                        }
                        self.windows = windows;
                        self.active = active;
                        self.workspace = workspace;
                        self.workspace_count = workspace_count;
                        self.output_workspaces = output_workspaces;
                        self.maximized_outputs = maximized_outputs;
                        self.dirty = true;
                    }
                }
                Ok(ShellEvent::DockEdge { edge, corridor }) => {
                    self.dock_edge = edge;
                    self.dock_corridor = corridor;
                    for dock in &mut self.docks {
                        // A leave and re-entry can arrive in the same dispatch.
                        if !dock.at_reveal_edge(edge) {
                            dock.reveal_at = None;
                        }
                    }
                }
                Ok(ShellEvent::ToggleLauncher) => {
                    self.overlay_request = Some(OverlayMode::Apps);
                }
                Ok(ShellEvent::ToggleSwitcher) => {
                    self.overlay_request = Some(OverlayMode::Windows);
                }
                Ok(ShellEvent::Lock) => {
                    // The compositor already stopped routing input to us.
                    self.defer_app_crash();
                    self.close_session_menu();
                    self.close_app_menu();
                    self.close_dock_windows();
                    self.calendar = None;
                    self.clip_popover = None;
                    self.clip_locked = true;
                    self.update_clipboard_capture();
                    if let Some(launcher) = self.launcher.take() {
                        Shell::destroy_overlay_acrylic(launcher.acrylic);
                    }
                    self.clear_toasts();
                }
                Ok(ShellEvent::Unlock) => {
                    self.clip_locked = false;
                    self.update_clipboard_capture();
                }
                Ok(ShellEvent::Osd { kind, value }) => {
                    self.show_osd(kind, value, qh);
                }
                Ok(ShellEvent::ToggleControlCentre) => {
                    // Super+A now means the smart centre's quick settings, the
                    // surface whose tiles these are. The launcher's old control
                    // centre remains reachable but is no longer the default.
                    self.drawer_request = Some(chrome::DrawerTab::Quick);
                }
                Ok(ShellEvent::ToggleSmartCentre) => {
                    self.drawer_request = Some(chrome::DrawerTab::Notifications);
                }
                Ok(ShellEvent::ToggleClipboard) => {
                    if let Err(err) = self.toggle_clipboard(qh) {
                        eprintln!("clipboard toggle failed: {err:?}");
                    }
                }
                Ok(ShellEvent::DismissCalendar) => self.close_calendar(),
                Ok(ShellEvent::ToggleCalendar) => {
                    if self.calendar.as_ref().is_some_and(|panel| !panel.closing) {
                        self.close_calendar();
                    } else if let Err(err) = self.open_calendar(qh) {
                        eprintln!("calendar open failed: {err:?}");
                    }
                }
                Ok(ShellEvent::DismissOverlays) => {
                    self.overlay_request = None;
                    self.close_app_menu();
                    self.close_dock_windows();
                    if !self.showing_app_crash() {
                        self.close_session_menu();
                    }
                    self.close_launcher();
                    self.close_drawer();
                    self.close_calendar();
                    self.close_clipboard();
                }
                Ok(ShellEvent::MediaKey { key }) => {
                    self.handle_media_key(key, qh);
                }
                Ok(ShellEvent::FullscreenEdge { output_name }) => {
                    // The compositor reports the edge crossing; the design only
                    // reveals the capsule on approaching the top, and hides it
                    // on stillness rather than on leaving, so the other half is
                    // the 3 s timer in `tick_fullscreen`.
                    self.summon_chip(&output_name);
                }
                Ok(ShellEvent::AppCrashed { report }) => self.queue_app_crash(report),
                Ok(ShellEvent::Notification { title, body }) => {
                    // Every notification goes into the history first, so a
                    // missed toast is never lost. Do-not-disturb suppresses
                    // only the toast, which is what the switch promises — and
                    // so does fullscreen, where a card over the app is the one
                    // thing the mode is for.
                    let previous_count = self.history.notices.len();
                    self.history.push(aurora_common::notifications::Notice::now(
                        "Aurora",
                        title.clone(),
                        body.clone(),
                    ));
                    let dropped = (previous_count + 1).saturating_sub(self.history.notices.len());
                    if dropped > 0
                        && let Some(drawer) = self.drawer.as_mut()
                    {
                        drawer.focus = match drawer.focus {
                            Some(DrawerAction::Notice(index)) => Some(
                                index
                                    .checked_sub(dropped)
                                    .map_or(DrawerAction::Dnd, DrawerAction::Notice),
                            ),
                            Some(DrawerAction::DismissNotice(index)) => Some(
                                index
                                    .checked_sub(dropped)
                                    .map_or(DrawerAction::Dnd, DrawerAction::DismissNotice),
                            ),
                            focus => focus,
                        };
                    }
                    self.history.save();
                    self.dirty = true;
                    eprintln!(
                        "notification recorded ({} unread): {title}",
                        self.history.unread()
                    );
                    if self.dnd {
                        eprintln!("do not disturb: toast suppressed");
                    } else if self
                        .fullscreen_outputs
                        .values()
                        .any(|output| output.window.is_some())
                    {
                        eprintln!("fullscreen: toast suppressed");
                    } else {
                        self.show_notification(title, body, qh);
                    }
                    if self.drawer.is_some()
                        && let Err(err) = self.draw_drawer()
                    {
                        eprintln!("drawer redraw failed: {err:?}");
                    }
                }
                Ok(ShellEvent::FullscreenChanged {
                    output_name,
                    output,
                    id,
                    active,
                    app_id,
                    title,
                }) => {
                    eprintln!(
                        "fullscreen output={output} active={active} app={app_id} title={title:?}"
                    );
                    self.set_fullscreen(
                        output_name,
                        active.then_some(FullscreenWindow { id, app_id, title }),
                        qh,
                    );
                    self.dirty = true;
                }
                Ok(ShellEvent::WorkspaceChanged { index, count }) => {
                    if index != self.workspace || count != self.workspace_count {
                        self.workspace = index;
                        self.workspace_count = count;
                        self.dirty = true;
                    }
                }
                Err(_) => {}
            }
        }

        if self.socket.is_none() && !self.clip_locked {
            self.clip_locked = true;
            self.defer_app_crash();
            self.clip_popover = None;
            self.update_clipboard_capture();
        }
        self.flush_tx();
    }

    fn flush_tx(&mut self) {
        let Some(stream) = self.socket.as_mut() else {
            return;
        };
        while !self.socket_tx.is_empty() {
            match stream.write(&self.socket_tx) {
                Ok(n) => {
                    self.socket_tx.drain(..n);
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => {
                    self.socket = None;
                    self.socket_tx.clear();
                    break;
                }
            }
        }
    }

    fn queue_command(&mut self, command: ShellCommand) {
        if let Ok(mut bytes) = serde_json::to_vec(&command) {
            bytes.push(b'\n');
            self.socket_tx.extend_from_slice(&bytes);
        }
        self.flush_tx();
    }

    fn start_lock_client(&mut self) {
        self.queue_command(ShellCommand::LockSession);
    }

    fn close_launcher(&mut self) {
        self.search_ime.disable();
        if self.app_menu.as_ref().is_some_and(|menu| menu.launcher) {
            self.close_app_menu();
        }
        let reduce_motion = self.settings.reduce_motion;
        let Some(launcher) = self.launcher.as_mut() else {
            return;
        };
        if launcher.closing {
            return;
        }
        launcher.closing = true;
        launcher.appear.set_target(0.0);
        if reduce_motion {
            launcher.appear.snap_to(0.0);
        } else {
            launcher
                .surface
                .set_keyboard_interactivity(KeyboardInteractivity::None);
            launcher.surface.commit();
        }
        if reduce_motion && let Some(launcher) = self.launcher.take() {
            Shell::destroy_overlay_acrylic(launcher.acrylic);
            eprintln!("launcher closed");
        }
    }

    /// Show a notification toast, evicting the oldest once the stack is full.
    ///
    /// Each toast is its own layer surface: the compositor's acrylic backdrop
    /// is one rounded region per surface, so a single stack surface could only
    /// blur one card (`set_region` is per acrylic object). The cards therefore
    /// have to be positioned individually anyway — layer-shell margins give
    /// each one its own slot in the stack.
    fn show_notification(&mut self, title: String, body: String, qh: &QueueHandle<Self>) {
        // One line per toast so a scene test can prove the completion and undo
        // notifications fired without reading the private body from a log.
        eprintln!("toast: {title}");
        // The design: at most three, newest at the bottom. A fourth evicts the
        // oldest *immediately* — fading it while the new one slides in would
        // leave four cards on screen, which is what the cap is there to stop.
        while self.toasts.len() >= TOAST_STACK_MAX {
            let oldest = self.toasts.remove(0);
            Shell::destroy_overlay_acrylic(oldest.acrylic);
            eprintln!(
                "notification evicted (stack {}/{})",
                self.toasts.len(),
                TOAST_STACK_MAX
            );
        }

        let reduce_motion = self.settings.reduce_motion;
        let lines = if body.is_empty() {
            1
        } else {
            self.toast_body_lines(&body)
        };
        let card_height = chrome::toast_height(lines);
        let surface_height = card_height + TOAST_SHADOW * 2;

        let surface = self.compositor_state.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("aurora-toast"),
            None,
        );
        layer.set_anchor(Anchor::BOTTOM | Anchor::RIGHT);
        layer.set_size(
            (chrome::TOAST_W + TOAST_SHADOW * 2) as u32,
            surface_height as u32,
        );
        // Place it in the stack. The bottom margin is recomputed for the whole
        // stack whenever one is added or removed, which is what keeps the cards
        // from overlapping as their heights differ.
        let bottom = self.toast_stack_bottom_for_next(card_height);
        layer.set_margin(
            0,
            chrome::TOAST_MARGIN - TOAST_SHADOW,
            (bottom - TOAST_SHADOW).max(0),
            0,
        );
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        // Only the card is interactive. The 6 px shadow ring around it is
        // transparent, so leaving it in the input region would let a toast
        // swallow clicks over the window behind it — the same defect the Dock's
        // tooltip strip had. If the region cannot be created the surface stays
        // fully interactive, which is the pre-existing behaviour; a toast is
        // transient, so this is not worth failing the notification over.
        match smithay_client_toolkit::compositor::Region::new(&self.compositor_state) {
            Ok(region) => {
                region.add(TOAST_SHADOW, TOAST_SHADOW, chrome::TOAST_W, card_height);
                layer
                    .wl_surface()
                    .set_input_region(Some(region.wl_region()));
            }
            Err(err) => eprintln!("could not restrict the toast input region: {err:?}"),
        }
        layer.commit();

        let pool_size = ((chrome::TOAST_W + TOAST_SHADOW * 2) * surface_height * 4) as usize;
        let pool = match SlotPool::new(pool_size, &self.shm) {
            Ok(pool) => pool,
            Err(err) => {
                eprintln!("could not create toast pool: {err:?}");
                return;
            }
        };

        let mut appear = Spring::new(SpringConfig::SNAPPY, 0.0);
        appear.set_target(1.0);
        if reduce_motion {
            appear.snap_to(1.0);
        }

        // The × button, already in *surface* coordinates: pointer events are
        // surface-local, and the card sits TOAST_SHADOW in from the surface
        // edge, so storing card coordinates here would put the hit area 6 px
        // up and left of where the glyph is painted.
        let close = Region::from_floats(
            (TOAST_SHADOW + chrome::TOAST_W - chrome::TOAST_PAD - chrome::TOAST_CLOSE) as f64,
            (TOAST_SHADOW + chrome::TOAST_PAD) as f64,
            chrome::TOAST_CLOSE as f64,
            chrome::TOAST_CLOSE as f64,
        );

        self.toasts.push(Toast {
            feedback: aurora_ui::Feedback::default(),
            surface: layer,
            pool,
            width: (chrome::TOAST_W + TOAST_SHADOW * 2) as u32,
            height: surface_height as u32,
            card_height,
            title,
            body,
            acrylic: None,
            appear,
            closing: false,
            expires: Instant::now() + TOAST_LIFETIME,
            paused: false,
            held: TOAST_LIFETIME,
            life_step: TOAST_LIFE_STEPS,
            close,
            configured: false,
        });
        self.reflow_toasts();
        eprintln!(
            "notification shown (stack {}/{})",
            self.toasts.len(),
            TOAST_STACK_MAX
        );
    }

    /// How many lines the body needs at the card's text width, capped.
    fn toast_body_lines(&mut self, body: &str) -> i32 {
        // Title and body share the same text column: 336 − 2×11 padding −
        // 30 icon − 9 gap − 18 close − 6 gap between body and close.
        let width = (chrome::TOAST_W - 2 * chrome::TOAST_PAD - chrome::TOAST_ICON - 9 - 25) as f32;
        let lines = self
            .text
            .wrap_lines(body, TOAST_BODY_FONT, TOAST_BODY_LINE, "Inter", width, 2);
        lines as i32
    }

    /// The bottom margin a new toast would get, before it joins the stack.
    fn toast_stack_bottom_for_next(&self, card_height: i32) -> i32 {
        let heights: Vec<i32> = self
            .toasts
            .iter()
            .map(|toast| toast.card_height)
            .chain(std::iter::once(card_height))
            .collect();
        chrome::toast_stack(&heights)
            .last()
            .copied()
            .unwrap_or(chrome::TOAST_MARGIN)
    }

    /// Recompute every toast's slot in the stack.
    ///
    /// Called whenever a card joins or leaves. The margin is the only thing
    /// that moves — the card's own surface never changes size — so this costs
    /// one commit per toast and no repainting.
    ///
    /// `chrome::toast_stack` works in *card* offsets: the distance from the
    /// output's bottom edge to the card's bottom edge. A layer surface is
    /// `TOAST_SHADOW` px taller than its card on each side, so the margin
    /// layer-shell wants — the gap between the output edge and the surface —
    /// is the card offset minus that padding.
    fn reflow_toasts(&mut self) {
        let heights: Vec<i32> = self.toasts.iter().map(|toast| toast.card_height).collect();
        let offsets = chrome::toast_stack(&heights);
        for (toast, bottom) in self.toasts.iter_mut().zip(offsets) {
            // The enter animation is a 16 px rise: an animating card sits
            // lower than its resting slot and climbs into it, which is cheap
            // here because the offset is already a bottom margin. Moving the
            // card inside its own buffer would clip — the surface is only
            // TOAST_SHADOW px taller than the card.
            let rise = ((1.0 - toast.appear.position().clamp(0.0, 1.0)) * 16.0).round() as i32;
            toast.surface.set_margin(
                0,
                chrome::TOAST_MARGIN - TOAST_SHADOW,
                (bottom - TOAST_SHADOW - rise).max(0),
                0,
            );
            toast.surface.commit();
        }
    }

    /// Advance every toast's spring, countdown and expiry.
    ///
    /// Returns the indices that need repainting, because a settled stack must
    /// not redraw on every frame: the countdown bar is the only thing that
    /// changes while a toast is merely sitting there, and it only changes when
    /// a whole 1/24th of its lifespan has passed.
    fn tick_toasts(&mut self, dt: f32, reduce_motion: bool) -> Vec<usize> {
        let now = Instant::now();
        // Flags rather than indices: finished cards are removed below, and an
        // index recorded against the old layout would point at a different
        // card afterwards.
        let mut redraw = vec![false; self.toasts.len()];
        let mut expired = Vec::new();
        // A card's enter/leave rise lives in its layer margin, so any frame in
        // which a spring actually moved has to re-place the stack.
        let mut moved = false;

        for (index, toast) in self.toasts.iter_mut().enumerate() {
            redraw[index] |= toast.feedback.animating();
            if !toast.appear.is_settled() {
                toast.appear.step(dt);
                redraw[index] = true;
                moved = true;
            }
            if toast.closing {
                if toast.appear.is_settled() {
                    expired.push(index);
                }
                continue;
            }
            let remaining = if toast.paused {
                // Hovering freezes the countdown. `held` is what was left when
                // the pointer arrived, so leaving resumes from exactly there
                // instead of granting a fresh 4.2 s.
                toast.held
            } else {
                toast.expires.saturating_duration_since(now)
            };
            if remaining.is_zero() {
                toast.closing = true;
                toast.appear.set_target(0.0);
                if reduce_motion {
                    toast.appear.snap_to(0.0);
                }
                redraw[index] = true;
                continue;
            }
            // The bar is a 24-step countdown; repaint only when the step
            // changes, so a stack that is merely counting down costs a handful
            // of frames per second rather than one per refresh.
            let step = (remaining.as_secs_f32() / TOAST_LIFETIME.as_secs_f32()
                * TOAST_LIFE_STEPS as f32)
                .ceil() as i32;
            if step != toast.life_step {
                toast.life_step = step;
                redraw[index] = true;
            }
        }

        // Remove finished cards back-to-front so the indices stay valid, and
        // drop their redraw flags with them. The survivors keep their order, so
        // the remaining flags still line up.
        let mut removed = false;
        for index in expired.into_iter().rev() {
            let toast = self.toasts.remove(index);
            redraw.remove(index);
            Shell::destroy_overlay_acrylic(toast.acrylic);
            removed = true;
            eprintln!(
                "notification hidden (stack {}/{})",
                self.toasts.len(),
                TOAST_STACK_MAX
            );
        }
        if removed || moved {
            self.reflow_toasts();
        }
        redraw
            .into_iter()
            .enumerate()
            .filter_map(|(index, wanted)| wanted.then_some(index))
            .collect()
    }

    /// Drop the whole stack without animating (lock, drawer, exit).
    fn clear_toasts(&mut self) {
        for toast in self.toasts.drain(..) {
            Shell::destroy_overlay_acrylic(toast.acrylic);
        }
    }

    /// Freeze or resume one toast's countdown.
    ///
    /// Entering remembers exactly how long was left; leaving restarts the
    /// deadline from that remainder. Recomputing the remainder from `expires`
    /// on exit would have let a hover *extend* the toast by however long the
    /// pointer rested on it, which is the bug this pair of fields exists to
    /// avoid.
    fn set_toast_hover(&mut self, index: usize, hovered: bool) {
        let now = Instant::now();
        let Some(toast) = self.toasts.get_mut(index) else {
            return;
        };
        if toast.closing || toast.paused == hovered {
            return;
        }
        toast.paused = hovered;
        if hovered {
            toast.held = toast.expires.saturating_duration_since(now);
            eprintln!("toast paused with {:?} left", toast.held);
        } else {
            toast.expires = now + toast.held;
            eprintln!("toast resumed");
        }
    }

    /// Begin fading one toast out, the way its deadline would.
    fn start_toast_close(&mut self, index: usize) {
        let reduce_motion = self.settings.reduce_motion;
        let Some(toast) = self.toasts.get_mut(index) else {
            return;
        };
        if toast.closing {
            return;
        }
        toast.closing = true;
        toast.appear.set_target(0.0);
        if reduce_motion {
            toast.appear.snap_to(0.0);
        }
        eprintln!("notification dismissed");
    }

    /// Paint toast `index` and its acrylic backdrop.
    ///
    /// The card's fields are copied out first: painting needs `&mut self` for
    /// the text renderer and the icon cache, which cannot coexist with a
    /// borrow of the stack entry.
    fn draw_toast(&mut self, index: usize) -> Result<()> {
        let palette = self.palette();
        let backdrop = acrylic_tint(&self.settings);
        let Some(toast) = self.toasts.get(index) else {
            return Ok(());
        };
        if !toast.configured {
            // Layer-shell forbids attaching a buffer before the first
            // configure; the configure handler calls back in.
            return Ok(());
        }
        let width = toast.width.max(1) as i32;
        let height = toast.height.max(1) as i32;
        let card_height = toast.card_height;
        let title = toast.title.clone();
        let body = toast.body.clone();
        let close = toast.close;
        let life = toast.life_step.clamp(0, TOAST_LIFE_STEPS);
        let opacity = toast.appear.position().clamp(0.0, 1.0);
        let has_acrylic = toast.acrylic.is_some();

        let mut canvas = Canvas::new_transparent(width, height);
        // A soft ring stands in for the design's 24 px box-shadow: nested
        // rounded rectangles from the surface edge inward, darkest nearest the
        // card. The card is painted over the middle, so only the 6 px margin
        // that no card covers is ever seen.
        for step in 0..TOAST_SHADOW {
            let inset = step as f32;
            let alpha = (4 + step * 4).clamp(4, 28) as u8;
            canvas.fill_rounded_rect(
                inset,
                inset,
                width as f32 - inset * 2.0,
                height as f32 - inset * 2.0,
                chrome::TOAST_RADIUS + (TOAST_SHADOW - step) as f32,
                TextColor::rgba(0, 0, 0, alpha),
            );
        }

        // The enter animation is a rise out of the corner, and it lives in the
        // stack margin (`reflow_toasts`), not here: moving the card inside a
        // fixed-size surface would clip it, because the surface is only 6 px
        // taller than the card.
        let card_y = TOAST_SHADOW;
        // The card: strong glass over the blurred backdrop.
        canvas.fill_rounded_rect(
            TOAST_SHADOW as f32,
            card_y as f32,
            chrome::TOAST_W as f32,
            card_height as f32,
            chrome::TOAST_RADIUS,
            palette.launcher_bg,
        );
        // A hairline border, which is what separates the card from a bright
        // wallpaper when the blur is disabled.
        canvas.stroke_rounded_rect(
            TOAST_SHADOW as f32,
            card_y as f32,
            chrome::TOAST_W as f32,
            card_height as f32,
            chrome::TOAST_RADIUS,
            palette.glass_border,
        );

        let icon_box = Region::from_floats(
            (TOAST_SHADOW + chrome::TOAST_PAD) as f64,
            (card_y + chrome::TOAST_PAD) as f64,
            chrome::TOAST_ICON as f64,
            chrome::TOAST_ICON as f64,
        );
        // The app tile behind the glyph: the design paints each notification
        // with the sending app's colour, and the protocol has no app field, so
        // every toast carries the Aurora accent gradient. When the IPC grows an
        // app id this is the one paint that changes.
        canvas.fill_rounded_rect_with(
            icon_box.x as f32,
            icon_box.y as f32,
            icon_box.width as f32,
            icon_box.height as f32,
            chrome::TOAST_ICON_RADIUS,
            |x, y| {
                let t = ((x - icon_box.x as f32 + y - icon_box.y as f32)
                    / (icon_box.width as f32 + icon_box.height as f32))
                    .clamp(0.0, 1.0);
                let (a, b, u) = if t < 0.55 {
                    ((0x40u8, 0x6Eu8, 0xFFu8), (0x8Bu8, 0x5Cu8, 0xF6u8), t / 0.55)
                } else {
                    (
                        (0x8Bu8, 0x5Cu8, 0xF6u8),
                        (0x22u8, 0xC5u8, 0x8Au8),
                        (t - 0.55) / 0.45,
                    )
                };
                let mix = |p: u8, q: u8| (p as f32 + (q as f32 - p as f32) * u).round() as u8;
                TextColor::rgba(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2), 255)
            },
        );
        self.paint_system_icon(
            &mut canvas,
            "aurora",
            icon_box,
            TextColor::rgba(255, 255, 255, 255),
        );

        let text_left = TOAST_SHADOW + chrome::TOAST_PAD + chrome::TOAST_ICON + 9;
        let text_width = close.x as f32 - 6.0;
        let title_bitmap = self.text.rasterize_weighted(
            &title,
            TOAST_TITLE_FONT,
            TOAST_TITLE_LINE,
            "Inter",
            TextWeight::SEMIBOLD,
            palette.text.as_rgba(),
            text_width,
        );
        canvas.blend_bitmap(&title_bitmap, text_left, card_y + chrome::TOAST_PAD - 1);
        if !body.is_empty() {
            let body_bitmap = self.text.rasterize_wrapped(
                &body,
                TOAST_BODY_FONT,
                TOAST_BODY_LINE,
                "Inter",
                palette.secondary.as_rgba(),
                text_width,
                2,
            );
            canvas.blend_bitmap(
                &body_bitmap,
                text_left,
                card_y + chrome::TOAST_PAD + chrome::TOAST_TITLE_H,
            );
        }

        // The close button: a dim × whose hit region the pointer handler
        // checks (and where hover also pauses the countdown). `close` is
        // already surface-local, so no shadow offset is added here.
        let close_glyph = self.text.rasterize(
            "×",
            13.0,
            15.0,
            "Inter",
            palette.tertiary.as_rgba(),
            chrome::TOAST_CLOSE as f32,
        );
        canvas.blend_bitmap(&close_glyph, close.x as i32 + 3, close.y as i32 + 1);

        // The countdown bar: a 2 px accent strip pinned flush to the card's
        // bottom edge, shortening from the right as the toast ages. It is
        // inset by the card's padding rather than run edge to edge like the
        // design's `left:0` CSS, because the canvas does not clip to the
        // rounded corner — a full-width bar would square off the arc.
        let track_w = chrome::TOAST_W - 2 * chrome::TOAST_PAD;
        let bar_y = (card_y + card_height - chrome::TOAST_LIFE_H) as f32;
        canvas.fill_rounded_rect(
            (TOAST_SHADOW + chrome::TOAST_PAD) as f32,
            bar_y,
            track_w as f32,
            chrome::TOAST_LIFE_H as f32,
            1.0,
            palette.button_dim,
        );
        let life_w = (track_w as f32 * life as f32 / TOAST_LIFE_STEPS as f32).round() as i32;
        if life_w > 0 {
            canvas.fill_rounded_rect(
                (TOAST_SHADOW + chrome::TOAST_PAD) as f32,
                bar_y,
                life_w as f32,
                chrome::TOAST_LIFE_H as f32,
                1.0,
                palette.accent,
            );
        }

        // Blur exactly the card, not the shadow ring around it: a blurred
        // shadow is a visible rectangle over the wallpaper. The backdrop is
        // created in the configure handler (the object needs the surface to
        // exist, which it only does after the role is configured), so on the
        // first paint there is nothing to update yet.
        if has_acrylic && let Some(acrylic) = self.toasts[index].acrylic.as_ref() {
            acrylic.set_region(
                TOAST_SHADOW as f64,
                card_y as f64,
                chrome::TOAST_W as f64,
                card_height as f64,
            );
            let (r, g, b, a) = backdrop;
            acrylic.set_tint(r, g, b, a);
            acrylic.set_enabled(if self.settings.opaque_panels() { 0 } else { 1 });
        }

        let stride = width * 4;
        let Some(toast) = self.toasts.get_mut(index) else {
            return Ok(());
        };
        toast.feedback.paint(
            &mut canvas,
            &aurora_common::theme::Theme::from(&self.settings),
            [close.rounded(4.)],
        );
        let pixels = canvas.into_pixels();
        let (buffer, shm_canvas) = toast
            .pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .context("creating toast buffer")?;
        let dst_pixels = shm_canvas.as_chunks_mut::<4>().0;
        let src_pixels = pixels.as_chunks::<4>().0;
        for (dst, src) in dst_pixels.iter_mut().zip(src_pixels.iter()) {
            let alpha = (src[3] as f32 * opacity).round() as u32;
            dst[0] = (src[2] as u32 * alpha / 255) as u8;
            dst[1] = (src[1] as u32 * alpha / 255) as u8;
            dst[2] = (src[0] as u32 * alpha / 255) as u8;
            dst[3] = alpha as u8;
        }
        toast
            .surface
            .wl_surface()
            .damage_buffer(0, 0, width, height);
        buffer
            .attach_to(toast.surface.wl_surface())
            .context("attaching toast buffer")?;
        toast.surface.commit();
        Ok(())
    }

    fn show_osd(&mut self, kind: String, value: u8, qh: &QueueHandle<Self>) {
        let reduce_motion = self.settings.reduce_motion;
        if let Some(osd) = self.osd.as_mut() {
            osd.kind = kind;
            osd.value = value;
            osd.expires = Instant::now() + Duration::from_millis(4000);
            osd.closing = false;
            osd.appear.set_target(1.0);
            if reduce_motion {
                osd.appear.snap_to(1.0);
            }
            if let Err(err) = self.draw_osd() {
                eprintln!("osd redraw failed: {err:?}");
            }
            return;
        }

        let surface = self.compositor_state.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("aurora-osd"),
            None,
        );
        layer.set_anchor(Anchor::BOTTOM);
        layer.set_size(320, 76);
        layer.set_margin(0, 0, 96, 0);
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();

        let pool = match SlotPool::new((320 * 76 * 4) as usize, &self.shm) {
            Ok(pool) => pool,
            Err(err) => {
                eprintln!("could not create osd pool: {err:?}");
                return;
            }
        };
        let mut appear = Spring::new(SpringConfig::SNAPPY, 0.0);
        appear.set_target(1.0);
        if reduce_motion {
            appear.snap_to(1.0);
        }
        let acrylic = self.create_acrylic(layer.wl_surface(), qh, 6.0, 6.0, 308.0, 64.0, 18.0);
        self.osd = Some(Osd {
            surface: layer,
            pool,
            width: 320,
            height: 76,
            kind,
            value,
            acrylic,
            appear,
            closing: false,
            expires: Instant::now() + Duration::from_millis(4000),
        });
        eprintln!("osd shown");
    }

    fn draw_osd(&mut self) -> Result<()> {
        let palette = self.palette();
        let Some(osd) = self.osd.as_ref() else {
            return Ok(());
        };
        let width = osd.width.max(1) as i32;
        let height = osd.height.max(1) as i32;
        let kind = osd.kind.clone();
        let value = osd.value.min(100);
        let opacity = osd.appear.position().clamp(0.0, 1.0);

        let mut canvas = Canvas::new_transparent(width, height);
        canvas.fill_rounded_rect(
            2.0,
            2.0,
            width as f32 - 4.0,
            height as f32 - 4.0,
            20.0,
            TextColor::rgba(0, 0, 0, 80),
        );
        canvas.fill_rounded_rect(
            4.0,
            4.0,
            width as f32 - 8.0,
            height as f32 - 8.0,
            18.0,
            palette.launcher_bg,
        );

        let (glyph, label) = match kind.as_str() {
            "brightness" => ("☀", i18n::t(TextKey::Brightness)),
            "mute" => ("🔇", i18n::t(TextKey::Muted)),
            _ => ("🔊", i18n::t(TextKey::Volume)),
        };
        let icon = self
            .text
            .rasterize(glyph, 20.0, 24.0, "Inter", palette.text.as_rgba(), 32.0);
        canvas.blend_bitmap(&icon, 20, 18);
        self.text.draw(
            &mut canvas,
            label,
            56,
            18,
            width as f32 - 96.0,
            13.0,
            18.0,
            "Inter",
            TextWeight::MEDIUM,
            palette.text,
        );
        let value_label = if kind == "mute" {
            "—".to_string()
        } else {
            format!("{value}%")
        };
        let value_bitmap = self.text.rasterize(
            &value_label,
            13.0,
            18.0,
            "Inter",
            palette.secondary.as_rgba(),
            64.0,
        );
        canvas.blend_bitmap(&value_bitmap, width - 20 - value_bitmap.width as i32, 18);

        // Level track.
        let track_x = 56.0;
        let track_w = width as f32 - 76.0;
        canvas.fill_rounded_rect(track_x, 44.0, track_w, 8.0, 4.0, palette.search_bg);
        if kind != "mute" && value > 0 {
            let filled = track_w * (value as f32 / 100.0);
            canvas.fill_rounded_rect(track_x, 44.0, filled, 8.0, 4.0, palette.accent);
        }

        let pixels = canvas.into_pixels();
        let stride = width * 4;
        let Some(osd) = self.osd.as_mut() else {
            return Ok(());
        };
        // Studio §8.2 moves the whole OSD up 10 px, including its backdrop.
        osd.surface
            .set_margin(0, 0, 96 - ((1. - opacity) * 10.).round() as i32, 0);
        let (buffer, shm_canvas) = osd
            .pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .context("creating osd buffer")?;
        let dst_pixels = shm_canvas.as_chunks_mut::<4>().0;
        let src_pixels = pixels.as_chunks::<4>().0;
        for (dst, src) in dst_pixels.iter_mut().zip(src_pixels.iter()) {
            let alpha = (src[3] as f32 * opacity).round() as u32;
            dst[0] = (src[2] as u32 * alpha / 255) as u8;
            dst[1] = (src[1] as u32 * alpha / 255) as u8;
            dst[2] = (src[0] as u32 * alpha / 255) as u8;
            dst[3] = alpha as u8;
        }
        osd.surface.wl_surface().damage_buffer(0, 0, width, height);
        buffer
            .attach_to(osd.surface.wl_surface())
            .context("attaching osd buffer")?;
        osd.surface.commit();
        Ok(())
    }

    /// The control centre: appearance toggles, session state (battery,
    /// network, workspace count) and shortcuts to Settings or the lock
    /// screen. It reads sysfs directly, so it still works before any portal or
    /// D-Bus service is up.
    fn draw_control_centre(&mut self) -> Result<()> {
        let palette = self.palette();
        // Take everything needed from the launcher up front and release the
        // borrow: the drawing code below needs `&mut self.text` at the same
        // time, so holding `self.launcher.as_mut()` would not compile.
        let (width, height, appearance) = {
            let Some(launcher) = self.launcher.as_mut() else {
                return Ok(());
            };
            let width = launcher.width.max(1) as i32;
            let height = launcher.height.max(1) as i32;
            launcher.buttons.clear();
            launcher.close = Region::new(width - 40, 16, 24, 24);
            (width, height, launcher.appear.position().clamp(0.0, 1.0))
        };
        let mut buttons: Vec<(Region, LauncherAction)> = Vec::new();

        let mut canvas = Canvas::new_transparent(width, height);
        canvas.fill_rounded_rect(
            0.0,
            0.0,
            width as f32,
            height as f32,
            20.0,
            palette.launcher_bg,
        );
        canvas.fill_rounded_rect(24.0, 0.0, 48.0, 2.0, 1.0, palette.accent);

        self.text.draw(
            &mut canvas,
            "Control centre",
            24,
            24,
            260.0,
            18.0,
            24.0,
            "Inter",
            TextWeight::BOLD,
            palette.text,
        );
        canvas.fill_rounded_rect((width - 40) as f32, 16.0, 24.0, 24.0, 8.0, palette.button);
        let close_bitmap =
            self.text
                .rasterize("×", 16.0, 18.0, "Inter", palette.secondary.as_rgba(), 24.0);
        canvas.blend_bitmap(&close_bitmap, width - 36, 18);

        // Session status card.
        let battery = battery_state();
        let network = self.network_summary();
        let bluetooth = self.bluetooth_summary();
        canvas.fill_rounded_rect(20.0, 64.0, (width - 40) as f32, 56.0, 14.0, palette.card);
        let (battery_text, battery_detail): (String, &str) = match battery {
            Some((percent, charging)) => (
                format!("{percent}%"),
                if charging { "Charging" } else { "On battery" },
            ),
            None => ("AC".to_string(), "No battery"),
        };
        self.text.draw(
            &mut canvas,
            "Battery",
            36,
            76,
            120.0,
            11.0,
            14.0,
            "Inter",
            TextWeight::NORMAL,
            palette.secondary,
        );
        self.text.draw(
            &mut canvas,
            &battery_text,
            36,
            90,
            120.0,
            15.0,
            18.0,
            "Inter",
            TextWeight::MEDIUM,
            palette.text,
        );
        let battery_hint = self.text.rasterize(
            battery_detail,
            11.0,
            14.0,
            "Inter",
            palette.secondary.as_rgba(),
            120.0,
        );
        canvas.blend_bitmap(&battery_hint, 100, 92);

        self.text.draw(
            &mut canvas,
            "Network",
            width - 148,
            76,
            120.0,
            11.0,
            14.0,
            "Inter",
            TextWeight::NORMAL,
            palette.secondary,
        );
        self.text.draw(
            &mut canvas,
            &network,
            width - 148,
            90,
            128.0,
            15.0,
            18.0,
            "Inter",
            TextWeight::MEDIUM,
            palette.text,
        );
        // The Bluetooth line only exists when the machine has an adapter: a
        // row that always said "No adapter" would be noise on every desktop
        // without one.
        if let Some(bluetooth) = bluetooth {
            self.text.draw(
                &mut canvas,
                "Bluetooth",
                width - 148,
                112,
                120.0,
                10.0,
                14.0,
                "Inter",
                TextWeight::NORMAL,
                palette.secondary,
            );
            self.text.draw(
                &mut canvas,
                &bluetooth,
                width - 148,
                125,
                150.0,
                11.0,
                15.0,
                "Inter",
                TextWeight::MEDIUM,
                palette.text,
            );
        }

        // Appearance toggles.
        let toggles = [
            ("Dark mode", self.settings.dark, LauncherAction::ToggleDark),
            (
                "Reduce motion",
                self.settings.reduce_motion,
                LauncherAction::ToggleMotion,
            ),
            (
                "Reduce transparency",
                self.settings.reduce_transparency,
                LauncherAction::ToggleTransparency,
            ),
        ];
        let row_height = 44.0f32;
        for (index, (label, on, action)) in toggles.iter().enumerate() {
            let row = 136.0 + index as f32 * (row_height + 6.0);
            canvas.fill_rounded_rect(
                20.0,
                row,
                (width - 40) as f32,
                row_height,
                12.0,
                palette.card,
            );
            self.text.draw(
                &mut canvas,
                label,
                36,
                row as i32 + 13,
                (width - 140) as f32,
                13.0,
                18.0,
                "Inter",
                TextWeight::NORMAL,
                palette.text,
            );
            let switch_x = (width - 84) as f32;
            let switch_y = row + 12.0;
            canvas.fill_rounded_rect(
                switch_x,
                switch_y,
                44.0,
                20.0,
                10.0,
                if *on {
                    palette.accent
                } else {
                    palette.search_bg
                },
            );
            let knob_x = if *on { switch_x + 26.0 } else { switch_x + 4.0 };
            canvas.fill_rounded_rect(
                knob_x,
                switch_y + 3.0,
                14.0,
                14.0,
                7.0,
                TextColor::rgba(255, 255, 255, 240),
            );
            buttons.push((
                Region::new(20, row as i32, width - 40, row_height as i32),
                action.clone(),
            ));
        }

        // Actions.
        let action_row = 136.0 + toggles.len() as f32 * (row_height + 6.0) + 8.0;
        for (index, (label, action)) in [
            ("Lock screen", LauncherAction::LockNow),
            ("All settings", LauncherAction::OpenSettings),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 20.0 + index as f32 * ((width as f32 - 48.0) / 2.0 + 8.0);
            let button_w = (width as f32 - 48.0) / 2.0;
            canvas.fill_rounded_rect(
                x,
                action_row,
                button_w,
                38.0,
                12.0,
                if index == 0 {
                    palette.accent
                } else {
                    palette.button
                },
            );
            let color = if index == 0 {
                TextColor::rgba(255, 255, 255, 250)
            } else {
                palette.text
            };
            self.text.draw(
                &mut canvas,
                label,
                x as i32 + 14,
                action_row as i32 + 10,
                button_w - 24.0,
                12.0,
                18.0,
                "Inter",
                TextWeight::MEDIUM,
                color,
            );
            buttons.push((
                Region::new(x as i32, action_row as i32, button_w as i32, 38),
                action,
            ));
        }

        let stride = width * 4;
        let Some(launcher) = self.launcher.as_mut() else {
            return Ok(());
        };
        launcher.buttons = buttons;
        launcher.feedback.paint(
            &mut canvas,
            &aurora_common::theme::Theme::from(&self.settings),
            launcher.buttons.iter().map(|(r, _)| r.rounded(8.)),
        );
        let pixels = canvas.into_pixels();
        let (buffer, shm_canvas) = launcher
            .pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .context("creating control-centre buffer")?;
        let dst = shm_canvas.as_chunks_mut::<4>().0;
        let src = pixels.as_chunks::<4>().0;
        for (dst, src) in dst.iter_mut().zip(src.iter()) {
            let alpha = (src[3] as f32 * appearance).round() as u32;
            dst[0] = (src[2] as u32 * alpha / 255) as u8;
            dst[1] = (src[1] as u32 * alpha / 255) as u8;
            dst[2] = (src[0] as u32 * alpha / 255) as u8;
            dst[3] = alpha as u8;
        }
        launcher
            .surface
            .wl_surface()
            .damage_buffer(0, 0, width, height);
        buffer
            .attach_to(launcher.surface.wl_surface())
            .context("attaching control-centre buffer")?;
        launcher.surface.commit();
        Ok(())
    }

    fn reload_apps(&mut self) {
        self.pacing.apps_dirty = false;
        let apps = aurora_apps::Registry::load();
        if apps.entries() != self.apps.entries() {
            self.apps = apps;
            self.invalidate_dock_window_rows();
            self.icon_cache.clear();
            self.dirty = true;
        }
    }

    fn toggle_launcher(&mut self, mode: OverlayMode, qh: &QueueHandle<Self>) -> Result<()> {
        let output = self
            .launcher
            .as_ref()
            .and_then(|launcher| launcher.output.clone());
        self.toggle_launcher_on(mode, output, qh)
    }

    fn toggle_launcher_on(
        &mut self,
        mode: OverlayMode,
        output: Option<wl_output::WlOutput>,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        self.close_app_menu();
        self.close_calendar();
        let output_size = output
            .as_ref()
            .and_then(|output| self.docks.iter().find(|dock| &dock.output == output))
            .map_or(self.screen_size, |dock| dock.size);
        if self
            .launcher
            .as_ref()
            .is_some_and(|launcher| launcher.output != output || launcher.closing)
            && let Some(launcher) = self.launcher.take()
        {
            Self::destroy_overlay_acrylic(launcher.acrylic);
        }
        // Decide from a short immutable borrow; acting on it needs `&mut self`.
        let existing_mode = self.launcher.as_ref().map(|launcher| launcher.mode);
        if mode == OverlayMode::Apps && existing_mode != Some(mode) {
            self.reload_apps();
        }
        if let Some(existing_mode) = existing_mode {
            if existing_mode == mode {
                self.close_launcher();
            } else {
                let size = match mode {
                    OverlayMode::Control => (360, 460),
                    OverlayMode::Apps => output_size,
                    OverlayMode::Windows => (520, 400),
                };
                if let Some(launcher) = self.launcher.as_mut() {
                    launcher.mode = mode;
                    launcher.search.clear();
                    launcher.focus = LauncherFocus::Search;
                    launcher.offset = 0;
                    launcher.selected = 0;
                    // A mode change can change the panel height; the surface
                    // is resized so the client-side size matches the layer.
                    if launcher.width != size.0 || launcher.height != size.1 {
                        launcher.surface.set_size(size.0, size.1);
                        launcher.surface.commit();
                        let _ = launcher
                            .pool
                            .resize((size.0 as usize * size.1 as usize * 4).max(1));
                    }
                }
                self.draw_launcher()?;
            }
            return Ok(());
        }

        let surface = self.compositor_state.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("aurora-launcher"),
            output.as_ref(),
        );
        layer.set_anchor(Anchor::empty());
        let (overlay_w, overlay_h) = match mode {
            OverlayMode::Control => (360, 460),
            // The application list is a Launchpad-style fullscreen grid.
            OverlayMode::Apps => output_size,
            OverlayMode::Windows => (520, 400),
        };
        layer.set_size(overlay_w, overlay_h);
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.commit();

        let pool = SlotPool::new(overlay_w as usize * overlay_h as usize * 4, &self.shm)
            .context("creating launcher pool")?;
        let acrylic = self.create_acrylic(
            layer.wl_surface(),
            qh,
            0.0,
            0.0,
            overlay_w as f64,
            overlay_h as f64,
            20.0,
        );
        self.launcher = Some(Launcher {
            feedback: aurora_ui::Feedback::default(),
            output,
            surface: layer,
            pool,
            width: overlay_w,
            height: overlay_h,
            buttons: Vec::new(),
            close: Region::new(overlay_w as i32 - 40, 16, 24, 24),
            search: TextInput::new().with_max_chars(64),
            focus: LauncherFocus::Search,
            search_region: Region::new(0, 0, 0, 0),
            selected: 0,
            offset: 0,
            category: Category::All,
            hits: Vec::new(),
            hits_query: String::new(),
            hits_category: None,
            file_index: None,
            mode,
            acrylic,
            closing: false,
            appear: {
                let mut appear = Spring::new(SpringConfig::SNAPPY, 0.0);
                appear.set_target(1.0);
                if self.settings.reduce_motion {
                    appear.snap_to(1.0);
                }
                appear
            },
        });
        eprintln!("launcher open");
        // Read the recent list once per open. The file only changes when
        // something opens a document, so a per-frame read would be wasted.
        if mode == OverlayMode::Apps {
            self.recent_items = aurora_apps::launcher::load_recent(4);
            // Files move underneath a long-lived shell; a fresh index per open
            // is what makes a just-created document findable without a restart.
            if let Some(launcher) = self.launcher.as_mut() {
                launcher.file_index = None;
            }
        }
        Ok(())
    }

    /// The category chips' widths at the current language.
    ///
    /// The design's 46 px chip is sized for two Chinese characters. English
    /// labels such as "Frequent" do not fit, and a pseudo-locale in the QA
    /// phase will be longer still, so the chip grows to its shaped label plus
    /// the design's horizontal padding instead of clipping the word.
    fn launcher_chip_widths(&mut self) -> Vec<i32> {
        let scale = self.settings.text_size.factor();
        let style = TextStyle::new(11.0 * scale, 14.0 * scale, "Inter").weight(WEIGHT_LABEL);
        let padding = if scale > 1.0 { 24 } else { 18 };
        Category::CHOICES
            .iter()
            .map(|category| {
                let width = self
                    .text
                    .measure_styled(category_label(*category), style)
                    .ceil() as i32;
                (width + padding).max(chrome::LAUNCH_CHIP_W)
            })
            .collect()
    }

    /// Draw the 2 px keyboard outline outside the control, as in
    /// prototype.html's launcher focus rules.
    fn launcher_focus_ring(&self, canvas: &mut Canvas, region: Region, radius: f32) {
        let [r, g, b, a] = aurora_common::theme::Theme::from(&self.settings).focus;
        let focus = TextColor::rgba(r, g, b, a);
        for outset in [3.0, 4.0] {
            canvas.stroke_rounded_rect(
                region.x as f32 - outset,
                region.y as f32 - outset,
                region.width as f32 + 2.0 * outset,
                region.height as f32 + 2.0 * outset,
                radius + outset,
                focus,
            );
        }
    }

    fn launcher_layout(
        &mut self,
        recent: usize,
        visible: usize,
        total: usize,
    ) -> chrome::LaunchLayout {
        let (width, height) = self.launcher.as_ref().map_or((1440, 900), |launcher| {
            (launcher.width.max(1) as i32, launcher.height.max(1) as i32)
        });
        let chip_widths = self.launcher_chip_widths();
        chrome::launch_layout_paged_widths(
            width,
            height,
            &chip_widths,
            recent,
            visible,
            total,
            self.settings.text_size.factor(),
        )
    }

    /// The launcher: the design's full-screen application grid.
    ///
    /// A 1040 px column starting 86 px down, over a blurred scrim — explicitly
    /// not a 700 px command palette. Layout comes from
    /// [`chrome::launch_layout`], so what is painted and what is clickable are
    /// the same rectangles.
    fn draw_app_grid(&mut self) -> Result<()> {
        let palette = self.palette();
        let accent = palette.accent;
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let scale = self.settings.text_size.factor();
        let scaled = |value: i32| (value as f32 * scale).round() as i32;
        let text_style = |size, line| TextStyle::new(size * scale, line * scale, "Inter");
        let (width, height) = match self.launcher.as_ref() {
            Some(launcher) => (launcher.width.max(1) as i32, launcher.height.max(1) as i32),
            None => return Ok(()),
        };
        // Build the grouped search list before reading it. The call is a no-op
        // when the query and chip have not changed, so a frame that only moves
        // the pointer does not re-filter the index.
        self.refresh_search();
        let query = self
            .launcher
            .as_ref()
            .map(|launcher| launcher.search.text().to_string())
            .unwrap_or_default();
        let search_mode = !query.trim().is_empty();
        let category = self
            .launcher
            .as_ref()
            .map(|launcher| launcher.category)
            .unwrap_or(Category::All);
        let recent_items = if query.is_empty() && category == Category::All {
            self.recent_items.clone()
        } else {
            // Recent items are a browsing aid; a search or a category is a
            // deliberate narrowing, and mixing them in makes results noisy.
            Vec::new()
        };

        // The registry is the only source of applications (design spec §7.4):
        // no hardcoded Terminal/Settings/Files entries. Test Client is a
        // development binary and deliberately absent from a release image.
        // A non-empty query uses the grouped list instead of this grid.
        let results = if search_mode {
            Vec::new()
        } else {
            self.launcher_results(&query, category)
        };

        let mut canvas = Canvas::new_transparent(width, height);

        // Scrim: the design uses `--scrim` plus a 36 px blur, which the
        // acrylic object behind this surface provides. The fill is what makes
        // the desktop unreadable enough for the column to carry.
        let scrim = if self.settings.opaque_panels() {
            let [r, g, b, a] = if theme.high_contrast {
                theme.ink
            } else {
                theme.surface
            };
            TextColor::rgba(r, g, b, a)
        } else if theme.dark {
            TextColor::rgba(0x02, 0x05, 0x06, if scale > 1.0 { 133 } else { 0xE8 })
        } else {
            TextColor::rgba(0xE8, 0xF0, 0xEC, 153)
        };
        canvas.fill_rect(0, 0, width, height, scrim);

        let recent_count = recent_items.len().min(4);
        let per_page = self.launcher_layout(recent_count, 0, 0).page_size;
        let launcher = self.launcher.as_mut().expect("checked above");
        launcher.feedback.sample(self.settings.reduce_motion);
        let focus = launcher.focus;
        if !search_mode {
            launcher.selected = launcher.selected.min(results.len().saturating_sub(1));
        }
        let selected = launcher.selected;
        let page = if search_mode { 0 } else { selected / per_page };
        let first = (page * per_page).min(results.len());
        let last = ((page + 1) * per_page).min(results.len());
        let page_results = first..last;
        let mut layout = self.launcher_layout(recent_count, page_results.len(), results.len());

        self.paint_launcher_header(&mut canvas, &layout, &palette, scale);

        // 580x54 search field, strong glass, magnifier on the left, the
        // shortcut hint on the right.
        canvas.fill_rounded_rect(
            layout.search.x as f32,
            layout.search.y as f32,
            layout.search.width as f32,
            layout.search.height as f32,
            16.0,
            palette.launcher_bg,
        );
        canvas.stroke_rounded_rect(
            layout.search.x as f32,
            layout.search.y as f32,
            layout.search.width as f32,
            layout.search.height as f32,
            16.0,
            palette.glass_border,
        );
        self.paint_system_icon(
            &mut canvas,
            "search",
            Region::from_floats(
                layout.search.x + 16.0,
                layout.search.y + (layout.search.height - 16.0) * 0.5,
                16.0,
                16.0,
            ),
            palette.tertiary,
        );
        let search_focused = focus == LauncherFocus::Search;
        let kbd_style = TextStyle::new(8.5 * scale, 11.0 * scale, "JetBrains Mono");
        let kbd_width = self.text.measure_styled("Ctrl K", kbd_style).ceil() as i32 + 10;
        let line_height = scaled(18);
        if search_focused {
            self.launcher_focus_ring(&mut canvas, layout.search, 16.0);
        }
        // The outer field carries the visible focus. Draw the shared widget
        // inside it without a second background.
        let style = InputStyle {
            font_size: 13.0 * scale,
            line_height: 18.0 * scale,
            family: "Inter",
            text: palette.text,
            placeholder: palette.tertiary,
            background: TextColor::rgba(0, 0, 0, 0),
            border: TextColor::rgba(0, 0, 0, 0),
            accent,
            radius: 0.0,
            padding: 0.0,
        };
        let input_rect = InputRect::new(
            layout.search.x as i32 + 44,
            layout.search.y as i32 + (layout.search.height as i32 - line_height) / 2,
            (layout.search.width as i32 - kbd_width - 72).max(1),
            line_height,
        );
        let caret = {
            let launcher = self.launcher.as_mut().expect("checked above");
            let mut preview = self.search_ime.preview(&launcher.search);
            let show_caret = preview.as_ref().is_none_or(|(_, visible)| *visible);
            let field = preview
                .as_mut()
                .map_or(&mut launcher.search, |(field, _)| field);
            let placeholder = i18n::t(TextKey::LauncherSearch);
            let renderer = self.ribbon_text.input(
                &mut self.text,
                if field.text().is_empty() {
                    placeholder
                } else {
                    field.text()
                },
                &style,
            );
            let caret = draw_text_input(
                &mut canvas,
                renderer,
                field,
                input_rect,
                &style,
                false,
                placeholder,
            );
            if search_focused && show_caret {
                canvas.fill_rect(caret, input_rect.y + 2, 1, line_height - 4, palette.text);
            }
            caret
        };
        self.paint_kbd(
            &mut canvas,
            (layout.search.x + layout.search.width) as i32 - kbd_width - 16,
            layout.search.y as i32
                + (layout.search.height as i32 - (kbd_style.line_height.ceil() as i32 + 5)) / 2,
            "Ctrl K",
            kbd_style,
            &palette,
        );

        // Category chips: 28 px tall, the active one on accent-soft with the
        // accent as its text colour.
        let mut buttons: Vec<(Region, LauncherAction)> = Vec::new();
        for (index, choice) in Category::CHOICES.iter().enumerate() {
            let Some(chip) = layout.chips.get(index) else {
                break;
            };
            let active = *choice == category;
            canvas.fill_rounded_rect(
                chip.x as f32,
                chip.y as f32,
                chip.width as f32,
                chip.height as f32,
                9.0,
                if active {
                    TextColor::rgba(accent.r(), accent.g(), accent.b(), 36)
                } else {
                    TextColor::rgba(0, 0, 0, 0)
                },
            );
            let style =
                text_style(11.0, 14.0).weight(if active { WEIGHT_LABEL } else { WEIGHT_BODY });
            // `rasterize` returns a bitmap as wide as its drawing surface, so
            // centring by `bitmap.width` centres the empty surface. Measure
            // the shaped run instead.
            let label = category_label(*choice);
            let text_width = self.text.measure_styled(label, style).ceil() as i32;
            let bitmap = self.text.rasterize_styled(
                label,
                style,
                if active {
                    accent.as_rgba()
                } else {
                    palette.secondary.as_rgba()
                },
                chip.width as f32,
            );
            canvas.blend_bitmap(
                &bitmap,
                chip.x as i32 + (chip.width as i32 - text_width) / 2,
                chip.y as i32 + (chip.height as i32 - scaled(14)) / 2,
            );
            if focus == LauncherFocus::Category(index) {
                self.launcher_focus_ring(&mut canvas, *chip, 9.0);
            }
            buttons.push((*chip, LauncherAction::Category(index)));
        }

        // Recent items: four 56 px cards with a 32 px icon, the name and the
        // folder it lives in.
        let mut recent_buttons = Vec::new();
        if recent_count > 0 {
            let heading_style = text_style(11.0, 15.0).weight(WEIGHT_TITLE);
            let label = self.text.rasterize_styled(
                i18n::t(TextKey::LauncherRecent),
                heading_style,
                palette.secondary.as_rgba(),
                200.0,
            );
            canvas.blend_bitmap(
                &label,
                layout.recent_label.x as i32,
                layout.recent_label.y as i32,
            );
            let note_style = text_style(10.5, 15.0);
            let note_label = i18n::t(TextKey::LauncherRecentNote);
            let note_width = self.text.measure_styled(note_label, note_style).ceil() as i32;
            let note = self.text.rasterize_styled(
                note_label,
                note_style,
                palette.tertiary.as_rgba(),
                100.0,
            );
            canvas.blend_bitmap(
                &note,
                (layout.recent_label.x + layout.recent_label.width) as i32 - note_width,
                layout.recent_label.y as i32,
            );
        }
        for (index, item) in recent_items.iter().enumerate() {
            let Some(card) = layout.recent.get(index) else {
                break;
            };
            canvas.fill_rounded_rect(
                card.x as f32,
                card.y as f32,
                card.width as f32,
                card.height as f32,
                12.0,
                palette.card,
            );
            let icon = self
                .dock_icon("editor", 32)
                .filter(|_| item.mime.starts_with("text/"))
                .or_else(|| {
                    self.dock_icon("photos", 32)
                        .filter(|_| item.mime.starts_with("image/"))
                })
                .or_else(|| self.dock_icon("files", 32))
                .or_else(|| self.dock_icon("folder", 32));
            match icon {
                Some(icon) => blit_rgba(
                    &mut canvas,
                    &icon,
                    card.x as i32 + 10,
                    card.y as i32 + (card.height as i32 - 32) / 2,
                    32,
                    32,
                ),
                None => canvas.fill_rounded_rect(
                    card.x as f32 + 10.0,
                    card.y as f32 + (card.height as f32 - 32.0) / 2.0,
                    32.0,
                    32.0,
                    9.0,
                    palette.accent,
                ),
            }
            let title = self.text.rasterize_styled(
                &item.display_name(),
                text_style(11.0, 14.0).weight(WEIGHT_LABEL),
                palette.text.as_rgba(),
                card.width as f32 - 60.0,
            );
            let text_y = card.y as i32 + (card.height as i32 - scaled(27)) / 2;
            canvas.blend_bitmap(&title, card.x as i32 + 52, text_y);
            let location = self.text.rasterize_styled(
                &item.location(),
                text_style(9.5, 12.0),
                palette.tertiary.as_rgba(),
                card.width as f32 - 60.0,
            );
            canvas.blend_bitmap(&location, card.x as i32 + 52, text_y + scaled(15));
            if focus == LauncherFocus::Recent(index) {
                self.launcher_focus_ring(&mut canvas, *card, 12.0);
            }
            recent_buttons.push((*card, LauncherAction::Recent(index)));
        }

        // The grid, or the AI card when nothing matched.
        let mut tile_buttons = Vec::new();
        // The section label names what the chip is showing, so "最近" is not
        // mistaken for part of the application list.
        if !page_results.is_empty() {
            let heading_style = text_style(11.0, 15.0).weight(WEIGHT_TITLE);
            let label = self.text.rasterize_styled(
                i18n::t(TextKey::LauncherAllApps),
                heading_style,
                palette.secondary.as_rgba(),
                240.0,
            );
            canvas.blend_bitmap(
                &label,
                layout.apps_label.x as i32,
                layout.apps_label.y as i32,
            );
            let count = i18n::one(TextKey::LauncherAppCount, results.len());
            let note_style = text_style(10.5, 15.0);
            let note_width = self.text.measure_styled(&count, note_style).ceil() as i32;
            let note =
                self.text
                    .rasterize_styled(&count, note_style, palette.tertiary.as_rgba(), 100.0);
            canvas.blend_bitmap(
                &note,
                (layout.apps_label.x + layout.apps_label.width) as i32 - note_width,
                layout.apps_label.y as i32,
            );
        }
        if search_mode && self.launcher_result_count() > 0 {
            let bottom = self.paint_search_results(&mut canvas, &layout, &palette, &mut buttons);
            if scale > 1.0
                && let Some(bottom) = bottom
            {
                layout.foot_left.y = bottom + 18.0;
                layout.foot_right.y = layout.foot_left.y;
            }
        } else if page_results.is_empty() {
            self.paint_launcher_ai(&mut canvas, &layout, &palette, &query, scale);
            if focus == LauncherFocus::Result {
                self.launcher_focus_ring(&mut canvas, layout.ai, 16.0);
            }
            buttons.push((layout.ai, LauncherAction::AskAi));
        } else {
            for (visible, result) in page_results.enumerate() {
                let Some(tile) = layout.tiles.get(visible) else {
                    break;
                };
                let entry = &results[result];
                let focused = focus == LauncherFocus::Result && result == selected;
                // .app-tile:hover sits behind the brand-coloured icon.
                if !focused && let Some(launcher) = &self.launcher {
                    launcher
                        .feedback
                        .paint_background(&mut canvas, *tile, 16., palette.card);
                }
                if focused {
                    canvas.fill_rounded_rect(
                        tile.x as f32,
                        tile.y as f32,
                        tile.width as f32,
                        tile.height as f32,
                        16.0,
                        TextColor::rgba(accent.r(), accent.g(), accent.b(), 36),
                    );
                    canvas.stroke_rounded_rect(
                        tile.x as f32,
                        tile.y as f32,
                        tile.width as f32,
                        tile.height as f32,
                        16.0,
                        TextColor::rgba(accent.r(), accent.g(), accent.b(), 110),
                    );
                }
                let icon_size = 56;
                let icon_x = (tile.x + (tile.width - icon_size as f64) * 0.5) as i32;
                // Icon + 9 px gap + name + 2 px + description = 94 of the
                // tile's 116, so the stack starts 11 px down and is centred
                // rather than sitting against the top edge.
                let content_h = 56 + 9 + scaled(15) + 3 + scaled(12);
                let icon_y = tile.y as i32 + (tile.height as i32 - content_h) / 2;
                if focused {
                    self.launcher_focus_ring(&mut canvas, *tile, 16.0);
                }
                match self.app_icon(LauncherAction::Desktop(entry.index)) {
                    Some(icon) => {
                        blit_rgba(&mut canvas, &icon, icon_x, icon_y, icon_size, icon_size)
                    }
                    None => {
                        let tint = TILE_TINTS[usize::from(entry.tile_index) % TILE_TINTS.len()];
                        canvas.fill_rounded_rect(
                            icon_x as f32,
                            icon_y as f32,
                            icon_size as f32,
                            icon_size as f32,
                            16.0,
                            TextColor::rgba(tint.0, tint.1, tint.2, 220),
                        );
                        let initial_style =
                            TextStyle::new(22.0, 26.0, "Inter").weight(WEIGHT_STRONG);
                        let initial_width = self
                            .text
                            .measure_styled(&entry.initial, initial_style)
                            .ceil() as i32;
                        let initial = self.text.rasterize_styled(
                            &entry.initial,
                            initial_style,
                            [255, 255, 255, 255],
                            56.0,
                        );
                        canvas.blend_bitmap(
                            &initial,
                            icon_x + (icon_size - initial_width) / 2,
                            icon_y + 15,
                        );
                    }
                }
                let name_style = text_style(11.5, 15.0).weight(WEIGHT_LABEL);
                let text_width = (tile.width as f32 - 12.0).max(1.0);
                let name_width = self
                    .text
                    .measure_styled(&entry.name, name_style)
                    .min(text_width)
                    .ceil();
                let label = self.text.rasterize_styled(
                    &entry.name,
                    name_style,
                    palette.text.as_rgba(),
                    text_width,
                );
                canvas.blend_bitmap(
                    &label,
                    (tile.x + (tile.width - name_width as f64) * 0.5) as i32,
                    icon_y + 65,
                );
                let description_style = text_style(9.5, 12.0);
                let description_width = self
                    .text
                    .measure_styled(&entry.description, description_style)
                    .min(text_width)
                    .ceil();
                let description = self.text.rasterize_styled(
                    &entry.description,
                    description_style,
                    palette.tertiary.as_rgba(),
                    text_width,
                );
                canvas.blend_bitmap(
                    &description,
                    (tile.x + (tile.width - description_width as f64) * 0.5) as i32,
                    icon_y + 68 + scaled(15),
                );
                tile_buttons.push((*tile, LauncherAction::Desktop(entry.index)));
            }
        }

        // Page dots and the two arrows, only on a grid that pages.
        let mut page_buttons = Vec::new();
        if !layout.dots.is_empty() {
            for (index, dot) in layout.dots.iter().enumerate() {
                let active = index == page;
                canvas.fill_rounded_rect(
                    dot.x as f32,
                    dot.y as f32,
                    dot.width as f32,
                    dot.height as f32,
                    dot.height as f32 * 0.5,
                    if active { accent } else { palette.tertiary },
                );
            }
            if layout.dots.len() > 1 {
                for (region, glyph, direction) in [(layout.prev, "‹", -1), (layout.next, "›", 1)]
                {
                    let bitmap = self.text.rasterize(
                        glyph,
                        16.0,
                        18.0,
                        "Inter",
                        palette.secondary.as_rgba(),
                        28.0,
                    );
                    canvas.blend_bitmap(&bitmap, region.x as i32 + 8, region.y as i32);
                    if focus == LauncherFocus::Page(direction) {
                        self.launcher_focus_ring(&mut canvas, region, 5.0);
                    }
                    page_buttons.push((region, LauncherAction::Page(direction)));
                }
            }
        }

        let left_hint = if search_mode {
            i18n::t(TextKey::LauncherHintSearch)
        } else {
            i18n::t(TextKey::LauncherHintGrid)
        };
        let right_hint = if search_mode {
            i18n::t(TextKey::LauncherSources)
        } else {
            i18n::t(TextKey::LauncherNatural)
        };
        let foot_style = text_style(9.5, 12.0);
        let left = self.text.rasterize_styled(
            left_hint,
            foot_style,
            palette.tertiary.as_rgba(),
            layout.foot_left.width as f32,
        );
        canvas.blend_bitmap(&left, layout.foot_left.x as i32, layout.foot_left.y as i32);
        let right_width = self
            .text
            .measure_styled(right_hint, foot_style)
            .min(layout.foot_right.width as f32);
        let right = self.text.rasterize_styled(
            right_hint,
            foot_style,
            palette.tertiary.as_rgba(),
            right_width.ceil(),
        );
        canvas.blend_bitmap(
            &right,
            (layout.foot_right.x + layout.foot_right.width) as i32 - right_width.ceil() as i32,
            layout.foot_right.y as i32,
        );

        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!("launcher layout focus={focus:?} selected={selected} page={page}");
            dump_region("launcher.search", layout.search);
            dump_region("launcher.footer", layout.foot_left);
            for (index, region) in layout.chips.iter().enumerate() {
                dump_region(&format!("launcher.chip.{index}"), *region);
            }
            for (region, action) in &recent_buttons {
                if let LauncherAction::Recent(index) = action {
                    dump_region(&format!("launcher.recent.{index}"), *region);
                }
            }
            for (index, tile) in layout.tiles.iter().enumerate() {
                dump_region(&format!("launcher.tile.{}", first + index), *tile);
            }
            if buttons
                .iter()
                .any(|(_, action)| matches!(action, LauncherAction::AskAi))
            {
                dump_region("launcher.ai", layout.ai);
            }
        }

        // Commit.
        let stride = width * 4;
        let Some(launcher) = self.launcher.as_mut() else {
            return Ok(());
        };
        let tiles = tile_buttons.len();
        launcher.buttons = tile_buttons;
        launcher.buttons.extend(recent_buttons);
        launcher.buttons.extend(buttons);
        launcher.buttons.extend(page_buttons);
        launcher.close = layout.esc;
        launcher.search_region = layout.search;
        launcher.feedback.paint(
            &mut canvas,
            &aurora_common::theme::Theme::from(&self.settings),
            launcher
                .buttons
                .iter()
                .enumerate()
                .map(|(index, (r, _))| {
                    if index < tiles {
                        r.background()
                    } else {
                        r.rounded(10.)
                    }
                })
                .chain([launcher.close.rounded(6.)]),
        );
        let pixels = canvas.into_pixels();
        let (buffer, shm_canvas) = launcher
            .pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .context("creating app grid buffer")?;
        let dst = shm_canvas.as_chunks_mut::<4>().0;
        let src = pixels.as_chunks::<4>().0;
        // Studio §8.2. Move the content over a stationary scrim in the
        // existing premultiplication pass. Avoid a second full-screen canvas.
        let appearance = launcher.appear.position().clamp(0.0, 1.0);
        let transform = aurora_motion::Transform2D::launcher(appearance);
        let (dx, dy) = transform.offset(width, height);
        let present = |dst: &mut [u8; 4], src: &[u8; 4]| {
            let alpha = ((src[3] as f32) * appearance).round() as u32;
            dst[0] = (src[2] as u32 * alpha / 255) as u8;
            dst[1] = (src[1] as u32 * alpha / 255) as u8;
            dst[2] = (src[0] as u32 * alpha / 255) as u8;
            dst[3] = alpha as u8;
        };
        if appearance >= 1.0 {
            for (pixel, source) in dst.iter_mut().zip(src) {
                present(pixel, source);
            }
        } else {
            let columns: Vec<_> = (0..width)
                .map(|x| {
                    ((x as f32 - dx) / transform.scale)
                        .round()
                        .clamp(0., (width - 1) as f32) as usize
                })
                .collect();
            for (y, row) in dst.chunks_mut(width as usize).enumerate() {
                let sy = ((y as f32 - dy) / transform.scale)
                    .round()
                    .clamp(0., (height - 1) as f32) as usize;
                for (pixel, &sx) in row.iter_mut().zip(&columns) {
                    present(pixel, &src[sy * width as usize + sx]);
                }
            }
            let project = |r: &mut Region| {
                r.x = r.x * f64::from(transform.scale) + f64::from(dx);
                r.y = r.y * f64::from(transform.scale) + f64::from(dy);
                r.width *= f64::from(transform.scale);
                r.height *= f64::from(transform.scale);
            };
            for (r, _) in &mut launcher.buttons {
                project(r);
            }
            project(&mut launcher.close);
            project(&mut launcher.search_region);
        }
        launcher
            .surface
            .wl_surface()
            .damage_buffer(0, 0, width, height);
        buffer
            .attach_to(launcher.surface.wl_surface())
            .context("attaching app grid buffer")?;
        self.search_ime.sync(
            launcher,
            [
                (caret as f32 * transform.scale + dx).round() as i32,
                (input_rect.y as f32 * transform.scale + dy).round() as i32,
                1,
                (line_height as f32 * transform.scale).round().max(1.) as i32,
            ],
        );
        launcher.surface.commit();
        Ok(())
    }

    /// The launcher's header: orb, title, and the `Esc` hint.
    fn paint_launcher_header(
        &mut self,
        canvas: &mut Canvas,
        layout: &chrome::LaunchLayout,
        palette: &ShellPalette,
        scale: f32,
    ) {
        let orb = layout.orb;
        canvas.fill_rounded_rect_with(
            orb.x as f32,
            orb.y as f32,
            orb.width as f32,
            orb.height as f32,
            11.0,
            |x, y| {
                let t = ((x - orb.x as f32 + y - orb.y as f32)
                    / (orb.width as f32 + orb.height as f32))
                    .clamp(0.0, 1.0);
                let (a, b, u) = if t < 0.55 {
                    ((0x40u8, 0x6Eu8, 0xFFu8), (0x8Bu8, 0x5Cu8, 0xF6u8), t / 0.55)
                } else {
                    (
                        (0x8Bu8, 0x5Cu8, 0xF6u8),
                        (0x22u8, 0xC5u8, 0x8Au8),
                        (t - 0.55) / 0.45,
                    )
                };
                let mix = |p: u8, q: u8| (p as f32 + (q as f32 - p as f32) * u).round() as u8;
                TextColor::rgba(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2), 255)
            },
        );
        self.paint_system_icon(
            canvas,
            "aurora",
            Region::from_floats(orb.x + 8.0, orb.y + 8.0, 18.0, 18.0),
            TextColor::rgba(255, 255, 255, 255),
        );
        let title = self.text.rasterize_styled(
            i18n::t(TextKey::LauncherTitle),
            TextStyle::new(19.0 * scale, 24.0 * scale, "Inter")
                .weight(WEIGHT_TITLE)
                .tracking(-0.01),
            palette.text.as_rgba(),
            layout.title.width as f32,
        );
        canvas.blend_bitmap(&title, layout.title.x as i32, layout.title.y as i32);

        // The design pairs an `Esc` keycap with the word 关闭, right-aligned to
        // the column's edge.
        let close_style = TextStyle::new(10.0 * scale, 13.0 * scale, "Inter");
        let close_label = i18n::t(TextKey::LauncherClose);
        let close_width = self.text.measure_styled(close_label, close_style).ceil() as i32;
        let esc_style = TextStyle::new(8.5 * scale, 11.0 * scale, "JetBrains Mono");
        let esc_width = self.text.measure_styled("Esc", esc_style).ceil() as i32 + 10;
        let total = esc_width + 7 + close_width;
        let start = (layout.esc.x + layout.esc.width) as i32 - total;
        self.paint_kbd(
            canvas,
            start,
            layout.esc.y as i32
                + (layout.esc.height as i32 - esc_style.line_height.ceil() as i32 - 5) / 2,
            "Esc",
            esc_style,
            palette,
        );
        let close = self.text.rasterize_styled(
            close_label,
            close_style,
            palette.tertiary.as_rgba(),
            close_width as f32,
        );
        canvas.blend_bitmap(
            &close,
            start + esc_width + 7,
            layout.esc.y as i32
                + (layout.esc.height as i32 - close_style.line_height.ceil() as i32) / 2,
        );
    }

    /// A `.kbd` keycap: mono label, 5 px horizontal padding, card fill and a
    /// hairline. Returns the painted width so the caller can align a label next
    /// to it.
    fn paint_kbd(
        &mut self,
        canvas: &mut Canvas,
        x: i32,
        y: i32,
        label: &str,
        style: TextStyle,
        palette: &ShellPalette,
    ) -> i32 {
        let width = self.text.measure_styled(label, style).ceil() as i32 + 10;
        let height = style.line_height.ceil() + 5.0;
        canvas.fill_rounded_rect(x as f32, y as f32, width as f32, height, 4.0, palette.card);
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            width as f32,
            height,
            4.0,
            palette.hairline,
        );
        let text =
            self.text
                .rasterize_styled(label, style, palette.tertiary.as_rgba(), width as f32);
        canvas.blend_bitmap(&text, x + 5, y + 3);
        width
    }

    /// The "hand this query to Aurora AI" card, shown only when nothing
    /// matched. The design gives it a gradient border and puts the query in
    /// the button's label.
    fn paint_launcher_ai(
        &mut self,
        canvas: &mut Canvas,
        layout: &chrome::LaunchLayout,
        palette: &ShellPalette,
        query: &str,
        scale: f32,
    ) {
        let card = layout.ai;
        // Gradient border: a slightly larger rounded rect in the brand
        // gradient with the glass card painted on top of it.
        canvas.fill_rounded_rect_with(
            card.x as f32,
            card.y as f32,
            card.width as f32,
            card.height as f32,
            16.0,
            |x, _| {
                let t = ((x - card.x as f32) / card.width as f32).clamp(0.0, 1.0);
                let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
                TextColor::rgba(mix(0x40, 0x22), mix(0x6E, 0xC5), mix(0xFF, 0x8A), 140)
            },
        );
        canvas.fill_rounded_rect(
            card.x as f32 + 1.0,
            card.y as f32 + 1.0,
            card.width as f32 - 2.0,
            card.height as f32 - 2.0,
            15.0,
            palette.launcher_bg,
        );
        self.paint_system_icon(
            canvas,
            "sparkle",
            Region::from_floats(
                card.x + 14.0,
                card.y + (card.height - 22.0) * 0.5,
                22.0,
                22.0,
            ),
            TextColor::rgba(0x9B, 0x7B, 0xFF, 0xFF),
        );
        let label = if query.is_empty() {
            i18n::t(TextKey::LauncherAskAi).to_string()
        } else {
            i18n::one(TextKey::LauncherAskAiQuery, query)
        };
        let bitmap = self.text.rasterize_styled(
            &label,
            TextStyle::new(12.0 * scale, 16.0 * scale, "Inter").weight(WEIGHT_LABEL),
            palette.text.as_rgba(),
            card.width as f32 - 140.0,
        );
        let text_y = card.y as i32 + ((card.height as f32 - 30.0 * scale) * 0.5).round() as i32;
        canvas.blend_bitmap(&bitmap, card.x as i32 + 48, text_y);
        let sub = self.text.rasterize_styled(
            i18n::t(TextKey::LauncherAiPreview),
            TextStyle::new(9.0 * scale, 12.0 * scale, "Inter"),
            palette.tertiary.as_rgba(),
            card.width as f32 - 140.0,
        );
        canvas.blend_bitmap(
            &sub,
            card.x as i32 + 48,
            text_y + (18.0 * scale).round() as i32,
        );
        // The "AI" tag on the right.
        let tag = Region::from_floats(
            card.x + card.width - 54.0,
            card.y + (card.height - 24.0) * 0.5,
            40.0,
            24.0,
        );
        canvas.fill_rounded_rect_with(
            tag.x as f32,
            tag.y as f32,
            tag.width as f32,
            tag.height as f32,
            6.0,
            |x, _| {
                let t = ((x - tag.x as f32) / tag.width as f32).clamp(0.0, 1.0);
                let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
                TextColor::rgba(mix(0x40, 0x8B), mix(0x6E, 0x5C), mix(0xFF, 0xF6), 220)
            },
        );
        let tag_style = TextStyle::new(8.5 * scale, 12.0 * scale, "Inter").weight(WEIGHT_STRONG);
        let tag_width = self.text.measure_styled("AI", tag_style).ceil() as i32;
        let tag_text =
            self.text
                .rasterize_styled("AI", tag_style, [255, 255, 255, 255], tag.width as f32);
        canvas.blend_bitmap(
            &tag_text,
            tag.x as i32 + (tag.width as i32 - tag_width) / 2,
            tag.y as i32 + ((tag.height as f32 - tag_style.line_height) * 0.5).round() as i32,
        );
    }

    /// Scroll by complete rows so the focused result and its heading stay
    /// inside the viewport even when the search has more hits than can fit.
    fn paint_search_results(
        &mut self,
        canvas: &mut Canvas,
        grid: &chrome::LaunchLayout,
        palette: &ShellPalette,
        buttons: &mut Vec<(Region, LauncherAction)>,
    ) -> Option<f64> {
        let launcher = self.launcher.as_mut().expect("launcher is drawing");
        let height = launcher.height as i32;
        let counts: Vec<usize> = launcher.hits.iter().map(|group| group.hits.len()).collect();
        let scale = self.settings.text_size.factor();
        let total = counts.iter().sum::<usize>();
        launcher.selected = launcher.selected.min(total.saturating_sub(1));
        let selected = launcher.selected;
        let focused = launcher.focus == LauncherFocus::Result;
        let mut offset = launcher.offset.min(selected);
        let mut layout = chrome::search_layout(grid, height, &counts, scale, offset);
        if focused {
            while offset < selected
                && offset + layout.iter().map(|group| group.rows.len()).sum::<usize>() <= selected
            {
                offset += 1;
                layout = chrome::search_layout(grid, height, &counts, scale, offset);
            }
        }
        launcher.offset = offset;
        let groups = launcher.hits.clone();
        let accent = palette.accent;
        let mut flat = offset;
        let mut bottom = None;
        for section in layout {
            let group = &groups[section.group];
            if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                dump_region(
                    &format!("launcher.group.{:?}", group.source),
                    section.header,
                );
            }
            let heading = self.text.rasterize_styled(
                source_label(group.source),
                TextStyle::new(9.5 * scale, 12.0 * scale, "Inter").weight(WEIGHT_TITLE),
                palette.tertiary.as_rgba(),
                section.header.width as f32,
            );
            canvas.blend_bitmap(
                &heading,
                section.header.x as i32 + 4,
                section.header.y as i32 + 4,
            );
            for (row_index, row) in section.rows {
                let hit = &group.hits[row_index];
                let action = search_action(hit);
                if (focused || scale == 1.0) && flat == selected {
                    canvas.fill_rounded_rect(
                        row.x as f32,
                        row.y as f32,
                        row.width as f32,
                        row.height as f32,
                        10.0,
                        TextColor::rgba(accent.r(), accent.g(), accent.b(), 36),
                    );
                    canvas.stroke_rounded_rect(
                        row.x as f32,
                        row.y as f32,
                        row.width as f32,
                        row.height as f32,
                        10.0,
                        TextColor::rgba(accent.r(), accent.g(), accent.b(), 110),
                    );
                }
                if focused && flat == selected {
                    self.launcher_focus_ring(canvas, row, 10.0);
                }
                let icon_y = row.y as i32 + (row.height as i32 - 20) / 2;
                match &hit.target {
                    aurora_search::Target::App(index) => {
                        match self.app_icon(LauncherAction::Desktop(*index)) {
                            Some(icon) => {
                                let icon = resize_icon(&icon, 20, 20);
                                blit_rgba(canvas, &icon, row.x as i32 + 12, icon_y, 20, 20);
                            }
                            None => {
                                let entry = self.apps.entries().get(*index);
                                let tint = entry
                                    .map(|entry| {
                                        TILE_TINTS
                                            [usize::from(entry.tile_index()) % TILE_TINTS.len()]
                                    })
                                    .unwrap_or(TILE_TINTS[0]);
                                canvas.fill_rounded_rect(
                                    row.x as f32 + 12.0,
                                    icon_y as f32,
                                    20.0,
                                    20.0,
                                    6.0,
                                    TextColor::rgba(tint.0, tint.1, tint.2, 220),
                                );
                                // The grid does the same: a missing icon still
                                // leaves a recognisable letter, not a bare
                                // square.
                                let initial =
                                    entry.map(|entry| entry.initial()).unwrap_or_default();
                                if !initial.is_empty() {
                                    let initial_style =
                                        TextStyle::new(9.5, 12.0, "Inter").weight(WEIGHT_LABEL);
                                    let initial_width =
                                        self.text.measure_styled(&initial, initial_style).ceil()
                                            as i32;
                                    let glyph = self.text.rasterize_styled(
                                        &initial,
                                        initial_style,
                                        [255, 255, 255, 255],
                                        20.0,
                                    );
                                    canvas.blend_bitmap(
                                        &glyph,
                                        row.x as i32 + 12 + (20 - initial_width) / 2,
                                        icon_y + (20 - glyph.height as i32) / 2,
                                    );
                                }
                            }
                        }
                    }
                    target => {
                        let name = if matches!(target, aurora_search::Target::Setting(_)) {
                            "settings"
                        } else {
                            "files"
                        };
                        if let Some(icon) = self.dock_icon(name, 20) {
                            blit_rgba(canvas, &icon, row.x as i32 + 12, icon_y, 20, 20);
                        }
                    }
                }
                // `aurora-search` builds its hit text in the shared catalogue's
                // Chinese, because it runs without a language. A settings hit
                // is re-labelled here so the result and the page it opens
                // cannot disagree after a switch.
                let (title, subtitle) = match &hit.target {
                    aurora_search::Target::Setting(index) => {
                        let page = &pages::PAGES[*index];
                        (
                            i18n::page_label(page.id).to_string(),
                            i18n::group_label(page.group).to_string(),
                        )
                    }
                    _ => (hit.title.clone(), hit.subtitle.clone()),
                };
                let title = self.text.rasterize_styled(
                    &title,
                    TextStyle::new(11.5 * scale, 15.0 * scale, "Inter").weight(WEIGHT_LABEL),
                    palette.text.as_rgba(),
                    row.width as f32 - 56.0,
                );
                let text_y =
                    row.y as i32 + ((row.height as f32 - 30.0 * scale) * 0.5).round() as i32;
                canvas.blend_bitmap(&title, row.x as i32 + 42, text_y);
                let subtitle = self.text.rasterize_styled(
                    &subtitle,
                    TextStyle::new(9.0 * scale, 12.0 * scale, "Inter"),
                    palette.tertiary.as_rgba(),
                    row.width as f32 - 56.0,
                );
                canvas.blend_bitmap(
                    &subtitle,
                    row.x as i32 + 42,
                    text_y + (18.0 * scale).round() as i32,
                );
                buttons.push((row, action));
                if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                    dump_region(&format!("launcher.result.{flat}"), row);
                }
                bottom = Some(row.y + row.height);
                flat += 1;
            }
        }
        bottom
    }

    /// Keep the global-search sections in step with the search field.
    ///
    /// The file index is built on the first query of at least two characters
    /// and dropped when the launcher closes; the scan is bounded (see
    /// `aurora_search::FileIndex`), so it cannot stall the panel. One-character
    /// queries still search applications and settings, which need no
    /// filesystem work.
    fn refresh_search(&mut self) {
        let (query, category) = match self.launcher.as_ref() {
            Some(launcher) => (launcher.search.text().trim().to_string(), launcher.category),
            None => return,
        };
        if query.is_empty() {
            if let Some(launcher) = self.launcher.as_mut() {
                launcher.hits.clear();
                launcher.hits_query.clear();
                launcher.hits_category = None;
            }
            return;
        }
        if self.launcher.as_ref().is_some_and(|launcher| {
            launcher.hits_query == query && launcher.hits_category == Some(category)
        }) {
            return;
        }
        // A single character is too broad to be worth a filesystem hit (and
        // would scan the user's documents on the first keystroke); applications
        // and settings still answer.
        let files_wanted = query.chars().count() >= 2;
        if files_wanted
            && self
                .launcher
                .as_ref()
                .is_some_and(|launcher| launcher.file_index.is_none())
        {
            let index = aurora_search::FileIndex::load();
            if let Some(launcher) = self.launcher.as_mut() {
                launcher.file_index = Some(index);
            }
        }
        let hits = {
            let files = if files_wanted {
                self.launcher
                    .as_ref()
                    .and_then(|launcher| launcher.file_index.as_ref())
            } else {
                None
            };
            aurora_search::search(
                self.apps.entries(),
                &self.settings.launches,
                &query,
                category,
                &self.recent_items,
                files,
            )
        };
        let count = |source| {
            hits.iter()
                .find(|group| group.source == source)
                .map(|group| group.hits.len())
                .unwrap_or(0)
        };
        eprintln!(
            "launcher search {query:?}: {} apps, {} settings, {} files",
            count(aurora_search::Source::App),
            count(aurora_search::Source::Setting),
            count(aurora_search::Source::File),
        );
        if let Some(launcher) = self.launcher.as_mut() {
            launcher.hits = hits;
            launcher.hits_query = query;
            launcher.hits_category = Some(category);
            launcher.offset = 0;
            launcher.selected = 0;
        }
    }

    /// The launcher's grid result list for a category chip.
    ///
    /// The registry is the only source (design spec §7.4): entries come from
    /// `.desktop` files, Flatpak exports and AppImages alike, deduplicated by
    /// the registry itself, and the shell does not add its own shortcuts.
    fn launcher_results(&self, query: &str, category: Category) -> Vec<LauncherResult> {
        let query = query.trim().to_lowercase();
        let mut results: Vec<LauncherResult> = self
            .apps
            .entries()
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                // The test client is a development binary; a release image
                // does not ship it, and showing it here would be a debug
                // artefact in a user-facing list.
                entry.id != "aurora-test-client"
            })
            .filter(|(_, entry)| match category {
                Category::All | Category::Frequent => true,
                other => aurora_apps::launcher::category_of(entry) == other,
            })
            .filter(|(_, entry)| {
                query.is_empty()
                    || entry.name.to_lowercase().contains(&query)
                    || entry.id.to_lowercase().contains(&query)
                    || entry.comment.to_lowercase().contains(&query)
                    || entry
                        .categories
                        .iter()
                        .any(|category| category.to_lowercase().contains(&query))
            })
            .map(|(index, entry)| LauncherResult {
                index,
                name: entry.name.clone(),
                description: if entry.comment.is_empty() {
                    entry.program()
                } else {
                    entry.comment.clone()
                },
                tile_index: entry.tile_index(),
                initial: entry.initial(),
            })
            .collect();
        if category == Category::Frequent {
            // Most-launched first; the registry order is the tie-break so the
            // chip does not reshuffle between identical counts.
            results.sort_by(|a, b| {
                let weight = |result: &LauncherResult| {
                    self.settings
                        .launches
                        .get(&self.apps.entries()[result.index].id)
                        .copied()
                        .unwrap_or(0)
                };
                weight(b).cmp(&weight(a)).then_with(|| a.name.cmp(&b.name))
            });
        }
        results
    }

    /// The decoded icon for a launcher action, cached by entry id.
    fn app_icon(&mut self, action: LauncherAction) -> Option<IconImage> {
        let LauncherAction::Desktop(index) = action else {
            return None;
        };
        self.app_icon_at(index, 56)
    }

    fn app_icon_at(&mut self, index: usize, size: i32) -> Option<IconImage> {
        let entry = self.apps.entries().get(index)?;
        let key = (entry.id.clone(), size);
        if let Some(cached) = self.icon_cache.get(&key) {
            return cached.clone();
        }
        let decoded = self
            .apps
            .app_icon_path(entry, size)
            .and_then(|path| load_icon(&path, size));
        self.icon_cache.insert(key, decoded.clone());
        decoded
    }

    /// Record an output's logical size; the app grid sizes itself from it.
    ///
    /// This is also where the shell publishes the work area. It is the only
    /// component that knows the ribbon is 32 px and the Dock band 88 px, and
    /// the compositor needs both to keep maximised windows off them.
    fn remember_output(&mut self, output: &wl_output::WlOutput, qh: &QueueHandle<Self>) {
        let Some(info) = self.output_state.info(output) else {
            return;
        };
        let Some((width, height)) = info.logical_size else {
            return;
        };
        if width <= 0 || height <= 0 {
            return;
        }
        let index = self.output_index(output);
        // The primary is output 0 in the compositor's announcement order,
        // which is also the one the Dock lives on. The launcher and overview
        // size themselves from the primary's geometry.
        if index == 0 {
            self.screen_size = (width as u32, height as u32);
        }
        let area = aurora_common::ipc::WorkArea::for_output(
            index,
            info.location.0,
            info.location.1,
            width,
            height,
            true,
        );
        // Remembered per output, then re-sent for all of them whenever one
        // changes: a display mode change moves the right and bottom edges, and
        // a stale area would clip maximised windows to the old size.
        while self.work_areas.len() <= index as usize {
            self.work_areas.push(area);
        }
        if self.work_areas[index as usize] != area {
            self.work_areas[index as usize] = area;
        }
        self.publish_work_areas();
        self.ensure_ribbon(output, qh);
        let size = (width as u32, height as u32);
        if let Some(dock) = self.docks.iter_mut().find(|dock| &dock.output == output) {
            if dock.size != size {
                dock.size = size;
                self.dirty = true;
            }
        } else if let Err(error) = self.add_dock(output, index, size, qh) {
            eprintln!("could not create the Dock for output {index}: {error:?}");
        }
        if let Some(name) = info.name.as_deref() {
            // The IPC event may have arrived before Wayland announced its output.
            self.ensure_chip(name, qh);
        }
        self.apply_chrome_input_regions();
        self.set_chrome_acrylic_enabled();
    }

    fn add_dock(
        &mut self,
        output: &wl_output::WlOutput,
        output_index: u32,
        size: (u32, u32),
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        let layout = chrome::dock_layout(
            chrome::dock_capacity(size.1 as i32, true).min(self.dock_apps.len()),
            true,
        );
        let height = layout.height;
        let width = METRICS.dock_w + TOOLTIP_SPACE;
        let pool = SlotPool::new((width * height * 4) as usize, &self.shm)?;
        let surface = self.layer_shell.create_layer_surface(
            qh,
            self.compositor_state.create_surface(qh),
            Layer::Top,
            Some("aurora-dock"),
            Some(output),
        );
        // prototype.html .dock; the tooltip strip stays outside the input region.
        surface.set_anchor(Anchor::TOP | Anchor::LEFT);
        surface.set_size(width as u32, height as u32);
        surface.set_margin(METRICS.dock_top, 0, 0, METRICS.dock_left);
        surface.set_exclusive_zone(0);
        surface.set_keyboard_interactivity(KeyboardInteractivity::None);
        let input_enabled = !self.output_is_fullscreen(output);
        self.set_dock_input_region(&surface, height, input_enabled)?;
        surface.commit();
        self.docks.push(Dock {
            feedback: aurora_ui::Feedback::default(),
            output: output.clone(),
            output_index,
            size,
            surface,
            pool,
            height,
            layout,
            acrylic: None,
            configured: false,
            input_enabled,
            reveal: Spring::new(SpringConfig::SNAPPY, 1.0),
            reveal_at: None,
            auto_hidden: false,
            offset: 0,
            hover: None,
            regions: Vec::new(),
        });
        eprintln!("dock created for output {output_index}");
        Ok(())
    }

    fn set_dock_input_region(
        &self,
        surface: &LayerSurface,
        height: i32,
        enabled: bool,
    ) -> Result<()> {
        let region = smithay_client_toolkit::compositor::Region::new(&self.compositor_state)?;
        if enabled {
            region.add(0, 0, METRICS.dock_w, height);
        }
        surface.set_input_region(Some(region.wl_region()));
        Ok(())
    }

    /// Send the compositor the work areas that changed.
    ///
    /// The command carries one area, so a desktop with two screens needs two
    /// commands. Only entries that actually differ are sent: re-sending every
    /// output's area on each `new_output`/`update_output` pair floods the
    /// control socket and makes the compositor re-lay-out windows that did not
    /// move.
    fn publish_work_areas(&mut self) {
        while self.published_work_areas.len() < self.work_areas.len() {
            self.published_work_areas.push(WorkArea::default());
        }
        let changed: Vec<WorkArea> = self
            .work_areas
            .iter()
            .zip(self.published_work_areas.iter())
            .filter(|(current, published)| current != published)
            .map(|(current, _)| *current)
            .collect();
        if changed.is_empty() {
            return;
        }
        self.published_work_areas = self.work_areas.clone();
        for area in changed {
            self.queue_command(aurora_common::ipc::ShellCommand::SetWorkArea(area));
        }
    }

    /// Create this output's ribbon the first time the output is seen.
    fn ensure_ribbon(&mut self, output: &wl_output::WlOutput, qh: &QueueHandle<Self>) {
        if self.ribbons.iter().any(|ribbon| &ribbon.output == output) {
            return;
        }
        let index = self.output_index(output);
        match self.add_ribbon(output, index, qh) {
            Ok(()) => eprintln!("ribbon created for output {index}"),
            Err(err) => eprintln!("could not create the ribbon for output {index}: {err:?}"),
        }
    }

    /// Build one ribbon on `output`.
    ///
    /// A layer surface with `None` as its output lets the compositor choose,
    /// which is always the primary; passing the output object is what puts a
    /// ribbon on a secondary screen.
    fn add_ribbon(
        &mut self,
        output: &wl_output::WlOutput,
        index: u32,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        let surface = self.compositor_state.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Top,
            Some(if index == 0 {
                "aurora-ribbon"
            } else {
                "aurora-ribbon-secondary"
            }),
            Some(output),
        );
        layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
        layer.set_size(0, METRICS.topbar_h as u32);
        layer.set_exclusive_zone(METRICS.topbar_h);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();
        let pool = SlotPool::new(
            (RIBBON_FALLBACK_WIDTH * METRICS.topbar_h as u32 * 4) as usize,
            &self.shm,
        )
        .context("creating ribbon shm pool")?;
        self.ribbons.push(Ribbon {
            feedback: aurora_ui::Feedback::default(),
            output: output.clone(),
            output_index: index,
            surface: layer,
            pool,
            width: RIBBON_FALLBACK_WIDTH,
            acrylic: None,
            configured: false,
            regions: Vec::new(),
            workspace_regions: Vec::new(),
        });
        self.chrome_input_enabled.push(true);
        Ok(())
    }

    /// The index the compositor uses for this output.
    ///
    /// The wire protocol identifies outputs by a number, and the compositor
    /// assigns them in the order it announces them — the same order
    /// `OutputState` stores them in, so the position in its list is the index.
    fn output_index(&self, output: &wl_output::WlOutput) -> u32 {
        self.output_state
            .outputs()
            .position(|candidate| &candidate == output)
            .unwrap_or(0) as u32
    }

    fn workspace_on(&self, output: u32) -> u32 {
        self.output_workspaces
            .get(output as usize)
            .copied()
            .unwrap_or(self.workspace)
    }

    fn launcher_result_count(&self) -> usize {
        let Some(launcher) = self.launcher.as_ref() else {
            return 0;
        };
        if launcher.search.text().trim().is_empty() {
            self.launcher_results("", launcher.category).len()
        } else {
            launcher.hits.iter().map(|group| group.hits.len()).sum()
        }
    }

    /// Enter from the search field with the first result. With result focus,
    /// resolve the absolute index, including rows scrolled out of the viewport.
    fn selected_launcher_action(&self) -> Option<LauncherAction> {
        let launcher = self.launcher.as_ref()?;
        let selected = match launcher.focus {
            LauncherFocus::Category(index) => return Some(LauncherAction::Category(index)),
            LauncherFocus::Recent(index) => return Some(LauncherAction::Recent(index)),
            LauncherFocus::Page(direction) => return Some(LauncherAction::Page(direction)),
            LauncherFocus::Search => 0,
            LauncherFocus::Result => launcher.selected,
        };
        if !launcher.search.text().trim().is_empty() {
            return Some(
                launcher
                    .hits
                    .iter()
                    .flat_map(|group| &group.hits)
                    .nth(selected)
                    .map_or(LauncherAction::AskAi, search_action),
            );
        }
        self.launcher_results("", launcher.category)
            .get(selected)
            .map(|entry| LauncherAction::Desktop(entry.index))
            .or(Some(LauncherAction::AskAi))
    }

    fn tab_launcher(&mut self, backward: bool) {
        let count = self.launcher_result_count().max(1);
        let Some(launcher) = self.launcher.as_mut() else {
            return;
        };
        if launcher.focus == LauncherFocus::Result {
            let next = list_neighbour(launcher.selected, count, if backward { -1 } else { 1 });
            if next != launcher.selected {
                launcher.selected = next;
                return;
            }
        }
        let mut stops = vec![LauncherFocus::Search];
        stops.extend((0..Category::CHOICES.len()).map(LauncherFocus::Category));
        stops.extend(
            launcher
                .buttons
                .iter()
                .filter_map(|(_, action)| match action {
                    LauncherAction::Recent(index) => Some(LauncherFocus::Recent(*index)),
                    _ => None,
                }),
        );
        stops.push(LauncherFocus::Result);
        stops.extend(
            launcher
                .buttons
                .iter()
                .filter_map(|(_, action)| match action {
                    LauncherAction::Page(direction) => Some(LauncherFocus::Page(*direction)),
                    _ => None,
                }),
        );
        let index = stops
            .iter()
            .position(|stop| *stop == launcher.focus)
            .unwrap_or(0);
        let step = if backward { stops.len() - 1 } else { 1 };
        launcher.focus = stops[(index + step) % stops.len()];
        if launcher.focus == LauncherFocus::Result {
            launcher.selected = if backward { count - 1 } else { 0 };
        }
    }

    fn launcher_key(&mut self, event: KeyEvent, qh: &QueueHandle<Self>) {
        use aurora_text::Movement;
        let symbol = event.keysym;
        let focus = self.launcher.as_ref().expect("launcher is open").focus;
        let count = self.launcher_result_count();
        let launcher = self.launcher.as_mut().expect("launcher is open");
        let search_mode = !launcher.search.text().trim().is_empty();
        match symbol {
            Keysym::Escape => {
                self.close_launcher();
                return;
            }
            Keysym::Return | Keysym::KP_Enter | Keysym::space
                if symbol != Keysym::space || focus != LauncherFocus::Search =>
            {
                if let Some(action) = self.selected_launcher_action() {
                    let keeps_open = matches!(
                        action,
                        LauncherAction::Category(_) | LauncherAction::Page(_)
                    );
                    self.launch_action(action);
                    if !keeps_open {
                        self.close_launcher();
                    }
                }
                return;
            }
            Keysym::Menu | Keysym::F10 if symbol == Keysym::Menu || self.modifiers.shift => {
                if focus == LauncherFocus::Result
                    && let Some(LauncherAction::Desktop(index)) = self.selected_launcher_action()
                    && let Some(launcher) = self.launcher.as_ref()
                    && let Some((region, _)) = launcher.buttons.iter().find(
                        |(_, action)| matches!(action, LauncherAction::Desktop(item) if *item == index)
                    )
                    && let Some(entry) = self.apps.entries().get(index)
                {
                    let id = chrome::canonical_app_id(&entry.id).to_owned();
                    if let Err(error) = self.open_app_menu(
                        id, true, region.x as i32, (region.y + region.height) as i32, None, qh,
                    ) {
                        eprintln!("could not open application menu: {error:?}");
                    } else if let Some(menu) = self.app_menu.as_mut() {
                        menu.selected = Some(0);
                        menu.keyboard_focus = true;
                    }
                }
                return;
            }
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                self.tab_launcher(symbol == Keysym::ISO_Left_Tab || self.modifiers.shift);
            }
            Keysym::Up | Keysym::Down if focus == LauncherFocus::Search => {
                launcher.selected = 0;
                launcher.offset = 0;
                launcher.focus = LauncherFocus::Result;
            }
            Keysym::Left
            | Keysym::Right
            | Keysym::Up
            | Keysym::Down
            | Keysym::Home
            | Keysym::End
                if focus == LauncherFocus::Result =>
            {
                let dx = i32::from(symbol == Keysym::Right) - i32::from(symbol == Keysym::Left);
                let dy = i32::from(symbol == Keysym::Down) - i32::from(symbol == Keysym::Up);
                let start = launcher.selected;
                launcher.selected = match symbol {
                    Keysym::Home => 0,
                    Keysym::End => count.saturating_sub(1),
                    _ if search_mode => list_neighbour(start, count, dy),
                    _ => chrome::grid_neighbour(
                        start,
                        count,
                        chrome::launcher_columns(
                            launcher.width as i32,
                            self.settings.text_size.factor(),
                        ),
                        dx,
                        dy,
                    ),
                };
            }
            Keysym::Left | Keysym::Right | Keysym::Home | Keysym::End
                if focus == LauncherFocus::Search =>
            {
                let movement = match symbol {
                    Keysym::Left => Movement::Left,
                    Keysym::Right => Movement::Right,
                    Keysym::Home => Movement::Home,
                    _ => Movement::End,
                };
                launcher.search.move_caret(movement, self.modifiers.shift);
            }
            Keysym::a | Keysym::A if focus == LauncherFocus::Search && self.modifiers.ctrl => {
                launcher.search.select_all();
            }
            _ => {
                let changed = match symbol {
                    Keysym::BackSpace => launcher.search.backspace(),
                    Keysym::Delete if focus == LauncherFocus::Search => {
                        launcher.search.delete_forward()
                    }
                    _ if !self.modifiers.ctrl && !self.modifiers.alt && !self.modifiers.logo => {
                        event.utf8.as_deref().is_some_and(|text| {
                            !text.is_empty()
                                && text.chars().all(|ch| !ch.is_control())
                                && launcher.search.insert_str(text)
                        })
                    }
                    _ => false,
                };
                if !changed {
                    return;
                }
                launcher.focus = LauncherFocus::Search;
                launcher.selected = 0;
                launcher.offset = 0;
            }
        }
        if let Err(err) = self.draw_launcher() {
            eprintln!("launcher redraw failed: {err:?}");
        }
    }

    /// Open a path with whatever claims its MIME type, the same way the file
    /// manager does: `aurora-open` resolves the default handler.
    fn open_path(&mut self, path: &std::path::Path) {
        let program = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("aurora-open")))
            .filter(|candidate| candidate.is_file())
            .unwrap_or_else(|| PathBuf::from("aurora-open"));
        match Command::new(program).arg(path).spawn() {
            Ok(child) => eprintln!("launcher opened {} pid={}", path.display(), child.id()),
            Err(err) => eprintln!("could not open {}: {err}", path.display()),
        }
    }

    fn draw_launcher(&mut self) -> Result<()> {
        if !self.launcher.as_ref().is_some_and(|l| {
            l.mode == OverlayMode::Apps && l.focus == LauncherFocus::Search && !l.closing
        }) {
            self.search_ime.disable();
        }
        aurora_common::profile_scope!("shell.launcher");
        if self
            .launcher
            .as_ref()
            .is_some_and(|launcher| launcher.mode == OverlayMode::Control)
        {
            return self.draw_control_centre();
        }
        if self
            .launcher
            .as_ref()
            .is_some_and(|launcher| launcher.mode == OverlayMode::Apps)
        {
            return self.draw_app_grid();
        }
        let palette = self.palette();
        let output = self
            .launcher
            .as_ref()
            .and_then(|launcher| launcher.output.as_ref())
            .map_or(0, |output| self.output_index(output));
        let workspace = self.workspace_on(output);
        let Some(launcher) = self.launcher.as_mut() else {
            return Ok(());
        };
        let width = launcher.width.max(1);
        let height = launcher.height.max(1);
        let mut canvas = Canvas::new_transparent(width as i32, height as i32);
        launcher.buttons.clear();

        canvas.fill_rounded_rect(
            0.0,
            0.0,
            width as f32,
            height as f32,
            20.0,
            palette.launcher_bg,
        );
        canvas.fill_rounded_rect(24.0, 0.0, 48.0, 2.0, 1.0, palette.accent);

        let title = if launcher.mode == OverlayMode::Apps {
            "Applications"
        } else {
            "Switch windows"
        };
        self.text.draw(
            &mut canvas,
            title,
            24,
            24,
            300.0,
            18.0,
            24.0,
            "Inter",
            TextWeight::BOLD,
            palette.text,
        );

        let close = launcher.close;
        canvas.fill_rounded_rect(
            close.x as f32,
            close.y as f32,
            close.width as f32,
            close.height as f32,
            8.0,
            palette.button,
        );
        let close_bitmap =
            self.text
                .rasterize("×", 16.0, 18.0, "Inter", palette.secondary.as_rgba(), 24.0);
        canvas.blend_bitmap(&close_bitmap, 484, 20);

        {
            let windows = self
                .windows
                .iter()
                .filter(|window| window.output == output && window.workspace == workspace)
                .take(3)
                .collect::<Vec<_>>();
            if windows.is_empty() {
                self.text.draw(
                    &mut canvas,
                    "No windows on this workspace",
                    24,
                    140,
                    width as f32 - 48.0,
                    14.0,
                    20.0,
                    "Inter",
                    TextWeight::NORMAL,
                    palette.secondary,
                );
            } else {
                launcher.selected = launcher.selected.min(windows.len() - 1);
                for (index, window) in windows.iter().enumerate() {
                    let x = 24;
                    let y = 80 + index as i32 * 88;
                    let selected = index == launcher.selected;
                    let active = Some(window.id) == self.active;
                    let tile = Region::new(x, y, 472, 76);
                    canvas.fill_rounded_rect(
                        x as f32,
                        y as f32,
                        472.0,
                        76.0,
                        14.0,
                        if selected {
                            TextColor::rgba(
                                palette.accent.r(),
                                palette.accent.g(),
                                palette.accent.b(),
                                48,
                            )
                        } else {
                            palette.card
                        },
                    );
                    if active {
                        canvas.fill_rounded_rect(
                            (x + 16) as f32,
                            46.0,
                            440.0,
                            2.0,
                            1.0,
                            TextColor::rgba(
                                palette.accent.r(),
                                palette.accent.g(),
                                palette.accent.b(),
                                220,
                            ),
                        );
                    }
                    canvas.fill_rounded_rect(
                        (x + 16) as f32,
                        (y + 16) as f32,
                        44.0,
                        44.0,
                        12.0,
                        TextColor::rgba(
                            palette.accent.r(),
                            palette.accent.g(),
                            palette.accent.b(),
                            90,
                        ),
                    );
                    let icon =
                        self.text
                            .rasterize("W", 18.0, 22.0, "Inter", palette.text.as_rgba(), 44.0);
                    canvas.blend_bitmap(&icon, x + 27, y + 26);
                    let title = if window.title.is_empty() {
                        window.app_id.as_str()
                    } else {
                        window.title.as_str()
                    };
                    self.text.draw(
                        &mut canvas,
                        title,
                        x + 76,
                        y + 16,
                        360.0,
                        15.0,
                        20.0,
                        "Inter",
                        TextWeight::BOLD,
                        palette.text,
                    );
                    let subtitle = if window.minimized {
                        "Minimized".to_string()
                    } else {
                        window.app_id.clone()
                    };
                    self.text.draw(
                        &mut canvas,
                        &subtitle,
                        x + 76,
                        y + 42,
                        360.0,
                        12.0,
                        16.0,
                        "Inter",
                        TextWeight::NORMAL,
                        palette.secondary,
                    );
                    launcher
                        .buttons
                        .push((tile, LauncherAction::Window(window.id)));
                }
            }
        }

        let stride = width as i32 * 4;
        launcher.feedback.paint(
            &mut canvas,
            &aurora_common::theme::Theme::from(&self.settings),
            launcher.buttons.iter().map(|(r, _)| r.rounded(8.)),
        );
        let pixels = canvas.into_pixels();
        let (buffer, shm_canvas) = launcher
            .pool
            .create_buffer(
                width as i32,
                height as i32,
                stride,
                wl_shm::Format::Argb8888,
            )
            .context("creating launcher buffer")?;
        let dst_pixels = shm_canvas.as_chunks_mut::<4>().0;
        let src_pixels = pixels.as_chunks::<4>().0;
        let opacity = launcher.appear.position().clamp(0.0, 1.0);
        for (dst, src) in dst_pixels.iter_mut().zip(src_pixels.iter()) {
            let alpha = (src[3] as f32 * opacity).round() as u32;
            dst[0] = (src[2] as u32 * alpha / 255) as u8;
            dst[1] = (src[1] as u32 * alpha / 255) as u8;
            dst[2] = (src[0] as u32 * alpha / 255) as u8;
            dst[3] = alpha as u8;
        }

        launcher
            .surface
            .wl_surface()
            .damage_buffer(0, 0, width as i32, height as i32);
        buffer
            .attach_to(launcher.surface.wl_surface())
            .context("attaching launcher buffer")?;
        launcher.surface.commit();
        Ok(())
    }

    fn launch_desktop(&mut self, index: usize) {
        let Some(app) = self.apps.entries().get(index) else {
            return;
        };
        if let Some(id) = self.running_app(&app.id).map(|window| window.id) {
            self.queue_command(ShellCommand::Activate { id });
            return;
        }
        Self::spawn_desktop(app, false);
    }

    fn app_index(&self, id: &str) -> Option<usize> {
        let id = chrome::canonical_app_id(id);
        let entries = self.apps.entries();
        entries
            .iter()
            .position(|entry| chrome::canonical_app_id(&entry.id).eq_ignore_ascii_case(id))
            .or_else(|| entries.iter().position(|entry| entry.matches_window_id(id)))
    }

    fn app_windows(&self, id: &str) -> impl Iterator<Item = &WindowInfo> {
        let id = chrome::canonical_app_id(id);
        let index = self.app_index(id);
        self.windows.iter().rev().filter(move |window| {
            chrome::canonical_app_id(&window.app_id).eq_ignore_ascii_case(id)
                || index.is_some_and(|index| self.app_index(&window.app_id) == Some(index))
        })
    }

    fn running_app(&self, id: &str) -> Option<&WindowInfo> {
        self.app_windows(id).min_by_key(|window| {
            (
                !window.active,
                window.workspace != self.workspace_on(window.output),
                window.minimized,
            )
        })
    }

    fn spawn_desktop(app: &aurora_apps::AppEntry, developer: bool) {
        if app.id == quick_settings::MIRACAST_APP_ID
            && matches!(&app.source, aurora_apps::AppSource::System { desktop_file }
                if desktop_file == std::path::Path::new("/usr/share/applications/org.gnome.NetworkDisplays.desktop"))
        {
            let result = if developer {
                Self::spawn_logged_app(&mut Self::miracast_command(), &app.name)
                    .map(|child| Self::watch_desktop_child(&app.id, child))
            } else {
                Self::spawn_miracast()
            };
            if let Err(err) = result {
                eprintln!("wireless displays could not start: {err}");
            }
            return;
        }
        // These session components use the same launch path as the Dock.
        // Only the image's desktop files may select the trusted path.
        let session_program = match app.id.as_str() {
            "aurora-store" | "aurora-settings" | "aurora-files" | "aurora-term" => {
                Some(app.id.as_str())
            }
            aurora_common::calendar::APP_ID => Some("aurora-calendar"),
            _ => None,
        };
        if let Some(program) = session_program
            && matches!(
                &app.source,
                aurora_apps::AppSource::System { desktop_file }
                    if desktop_file == &PathBuf::from(format!("/usr/share/applications/{}.desktop", app.id))
            )
        {
            let program = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|directory| directory.join(program)))
                .filter(|path| path.is_file())
                .unwrap_or_else(|| PathBuf::from("/usr/bin").join(program));
            let mut command = session_app_command(&program);
            let child = if developer {
                Self::spawn_logged_app(&mut command, &app.name)
            } else {
                command.spawn()
            };
            match child {
                Ok(child) => {
                    eprintln!(
                        "launching trusted app {} id={} pid={}",
                        app.name,
                        app.id,
                        child.id()
                    );
                    Self::watch_desktop_child(&app.id, child);
                }
                Err(err) => eprintln!("could not launch {}: {err}", app.name),
            }
            return;
        }
        let appd = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|directory| directory.join("aurora-appd")))
            .unwrap_or_else(|| PathBuf::from("aurora-appd"));
        let mut command = session_app_command(&appd);
        match &app.source {
            aurora_apps::AppSource::Flatpak { app_id } => {
                command.arg("flatpak").arg("--id").arg(app_id);
            }
            aurora_apps::AppSource::AppImage { .. } => {
                command.arg("app-image").arg("--id").arg(&app.id);
            }
            aurora_apps::AppSource::System { .. } => {
                command.arg("run").arg("--id").arg(&app.id).arg("--");
                command.args(app.launch_parts());
            }
        }
        let child = if developer {
            Self::spawn_logged_app(&mut command, &app.name)
        } else {
            command.spawn()
        };
        match child {
            Ok(mut child) => {
                eprintln!(
                    "launching desktop app {} id={} pid={}",
                    app.name,
                    app.id,
                    child.id()
                );
                // appd owns crash reports on this path.
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(err) => eprintln!("could not launch {}: {err}", app.name),
        }
    }

    fn spawn_miracast() -> std::io::Result<()> {
        // The packaged desktop component needs the live P2P interface and
        // NetworkManager, just like Settings. Capture goes through the
        // consented portal. Keep the upstream X11 fallback off the display.
        let mut child = Self::miracast_command().spawn()?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    fn miracast_command() -> Command {
        let mut command = Command::new(quick_settings::MIRACAST_PROGRAM);
        command.env("GDK_BACKEND", "wayland").env_remove("DISPLAY");
        command
    }

    fn spawn_logged_app(command: &mut Command, name: &str) -> std::io::Result<std::process::Child> {
        use std::{io, process::Stdio};

        let (mut reader, writer) = io::pipe()?;
        let stdout = writer.try_clone()?;
        let terminal = std::env::current_exe()?.with_file_name("aurora-term");
        let mut viewer = Command::new(terminal)
            .args(["--app-log", name])
            .stdin(Stdio::piped())
            .spawn()?;
        let child = command
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(writer)
            .spawn();
        // Command retains the pipe writers for possible later spawns.
        command.stdout(Stdio::null()).stderr(Stdio::null());
        let launch_error = child.as_ref().err().map(|err| format!("{err}\n"));
        std::thread::spawn(move || {
            if let Some(mut input) = viewer.stdin.take() {
                if let Some(error) = launch_error {
                    let _ = input.write_all(error.as_bytes());
                } else if io::copy(&mut reader, &mut input).is_err() {
                    // Closing the viewer must not break the application's stdout.
                    let _ = io::copy(&mut reader, &mut io::sink());
                }
            }
            let _ = viewer.wait();
        });
        child
    }

    /// Start `aurora-settings`, optionally straight to one page.
    ///
    /// The page flag is logged before the spawn so a scene test can assert
    /// which result Return chose without depending on the settings window
    /// mapping on a headless compositor.
    fn open_settings(&mut self, page: Option<&str>) {
        if let Some(flag) = page {
            eprintln!("launcher: opening settings page {flag}");
        }
        Self::spawn_session_app("org.aurora.Settings", "aurora-settings", |command| {
            if let Some(flag) = page {
                command.arg(format!("--{flag}"));
            }
        });
    }

    fn launch_action(&mut self, action: LauncherAction) {
        match action {
            LauncherAction::Settings => self.launch_app_id("org.aurora.Settings"),
            LauncherAction::SettingPage(index) => {
                let flag = aurora_common::pages::PAGES.get(index).map(|page| page.flag);
                self.open_settings(flag);
            }
            LauncherAction::OpenFile(path) => self.open_path(&path),
            LauncherAction::Desktop(index) => self.launch_desktop(index),
            LauncherAction::Window(id) => {
                self.queue_command(ShellCommand::Activate { id });
            }
            LauncherAction::Page(direction) => {
                let Some(launcher) = self.launcher.as_ref().filter(|launcher| {
                    launcher.mode == OverlayMode::Apps && launcher.search.text().trim().is_empty()
                }) else {
                    return;
                };
                let recent = if launcher.category == Category::All {
                    self.recent_items.len().min(4)
                } else {
                    0
                };
                let per_page = self.launcher_layout(recent, 0, 0).page_size;
                let count = self.launcher_result_count();
                let last = count.saturating_sub(1) / per_page;
                let launcher = self.launcher.as_mut().expect("checked above");
                let current = (launcher.selected / per_page).min(last);
                let next = current.saturating_add_signed(direction as isize).min(last);
                if next != current {
                    launcher.selected = next * per_page;
                    if let Err(err) = self.draw_launcher() {
                        eprintln!("app grid redraw failed: {err:?}");
                    }
                }
            }
            LauncherAction::Category(index) => {
                // A chip narrows the list, so the cursor goes back to the top;
                // keeping a row-9 selection on a three-result list would leave
                // the highlight nowhere.
                if let Some(category) = Category::CHOICES.get(index).copied() {
                    if let Some(launcher) = self.launcher.as_mut() {
                        launcher.category = category;
                        launcher.selected = 0;
                        launcher.offset = 0;
                    }
                    // A chip narrows the application section; the search list
                    // must be rebuilt because `hits_category` is now stale.
                    self.refresh_search();
                    if let Err(err) = self.draw_launcher() {
                        eprintln!("app grid redraw failed: {err:?}");
                    }
                }
            }
            LauncherAction::Recent(index) => {
                // Open the file with whatever the registry says handles its
                // MIME type; the launcher does not guess a program.
                if let Some(item) = self.recent_items.get(index).cloned() {
                    self.open_path(&item.path);
                }
                self.close_launcher();
            }
            LauncherAction::AskAi => {
                if let Some(launcher) = self.launcher.as_ref() {
                    self.ai.input.set_text(launcher.search.text().trim());
                }
                self.drawer_request = Some(chrome::DrawerTab::Ai);
            }
            LauncherAction::ToggleDark => {
                self.edit_settings(|settings| settings.dark = !settings.dark);
                self.dirty = true;
                if let Err(err) = self.draw_launcher() {
                    eprintln!("control redraw failed: {err:?}");
                }
            }
            LauncherAction::ToggleMotion => {
                self.edit_settings(|settings| settings.reduce_motion = !settings.reduce_motion);
                self.dirty = true;
                if let Err(err) = self.draw_launcher() {
                    eprintln!("control redraw failed: {err:?}");
                }
            }
            LauncherAction::ToggleTransparency => {
                self.edit_settings(|settings| {
                    settings.reduce_transparency = !settings.reduce_transparency
                });
                self.update_acrylic();
                self.dirty = true;
                if let Err(err) = self.draw_launcher() {
                    eprintln!("control redraw failed: {err:?}");
                }
            }
            LauncherAction::LockNow => {
                self.start_lock_client();
            }
            LauncherAction::OpenSettings => {
                self.launch_action(LauncherAction::Settings);
                self.close_launcher();
            }
        }
    }

    fn request_power(&mut self, action: aurora_common::power::SessionPowerAction) {
        self.queue_command(ShellCommand::SessionPower { action });
    }

    /// Paint every chrome surface that has been configured.
    ///
    /// The compositor sends one configure per surface, so a frame is drawn as
    /// soon as its own surface is ready; the others keep their old buffers
    /// until their configure arrives. `configured` is only true once the
    /// primary ribbon and the Dock have, which is what the main loop waits for
    /// before requesting redraws.
    fn draw(&mut self, _qh: &QueueHandle<Self>) -> Result<()> {
        aurora_common::profile_scope!("shell.draw");
        let indices: Vec<usize> = self
            .ribbons
            .iter()
            .enumerate()
            .filter(|(_, ribbon)| ribbon.configured)
            .map(|(index, _)| index)
            .collect();
        for index in indices {
            self.draw_ribbon(index)?;
        }
        self.refresh_dock()?;
        self.draw_dock_windows()?;
        for index in 0..self.docks.len() {
            if self.docks[index].configured {
                self.draw_dock(index)?;
            }
        }
        Ok(())
    }

    /// Draw one output's 32 px ribbon: workspace chips, the focused
    /// application's name, search and overview, then the status group.
    fn draw_ribbon(&mut self, index: usize) -> Result<()> {
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        // Copy the two values out before any `&mut self` call: the drawing
        // helpers below all need `&mut self`.
        let Some((width, output)) = self.ribbons.get(index).map(|ribbon| {
            (
                ribbon.width.max(1) as i32,
                self.output_index(&ribbon.output),
            )
        }) else {
            return Ok(());
        };
        let height = METRICS.topbar_h;
        let workspace = self.workspace_on(output);
        // The focused window's name. `app_display_name` is the same answer the
        // rest of the shell uses; an empty title falls back to it.
        let app_name = self
            .windows
            .iter()
            .rev()
            .filter(|window| {
                window.output == output && window.workspace == workspace && !window.minimized
            })
            .min_by_key(|window| !window.active)
            .map(|window| {
                if window.title.is_empty() {
                    chrome::app_display_name(&window.app_id)
                } else {
                    window.title.clone()
                }
            })
            .unwrap_or_default();
        // prototype.html .ws-chip, .c-app, .c-time and .ai-chip share the
        // fixed 32 px ribbon. Scale line boxes, keeping controls stationary.
        let scale = self.settings.text_size.factor();
        let number_style = TextStyle::new(9.5 * scale, 12.0 * scale, "JetBrains Mono");
        let app_style = TextStyle::new(11.5 * scale, 16.0 * scale, "Inter").weight(WEIGHT_LABEL);
        let clock_style = chrome::clock_style(scale);
        let ai_style = chrome::ai_style(scale);
        let now = chrono::Local::now();
        let date = i18n::month_day(
            now.month(),
            now.day(),
            now.weekday().num_days_from_monday() as usize,
        );
        let clock = format!("{date} · {}", now.format("%H:%M"));
        #[cfg(feature = "skia-clock-test")]
        let clock = std::env::var("AURORA_TEST_CLOCK").unwrap_or(clock);
        let clock_width =
            self.ribbon_text
                .width(&mut self.text, &clock, clock_style, palette.secondary);
        let layout = ribbon_layout(
            width,
            self.workspace_count,
            workspace,
            self.ribbon_text
                .width(&mut self.text, &app_name, app_style, palette.text),
            clock_width,
            if cfg!(feature = "skia-ribbon") {
                chrome::ai_label_slot(
                    scale,
                    self.ribbon_text
                        .width(&mut self.text, "AI", ai_style, palette.text),
                )
            } else {
                0
            },
        );
        let line_y = |style: TextStyle| (height - style.line_height.ceil() as i32) / 2;
        let clock_line = chrome::clock_line(layout.clock, height, clock_style);
        let mut pixels = Canvas::new_transparent(width, height);
        let mut ribbon_regions: Vec<(Region, RibbonAction)> = Vec::new();
        let mut workspace_regions: Vec<(Region, u32)> = Vec::new();

        // The design's gradient runs from rgba(8,13,16,.88) at the top to .42
        // at the bottom, over a 22 px blur. The blur is the compositor's
        // acrylic; the gradient is ours. As with the Dock, an opaque base goes
        // underneath so the band reads as chrome when the acrylic object is
        // absent or switched off.
        let base = if theme.dark {
            [0x04u8, 0x07, 0x0A]
        } else {
            [0xF2u8, 0xF6, 0xF4]
        };
        pixels.fill_rect(
            0,
            0,
            width,
            height,
            TextColor::rgba(base[0], base[1], base[2], 255),
        );
        let (top, bottom) = chrome::ribbon_gradient(&theme);
        #[cfg(feature = "skia-ribbon")]
        let mut surface = ribbon_canvas::surface(&mut pixels)?;
        let mut canvas = ribbon_canvas::RibbonCanvas {
            #[cfg(feature = "skia-ribbon")]
            target: surface.canvas(),
            #[cfg(not(feature = "skia-ribbon"))]
            target: &mut pixels,
        };
        #[cfg(feature = "skia-ribbon")]
        {
            canvas.gradient(Region::new(0, 0, width, height), 0., 180., [top, bottom]);
            if aurora_text::LayoutDump::from_env().enabled() {
                println!("ribbon surface backend=skia");
            }
        }
        #[cfg(not(feature = "skia-ribbon"))]
        for y in 0..height {
            let t = y as f32 / (height.max(2) - 1) as f32;
            let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
            canvas.target.fill_rect(
                0,
                y,
                width,
                1,
                TextColor::rgba(
                    mix(top[0], bottom[0]),
                    mix(top[1], bottom[1]),
                    mix(top[2], bottom[2]),
                    mix(top[3], bottom[3]),
                ),
            );
        }
        // The hairline along the bottom edge is what makes the ribbon read as
        // a separate band from the wallpaper.
        canvas.fill(Region::new(0, height - 1, width, 1), 0., palette.hairline);
        self.ribbon_text.draw(
            &mut self.text,
            &mut canvas,
            "clock",
            &clock,
            clock_style,
            palette.secondary,
            clock_line,
            false,
        );

        // Workspace chips: the number in mono 9.5, the active one carrying a
        // 4 px accent dot before it. The design's active chip is a 6 px-radius
        // card with a hairline inset. Only the active chip carries a dot.
        for (index, region) in layout.chips.iter().enumerate() {
            let number = index + 1;
            // The compositor sends a 0-based index; the chip
            // shows the 1-based label. Comparing the label instead would
            // highlight the wrong chip for every workspace.
            let active = index as u32 == workspace;
            if active {
                canvas.fill(*region, 6., palette.card);
                // .ws-chip.on inset hairline and ::before accent dot.
                #[cfg(feature = "skia-ribbon")]
                canvas.outline(*region, 6., palette.hairline.as_rgba());
                #[cfg(not(feature = "skia-ribbon"))]
                for y in [region.y, region.y + region.height - 1.] {
                    canvas.target.fill_rect(
                        region.x as i32 + 3,
                        y as i32,
                        region.width as i32 - 6,
                        1,
                        palette.hairline,
                    );
                }
                canvas.fill(
                    Region::new(region.x as i32 + 6, region.y as i32 + 8, 4, 4),
                    2.,
                    palette.accent,
                );
            }
            let color = if active {
                palette.text
            } else {
                palette.tertiary
            };
            // With the dot present the number starts after it (6 + 4 + 4 px
            // gap); without one it is centred in the chip.
            let number_text = number.to_string();
            let number_width =
                self.ribbon_text
                    .width(&mut self.text, &number_text, number_style, color);
            let number_x = if active {
                region.x as i32 + 14
            } else {
                region.x as i32 + (region.width as i32 - number_width) / 2
            };
            self.ribbon_text.draw(
                &mut self.text,
                &mut canvas,
                "workspace",
                &number_text,
                number_style,
                color,
                Region::new(
                    number_x,
                    line_y(number_style),
                    14,
                    number_style.line_height.ceil() as i32,
                ),
                false,
            );
            workspace_regions.push((*region, index as u32));
            ribbon_regions.push((*region, RibbonAction::Workspace(index as u32)));
        }

        if layout.app_name.width > 0.0 {
            let mut region = layout.app_name;
            region.y = line_y(app_style) as f64;
            self.ribbon_text.draw(
                &mut self.text,
                &mut canvas,
                "app",
                &app_name,
                app_style,
                palette.text,
                region,
                false,
            );
        }

        // Search and overview, drawn as glyph buttons because the icon theme's
        // 13 px SVGs have no raster at that size — the 16 px PNGs do.
        for (region, action, glyph) in [
            (layout.search, RibbonAction::Search, "search"),
            (layout.overview, RibbonAction::Overview, "grid"),
        ] {
            // .tb-tool is transparent until hovered.
            #[cfg(not(feature = "skia-ribbon"))]
            canvas.fill(region, 5., palette.button_dim);
            let tint = if cfg!(feature = "skia-ribbon") {
                palette.tertiary
            } else {
                palette.secondary
            };
            canvas.icon(self.dock_icon(glyph, 16), region, tint, 13.);
            ribbon_regions.push((region, action));
        }

        let dump = aurora_text::LayoutDump::from_env();
        dump.rect("ribbon.clock", layout.clock.rect());
        dump.rect("ribbon.ai", layout.ai.rect());
        dump.rect("ribbon.clock.line", clock_line.rect());
        dump.rect("ribbon.app", layout.app_name.rect());
        dump.rect("ribbon.overview", layout.overview.rect());
        ribbon_regions.push((layout.clock, RibbonAction::Clock));

        let ai = layout.ai;
        #[cfg(feature = "skia-ribbon")]
        {
            // prototype.html .ai-chip uses its own two stops across accents.
            canvas.gradient(ai, 6., 120., [[64, 110, 255, 41], [139, 92, 246, 51]]);
            canvas.outline(ai, 6., [139, 92, 246, 71]);
        }
        #[cfg(not(feature = "skia-ribbon"))]
        {
            let accent = palette.accent.as_rgba();
            let violet = (0x8B, 0x5C, 0xF6);
            canvas.target.fill_rounded_rect_with(
                ai.x as f32,
                ai.y as f32,
                ai.width as f32,
                ai.height as f32,
                6.0,
                |x, _| {
                    let t = ((x - ai.x as f32) / ai.width as f32).clamp(0.0, 1.0);
                    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
                    TextColor::rgba(
                        mix(accent[0], violet.0),
                        mix(accent[1], violet.1),
                        mix(accent[2], violet.2),
                        46,
                    )
                },
            );
        }
        // .ai-chip: 7 px inset, 11 px sparkle and a 5 px gap before AI.
        let sparkle = Region::new(ai.x as i32 + 7, ai.y as i32, 11, ai.height as i32);
        if cfg!(feature = "skia-ribbon") {
            canvas.icon(
                self.status_icon("sparkle", 11),
                sparkle,
                TextColor::rgba(155, 123, 255, 255),
                11.,
            );
        } else {
            canvas.icon(self.dock_icon("sparkle", 16), sparkle, palette.text, 16.);
        }
        self.ribbon_text.draw(
            &mut self.text,
            &mut canvas,
            "ai",
            "AI",
            ai_style,
            palette.text,
            Region::new(
                ai.x as i32 + 23,
                line_y(ai_style),
                ai.width as i32 - 30,
                ai_style.line_height.ceil() as i32,
            ),
            false,
        );
        ribbon_regions.push((layout.ai, RibbonAction::Ai));

        let wifi_tint = if self.network_summary().starts_with("Offline") {
            palette.tertiary
        } else {
            palette.secondary
        };
        for (region, name, tint, action) in [
            (layout.wifi, "wifi", wifi_tint, RibbonAction::Wifi),
            (
                layout.volume,
                "volume",
                palette.secondary,
                RibbonAction::Volume,
            ),
            (
                layout.battery,
                "battery",
                palette.secondary,
                RibbonAction::Battery,
            ),
            (
                layout.bell,
                "bell",
                palette.secondary,
                RibbonAction::Notifications,
            ),
        ] {
            canvas.icon(self.dock_icon(name, 16), region, tint, 13.5);
            ribbon_regions.push((region, action));
        }

        // The unread badge counts the same history the drawer's notification
        // tab does, so marking everything read clears both. `min(9)` keeps a
        // two-digit count from overflowing the 11 px badge; the exact number
        // is in the drawer.
        let unread = self.history.unread().min(9);
        if unread > 0 {
            let diameter = (11.0 * scale).round();
            let badge = Region::from_floats(
                layout.bell.x + layout.bell.width - 1.0 - f64::from(diameter),
                layout.bell.y + 2.0,
                diameter.into(),
                diameter.into(),
            );
            #[cfg(feature = "skia-ribbon")]
            canvas.fill(
                Region::from_floats(
                    badge.x - 1.5,
                    badge.y - 1.5,
                    badge.width + 3.,
                    badge.height + 3.,
                ),
                diameter * 0.5 + 1.5,
                if theme.dark {
                    TextColor::rgba(8, 13, 16, 230)
                } else {
                    TextColor::rgba(255, 255, 255, 255)
                },
            );
            canvas.fill(badge, diameter * 0.5, palette.accent);
            self.ribbon_text.draw(
                &mut self.text,
                &mut canvas,
                "badge",
                &unread.to_string(),
                TextStyle::new(7.0 * scale, 9.0 * scale, "Inter").weight(WEIGHT_STRONG),
                palette.on_accent,
                badge,
                true,
            );
        }

        // The avatar is the design's gradient disc with the user's initial.
        let avatar = layout.avatar;
        #[cfg(feature = "skia-ribbon")]
        canvas.gradient(
            avatar,
            12.,
            135.,
            [[74, 123, 255, 255], [34, 197, 138, 255]],
        );
        #[cfg(not(feature = "skia-ribbon"))]
        canvas.target.fill_rounded_rect_with(
            avatar.x as f32,
            avatar.y as f32,
            avatar.width as f32,
            avatar.height as f32,
            avatar.width as f32 * 0.5,
            |x, y| {
                let t = ((x - avatar.x as f32 + y - avatar.y as f32)
                    / (avatar.width as f32 + avatar.height as f32))
                    .clamp(0.0, 1.0);
                let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
                TextColor::rgba(mix(0x4A, 0x22), mix(0x7B, 0xC5), mix(0xFF, 0x8A), 255)
            },
        );
        let initial = self
            .user_name()
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "A".to_string());
        self.ribbon_text.draw(
            &mut self.text,
            &mut canvas,
            "avatar",
            &initial,
            TextStyle::new(9.5 * scale, 12.0 * scale, "Inter").weight(WEIGHT_STRONG),
            TextColor::rgba(255, 255, 255, 255),
            avatar,
            true,
        );
        #[cfg(feature = "skia-ribbon")]
        {
            // .user-btn includes the chevron and padding in its hit target.
            canvas.icon(
                self.status_icon("chevron", 10),
                Region::new(avatar.x as i32 + 29, 11, 10, 10),
                palette.tertiary,
                10.,
            );
            ribbon_regions.push((
                Region::new(avatar.x as i32 - 1, 3, 44, 26),
                RibbonAction::Avatar,
            ));
        }
        #[cfg(not(feature = "skia-ribbon"))]
        ribbon_regions.push((layout.avatar, RibbonAction::Avatar));

        #[cfg(feature = "skia-ribbon")]
        drop(surface);
        let mut canvas = pixels;
        // The fade applies to the fullscreen output only: the design keeps the
        // other screens' ribbons up while one app is fullscreen.
        let fade = self.chrome_opacity(&self.ribbons[index].output);
        let Some(ribbon) = self.ribbons.get_mut(index) else {
            return Ok(());
        };
        ribbon.regions = ribbon_regions;
        ribbon.workspace_regions = workspace_regions;
        let controls = ribbon
            .regions
            .iter()
            .map(|(r, _)| r.rounded(6.))
            .chain(ribbon.workspace_regions.iter().map(|(r, _)| r.rounded(6.)));
        ribbon.feedback.paint(&mut canvas, &theme, controls);
        Shell::submit_pixels(
            &ribbon.surface,
            &mut ribbon.pool,
            width,
            height,
            canvas,
            fade,
        )
    }

    fn edit_settings(&mut self, change: impl FnOnce(&mut Settings)) {
        match Settings::edit(|settings| {
            change(settings);
            Ok(settings.clone())
        }) {
            Ok(settings) => self.settings = settings,
            Err(err) => eprintln!("could not edit preferences: {err}"),
        }
    }

    fn dock_pins(settings: &Settings) -> Vec<String> {
        settings
            .dock_pins
            .clone()
            .unwrap_or_else(chrome::default_dock_pins)
    }

    fn refresh_dock(&mut self) -> Result<()> {
        let mut apps = Self::dock_pins(&self.settings);
        for window in &self.windows {
            let id = chrome::canonical_app_id(&window.app_id);
            let id = self
                .app_index(id)
                .map(|index| chrome::canonical_app_id(&self.apps.entries()[index].id))
                .unwrap_or(id);
            if !id.is_empty() && !apps.iter().any(|app| app.eq_ignore_ascii_case(id)) {
                apps.push(id.to_owned());
            }
        }
        let settings = apps
            .iter()
            .any(|id| id.eq_ignore_ascii_case(chrome::DOCK_SETTINGS_ID));
        apps.retain(|id| !id.eq_ignore_ascii_case(chrome::DOCK_SETTINGS_ID));
        if apps != self.dock_apps {
            for dock in &mut self.docks {
                dock.hover = None;
            }
            self.dock_apps = apps;
        }
        for index in 0..self.docks.len() {
            let dock = &self.docks[index];
            let capacity = chrome::dock_capacity(dock.size.1 as i32, settings);
            let count = capacity.min(self.dock_apps.len());
            let layout = chrome::dock_layout(count, settings);
            if layout.height != dock.layout.height {
                let height = layout.height;
                dock.surface
                    .set_size((METRICS.dock_w + TOOLTIP_SPACE) as u32, height as u32);
                self.set_dock_input_region(&dock.surface, height, dock.input_enabled)?;
                if let Some(acrylic) = &dock.acrylic {
                    acrylic.set_region(0.0, 0.0, f64::from(METRICS.dock_w), f64::from(height));
                }
                dock.surface.commit();
            }
            let dock = &mut self.docks[index];
            dock.offset = dock.offset.min(self.dock_apps.len() - count);
            dock.layout = layout;
        }
        self.publish_dock_targets();
        if self.app_menu.as_ref().is_some_and(|menu| menu.configured) {
            self.draw_app_menu()?;
        }
        Ok(())
    }

    /// Use the same window matching and visible cells as draw_dock.
    /// The icon centre stays fixed while the pointer lifts the artwork.
    fn publish_dock_targets(&mut self) {
        let mut targets = Vec::with_capacity(self.windows.len());
        for dock in &self.docks {
            let apps = dock
                .layout
                .apps
                .iter()
                .zip(self.dock_apps.iter().skip(dock.offset))
                .map(|(cell, id)| (cell, id.as_str()));
            let settings = (dock.layout.bottom.len() == 2)
                .then(|| (&dock.layout.bottom[0], chrome::DOCK_SETTINGS_ID));
            for (cell, id) in apps.chain(settings) {
                let icon = cell.icon.rect();
                for window in self
                    .app_windows(id)
                    .filter(|w| w.output == dock.output_index)
                {
                    targets.push(aurora_common::ipc::DockTarget {
                        id: window.id,
                        output: dock.output_index,
                        x: METRICS.dock_left + icon.center_x().round() as i32,
                        y: METRICS.dock_top + icon.center_y().round() as i32,
                    });
                }
            }
        }
        targets.sort_unstable_by_key(|entry| entry.id);
        if self.dock_targets != targets {
            self.dock_targets.clone_from(&targets);
            self.queue_command(ShellCommand::SetDockTargets { targets });
        }
    }

    fn dock_app_name(&self, id: &str) -> String {
        if let Some(index) = self.app_index(id) {
            return self.apps.entries()[index].name.clone();
        }
        chrome::PINNED_APPS
            .iter()
            .find(|(app, _, _)| *app == id)
            .map_or_else(
                || chrome::app_display_name(id),
                |(_, name, _)| (*name).to_owned(),
            )
    }

    /// Draw the Dock: the launcher orb, the pinned apps with running dots, and
    /// the settings and trash group, plus the hover tooltip.
    fn draw_dock(&mut self, dock_index: usize) -> Result<()> {
        self.docks[dock_index]
            .feedback
            .sample(self.settings.reduce_motion);
        let palette = self.palette();
        let width = (METRICS.dock_w + TOOLTIP_SPACE).max(1);
        let dock = &self.docks[dock_index];
        let height = dock.height.max(1);
        let mut canvas = Canvas::new_transparent(width, height);
        let layout = dock.layout.clone();
        let offset = dock.offset;
        let hover = dock.hover;
        let window_list_open = self.dock_windows_on(&dock.output);
        let mut regions = Vec::new();

        // The pill: glass 74 %, radius 20, hairline border, and the design's
        // inner top highlight (one row of white at 10 %) for the machined edge.
        //
        // The design stacks `rgba(14,21,24,.72)` over a 30 px blur. The shell
        // does not assume the compositor granted the acrylic object (an older
        // compositor has no such global, and `reduce_transparency` switches it
        // off), so it paints a darker base underneath: over a dark wallpaper a
        // 72 % mid-tone panel is invisible, and the Dock has to read as a
        // surface either way.
        canvas.fill_rounded_rect(
            0.0,
            0.0,
            METRICS.dock_w as f32,
            layout.height as f32,
            METRICS.panel_radius,
            palette.pill_base,
        );
        canvas.fill_rounded_rect(
            0.0,
            0.0,
            METRICS.dock_w as f32,
            layout.height as f32,
            METRICS.panel_radius,
            palette.panel_bg,
        );
        canvas.fill_rounded_rect(
            1.0,
            1.0,
            METRICS.dock_w as f32 - 2.0,
            layout.height as f32 - 2.0,
            METRICS.panel_radius - 1.0,
            TextColor::rgba(255, 255, 255, 6),
        );
        canvas.fill_rect(1, 0, METRICS.dock_w - 2, 1, palette.hairline);

        // The orb: the design's 135-degree blue-violet-mint gradient with the
        // star glyph in white.
        let orb = layout.orb;
        canvas.fill_rounded_rect_with(
            orb.x as f32,
            orb.y as f32,
            orb.width as f32,
            orb.height as f32,
            13.0,
            |x, y| {
                let t = ((x - orb.x as f32 + y - orb.y as f32)
                    / (orb.width as f32 + orb.height as f32))
                    .clamp(0.0, 1.0);
                // Three stops: blue at 0, violet at 0.55, mint at 1.
                let (a, b, u) = if t < 0.55 {
                    ((0x40u8, 0x6Eu8, 0xFFu8), (0x8Bu8, 0x5Cu8, 0xF6u8), t / 0.55)
                } else {
                    (
                        (0x8Bu8, 0x5Cu8, 0xF6u8),
                        (0x22u8, 0xC5u8, 0x8Au8),
                        (t - 0.55) / 0.45,
                    )
                };
                let mix = |p: u8, q: u8| (p as f32 + (q as f32 - p as f32) * u).round() as u8;
                TextColor::rgba(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2), 255)
            },
        );
        self.paint_system_icon(
            &mut canvas,
            "aurora",
            Region::from_floats(
                layout.orb_icon.x + 1.0,
                layout.orb_icon.y + 1.0,
                layout.orb_icon.width - 2.0,
                layout.orb_icon.height - 2.0,
            ),
            TextColor::rgba(255, 255, 255, 255),
        );
        regions.push((layout.orb, DockAction::Launcher));

        for separator in layout.separators {
            canvas.fill_rect(
                separator.x as i32,
                separator.y as i32,
                separator.width as i32,
                1,
                palette.hairline,
            );
        }

        // Pinned applications. Running state comes from the window list, which
        // the compositor publishes on every change; a minimized window keeps
        // its dot, which is how the design distinguishes "open" from "hidden".
        for (slot, cell) in layout.apps.iter().enumerate() {
            let index = offset + slot;
            let Some(app_id) = self.dock_apps.get(index).cloned() else {
                continue;
            };
            let name = self.dock_app_name(&app_id);
            let focused = self.app_windows(&app_id).any(|window| window.active);
            let running = self.running_app(&app_id).is_some();
            let icon = self
                .app_index(&app_id)
                .and_then(|index| self.app_icon_at(index, cell.icon.width as i32))
                .or_else(|| {
                    chrome::PINNED_APPS
                        .iter()
                        .find(|(id, _, _)| *id == app_id)
                        .and_then(|(_, _, icon)| self.dock_icon(icon, cell.icon.width as i32))
                });
            Self::paint_dock_cell(
                &mut self.text,
                &mut canvas,
                cell,
                icon,
                &name,
                running,
                focused,
                &self.docks[dock_index].feedback,
                &palette,
            );
            regions.push((cell.region, DockAction::App(index)));
        }

        // Settings and trash.
        for (index, cell) in layout.bottom.iter().enumerate() {
            let (icon, name, action) = if index == 0 && layout.bottom.len() == 2 {
                (
                    "settings",
                    i18n::t(TextKey::DockSettings),
                    DockAction::Settings,
                )
            } else {
                ("trash", i18n::t(TextKey::DockTrash), DockAction::Trash)
            };
            let running = action == DockAction::Settings
                && self.running_app(chrome::DOCK_SETTINGS_ID).is_some();
            let focused = action == DockAction::Settings
                && self
                    .app_windows(chrome::DOCK_SETTINGS_ID)
                    .any(|window| window.active);

            let icon = self.dock_icon(icon, cell.icon.width as i32);
            Self::paint_dock_cell(
                &mut self.text,
                &mut canvas,
                cell,
                icon,
                name,
                running,
                focused,
                &self.docks[dock_index].feedback,
                &palette,
            );
            regions.push((cell.region, action));
        }

        // The tooltip lives in the transparent strip. It is drawn last so it
        // is on top, and never inside the pill's input region.
        if self.app_menu.is_none()
            && !window_list_open
            && let Some(action) = hover
            && let Some(name) = self.dock_hover_label(action)
            && let Some((cell, _)) = regions.iter().find(|(_, target)| *target == action)
        {
            let (x, y) = chrome::tooltip_origin(cell);
            let bitmap =
                self.text
                    .rasterize(&name, 9.5, 12.0, "Inter", palette.text.as_rgba(), 140.0);
            let tooltip_w = (bitmap.width as f64 + 16.0).min(TOOLTIP_SPACE as f64 - 12.0);
            let tooltip_h = 22.0;
            canvas.fill_rounded_rect(
                x as f32,
                (y - tooltip_h * 0.5) as f32,
                tooltip_w as f32,
                tooltip_h as f32,
                6.0,
                palette.launcher_bg,
            );
            canvas.stroke_rounded_rect(
                x as f32,
                (y - tooltip_h * 0.5) as f32,
                tooltip_w as f32,
                tooltip_h as f32,
                6.0,
                palette.glass_border,
            );
            canvas.blend_bitmap(&bitmap, x as i32 + 8, (y - 6.0) as i32);
        }

        let fullscreen_fade = self.chrome_opacity(&self.docks[dock_index].output);
        let dock = &mut self.docks[dock_index];
        let fade = fullscreen_fade * dock.reveal.position();
        dock.regions = regions;
        dock.feedback.paint(
            &mut canvas,
            &aurora_common::theme::Theme::from(&self.settings),
            dock.regions.iter().map(|(r, action)| {
                if *action == DockAction::Launcher {
                    r.rounded(13.)
                } else {
                    r.dock_icon()
                }
            }),
        );
        Shell::submit_pixels(&dock.surface, &mut dock.pool, width, height, canvas, fade)
    }

    /// One Dock cell: hover background, the icon (or its initial), and the
    /// running dot.
    #[allow(clippy::too_many_arguments)]
    fn paint_dock_cell(
        text: &mut TextRenderer,
        canvas: &mut Canvas,
        cell: &chrome::DockCell,
        icon: Option<IconImage>,
        name: &str,
        running: bool,
        focused: bool,
        feedback: &aurora_ui::Feedback,
        palette: &ShellPalette,
    ) {
        // prototype.html .dock-app:hover .app-ic, centred inside a
        // stationary cell. Request the cached icon at its original size.
        let lift = f64::from(feedback.lift(cell.region));
        feedback.paint_background(canvas, cell.region, 12., palette.card);
        let size = (cell.icon.width * (1. + 0.05 * lift)).round() as i32;
        let inset = (cell.icon.width - f64::from(size)) / 2.;
        let box_ = Region::from_floats(
            (cell.icon.x + inset).round(),
            (cell.icon.y + inset - 2. * lift).round(),
            size.into(),
            size.into(),
        );
        match icon {
            Some(image) => {
                let image = if size == image.width && size == image.height {
                    image
                } else {
                    resize_icon(&image, size, size)
                };
                blit_rgba(canvas, &image, box_.x as i32, box_.y as i32, size, size);
            }
            None => {
                let tint = TILE_TINTS[icon_tint(name)];
                canvas.fill_rounded_rect(
                    box_.x as f32,
                    box_.y as f32,
                    box_.width as f32,
                    box_.height as f32,
                    if cell.compact { 10.0 } else { 11.0 },
                    TextColor::rgba(tint.0, tint.1, tint.2, 255),
                );
                let initial = name
                    .chars()
                    .next()
                    .unwrap_or('?')
                    .to_uppercase()
                    .to_string();
                let bitmap = text.rasterize(
                    &initial,
                    (size as f32 * 0.42).max(8.0),
                    size as f32 * 0.55,
                    "Inter",
                    TextColor::rgba(255, 255, 255, 255).as_rgba(),
                    size as f32,
                );
                canvas.blend_bitmap(&bitmap, box_.x as i32 + size / 3, box_.y as i32 + size / 5);
            }
        }
        if running {
            // 3.5 px dot, sitting on the cell's bottom edge; focused windows
            // get the full accent, background ones a dimmer copy.
            let dot = if focused { 255 } else { 150 };
            let accent = palette.accent.as_rgba();
            canvas.fill_rounded_rect(
                (cell.region.x + cell.region.width * 0.5 - 1.75) as f32,
                (cell.region.y + cell.region.height - 4.5) as f32,
                3.5,
                3.5,
                1.75,
                TextColor::rgba(accent[0], accent[1], accent[2], dot),
            );
        }
    }

    /// The decoded icon for a Dock name at `size`, cached.
    fn dock_icon(&mut self, name: &'static str, size: i32) -> Option<IconImage> {
        if let Some(cached) = self.dock_icons.get(name, size) {
            return cached;
        }
        let icon = aurora_apps::icon_for_size(name, &self.data_dirs, size)
            .and_then(|path| load_icon(&path, size));
        self.dock_icons.insert(name, size, icon.clone());
        icon
    }

    /// A media/status glyph at `size`, resolved only from the theme's
    /// `status` directory.
    ///
    /// The application icon search must not be used here: `music` also names
    /// the pink Music application tile in `apps/`, and the empty card wants
    /// the line note in `system/*/music-16.png`.
    fn status_icon(&mut self, name: &'static str, size: i32) -> Option<IconImage> {
        if let Some(cached) = self.status_icons.get(name, size) {
            return cached;
        }
        let icon =
            status_icon_path(name, &self.data_dirs).and_then(|path| load_scaled_icon(&path, size));
        self.status_icons.insert(name, size, icon.clone());
        icon
    }

    /// Paint a status glyph loaded at `size`, centred in `cell`.
    fn paint_status_icon(
        &mut self,
        canvas: &mut Canvas,
        name: &'static str,
        cell: Region,
        size: i32,
        tint: TextColor,
    ) {
        let Some(image) = self.status_icon(name, size) else {
            return;
        };
        paint_tinted_icon(canvas, &image, cell, tint);
    }

    /// Paint a 16 px system icon from the Aurora theme at the right of `cell`.
    fn paint_system_icon(
        &mut self,
        canvas: &mut Canvas,
        name: &'static str,
        cell: Region,
        tint: TextColor,
    ) {
        let Some(image) = self.dock_icon(name, 16) else {
            return;
        };
        paint_tinted_icon(canvas, &image, cell, tint);
    }

    /// Upload a canvas into `pool` and commit it to `surface`.
    ///
    fn submit_pixels(
        surface: &LayerSurface,
        pool: &mut SlotPool,
        width: i32,
        height: i32,
        canvas: Canvas,
        fade: f32,
    ) -> Result<()> {
        let pixels = canvas.into_pixels();
        let stride = width * 4;
        let (buffer, shm_canvas) = pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .context("creating chrome buffer")?;
        let fade = fade.clamp(0.0, 1.0);
        let dst_pixels = shm_canvas.as_chunks_mut::<4>().0;
        let src_pixels = pixels.as_chunks::<4>().0;
        for (dst, src) in dst_pixels.iter_mut().zip(src_pixels.iter()) {
            // The chrome fade multiplies the premultiplied alpha; scaling the
            // straight-alpha colour by the faded alpha keeps the compositing
            // correct as the surface becomes transparent.
            let alpha = (src[3] as f32 * fade).round() as u32;
            dst[0] = (src[2] as u32 * alpha / 255) as u8;
            dst[1] = (src[1] as u32 * alpha / 255) as u8;
            dst[2] = (src[0] as u32 * alpha / 255) as u8;
            dst[3] = alpha as u8;
        }
        surface.wl_surface().damage_buffer(0, 0, width, height);
        buffer
            .attach_to(surface.wl_surface())
            .context("attaching chrome buffer")?;
        surface.commit();
        Ok(())
    }

    /// The current user's display name, for the avatar initial.
    ///
    /// `$USER` is what the session unit sets; the gecos field would be nicer,
    /// but reading `/etc/passwd` for a one-letter avatar is more machinery
    /// than the surface is worth. Falls back to "A" so the disc is never
    /// empty.
    fn user_name(&self) -> String {
        env::var("USER")
            .ok()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "A".to_string())
    }
}

impl LayerShellHandler for Shell {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        // Losing the chrome is fatal: without the ribbon and Dock there is no
        // way to reach anything, so exit and let the session manager restart
        // the shell rather than running blind.
        if self
            .ribbons
            .iter()
            .any(|ribbon| ribbon.surface.wl_surface() == layer.wl_surface())
            || self
                .docks
                .iter()
                .any(|dock| dock.surface.wl_surface() == layer.wl_surface())
        {
            // A ribbon is not optional: without it there is no workspace
            // switcher or clock on that screen. Treat it like the Dock.
            self.exit = true;
        } else if self
            .launcher
            .as_ref()
            .is_some_and(|launcher| launcher.surface.wl_surface() == layer.wl_surface())
        {
            self.launcher = None;
        } else if self
            .app_menu
            .as_ref()
            .is_some_and(|menu| menu.surface.wl_surface() == layer.wl_surface())
        {
            self.close_app_menu();
        } else if self
            .dock_windows
            .as_ref()
            .is_some_and(|menu| menu.matches(layer.wl_surface()))
        {
            self.close_dock_windows();
        } else if let Some(index) = self
            .toasts
            .iter()
            .position(|toast| toast.surface.wl_surface() == layer.wl_surface())
        {
            // A toast is disposable: it is a notification that already landed
            // in the history. Dropping it must not leave a hole in the stack
            // that the next card then overlaps, hence the reflow.
            self.toasts.remove(index);
            self.reflow_toasts();
        } else if let Some(output) = self.fullscreen_outputs.values_mut().find(|output| {
            output
                .chip
                .as_ref()
                .is_some_and(|chip| chip.surface.wl_surface() == layer.wl_surface())
        }) {
            // The capsule is disposable: the app is still fullscreen and Esc
            // and F11 both work, so losing it is not worth exiting over.
            output.chip = None;
        } else if self
            .session_menu
            .as_ref()
            .is_some_and(|menu| menu.surface.wl_surface() == layer.wl_surface())
        {
            self.defer_app_crash();
            self.close_session_menu();
        } else if self
            .clip_popover
            .as_ref()
            .is_some_and(|popover| popover.surface.wl_surface() == layer.wl_surface())
        {
            self.clip_popover = None;
        } else if self
            .calendar
            .as_ref()
            .is_some_and(|calendar| calendar.surface.wl_surface() == layer.wl_surface())
        {
            self.calendar = None;
        } else if self
            .drawer
            .as_ref()
            .is_some_and(|drawer| drawer.surface.wl_surface() == layer.wl_surface())
        {
            self.drawer = None;
        } else if self
            .veil
            .as_ref()
            .is_some_and(|veil| veil.surface.wl_surface() == layer.wl_surface())
        {
            self.veil = None;
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let configured_ribbon = self
            .ribbons
            .iter()
            .position(|ribbon| ribbon.surface.wl_surface() == layer.wl_surface());
        if let Some(index) = configured_ribbon {
            // The ribbon is anchored left+right, so the compositor assigns the
            // output width; a zero keeps the fallback.
            if configure.new_size.0 > 0 {
                self.ribbons[index].width = configure.new_size.0;
                self.resize_ribbon_acrylic(index);
            }
            self.ribbons[index].configured = true;
            let primary_ready = self
                .ribbons
                .iter()
                .find(|ribbon| ribbon.output_index == 0)
                .is_some_and(|ribbon| ribbon.configured);
            self.configured = primary_ready
                && self
                    .docks
                    .iter()
                    .any(|dock| dock.output_index == 0 && dock.configured);
            if let Err(err) = self.draw_ribbon(index) {
                eprintln!("ribbon draw failed: {err:?}");
                self.exit = true;
            }
            // The blur object needs the surface, which only exists now.
            if self.ribbons[index].acrylic.is_none() {
                let acrylic = self.create_acrylic(
                    self.ribbons[index].surface.wl_surface(),
                    qh,
                    0.0,
                    0.0,
                    self.ribbons[index].width as f64,
                    METRICS.topbar_h as f64,
                    0.0,
                );
                self.ribbons[index].acrylic = acrylic;
            }
            return;
        }

        if self.configure_dock_windows(layer.wl_surface()) {
            return;
        }

        if let Some(menu) = self.app_menu.as_mut()
            && menu.surface.wl_surface() == layer.wl_surface()
        {
            if configure.new_size.0 > 0 && configure.new_size.1 > 0 {
                menu.size = configure.new_size;
            }
            menu.configured = true;
            if let Err(error) = self.draw_app_menu() {
                eprintln!("app menu draw failed: {error:?}");
            }
            return;
        }

        if let Some(index) = self
            .docks
            .iter()
            .position(|dock| dock.surface.wl_surface() == layer.wl_surface())
        {
            if configure.new_size.1 > 0 {
                self.docks[index].height = configure.new_size.1 as i32;
            }
            self.docks[index].configured = true;
            self.configured = self
                .ribbons
                .iter()
                .any(|ribbon| ribbon.output_index == 0 && ribbon.configured)
                && self
                    .docks
                    .iter()
                    .any(|dock| dock.output_index == 0 && dock.configured);
            if self.docks[index].acrylic.is_none() {
                let dock = &self.docks[index];
                self.docks[index].acrylic = self.create_acrylic(
                    dock.surface.wl_surface(),
                    qh,
                    0.0,
                    0.0,
                    METRICS.dock_w as f64,
                    dock.height as f64,
                    METRICS.panel_radius as f64,
                );
                self.set_chrome_acrylic_enabled();
            }
            if let Err(err) = self.draw_dock(index) {
                eprintln!("dock draw failed: {err:?}");
                self.exit = true;
            }
            return;
        }

        let is_launcher = self
            .launcher
            .as_ref()
            .is_some_and(|launcher| launcher.surface.wl_surface() == layer.wl_surface());
        if is_launcher {
            if let Some(launcher) = self.launcher.as_mut() {
                if configure.new_size.0 > 0 {
                    launcher.width = configure.new_size.0;
                }
                if configure.new_size.1 > 0 {
                    launcher.height = configure.new_size.1;
                }
            }
            if let Err(err) = self.draw_launcher() {
                eprintln!("launcher draw failed: {err:?}");
            }
            return;
        }

        let toast_index = self
            .toasts
            .iter()
            .position(|toast| toast.surface.wl_surface() == layer.wl_surface());
        if let Some(index) = toast_index {
            if let Some(toast) = self.toasts.get_mut(index) {
                if configure.new_size.0 > 0 {
                    toast.width = configure.new_size.0;
                }
                if configure.new_size.1 > 0 {
                    toast.height = configure.new_size.1;
                }
                toast.configured = true;
            }
            // The blur object needs a configured surface; this is the first
            // moment the card has one. The card's geometry is the shadow-free
            // rect inside the surface, which `draw_toast` keeps in sync.
            if self.toasts[index].acrylic.is_none() {
                let card_height = self.toasts[index].card_height;
                let acrylic = self.create_acrylic(
                    self.toasts[index].surface.wl_surface(),
                    qh,
                    TOAST_SHADOW as f64,
                    TOAST_SHADOW as f64,
                    chrome::TOAST_W as f64,
                    card_height as f64,
                    chrome::TOAST_RADIUS as f64,
                );
                self.toasts[index].acrylic = acrylic;
            }
            if let Err(err) = self.draw_toast(index) {
                eprintln!("toast draw failed: {err:?}");
            }
            return;
        }

        let is_drawer = self
            .drawer
            .as_ref()
            .is_some_and(|drawer| drawer.surface.wl_surface() == layer.wl_surface());
        if is_drawer {
            if let Some(drawer) = self.drawer.as_mut() {
                if configure.new_size.0 > 0 {
                    drawer.width = configure.new_size.0;
                }
                if configure.new_size.1 > 0 {
                    drawer.height = configure.new_size.1;
                }
                drawer.configured = true;
            }
            if let Err(err) = self.draw_drawer() {
                eprintln!("drawer draw failed: {err:?}");
            }
            return;
        }

        let is_ai_modal = self
            .ai
            .modal
            .as_ref()
            .is_some_and(|modal| modal.surface.wl_surface() == layer.wl_surface());
        if is_ai_modal {
            if let Some(modal) = self.ai.modal.as_mut() {
                if configure.new_size.0 > 0 {
                    modal.width = configure.new_size.0;
                }
                if configure.new_size.1 > 0 {
                    modal.height = configure.new_size.1;
                }
                modal.configured = true;
                // Recenter if the compositor forced a different size.
                let card_height = 187 + 34 * modal.plan.steps.len().max(1) as i32;
                modal.card = Region::new(
                    (modal.width as i32 - 520) / 2,
                    (modal.height as i32 - card_height) / 2,
                    520,
                    card_height,
                );
            }
            if let Err(error) = self.draw_ai_modal() {
                eprintln!("AI modal draw failed: {error:?}");
            }
            return;
        }

        let is_veil = self
            .veil
            .as_ref()
            .is_some_and(|veil| veil.surface.wl_surface() == layer.wl_surface());
        if is_veil {
            if let Some(veil) = self.veil.as_mut() {
                if configure.new_size.0 > 0 {
                    veil.width = configure.new_size.0;
                }
                if configure.new_size.1 > 0 {
                    veil.height = configure.new_size.1;
                }
                veil.configured = true;
            }
            if let Err(err) = self.draw_veil() {
                eprintln!("veil draw failed: {err:?}");
            }
            return;
        }

        if self
            .session_menu
            .as_ref()
            .is_some_and(|menu| menu.surface.wl_surface() == layer.wl_surface())
        {
            self.configure_session_menu(configure.new_size, qh);
            return;
        }

        let is_clipboard = self
            .clip_popover
            .as_ref()
            .is_some_and(|popover| popover.surface.wl_surface() == layer.wl_surface());
        if is_clipboard {
            if let Some(popover) = self.clip_popover.as_mut() {
                if configure.new_size.0 > 0 {
                    popover.width = configure.new_size.0;
                }
                if configure.new_size.1 > 0 {
                    popover.height = configure.new_size.1;
                }
                popover.configured = true;
            }
            if let Err(err) = self.draw_clipboard() {
                eprintln!("clipboard draw failed: {err:?}");
            }
            return;
        }

        let is_calendar = self
            .calendar
            .as_ref()
            .is_some_and(|calendar| calendar.surface.wl_surface() == layer.wl_surface());
        if is_calendar {
            if let Some(calendar) = self.calendar.as_mut() {
                if configure.new_size.0 > 0 {
                    calendar.width = configure.new_size.0;
                }
                if configure.new_size.1 > 0 {
                    calendar.height = configure.new_size.1;
                }
                calendar.configured = true;
            }
            if let Err(err) = self.draw_calendar() {
                eprintln!("calendar draw failed: {err:?}");
            }
            return;
        }

        if let Some(chip) = self
            .fullscreen_outputs
            .values_mut()
            .filter_map(|output| output.chip.as_mut())
            .find(|chip| chip.surface.wl_surface() == layer.wl_surface())
        {
            if configure.new_size.0 > 0 {
                chip.width = configure.new_size.0;
            }
            if configure.new_size.1 > 0 {
                chip.height = configure.new_size.1;
            }
            chip.configured = true;
            chip.dirty = true;
        }
    }
}

impl CompositorHandler for Shell {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        if self
            .pacing
            .pending
            .as_ref()
            .is_some_and(|(s, _)| s == surface)
        {
            self.pacing.pending = None;
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for Shell {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.remember_output(&output, qh);
    }

    fn update_output(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.remember_output(&output, qh);
    }
    fn output_destroyed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        // OutputState calls this before removing the proxy, so its index is
        // still the one the compositor had before compacting its layout.
        let removed = self.output_index(&output);
        if let Some(name) = self.output_state.info(&output).and_then(|info| info.name) {
            self.fullscreen_outputs.remove(&name);
        }
        if let Some(index) = self
            .ribbons
            .iter()
            .position(|ribbon| ribbon.output == output)
        {
            let mut ribbon = self.ribbons.remove(index);
            Self::destroy_overlay_acrylic(ribbon.acrylic.take());
            self.chrome_input_enabled.remove(index);
        }
        if let Some(index) = self.docks.iter().position(|dock| dock.output == output) {
            let mut dock = self.docks.remove(index);
            Self::destroy_overlay_acrylic(dock.acrylic.take());
        }
        for ribbon in &mut self.ribbons {
            if ribbon.output_index > removed {
                ribbon.output_index -= 1;
            }
        }
        for dock in &mut self.docks {
            if dock.output_index > removed {
                dock.output_index -= 1;
            }
            if dock.output_index == 0 {
                self.screen_size = dock.size;
            }
        }
        if (removed as usize) < self.work_areas.len() {
            self.work_areas.remove(removed as usize);
            for (index, area) in self.work_areas.iter_mut().enumerate() {
                area.output = index as u32;
            }
        }
        self.published_work_areas.clear();
        self.publish_work_areas();
        self.dirty = true;
    }
}

impl SeatHandler for Shell {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
            if self.keyboard.is_some() {
                self.search_ime.bind(&seat, qh);
            }
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer
            && let Some(pointer) = self.pointer.take()
        {
            pointer.release();
        }
        if capability == Capability::Keyboard
            && let Some(keyboard) = self.keyboard.take()
        {
            self.search_ime.unbind();
            keyboard.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for Shell {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        if self.session_menu.is_none()
            && self
                .launcher
                .as_ref()
                .is_some_and(|launcher| launcher.closing)
        {
            return;
        }
        for event in events {
            if let Some((_, feedback)) = self
                .feedback_surfaces()
                .find(|(surface, _)| *surface == &event.surface)
            {
                feedback.pointer(&event.kind, event.position);
            }
            let x = event.position.0;
            let y = event.position.1;
            if self
                .app_menu
                .as_ref()
                .is_some_and(|menu| menu.surface.wl_surface() == &event.surface)
            {
                self.app_menu_pointer(event);
                continue;
            }
            if self
                .dock_windows
                .as_ref()
                .is_some_and(|menu| menu.matches(&event.surface))
            {
                self.dock_windows_pointer(event, qh);
                continue;
            }
            if let PointerEventKind::Axis { vertical, .. } = &event.kind
                && self.launcher.as_ref().is_some_and(|launcher| {
                    launcher.mode == OverlayMode::Apps
                        && launcher.surface.wl_surface() == &event.surface
                })
            {
                let direction = if vertical.discrete != 0 {
                    vertical.discrete.signum()
                } else {
                    vertical.absolute.signum() as i32
                };
                if direction != 0 {
                    let search = self
                        .launcher
                        .as_ref()
                        .is_some_and(|launcher| !launcher.search.text().trim().is_empty());
                    if search {
                        let count = self.launcher_result_count();
                        if let Some(launcher) = self.launcher.as_mut() {
                            launcher.selected = list_neighbour(launcher.selected, count, direction);
                            launcher.focus = LauncherFocus::Result;
                        }
                        if let Err(error) = self.draw_launcher() {
                            eprintln!("launcher scroll draw failed: {error:?}");
                        }
                    } else {
                        self.launch_action(LauncherAction::Page(direction));
                    }
                }
                continue;
            }
            let dock_index = self
                .docks
                .iter()
                .position(|dock| dock.surface.wl_surface() == &event.surface);
            if dock_index.is_none() && matches!(event.kind, PointerEventKind::Press { .. }) {
                self.close_dock_windows();
            }
            if let Some(index) = dock_index
                && let PointerEventKind::Axis { vertical, .. } = &event.kind
            {
                let delta = if vertical.discrete != 0 {
                    vertical.discrete
                } else {
                    vertical.absolute.signum() as i32
                };
                self.close_dock_windows();
                let dock = &mut self.docks[index];
                let last = self.dock_apps.len().saturating_sub(dock.layout.apps.len());
                let next = dock.offset.saturating_add_signed(delta as isize).min(last);
                if next != dock.offset {
                    dock.offset = next;
                    dock.hover = None;
                    self.dirty = true;
                }
                continue;
            }
            if self
                .session_menu
                .as_ref()
                .is_some_and(|menu| menu.surface.wl_surface() == &event.surface)
            {
                self.session_menu_pointer(event, qh);
                continue;
            }

            // The clipboard popover: 清空 empties it, a row picks an entry, a
            // click on the scrim closes.
            let on_clipboard = self
                .clip_popover
                .as_ref()
                .is_some_and(|popover| &event.surface == popover.surface.wl_surface());
            if on_clipboard && let Some(panel) = self.clip_popover.as_mut() {
                let action = panel.action_at(x, y);
                match &event.kind {
                    PointerEventKind::Press { button: 0x110, .. } => {
                        if let Some(action) = action {
                            self.clipboard_action(action);
                        } else if !panel.card.contains(x, y) {
                            self.close_clipboard();
                        }
                    }
                    PointerEventKind::Axis { vertical, .. } if panel.card.contains(x, y) => {
                        let delta = if vertical.discrete == 0 {
                            vertical.absolute.signum() as i32
                        } else {
                            vertical.discrete
                        };
                        panel.first = panel
                            .first
                            .saturating_add_signed(delta as isize)
                            .min(self.clipboard.len().saturating_sub(panel.visible));
                        panel.hover = None;
                        panel.focus = None;
                        let _ = self.draw_clipboard();
                    }
                    PointerEventKind::Motion { .. }
                    | PointerEventKind::Enter { .. }
                    | PointerEventKind::Leave { .. } => {
                        let hover = if matches!(event.kind, PointerEventKind::Leave { .. }) {
                            None
                        } else {
                            action
                        };
                        if panel.hover != hover {
                            panel.hover = hover;
                            let _ = self.draw_clipboard();
                        }
                    }
                    _ => {}
                }
                continue;
            }

            // The calendar flyout: the two arrows step the month, a day cell
            // selects it, and a click outside the panel closes the flyout —
            // the same "click away to dismiss" a popover has everywhere else.
            let on_calendar = self
                .calendar
                .as_ref()
                .is_some_and(|calendar| &event.surface == calendar.surface.wl_surface());
            if on_calendar && let Some(calendar) = self.calendar.as_ref() {
                if let PointerEventKind::Axis { vertical, .. } = event.kind
                    && calendar.events.contains(x, y)
                {
                    let delta = if vertical.discrete == 0 {
                        vertical.absolute.round() as i32
                    } else {
                        vertical.discrete * 24
                    };
                    self.scroll_calendar_events(delta);
                } else if matches!(event.kind, PointerEventKind::Press { button: 0x110, .. }) {
                    let action = if calendar.open_app.contains(x, y) {
                        Some(CalendarControl::Open)
                    } else if calendar.previous.contains(x, y) {
                        Some(CalendarControl::Previous)
                    } else if calendar.next.contains(x, y) {
                        Some(CalendarControl::Next)
                    } else {
                        calendar.days.iter().find_map(|(region, day)| {
                            day.filter(|_| region.contains(x, y))
                                .map(CalendarControl::Day)
                        })
                    };
                    if let Some(action) = action {
                        self.activate_calendar(action, false);
                    }
                }
                // The shadow ring is outside the panel and outside the input
                // region, so a press reaching here is on the panel itself.
                continue;
            }

            // Toasts: hover freezes the countdown, a click on × dismisses.
            // This runs before the generic press filter because a toast is the
            // one surface with no other interactive affordance — losing the
            // motion events here would make "hover pauses" a promise the shell
            // never keeps.
            let toast_index = self
                .toasts
                .iter()
                .position(|toast| &event.surface == toast.surface.wl_surface());
            if let Some(index) = toast_index {
                match event.kind {
                    PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                        self.set_toast_hover(index, true);
                    }
                    PointerEventKind::Leave { .. } => {
                        self.set_toast_hover(index, false);
                    }
                    PointerEventKind::Press { button, .. } => {
                        let dismiss = button == 0x110
                            && self
                                .toasts
                                .get(index)
                                .is_some_and(|toast| toast.close.contains(x, y));
                        if dismiss {
                            self.start_toast_close(index);
                        }
                    }
                    _ => {}
                }
                continue;
            }

            if let Some(index) = dock_index {
                match event.kind {
                    PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                        self.dock_window_hover(index, Some((x, y)), qh);
                        continue;
                    }
                    PointerEventKind::Leave { .. } => {
                        self.dock_window_hover(index, None, qh);
                        continue;
                    }
                    _ => {}
                }
            }

            // A slider drag owns the pointer until release. This has to run
            // *before* the press-only filter below: the motion events are what
            // move the slider, and the filter would drop them.
            let on_drawer_surface = self
                .drawer
                .as_ref()
                .is_some_and(|drawer| &event.surface == drawer.surface.wl_surface());
            if self.slider_drag.is_some() {
                match event.kind {
                    PointerEventKind::Motion { .. } => {
                        self.drag_slider(x);
                    }
                    PointerEventKind::Release { .. } | PointerEventKind::Leave { .. } => {
                        // Release ends it; so does leaving the surface, since
                        // the shell cannot know where the pointer went after.
                        self.slider_drag = None;
                        eprintln!("slider released");
                    }
                    _ => {}
                }
                continue;
            }
            if on_drawer_surface
                && matches!(
                    event.kind,
                    PointerEventKind::Enter { .. }
                        | PointerEventKind::Motion { .. }
                        | PointerEventKind::Leave { .. }
                )
                && let Some(drawer) = self.drawer.as_mut()
                && drawer.tab == chrome::DrawerTab::Notifications
                && !drawer.closing
            {
                let hit = |pointer: Option<(f64, f64)>| {
                    let (x, y) = pointer?;
                    let body = drawer.scrollable.data.as_ref()?;
                    if !body.viewport.contains(x, y) {
                        return None;
                    }
                    body.controls.iter().find_map(|(region, action)| {
                        matches!(action, DrawerAction::Notice(_))
                            .then_some(*action)
                            .filter(|_| region.contains(x, y))
                    })
                };
                let old = hit(drawer.pointer);
                let pointer =
                    (!matches!(event.kind, PointerEventKind::Leave { .. })).then_some((x, y));
                let new = hit(pointer);
                drawer.pointer = pointer;
                if old != new {
                    let _ = self.draw_drawer();
                }
                continue;
            }
            if on_drawer_surface
                && let PointerEventKind::Axis { vertical, .. } = &event.kind
                && let Some(drawer) = self.drawer.as_mut()
                && !drawer.closing
                && let Some(content) = &drawer.scrollable.data
                && content.viewport.contains(x, y)
            {
                let delta = if vertical.discrete == 0 {
                    vertical.absolute.round() as i32
                } else {
                    vertical.discrete * 36
                };
                let scroll = (drawer.scrollable.scroll + delta).clamp(0, content.max_scroll);
                if scroll != drawer.scrollable.scroll {
                    if drawer.tab != chrome::DrawerTab::Ai
                        || !matches!(
                            drawer.focus,
                            Some(
                                DrawerAction::Close
                                    | DrawerAction::Tab(_)
                                    | DrawerAction::AiShowHistory
                            )
                        )
                    {
                        drawer.focus = None;
                    }
                    drawer.scrollable.scroll = scroll;
                    let _ = self.draw_drawer();
                }
                continue;
            }

            // The fullscreen capsule is summoned by the compositor, which is
            // the only process that sees the pointer while the capsule is
            // hidden and click-through. Motion over the capsule while it *is*
            // visible resets its idle timer, which is what keeps it from
            // vanishing under the pointer.
            let chip_output = self.fullscreen_outputs.values_mut().find(|output| {
                output
                    .chip
                    .as_ref()
                    .is_some_and(|chip| &event.surface == chip.surface.wl_surface())
            });
            let on_chip = chip_output.is_some();
            let mut chip_action = None;
            if let Some(output) = chip_output
                && let Some(chip) = output.chip.as_mut()
            {
                if matches!(
                    event.kind,
                    PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. }
                ) {
                    chip.shown_at = Instant::now();
                }
                if let Some(window) = &output.window
                    && let Some((_, action)) = chip
                        .buttons
                        .iter()
                        .find(|(region, _)| region.contains(x, y))
                {
                    chip_action = Some((window.id, *action));
                }
                // A press still falls through to the click handling below.
                if !matches!(event.kind, PointerEventKind::Press { .. }) {
                    continue;
                }
            }

            let PointerEventKind::Press { button, .. } = event.kind else {
                continue;
            };

            let on_modal = self
                .ai
                .modal
                .as_ref()
                .is_some_and(|modal| &event.surface == modal.surface.wl_surface());
            if on_modal {
                if button != 0x110 {
                    continue;
                }
                let action = self.ai.modal.as_ref().and_then(|modal| {
                    modal
                        .regions
                        .iter()
                        .find(|(region, _)| region.contains(x, y))
                        .map(|(_, action)| *action)
                });
                let inside = self
                    .ai
                    .modal
                    .as_ref()
                    .is_some_and(|modal| modal.card.contains(x, y));
                match action {
                    Some(AiModalAction::Allow) => self.allow_ai(),
                    Some(AiModalAction::Cancel | AiModalAction::Close) => self.cancel_ai(),
                    None if !inside => self.cancel_ai(),
                    None => {}
                }
                continue;
            }

            let on_launcher = self
                .launcher
                .as_ref()
                .is_some_and(|launcher| &event.surface == launcher.surface.wl_surface());
            if on_launcher {
                if button == 0x111 {
                    let id = self
                        .launcher
                        .as_ref()
                        .filter(|launcher| launcher.mode == OverlayMode::Apps)
                        .and_then(|launcher| {
                            launcher
                                .buttons
                                .iter()
                                .find(|(region, _)| region.contains(x, y))
                        })
                        .and_then(|(_, action)| match action {
                            LauncherAction::Desktop(index) => self.apps.entries().get(*index),
                            _ => None,
                        })
                        .map(|entry| chrome::canonical_app_id(&entry.id).to_owned());
                    if let Some(id) = id
                        && let Err(error) =
                            self.open_app_menu(id, true, x as i32, y as i32, None, qh)
                    {
                        eprintln!("could not open application menu: {error:?}");
                    }
                    continue;
                }
                if button != 0x110 {
                    continue;
                }
                let (action, close) = {
                    let Some(launcher) = self.launcher.as_mut() else {
                        continue;
                    };
                    if launcher.close.contains(x, y) {
                        (None, true)
                    } else if let Some((_, action)) = launcher
                        .buttons
                        .iter()
                        .find(|(region, _)| region.contains(x, y))
                    {
                        // Appearance switches and category chips change what the
                        // open overlay shows, so they must not close it;
                        // launching something must.
                        let keeps_open = match action {
                            LauncherAction::ToggleDark
                            | LauncherAction::ToggleMotion
                            | LauncherAction::ToggleTransparency => {
                                launcher.mode == OverlayMode::Control
                            }
                            LauncherAction::Category(_) | LauncherAction::Page(_) => {
                                launcher.mode == OverlayMode::Apps
                            }
                            _ => false,
                        };
                        if let LauncherAction::Category(index) = action {
                            launcher.focus = LauncherFocus::Category(*index);
                        }
                        (Some(action.clone()), !keeps_open)
                    } else if launcher.search_region.contains(x, y)
                        && launcher.mode == OverlayMode::Apps
                    {
                        launcher.focus = LauncherFocus::Search;
                        if let Err(error) = self.draw_launcher() {
                            eprintln!("launcher search redraw failed: {error:?}");
                        }
                        continue;
                    } else {
                        (
                            None,
                            launcher.mode == OverlayMode::Apps
                                && !launcher.search_region.contains(x, y),
                        )
                    }
                };
                if let Some(action) = action {
                    self.launch_action(action);
                }
                if close {
                    self.close_launcher();
                }
                continue;
            }

            // The veil covers everything: any click on it closes the drawer.
            if self
                .veil
                .as_ref()
                .is_some_and(|veil| &event.surface == veil.surface.wl_surface())
            {
                if button == 0x110 {
                    self.close_drawer();
                }
                continue;
            }

            let on_drawer = on_drawer_surface;
            if on_drawer {
                if button != 0x110 {
                    continue;
                }
                let Some(drawer) = self.drawer.as_mut().filter(|drawer| !drawer.closing) else {
                    continue;
                };
                let action = drawer
                    .chrome_regions
                    .iter()
                    .chain(drawer.pane_regions.iter())
                    .find(|(region, _)| region.contains(x, y))
                    .map(|(_, action)| *action);
                let content = drawer
                    .scrollable
                    .data
                    .as_ref()
                    .filter(|data| data.viewport.contains(x, y));
                let action = action.or_else(|| {
                    content?
                        .controls
                        .iter()
                        .rev()
                        .find_map(|(region, action)| region.contains(x, y).then_some(*action))
                });
                let had_focus = drawer.focus.take().is_some();
                if matches!(
                    action,
                    Some(DrawerAction::AiFocus | DrawerAction::AiSend | DrawerAction::AiPrompt(_))
                ) {
                    drawer.focus = action;
                }
                if let Some(DrawerAction::Slider(kind)) = action {
                    if let Some(tracks) = content.and_then(|content| content.tracks) {
                        let track = tracks[usize::from(kind == SliderKind::Volume)];
                        if chrome::slider_hit(track).contains(x, y) {
                            self.begin_slider(kind, track, x);
                        }
                    }
                } else if let Some(action) = action {
                    self.activate_drawer(action, qh);
                }
                if had_focus {
                    let _ = self.draw_drawer();
                }
                continue;
            }

            // The fullscreen capsule: only present while an app is fullscreen.
            if on_chip {
                if button != 0x110 {
                    continue;
                }
                match chip_action {
                    Some((id, ChipAction::Exit)) => {
                        // Leaving fullscreen is the compositor's business: ask
                        // it, and the FullscreenChanged event brings the chrome
                        // back. Clearing the flag here would desynchronise the
                        // two if the app refused.
                        self.queue_command(ShellCommand::SetFullscreen {
                            id,
                            fullscreen: false,
                        });
                    }
                    Some((_, ChipAction::Ai)) => {
                        eprintln!("chip: AI wants the smart centre (P2)");
                        self.open_control_centre(qh);
                    }
                    None => {}
                }
                continue;
            }

            if let Some(index) = dock_index {
                let hit = self.docks[index]
                    .regions
                    .iter()
                    .find(|(region, _)| region.contains(x, y))
                    .copied();
                if let Some((region, action)) = hit {
                    match button {
                        0x110 => {
                            self.close_dock_windows();
                            self.activate_dock(action, index, qh);
                        }
                        0x111 => {
                            let id = self.dock_app_id(action).map(str::to_owned);
                            if let Some(id) = id
                                && let Err(error) = self.open_app_menu(
                                    id,
                                    false,
                                    METRICS.dock_left + dock_windows::cell_right(region),
                                    METRICS.dock_top + y as i32,
                                    Some((index, action, region)),
                                    qh,
                                )
                            {
                                eprintln!("could not open Dock menu: {error:?}");
                            }
                        }
                        _ => {}
                    }
                }
                continue;
            }

            let ribbon_index = self
                .ribbons
                .iter()
                .position(|ribbon| &event.surface == ribbon.surface.wl_surface());
            let Some(ribbon_index) = ribbon_index else {
                continue;
            };
            if button != 0x110 {
                continue;
            }
            let action = self.ribbons[ribbon_index]
                .regions
                .iter()
                .find(|(region, _)| region.contains(x, y))
                .map(|(_, action)| *action);
            if !matches!(action, Some(RibbonAction::Clock)) {
                self.close_calendar();
            }
            if let Some(action) = action {
                self.activate_ribbon(action, ribbon_index, qh);
            }
        }
    }
}

impl Shell {
    /// Track which Dock cell the pointer is over, redrawing only on change.
    fn update_dock_hover(&mut self, index: usize, position: Option<(f64, f64)>) {
        let dock = &mut self.docks[index];
        let hover = position.and_then(|(x, y)| {
            dock.regions
                .iter()
                .find(|(region, _)| region.contains(x, y))
                .map(|(_, action)| *action)
        });
        if hover != dock.hover {
            dock.hover = hover;
            if let Err(err) = self.draw_dock(index) {
                eprintln!("dock redraw failed: {err:?}");
            }
        }
    }

    fn dock_hover_label(&self, action: DockAction) -> Option<String> {
        Some(match action {
            DockAction::Launcher => i18n::t(TextKey::DockLauncher).to_owned(),
            DockAction::App(index) => self.dock_app_name(self.dock_apps.get(index)?),
            DockAction::Settings => i18n::t(TextKey::DockSettings).to_owned(),
            DockAction::Trash => i18n::t(TextKey::DockTrash).to_owned(),
        })
    }

    fn open_app_menu(
        &mut self,
        id: String,
        launcher: bool,
        x: i32,
        y: i32,
        dock_source: Option<(usize, DockAction, Region)>,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        self.close_app_menu();
        self.close_dock_windows();
        let dock = dock_source.map(|(index, _, _)| &self.docks[index]);
        let (output, size) = if let Some(dock) = dock {
            (Some(&dock.output), dock.size)
        } else if let Some(launcher) = &self.launcher {
            (launcher.output.as_ref(), (launcher.width, launcher.height))
        } else {
            (None, self.screen_size)
        };
        let dock_source = dock_source
            .map(|(index, action, region)| (self.docks[index].output.clone(), action, region));
        let removal = launcher.then(|| self.removable_launcher_ref(&id)).flatten();
        let scale = if launcher {
            self.settings.text_size.factor()
        } else {
            1.0
        };
        let region = chrome::app_menu_region(
            x,
            y,
            size.0 as i32,
            size.1 as i32,
            2 + usize::from(removal.is_some())
                + usize::from(launcher && aurora_common::DEVELOPMENT_IMAGE),
            scale,
        );
        let pool = SlotPool::new(size.0 as usize * size.1 as usize * 4, &self.shm)?;
        let surface = self.layer_shell.create_layer_surface(
            qh,
            self.compositor_state.create_surface(qh),
            Layer::Overlay,
            Some("aurora-app-menu"),
            output,
        );
        surface.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT | Anchor::BOTTOM);
        surface.set_size(0, 0);
        surface.set_exclusive_zone(0);
        if !launcher {
            surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        }
        let acrylic = self.create_acrylic(
            surface.wl_surface(),
            qh,
            region.x,
            region.y,
            region.width,
            region.height,
            10.0,
        );
        surface.commit();
        self.app_menu = Some(AppMenu {
            feedback: aurora_ui::Feedback::default(),
            surface,
            pool,
            acrylic,
            id,
            launcher,
            dock_source,
            removal,
            region,
            size,
            scale,
            selected: None,
            keyboard_focus: false,
            configured: false,
        });
        self.dirty = true;
        Ok(())
    }

    fn close_app_menu(&mut self) {
        if let Some(menu) = self.app_menu.take() {
            Self::destroy_overlay_acrylic(menu.acrylic);
            for dock in &mut self.docks {
                dock.hover = None;
            }
            self.dirty = true;
        }
    }

    fn draw_app_menu(&mut self) -> Result<()> {
        let palette = self.palette();
        let [r, g, b, a] = aurora_common::theme::Theme::from(&self.settings).focus;
        let focus_color = TextColor::rgba(r, g, b, a);
        let Some(menu) = self.app_menu.as_mut().filter(|menu| menu.configured) else {
            return Ok(());
        };
        let mut canvas = Canvas::new_transparent(menu.size.0 as i32, menu.size.1 as i32);
        let (x, y) = (menu.region.x as i32, menu.region.y as i32);
        let w = menu.region.width as i32;
        let h = menu.region.height as i32;
        let inset = chrome::APP_MENU_INSET;
        let row_h = chrome::app_menu_row_height(menu.scale);
        // prototype.html `.app-menu` uses the strong glass and `.app-menu button` has a 6 px radius.
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            w as f32,
            h as f32,
            10.0,
            palette.launcher_bg,
        );
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            w as f32,
            h as f32,
            10.0,
            palette.glass_border,
        );
        let pinned = Self::dock_pins(&self.settings)
            .iter()
            .any(|id| id.eq_ignore_ascii_case(&menu.id));
        let pin = if pinned {
            TextKey::AppMenuUnpin
        } else {
            TextKey::AppMenuPin
        };
        for (index, label) in [TextKey::AppMenuOpen, pin]
            .into_iter()
            .chain(menu.removal.is_some().then_some(TextKey::AppMenuRemove))
            .chain(menu.has_develop().then_some(TextKey::AppMenuDevelop))
            .enumerate()
        {
            let top = y + inset + index as i32 * row_h;
            let selected = menu.selected == Some(index);
            let color = if selected {
                let accent = palette.accent;
                canvas.fill_rounded_rect(
                    (x + inset) as f32,
                    top as f32,
                    (w - 2 * inset) as f32,
                    row_h as f32,
                    6.0,
                    TextColor::rgba(accent.r(), accent.g(), accent.b(), 36),
                );
                if menu.keyboard_focus {
                    for inset in [0.0, 1.0] {
                        canvas.stroke_rounded_rect(
                            (x + chrome::APP_MENU_INSET) as f32 + inset,
                            top as f32 + inset,
                            (w - 2 * chrome::APP_MENU_INSET) as f32 - 2.0 * inset,
                            row_h as f32 - 2.0 * inset,
                            6.0 - inset,
                            focus_color,
                        );
                    }
                    dump_region(
                        "launcher.menu.focus",
                        Region::new(
                            x + chrome::APP_MENU_INSET,
                            top,
                            w - 2 * chrome::APP_MENU_INSET,
                            row_h,
                        ),
                    );
                }
                accent
            } else {
                palette.text
            };
            let style = TextStyle::new(11.0 * menu.scale, 16.0 * menu.scale, "Inter");
            let label = self.text.rasterize_styled(
                i18n::t(label),
                style,
                color.as_rgba(),
                (w - 2 * (inset + 8)).max(1) as f32,
            );
            canvas.blend_bitmap(
                &label,
                x + inset + 8,
                top + (row_h - style.line_height.ceil() as i32) / 2,
            );
        }
        if let Some(acrylic) = &menu.acrylic {
            acrylic.set_enabled(i32::from(!self.settings.opaque_panels()));
        }
        let controls = (0..menu.row_count() as i32).map(|row| {
            Region::new(x + inset, y + inset + row * row_h, w - 2 * inset, row_h).custom()
        });
        menu.feedback.paint(
            &mut canvas,
            &aurora_common::theme::Theme::from(&self.settings),
            controls,
        );
        Self::submit_pixels(
            &menu.surface,
            &mut menu.pool,
            menu.size.0 as i32,
            menu.size.1 as i32,
            canvas,
            1.0,
        )
    }

    fn app_menu_pointer(&mut self, event: &PointerEvent) {
        let Some(menu) = self.app_menu.as_mut() else {
            return;
        };
        let (x, y) = event.position;
        let offset = y as i32 - menu.region.y as i32 - chrome::APP_MENU_INSET;
        let inset = f64::from(chrome::APP_MENU_INSET);
        let row_h = chrome::app_menu_row_height(menu.scale);
        let row = (x >= menu.region.x + inset
            && x < menu.region.x + menu.region.width - inset
            && (0..menu.row_count() as i32 * row_h).contains(&offset))
        .then(|| (offset / row_h) as usize);
        match event.kind {
            PointerEventKind::Motion { .. } | PointerEventKind::Enter { .. }
                if menu.selected != row =>
            {
                menu.selected = row;
                menu.keyboard_focus = false;
                if let Err(error) = self.draw_app_menu() {
                    eprintln!("app menu draw failed: {error:?}");
                }
            }
            PointerEventKind::Press { button: 0x110, .. } => self.activate_app_menu(row),
            PointerEventKind::Press { .. } if row.is_none() => self.close_app_menu(),
            _ => {}
        }
    }

    fn activate_app_menu(&mut self, row: Option<usize>) {
        let Some(menu) = self.app_menu.as_ref() else {
            return;
        };
        let (id, launcher) = (menu.id.clone(), menu.launcher);
        let removal = menu.removal.clone();
        let develop = menu.has_develop() && row == Some(menu.row_count() - 1);
        self.close_app_menu();
        if develop {
            if let Some(index) = self.app_index(&id) {
                Self::spawn_desktop(&self.apps.entries()[index], true);
                self.close_launcher();
            }
            return;
        }
        match row {
            Some(0) => {
                if launcher {
                    if let Some(index) = self.app_index(&id) {
                        self.launch_desktop(index);
                    } else {
                        self.launch_app_id(&id);
                    }
                } else {
                    self.spawn_app_id(&id);
                }
                if launcher {
                    self.close_launcher();
                }
            }
            Some(1) => {
                self.edit_settings(|settings| {
                    let mut pins = Self::dock_pins(settings);
                    if let Some(index) = pins.iter().position(|pin| pin.eq_ignore_ascii_case(&id)) {
                        pins.remove(index);
                        eprintln!("dock unpinned {id}");
                    } else {
                        eprintln!("dock pinned {id}");
                        pins.push(id);
                    }
                    settings.dock_pins = Some(pins);
                });
            }
            Some(2) if let Some(reference) = removal => {
                self.close_launcher();
                let program = std::env::current_exe()
                    .map(|path| path.with_file_name("aurora-store"))
                    .unwrap_or_else(|_| PathBuf::from("/usr/bin/aurora-store"));
                match session_app_command(&program)
                    .args(["--remove-ref", &reference])
                    .spawn()
                {
                    Ok(mut child) => {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                    Err(error) => eprintln!("could not open app removal: {error}"),
                }
            }
            _ => {}
        }
    }

    fn removable_launcher_ref(&self, id: &str) -> Option<String> {
        use aurora_apps::{AppSource, store};
        let index = self.app_index(id)?;
        let entry = self.apps.entries().get(index)?;
        match &entry.source {
            AppSource::AppImage { path } => {
                let reference = format!("appimage/{}", path.file_stem()?.to_str()?);
                store::appimage_stem(&reference)?;
                Some(reference)
            }
            AppSource::Flatpak { app_id } => {
                let output = Command::new("flatpak")
                    .args(["info", "--user", "--show-ref", app_id])
                    .output()
                    .ok()?;
                output.status.success().then_some(())?;
                store::app_ref(std::str::from_utf8(&output.stdout).ok()?.trim())
            }
            _ => None,
        }
    }

    /// Run a Dock click.
    fn activate_dock(&mut self, action: DockAction, index: usize, qh: &QueueHandle<Self>) {
        match action {
            DockAction::Launcher => {
                let output = self.docks[index].output.clone();
                if let Err(err) = self.toggle_launcher_on(OverlayMode::Apps, Some(output), qh) {
                    eprintln!("overlay toggle failed: {err:?}");
                }
            }
            DockAction::App(_) | DockAction::Settings => {
                if let Some(app_id) = self.dock_app_id(action).map(str::to_owned) {
                    if let Some(id) = self
                        .recent_app_windows(&app_id)
                        .first()
                        .map(|window| window.id)
                    {
                        self.queue_command(ShellCommand::Activate { id });
                    } else {
                        self.spawn_app_id(&app_id);
                    }
                }
            }
            DockAction::Trash => {
                // The file manager owns the trash; open it straight into the
                // trash view rather than spawning a second, divergent UI.
                self.launch_files(true);
            }
        }
    }

    fn launch_app_id(&mut self, app_id: &str) {
        if let Some(id) = self.running_app(app_id).map(|window| window.id) {
            self.queue_command(ShellCommand::Activate { id });
            return;
        }
        self.spawn_app_id(app_id);
    }

    fn spawn_app_id(&self, app_id: &str) {
        let program = match app_id {
            "org.aurora.Files" => Some("aurora-files"),
            "org.aurora.Terminal" => Some("aurora-term"),
            "org.aurora.Editor" => Some("aurora-editor"),
            "org.aurora.Store" => Some("aurora-store"),
            "org.aurora.Settings" => Some("aurora-settings"),
            aurora_common::calendar::APP_ID => Some("aurora-calendar"),
            _ => None,
        };
        if let Some(program) = program {
            Self::spawn_session_app(app_id, program, |_| {});
        } else if let Some(index) = self.app_index(app_id) {
            Self::spawn_desktop(&self.apps.entries()[index], false);
        } else {
            eprintln!("{app_id} is not installed");
        }
    }

    /// Spawn a first-party program, preferring the one beside the shell so a
    /// test build runs the test build.
    fn spawn_session_app(app_id: &str, program: &str, configure: impl Fn(&mut Command)) {
        let spawn = |path: &Path| {
            let mut command = session_app_command(path);
            configure(&mut command);
            command.spawn()
        };
        let local = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join(program)))
            .filter(|path| path.is_file());
        let fallback = if program == "aurora-term" && Path::new("/usr/bin/aurora-term").is_file() {
            Path::new("/usr/bin/aurora-term")
        } else {
            Path::new(program)
        };
        match local
            .filter(|path| path != fallback)
            .and_then(|path| spawn(&path).ok())
            .map_or_else(|| spawn(fallback), Ok)
        {
            Ok(child) => Self::watch_desktop_child(app_id, child),
            Err(err) => eprintln!("could not launch {program}: {err}"),
        }
    }

    fn watch_desktop_child(app_id: &str, mut child: std::process::Child) {
        let app_id = app_id.to_owned();
        let field = format!("COREDUMP_PID={}", child.id());
        std::thread::spawn(move || {
            if let Ok(status) = child.wait() {
                aurora_common::ipc::report_app_crash(&app_id, status, false, Some(&field));
            }
        });
    }

    /// Open the file manager, optionally straight into the trash.
    ///
    /// The trash is a view of the same app, not a second one: `AURORA_FILES_TRASH`
    /// is the file manager's own startup hook for it.
    fn launch_files(&mut self, trash: bool) {
        Self::spawn_session_app("org.aurora.Files", "aurora-files", |command| {
            if trash {
                command.env("AURORA_FILES_TRASH", "1");
            }
        });
    }

    /// Run a ribbon click.
    ///
    /// The design sends the clock, the AI chip and the bell to the smart
    /// centre's calendar, AI and notification tabs. That surface is P2 and does
    /// not exist yet, so those three open the control centre — the closest
    /// working surface — rather than queueing a command nothing handles. When
    /// the drawer lands, only these three arms change.
    fn activate_ribbon(&mut self, action: RibbonAction, index: usize, qh: &QueueHandle<Self>) {
        match action {
            RibbonAction::Workspace(workspace) => {
                let output = Some(self.output_index(&self.ribbons[index].output));
                self.queue_command(ShellCommand::SwitchWorkspace {
                    index: workspace,
                    output,
                });
            }
            RibbonAction::Search => {
                let output = self.ribbons[index].output.clone();
                if let Err(err) = self.toggle_launcher_on(OverlayMode::Apps, Some(output), qh) {
                    eprintln!("overlay toggle failed: {err:?}");
                }
            }
            RibbonAction::Overview => {
                let output = Some(self.output_index(&self.ribbons[index].output));
                self.queue_command(ShellCommand::ToggleOverview { output });
            }
            RibbonAction::Ai => {
                if let Err(err) = self.open_drawer(chrome::DrawerTab::Ai, qh) {
                    eprintln!("drawer open failed: {err:?}");
                }
            }
            RibbonAction::Clock => {
                // The design sends the clock to the calendar popover, not to a
                // drawer page: `.cal` is its own 324 px surface under the
                // clock.
                if self
                    .calendar
                    .as_ref()
                    .is_some_and(|calendar| !calendar.closing)
                {
                    self.close_calendar();
                } else if let Err(err) = self.open_calendar(qh) {
                    eprintln!("calendar open failed: {err:?}");
                }
            }
            RibbonAction::Wifi | RibbonAction::Volume | RibbonAction::Battery => {
                if let Err(err) = self.open_drawer(chrome::DrawerTab::Quick, qh) {
                    eprintln!("drawer open failed: {err:?}");
                }
            }
            RibbonAction::Notifications => {
                if let Err(err) = self.open_drawer(chrome::DrawerTab::Notifications, qh) {
                    eprintln!("drawer open failed: {err:?}");
                }
            }
            RibbonAction::Avatar => {
                let output = self.ribbons[index].output.clone();
                if let Err(err) = self.open_session_menu(&output, qh) {
                    eprintln!("session menu failed: {err:?}");
                }
            }
        }
    }

    // --- clipboard popover --------------------------------------------------

    /// Open the clipboard history, or close it when it is already open.
    ///
    /// The design says a popover closes the other popups: the launcher, the
    /// drawer and the calendar all occupy the centre of the screen.
    fn toggle_clipboard(&mut self, qh: &QueueHandle<Self>) -> Result<()> {
        if self.clip_locked {
            return Ok(());
        }
        if self
            .clip_popover
            .as_ref()
            .is_some_and(|popover| !popover.closing)
        {
            self.close_clipboard();
            return Ok(());
        }
        self.close_launcher();
        self.close_drawer();
        self.close_session_menu();
        if self.calendar.is_some() {
            self.close_calendar();
        }
        self.clipboard.prune(aurora_clipboard::now());
        if self.clip_status != Some(TextKey::ClipboardCopying) {
            self.clip_status = self
                .clip_restore
                .is_none()
                .then_some(TextKey::ClipboardUnavailable);
        }
        if let Some(existing) = self.clip_popover.as_mut() {
            existing.closing = false;
            existing.appear.set_target(1.0);
            existing
                .surface
                .set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            return self.draw_clipboard();
        }
        let surface = self.compositor_state.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("aurora-clipboard"),
            None,
        );
        // The layer spans the output so clicks outside the centered `.clip`
        // dismiss it without reaching the underlying application.
        layer.set_anchor(Anchor::LEFT | Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM);
        layer.set_size(0, 0);
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.set_input_region(None);
        layer.commit();
        let pool_size = (self.screen_size.0 as usize * self.screen_size.1 as usize * 4).max(1);
        let pool = SlotPool::new(pool_size, &self.shm).context("creating clipboard pool")?;
        let mut appear = Spring::new(SpringConfig::SNAPPY, 0.0);
        appear.set_target(1.0);
        if self.settings.reduce_motion {
            appear.snap_to(1.0);
        }
        self.clip_popover = Some(ClipPopover {
            feedback: aurora_ui::Feedback::default(),
            acrylic: self.create_acrylic(
                layer.wl_surface(),
                qh,
                0.0,
                0.0,
                self.screen_size.0.into(),
                self.screen_size.1.into(),
                0.0,
            ),
            surface: layer,
            pool,
            width: self.screen_size.0,
            height: self.screen_size.1,
            rows: Vec::new(),
            clear: Region::new(0, 0, 0, 0),
            enable: Region::new(0, 0, 0, 0),
            disable: Region::new(0, 0, 0, 0),
            card: Region::new(0, 0, 0, 0),
            first: 0,
            visible: CLIP_VISIBLE,
            focus: None,
            hover: None,
            appear,
            closing: false,
            configured: false,
        });
        eprintln!("clipboard open entries={}", self.clipboard.len());
        Ok(())
    }

    fn close_clipboard(&mut self) {
        let reduce_motion = self.settings.reduce_motion;
        if let Some(popover) = self.clip_popover.as_mut() {
            if popover.closing {
                return;
            }
            popover.closing = true;
            popover.appear.set_target(0.0);
            if reduce_motion {
                popover.appear.snap_to(0.0);
            } else {
                popover
                    .surface
                    .set_keyboard_interactivity(KeyboardInteractivity::None);
                popover.surface.commit();
            }
        }
        if reduce_motion {
            self.clip_popover = None;
            eprintln!("clipboard closed");
        }
    }

    fn clipboard_animating(&self) -> bool {
        self.clip_popover
            .as_ref()
            .is_some_and(|popover| !popover.appear.is_settled())
    }

    fn tick_clipboard(&mut self, dt: f32) {
        let Some(popover) = self.clip_popover.as_mut() else {
            return;
        };
        popover.appear.step(dt);
        if popover.closing && popover.appear.is_settled() {
            self.clip_popover = None;
            eprintln!("clipboard closed");
        }
    }

    fn use_clipboard_entry(&mut self, index: usize) {
        if !self.settings.clipboard_history
            || self.clip_locked
            || self.clip_status == Some(TextKey::ClipboardCopying)
        {
            return;
        }
        let Some(entry) = self.clipboard.get(index) else {
            return;
        };
        let sent = self.clip_restore.as_ref().is_some_and(|restore| {
            restore
                .send(clipboard_watch::Command::Restore(entry.content().into()))
                .is_ok()
        });
        self.clip_status = Some(if sent {
            TextKey::ClipboardCopying
        } else {
            TextKey::ClipboardUnavailable
        });
        if let Err(err) = self.draw_clipboard() {
            eprintln!("clipboard draw failed: {err:?}");
        }
    }

    fn clipboard_event(&mut self, event: clipboard_watch::Event, qh: &QueueHandle<Self>) {
        match event {
            clipboard_watch::Event::Selection {
                content,
                generation,
            } => {
                if generation == self.clip_generation
                    && self.settings.clipboard_history
                    && !self.clip_locked
                    && self
                        .clipboard
                        .push_content(content, aurora_clipboard::now())
                {
                    let _ = self.clipboard.save();
                }
            }
            clipboard_watch::Event::Restored {
                content,
                applied: true,
            } => {
                self.clip_status = None;
                if self.settings.clipboard_history && !self.clip_locked {
                    self.clipboard
                        .push_content((*content).clone(), aurora_clipboard::now());
                    let _ = self.clipboard.save();
                }
                if self
                    .clip_popover
                    .as_ref()
                    .is_some_and(|panel| !panel.closing)
                {
                    self.close_clipboard();
                    self.show_notification(
                        i18n::t(TextKey::ClipboardCopied).to_owned(),
                        String::new(),
                        qh,
                    );
                }
                eprintln!("clipboard selection restored");
            }
            clipboard_watch::Event::Restored { applied: false, .. } => {
                self.clip_status = Some(TextKey::ClipboardCopyFailed);
            }
            clipboard_watch::Event::Unavailable => {
                self.clip_restore = None;
                self.clip_status = Some(TextKey::ClipboardUnavailable);
            }
        }
        if let Err(err) = self.draw_clipboard() {
            eprintln!("clipboard draw failed: {err:?}");
        }
    }

    fn update_clipboard_capture(&mut self) {
        // A delivery already queued when the history was cleared or the
        // screen locked belongs to the previous capture interval.
        self.clip_generation = self.clip_generation.wrapping_add(1);
        if let Some(sender) = &self.clip_restore {
            let _ = sender.send(clipboard_watch::Command::Capture {
                enabled: self.settings.clipboard_history && !self.clip_locked,
                generation: self.clip_generation,
            });
        }
    }

    fn clipboard_action(&mut self, action: ClipAction) {
        if self.clip_status == Some(TextKey::ClipboardCopying) {
            return;
        }
        match action {
            ClipAction::Entry(index) => {
                self.use_clipboard_entry(index);
                return;
            }
            ClipAction::Enable | ClipAction::Disable => {
                let enabled = action == ClipAction::Enable;
                if enabled && self.clip_restore.is_none() {
                    return;
                }
                if let Err(err) = Settings::set_clipboard_history(enabled) {
                    eprintln!("could not save clipboard history setting: {err}");
                    return;
                }
                self.settings.clipboard_history = enabled;
                self.clipboard.clear();
            }
            ClipAction::Clear => self.clipboard.clear(),
        }
        self.update_clipboard_capture();
        if let Err(err) = self.clipboard.save() {
            eprintln!("could not save clipboard history: {err}");
        }
        if let Some(panel) = self.clip_popover.as_mut() {
            panel.first = 0;
            panel.focus = None;
            panel.hover = None;
        }
        let _ = self.draw_clipboard();
    }

    fn move_clipboard_focus(&mut self, direction: isize) {
        if self.clip_status == Some(TextKey::ClipboardCopying) {
            return;
        }
        let Some(panel) = self.clip_popover.as_mut() else {
            return;
        };
        let mut actions = Vec::new();
        if self.settings.clipboard_history {
            actions.push(ClipAction::Disable);
            if !self.clipboard.is_empty() {
                actions.push(ClipAction::Clear);
            }
            if self.clip_restore.is_some() {
                actions.extend((0..self.clipboard.len()).map(ClipAction::Entry));
            }
        } else if self.clip_restore.is_some() {
            actions.push(ClipAction::Enable);
        }
        if actions.is_empty() {
            return;
        }
        let current = actions
            .iter()
            .position(|action| Some(*action) == panel.focus);
        let next = current.map_or(if direction > 0 { 0 } else { actions.len() - 1 }, |index| {
            (index as isize + direction).rem_euclid(actions.len() as isize) as usize
        });
        panel.focus = Some(actions[next]);
        let _ = self.draw_clipboard();
    }

    /// Paint the clipboard popover.
    fn draw_clipboard(&mut self) -> Result<()> {
        let palette = self.palette();
        let Some(popover) = self.clip_popover.as_ref() else {
            return Ok(());
        };
        if !popover.configured {
            return Ok(());
        }
        let width = popover.width.max(1) as i32;
        let height = popover.height.max(1) as i32;
        let appear = popover.appear.position().clamp(0.0, 1.0);
        if let Some(acrylic) = &popover.acrylic {
            acrylic.set_region(0.0, 0.0, width.into(), height.into());
            acrylic.set_tint(0.0, 0.0, 0.0, 0.0);
            acrylic.set_opacity(f64::from(appear));
            acrylic.set_enabled(i32::from(!self.settings.opaque_panels()));
        }
        let scale = self.settings.text_size.factor();
        let scaled = |value| (value as f32 * scale).round() as i32;
        let style = |font, line| TextStyle::new(font * scale, line * scale, "Inter");
        let large = scale > 1.0;
        let focus_color = if self.settings.high_contrast {
            let [r, g, b, a] = aurora_common::theme::Theme::from(&self.settings).focus;
            TextColor::rgba(r, g, b, a)
        } else {
            palette.accent
        };
        let focus = popover.focus;
        let hover = popover.hover;
        let recording = self.settings.clipboard_history;
        let copying = self.clip_status == Some(TextKey::ClipboardCopying);
        let available = self.clip_restore.is_some();
        let card_w =
            ((CLIP_W.min((width - 32).max(1)) as f32) * (0.98 + 0.02 * appear)).round() as i32;
        let inset = scaled(CLIP_PAD) + 1;
        let inner = (card_w - 2 * inset).max(1);
        let heading_x = 26 + scaled(9);
        let title_style = style(12.0, 17.0).weight(WEIGHT_TITLE);
        let caption_style = style(8.5, 12.0);
        let note_style = style(9.0, 13.0);
        let action_gap = scaled(2);
        let action_pad = scaled(7);
        let action_h = scaled(20);
        let buttons = [
            (
                ClipAction::Clear,
                TextKey::ClipboardClear,
                recording && !copying && !self.clipboard.is_empty(),
            ),
            (
                ClipAction::Disable,
                TextKey::ClipboardDisable,
                recording && !copying,
            ),
        ]
        .map(|(action, key, enabled)| {
            let label = i18n::t(key);
            let width =
                self.text.measure_styled(label, caption_style).ceil() as i32 + 2 * action_pad;
            (action, label, enabled, width)
        });
        let actions_width = buttons[0].3 + buttons[1].3 + action_gap;
        let stacked = large && inner - heading_x - scaled(9) - actions_width < scaled(112);
        let heading_w = if !large {
            255
        } else {
            (inner
                - heading_x
                - if stacked {
                    0
                } else {
                    actions_width + scaled(9)
                })
            .max(1)
        };
        let title = i18n::t(TextKey::ClipboardTitle);
        let note = i18n::t(TextKey::ClipboardNote);
        let title_h = self
            .text
            .measure_wrapped_styled(title, title_style, heading_w as f32);
        let caption_h = self
            .text
            .measure_wrapped_styled(note, caption_style, heading_w as f32);
        let heading_content = (title_h + 1 + caption_h).max(26);
        let heading_h = if large {
            heading_content + scaled(10) + if stacked { scaled(9) + action_h } else { 0 }
        } else {
            CLIP_HEAD
        };
        let actions_y = if stacked {
            heading_content + scaled(9)
        } else {
            (heading_content - action_h) / 2
        };
        let privacy = i18n::t(TextKey::ClipboardPrivacy);
        let privacy_w = (inner - 17).max(1);
        let privacy_h = self
            .text
            .measure_wrapped_styled(privacy, note_style, privacy_w as f32);
        let status_w = (inner - 2 * scaled(8)).max(1);
        let status_h = self.clip_status.map_or(0, |status| {
            let text_h =
                self.text
                    .measure_wrapped_styled(i18n::t(status), note_style, status_w as f32);
            text_h + scaled(12) + 2
        });
        let foot_h = CLIP_FOOT - 13 + privacy_h + if status_h > 0 { status_h + 8 } else { 0 };
        let empty = i18n::t(if recording {
            TextKey::ClipboardEmpty
        } else {
            TextKey::ClipboardOff
        });
        let empty_style = style(10.0, 15.0);
        let empty_h = self.text.measure_wrapped_styled(
            empty,
            empty_style,
            (inner - 2 * scaled(8)).max(1) as f32,
        );
        let row_h = scaled(CLIP_ROW);
        // Keep complete rows between the heading and the privacy note on short outputs.
        let available_rows =
            ((height - 32 - 2 * inset - heading_h - foot_h) / row_h).max(1) as usize;
        let visible = available_rows.min(CLIP_VISIBLE);
        let body_h = if !recording {
            if large { empty_h + scaled(59) } else { 74 }
        } else if self.clipboard.is_empty() {
            scaled(64)
        } else {
            self.clipboard.len().min(visible) as i32 * row_h
        };
        let card_h = 2 * inset + heading_h + body_h + foot_h;
        let last_first = self.clipboard.len().saturating_sub(visible);
        let mut first = popover.first.min(last_first);
        if let Some(ClipAction::Entry(index)) = focus {
            first = first
                .clamp(index.saturating_sub(visible - 1), index)
                .min(last_first);
        }
        let mut canvas = Canvas::new_transparent(width, height);

        // `prototype.html` .scrim uses the desktop theme's wash.
        let (r, g, b, alpha) = if self.settings.dark {
            (2, 5, 6, 133.0)
        } else {
            (232, 240, 236, 153.0)
        };
        canvas.fill_rect(0, 0, width, height, TextColor::rgba(r, g, b, alpha as u8));

        // The card, centred and scaled 0.98 -> 1 as it opens.
        let x = (width - card_w) / 2;
        let y = (height - card_h) / 2;
        dump_region("clipboard.card", Region::new(x, y, card_w, card_h));
        // A wide, soft shadow under the card.
        for (index, alpha) in [(3_i32, 24u8), (2, 40), (1, 60)] {
            canvas.fill_rounded_rect(
                (x - index) as f32,
                (y + index * 3) as f32,
                (card_w + index * 2) as f32,
                (card_h + index) as f32,
                CLIP_RADIUS + index as f32,
                TextColor::rgba(0x00, 0x00, 0x00, alpha),
            );
        }
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            card_w as f32,
            card_h as f32,
            CLIP_RADIUS,
            palette.launcher_bg,
        );
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            card_w as f32,
            card_h as f32,
            CLIP_RADIUS,
            palette.glass_border,
        );

        let head_top = y + inset;
        dump_region(
            "clipboard.heading",
            Region::new(x + inset + heading_x, head_top, heading_w, heading_content),
        );
        let orb = Region::new(x + inset, head_top + (heading_content - 26) / 2, 26, 26);
        paint_album_placeholder(&mut canvas, orb, 8.0);
        self.paint_system_icon(
            &mut canvas,
            "clipboard",
            Region::new(orb.x as i32 + 6, orb.y as i32 + 6, 14, 14),
            TextColor::rgba(255, 255, 255, 255),
        );
        self.text.draw_styled(
            &mut canvas,
            title,
            x + inset + heading_x,
            head_top,
            heading_w as f32,
            title_style,
            palette.text,
        );
        self.text.draw_styled(
            &mut canvas,
            note,
            x + inset + heading_x,
            head_top + title_h + 1,
            heading_w as f32,
            caption_style,
            palette.tertiary,
        );
        let mut right = x + card_w - inset;
        let mut clear = Region::new(0, 0, 0, 0);
        let mut disable = clear;
        let mut enable = clear;
        for ((action, label, enabled, button_width), hit) in
            buttons.into_iter().zip([&mut clear, &mut disable])
        {
            let button_width = button_width.min(inner / 2);
            right -= button_width;
            let top = head_top + actions_y;
            let region = Region::new(right, top, button_width, action_h);
            if action == ClipAction::Disable {
                dump_region("clipboard.actions", region);
            }
            if enabled {
                *hit = region;
                paint_control_highlight(
                    &mut canvas,
                    region,
                    5.0,
                    hover == Some(action),
                    focus == Some(action),
                    focus_color,
                    &palette,
                );
            }
            let bitmap = self.text.rasterize_styled(
                label,
                caption_style,
                if enabled {
                    palette.tertiary
                } else {
                    clip_disabled(palette.tertiary)
                }
                .as_rgba(),
                (button_width - 2 * action_pad).max(1) as f32 + 1.0,
            );
            canvas.blend_bitmap(&bitmap, right + action_pad, top + scaled(4));
            right -= action_gap;
        }

        // Rows.
        let list_top = head_top + heading_h;
        let now = aurora_clipboard::now();
        let mut rows = Vec::new();
        if !recording || self.clipboard.is_empty() {
            let text_w = self.text.measure_styled(empty, empty_style).ceil() as i32;
            let left = ((inner - text_w) / 2).max(scaled(8));
            self.text.draw_styled(
                &mut canvas,
                empty,
                x + inset + left,
                list_top
                    + if recording {
                        (body_h - empty_h) / 2
                    } else {
                        scaled(10)
                    },
                (inner - left - scaled(8)).max(1) as f32,
                empty_style,
                palette.secondary,
            );
        }
        if !recording {
            let label = i18n::t(TextKey::ClipboardEnable);
            let style = style(10.5, 15.0).weight(WEIGHT_LABEL);
            let text_w = self.text.measure_styled(label, style).ceil() as i32;
            let button_w = (text_w + 2 * scaled(10)).min(inner);
            let left = x + (card_w - button_w) / 2;
            let top = list_top + empty_h + scaled(19);
            let button_h = scaled(30);
            let region = Region::new(left, top, button_w, button_h);
            canvas.fill_rounded_rect(
                left as f32,
                top as f32,
                button_w as f32,
                button_h as f32,
                7.0,
                if available {
                    palette.accent
                } else {
                    palette.button_dim
                },
            );
            if available {
                enable = region;
                if focus == Some(ClipAction::Enable) {
                    for offset in [3, 4] {
                        canvas.stroke_rounded_rect(
                            (left - offset) as f32,
                            (top - offset) as f32,
                            (button_w + 2 * offset) as f32,
                            (button_h + 2 * offset) as f32,
                            (7 + offset) as f32,
                            focus_color,
                        );
                    }
                }
            }
            self.text.draw_styled(
                &mut canvas,
                label,
                left + scaled(10),
                top + scaled(7),
                (button_w - 2 * scaled(10)).max(1) as f32 + 1.0,
                style,
                if available {
                    palette.on_accent
                } else {
                    palette.tertiary
                },
            );
        }
        let row_icons = ["clipboard", "browser", "folder", "terminal", "image"]
            .map(|name| self.status_icon(name, 15));
        for (index, entry) in self
            .clipboard
            .entries()
            .iter()
            .skip(first)
            .take(if recording { visible } else { 0 })
            .enumerate()
        {
            let row = Region::new(x + inset, list_top + index as i32 * row_h, inner, row_h);
            dump_region("clipboard.row", row);
            rows.push(row);
            let action = ClipAction::Entry(index + first);
            let interactive = available && !copying;
            paint_control_highlight(
                &mut canvas,
                row,
                8.0,
                interactive && hover == Some(action),
                interactive && focus == Some(action),
                focus_color,
                &palette,
            );
            let kind = entry.kind();
            let icon = match kind {
                aurora_clipboard::Kind::Text => &row_icons[0],
                aurora_clipboard::Kind::Link => &row_icons[1],
                aurora_clipboard::Kind::Path => &row_icons[2],
                aurora_clipboard::Kind::Command => &row_icons[3],
                aurora_clipboard::Kind::Image => &row_icons[4],
            };
            let icon_color = if interactive {
                palette.secondary
            } else {
                clip_disabled(palette.secondary)
            };
            if let Some(image) = icon {
                paint_tinted_icon(
                    &mut canvas,
                    image,
                    Region::new(
                        row.x as i32 + scaled(8) + 5,
                        row.y as i32 + (row_h - 15) / 2,
                        15,
                        15,
                    ),
                    icon_color,
                );
            }
            let text_x = scaled(8) + 26 + scaled(9);
            let text_y = (row_h - scaled(28)) / 2;
            let text_w = (inner - text_x - scaled(17)).clamp(1, 330) as f32;
            let bitmap = self.text.rasterize_styled(
                &entry.preview(),
                style(10.0, 14.0).weight(WEIGHT_LABEL),
                if interactive {
                    palette.text
                } else {
                    clip_disabled(palette.text)
                }
                .as_rgba(),
                text_w,
            );
            canvas.blend_bitmap(&bitmap, row.x as i32 + text_x, row.y as i32 + text_y);
            let bitmap = self.text.rasterize_styled(
                &format!(
                    "{} · {}",
                    clip_kind_label(kind),
                    i18n::relative_time(now.saturating_sub(entry.at))
                ),
                caption_style,
                palette.tertiary.as_rgba(),
                text_w,
            );
            canvas.blend_bitmap(
                &bitmap,
                row.x as i32 + text_x,
                row.y as i32 + text_y + scaled(16),
            );
            let hint = if index + first < CLIP_VISIBLE {
                (index + first + 1).to_string()
            } else {
                String::new()
            };
            let hint_style = TextStyle::new(7.5 * scale, 11.0 * scale, "JetBrains Mono");
            let hint_w = self.text.measure_styled(&hint, hint_style).ceil() as i32;
            self.text.draw_styled(
                &mut canvas,
                &hint,
                row.x as i32 + row.width as i32 - hint_w - 12,
                row.y as i32 + (row_h - scaled(11)) / 2,
                (hint_w + 4) as f32,
                hint_style,
                palette.tertiary,
            );
        }

        // Footer note, as the design's shield line.
        let foot_y = y + card_h - inset - privacy_h;
        if let Some(status) = self.clip_status {
            let status_y = foot_y - status_h - 8;
            canvas.fill_rounded_rect(
                (x + inset) as f32,
                status_y as f32,
                inner as f32,
                status_h as f32,
                6.0,
                palette.button_dim,
            );
            self.text.draw_styled(
                &mut canvas,
                i18n::t(status),
                x + inset + scaled(8),
                status_y + scaled(6),
                status_w as f32,
                note_style,
                if status == TextKey::ClipboardCopying {
                    palette.secondary
                } else {
                    palette.danger
                },
            );
        }
        self.paint_system_icon(
            &mut canvas,
            "shield",
            Region::new(x + inset, foot_y + 1, 11, 11),
            palette.accent,
        );
        self.text.draw_styled(
            &mut canvas,
            privacy,
            x + inset + 17,
            foot_y,
            privacy_w as f32,
            note_style,
            palette.tertiary,
        );
        if let Some(action) = focus
            && std::env::var_os("AURORA_LAYOUT_DUMP").is_some()
        {
            let region = match action {
                ClipAction::Entry(index) => index
                    .checked_sub(first)
                    .and_then(|index| rows.get(index).copied()),
                ClipAction::Enable => Some(enable),
                ClipAction::Disable => Some(disable),
                ClipAction::Clear => Some(clear),
            };
            if let Some(region) = region {
                dump_region(&format!("clipboard.focus.{action:?}"), region);
            }
        }

        if let Some(popover) = self.clip_popover.as_mut() {
            popover.rows = if available && !copying {
                rows
            } else {
                Vec::new()
            };
            popover.clear = clear;
            popover.enable = enable;
            popover.disable = disable;
            popover.first = first;
            popover.visible = visible;
            popover.card = Region::new(x, y, card_w, card_h);
        }

        let stride = width * 4;
        let Some(popover) = self.clip_popover.as_mut() else {
            return Ok(());
        };
        popover.feedback.paint(
            &mut canvas,
            &aurora_common::theme::Theme::from(&self.settings),
            popover
                .rows
                .iter()
                .copied()
                .chain([popover.clear, popover.enable, popover.disable])
                .map(|r| r.custom()),
        );
        let pixels = canvas.into_pixels();
        let (buffer, shm_canvas) = popover
            .pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .context("creating clipboard buffer")?;
        let dst = shm_canvas.as_chunks_mut::<4>().0;
        let src = pixels.as_chunks::<4>().0;
        for (dst, src) in dst.iter_mut().zip(src.iter()) {
            let alpha = (f32::from(src[3]) * appear).round() as u32;
            dst[0] = (src[2] as u32 * alpha / 255) as u8;
            dst[1] = (src[1] as u32 * alpha / 255) as u8;
            dst[2] = (src[0] as u32 * alpha / 255) as u8;
            dst[3] = src[3];
        }
        popover
            .surface
            .wl_surface()
            .damage_buffer(0, 0, width, height);
        buffer
            .attach_to(popover.surface.wl_surface())
            .context("attaching clipboard buffer")?;
        popover.surface.commit();
        // A scene test may stop the shell mid-draw. The footer marks the end
        // of this layout dump once its buffer has been committed.
        dump_region(
            "clipboard.footer",
            Region::new(x + inset, foot_y, inner, privacy_h),
        );
        Ok(())
    }

    // --- calendar flyout ---------------------------------------------------

    /// Open the calendar under the ribbon's clock.
    ///
    /// The design says "opening the calendar closes the other popups", so this
    /// closes the launcher and the drawer: a 324 px popover under a full-height
    /// drawer would be painting on a surface it cannot reach.
    fn open_calendar(&mut self, qh: &QueueHandle<Self>) -> Result<()> {
        if self.clip_locked || self.showing_app_crash() {
            return Ok(());
        }
        self.close_app_menu();
        self.close_session_menu();
        self.close_launcher();
        self.close_clipboard();
        if self.drawer.is_some() {
            self.close_drawer();
        }
        if let Some(existing) = self.calendar.as_mut() {
            existing.closing = false;
            existing.appear.set_target(1.0);
            existing
                .surface
                .set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            return self.draw_calendar();
        }
        let now = chrono::Local::now();
        let (year, month, today) = (now.year(), now.month(), now.day());
        // A 12 px ring for the design's `--shadow-panel`.
        let shadow = CALENDAR_SHADOW;
        let surface_height = 1 + shadow * 2;
        let screen_w = self.screen_size.0 as i32;
        let (x, top) = calendar::panel_origin(screen_w);

        let surface = self.compositor_state.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("aurora-calendar"),
            None,
        );
        layer.set_anchor(Anchor::TOP | Anchor::RIGHT);
        layer.set_size((calendar::WIDTH + shadow * 2) as u32, surface_height as u32);
        // The margin is measured from the output's right edge, while the panel
        // origin is computed from the left: convert once here rather than
        // keeping two spellings of the same position.
        let right_margin = (screen_w - x - calendar::WIDTH - shadow).max(8);
        layer.set_margin((top - shadow).max(0), right_margin, 0, 0);
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.commit();

        let pool_size = ((calendar::WIDTH + shadow * 2) * surface_height * 4) as usize;
        let pool = SlotPool::new(pool_size, &self.shm).context("creating the calendar pool")?;
        let mut appear = Spring::new(SpringConfig::SNAPPY, 0.0);
        appear.set_target(1.0);
        if self.settings.reduce_motion {
            appear.snap_to(1.0);
        }
        self.calendar = Some(CalendarFlyout {
            feedback: aurora_ui::Feedback::default(),
            surface: layer,
            pool,
            width: (calendar::WIDTH + shadow * 2) as u32,
            height: surface_height as u32,
            year,
            month,
            selected: today,
            days: Vec::new(),
            previous: Region::new(0, 0, 0, 0),
            next: Region::new(0, 0, 0, 0),
            open_app: Region::new(0, 0, 0, 0),
            events: Region::new(0, 0, 0, 0),
            event_scroll: 0,
            event_scroll_max: 0,
            focus: None,
            appear,
            closing: false,
            configured: false,
        });
        eprintln!("calendar open {year}-{month:02} today={today}");
        Ok(())
    }

    fn activate_calendar(&mut self, control: CalendarControl, keyboard: bool) {
        if control == CalendarControl::Open {
            self.close_calendar();
            self.launch_app_id(aurora_common::calendar::APP_ID);
            return;
        }
        let Some(panel) = self.calendar.as_mut().filter(|panel| !panel.closing) else {
            return;
        };
        panel.focus = keyboard.then_some(control);
        match control {
            CalendarControl::Previous | CalendarControl::Next => {
                let delta = if control == CalendarControl::Previous {
                    -1
                } else {
                    1
                };
                let (year, month) = calendar::step(panel.year, panel.month, delta);
                let today = chrono::Local::now().date_naive();
                let day = if (year, month) == (today.year(), today.month()) {
                    today.day()
                } else {
                    1
                };
                Self::select_calendar_date(panel, year, month, day);
            }
            CalendarControl::Day(day) => {
                Self::select_calendar_date(panel, panel.year, panel.month, day)
            }
            CalendarControl::Events | CalendarControl::Open => {}
        }
        if let Err(err) = self.draw_calendar() {
            eprintln!("calendar draw failed: {err:?}");
        }
    }

    fn select_calendar_date(panel: &mut CalendarFlyout, year: i32, month: u32, day: u32) {
        if (panel.year, panel.month) != (year, month) {
            eprintln!("calendar month {year}-{month:02}");
        }
        eprintln!("calendar selected day {day}");
        panel.year = year;
        panel.month = month;
        panel.selected = day;
        panel.event_scroll = 0;
    }

    fn scroll_calendar_events(&mut self, delta: i32) {
        if let Some(panel) = self.calendar.as_mut() {
            panel.event_scroll = panel
                .event_scroll
                .saturating_add(delta)
                .clamp(0, panel.event_scroll_max);
        }
        if let Err(err) = self.draw_calendar() {
            eprintln!("calendar draw failed: {err:?}");
        }
    }

    fn calendar_key(&mut self, key: Keysym) {
        let Some(panel) = self.calendar.as_ref().filter(|panel| !panel.closing) else {
            return;
        };
        let focus = panel.focus;
        match key {
            Keysym::Escape => self.close_calendar(),
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                if let Some(control) = focus {
                    self.activate_calendar(control, true);
                }
            }
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                let reverse = self.modifiers.shift || key == Keysym::ISO_Left_Tab;
                let controls = [
                    CalendarControl::Previous,
                    CalendarControl::Next,
                    CalendarControl::Day(panel.selected),
                    CalendarControl::Events,
                    CalendarControl::Open,
                ];
                let controls: Vec<_> = controls
                    .into_iter()
                    .filter(|control| {
                        *control != CalendarControl::Events || panel.event_scroll_max > 0
                    })
                    .collect();
                let index =
                    focus.and_then(|control| controls.iter().position(|item| *item == control));
                let len = controls.len();
                let next = match (index, reverse) {
                    (Some(index), true) => (index + len - 1) % len,
                    (Some(index), false) => (index + 1) % len,
                    (None, true) => len - 1,
                    (None, false) => 0,
                };
                if let Some(panel) = self.calendar.as_mut() {
                    panel.focus = Some(controls[next]);
                }
                if let Err(err) = self.draw_calendar() {
                    eprintln!("calendar draw failed: {err:?}");
                }
            }
            _ if focus == Some(CalendarControl::Events) => {
                let delta = match key {
                    Keysym::Up => -24,
                    Keysym::Down => 24,
                    Keysym::Page_Up => -(panel.events.height as i32),
                    Keysym::Page_Down => panel.events.height as i32,
                    Keysym::Home => -panel.event_scroll_max,
                    Keysym::End => panel.event_scroll_max,
                    _ => return,
                };
                self.scroll_calendar_events(delta);
            }
            _ if matches!(focus, Some(CalendarControl::Day(_))) => {
                let delta = match key {
                    Keysym::Left => -1,
                    Keysym::Right => 1,
                    Keysym::Up => -7,
                    Keysym::Down => 7,
                    _ => return,
                };
                if let Some(date) =
                    chrono::NaiveDate::from_ymd_opt(panel.year, panel.month, panel.selected)
                        .and_then(|date| date.checked_add_signed(chrono::TimeDelta::days(delta)))
                    && let Some(panel) = self.calendar.as_mut()
                {
                    Self::select_calendar_date(panel, date.year(), date.month(), date.day());
                    panel.focus = Some(CalendarControl::Day(date.day()));
                    if let Err(err) = self.draw_calendar() {
                        eprintln!("calendar draw failed: {err:?}");
                    }
                }
            }
            _ => {}
        }
    }

    fn close_calendar(&mut self) {
        let Some(calendar) = self.calendar.as_mut().filter(|panel| !panel.closing) else {
            return;
        };
        if self.settings.reduce_motion {
            self.calendar = None;
            eprintln!("calendar closed");
            return;
        }
        calendar.closing = true;
        calendar.appear.set_target(0.0);
        // A closing frame must not take focus back from the next overlay.
        calendar
            .surface
            .set_keyboard_interactivity(KeyboardInteractivity::None);
        calendar.surface.commit();
    }

    /// Step the flyout's spring and drop it once a close has finished.
    fn tick_calendar(&mut self, dt: f32) {
        let Some(calendar) = self.calendar.as_mut() else {
            return;
        };
        calendar.appear.step(dt);
        if calendar.closing && calendar.appear.is_settled() {
            self.calendar = None;
            eprintln!("calendar closed");
        }
    }

    /// Whether the flyout's open or close animation is still running.
    fn calendar_animating(&self) -> bool {
        self.calendar
            .as_ref()
            .is_some_and(|calendar| !calendar.appear.is_settled())
    }

    // --- smart centre -----------------------------------------------------

    /// Open the drawer on `tab`, closing the launcher and any other overlay.
    ///
    /// The design says "opening the drawer closes the other popups"; the
    /// launcher and the drawer are both full-screen overlays and cannot share
    /// the screen, so opening one closes the other.
    fn open_drawer(&mut self, tab: chrome::DrawerTab, qh: &QueueHandle<Self>) -> Result<()> {
        self.close_app_menu();
        self.close_launcher();
        self.close_calendar();
        // The design says "opening the drawer closes the other popups". The
        // stack is the one that matters: it floats over the right-hand side,
        // exactly where the drawer goes, so leaving it up would paint
        // notifications on top of their own list.
        if !self.toasts.is_empty() {
            self.clear_toasts();
            eprintln!("notifications hidden for the drawer");
        }
        if let Some(drawer) = self.drawer.as_mut() {
            // Already open: switch tabs rather than rebuilding the surface,
            // so the slide-in does not replay.
            if drawer.tab != tab || drawer.closing {
                drawer.scrollable = DrawerScroll::default();
                drawer.pointer = None;
                drawer.focus = (tab == chrome::DrawerTab::Ai).then_some(DrawerAction::AiFocus);
            }
            drawer.tab = tab;
            drawer.closing = false;
            drawer.appear.set_target(1.0);
            drawer
                .surface
                .set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            if let Some(veil) = self.veil.as_mut() {
                veil.closing = false;
                veil.appear.set_target(1.0);
            }
            if tab == chrome::DrawerTab::Ai {
                self.ai.history_requested = false;
                self.request_ai_history();
            }
            return self.draw_drawer();
        }

        let (width, height) = self.drawer_size();
        let veil_surface = self.compositor_state.create_surface(qh);
        let veil_layer = self.layer_shell.create_layer_surface(
            qh,
            veil_surface,
            Layer::Overlay,
            Some("aurora-veil"),
            None,
        );
        // Anchored on all four sides, so the compositor assigns the whole
        // output: layer-shell requires a 0x0 requested size in that case, and
        // asking for the output size here is a protocol error that kills the
        // connection.
        veil_layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        veil_layer.set_size(0, 0);
        veil_layer.set_exclusive_zone(0);
        veil_layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        veil_layer.commit();
        let veil_pool = SlotPool::new((width as usize * height as usize * 4).max(1), &self.shm)
            .context("creating the veil pool")?;
        self.veil = Some(Veil {
            surface: veil_layer,
            pool: veil_pool,
            width,
            height,
            appear: Spring::new(SpringConfig::SNAPPY, 0.0),
            closing: false,
            configured: false,
        });
        if let Some(veil) = self.veil.as_mut() {
            veil.appear.set_target(1.0);
            if self.settings.reduce_motion {
                veil.appear.snap_to(1.0);
            }
        }

        let surface = self.compositor_state.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("aurora-smart-centre"),
            None,
        );
        // Anchored TOP|RIGHT|BOTTOM with height 0 asks the compositor to fill
        // the vertical space, which is what "full height" means for a layer
        // surface. A zero height is legal only when both vertical edges are
        // anchored; without `set_anchor` the compositor drops the connection
        // with "height 0 requested without setting top and bottom anchors".
        layer.set_anchor(Anchor::TOP | Anchor::RIGHT | Anchor::BOTTOM);
        layer.set_size(chrome::DRAWER_W as u32, 0);
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.commit();
        let pool = SlotPool::new(
            (chrome::DRAWER_W as usize * height as usize * 4).max(1),
            &self.shm,
        )
        .context("creating the drawer pool")?;
        let acrylic = self.create_acrylic(
            layer.wl_surface(),
            qh,
            0.0,
            0.0,
            chrome::DRAWER_W as f64,
            height as f64,
            0.0,
        );
        let mut appear = Spring::new(SpringConfig::SNAPPY, 0.0);
        appear.set_target(1.0);
        if self.settings.reduce_motion {
            appear.snap_to(1.0);
        }
        self.drawer = Some(SmartCentre {
            feedback: aurora_ui::Feedback::default(),
            surface: layer,
            pool,
            width: chrome::DRAWER_W as u32,
            height,
            tab,
            chrome_regions: Vec::new(),
            pane_regions: Vec::new(),
            focus: (tab == chrome::DrawerTab::Ai).then_some(DrawerAction::AiFocus),
            scrollable: DrawerScroll::default(),
            pointer: None,
            acrylic,
            appear,
            closing: false,
            configured: false,
        });
        eprintln!("smart centre open tab={:?}", tab);
        if tab == chrome::DrawerTab::Ai {
            self.ai.history_requested = false;
            self.request_ai_history();
        }
        // The surfaces are not configured yet. Committing a buffer to an
        // unconfigured layer surface is a protocol error that tears down the
        // whole connection, which is what the first version did. The configure
        // handler paints both.
        Ok(())
    }

    // --- quick-settings sliders -------------------------------------------

    /// Act on a hardware media key.
    ///
    /// Every key path goes through `au_audio` / `aurora-power` rather than
    /// writing state here, so the OSD always shows what the device actually
    /// did. The step is 5 % for volume and 10 % for brightness: a panel that
    /// dims by 5 % per press needs twenty presses to go dark, which is more
    /// than the usual laptop key does.
    fn handle_media_key(&mut self, key: aurora_common::ipc::MediaKey, qh: &QueueHandle<Self>) {
        use aurora_common::ipc::MediaKey;
        match key {
            MediaKey::VolumeUp | MediaKey::VolumeDown | MediaKey::VolumeMute => {
                let audio = aurora_audio::Audio::new();
                let result = match key {
                    MediaKey::VolumeMute => audio.toggle_mute(),
                    MediaKey::VolumeUp => {
                        // A press on a muted sink must make sound, not silently
                        // raise a level nobody can hear.
                        audio.unmute().and_then(|()| {
                            let current = audio.status()?.volume;
                            audio.set_volume(current.saturating_add(5).min(100))
                        })
                    }
                    _ => audio
                        .status()
                        .and_then(|snapshot| audio.set_volume(snapshot.volume.saturating_sub(5))),
                };
                match result.and_then(|()| audio.status()) {
                    Ok(snapshot) => {
                        self.volume_cache.store(snapshot);
                        // Mute is its own OSD kind: the design draws a muted
                        // icon and no bar, so the level is not the news.
                        let kind = if snapshot.muted { "mute" } else { "volume" };
                        let value = if snapshot.muted { 0 } else { snapshot.volume };
                        eprintln!("media key {:?}: {}", key, snapshot.summary());
                        self.show_osd(kind.to_string(), value, qh);
                    }
                    Err(err) => eprintln!("media key {:?} failed: {err}", key),
                }
                // The drawer may be open on the pane that shows this slider.
                if self
                    .drawer
                    .as_ref()
                    .is_some_and(|drawer| drawer.tab == chrome::DrawerTab::Quick)
                    && let Err(err) = self.draw_drawer()
                {
                    eprintln!("drawer redraw failed: {err:?}");
                }
            }
            MediaKey::BrightnessUp | MediaKey::BrightnessDown => {
                let Some(device) = self.brightness_cache.state().cloned() else {
                    eprintln!("media key {:?}: no backlight", key);
                    return;
                };
                let current = device.percent();
                let next = if key == MediaKey::BrightnessUp {
                    current.saturating_add(10).min(100)
                } else {
                    current.saturating_sub(10)
                };
                let path = std::env::var_os("AURORA_POWER")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("aurora-power"));
                let result = std::process::Command::new(&path)
                    .args([
                        "brightness",
                        &next.to_string(),
                        "--device",
                        &device.device,
                        "--max",
                        &device.max.to_string(),
                    ])
                    .output();
                match result {
                    Ok(output) if output.status.success() => {
                        let raw = (u64::from(next) * u64::from(device.max) / 100) as u32;
                        self.brightness_cache.store(raw);
                        eprintln!("media key {:?}: brightness {next}%", key);
                        self.show_osd("brightness".to_string(), next, qh);
                    }
                    Ok(output) => eprintln!(
                        "media key {:?} failed: {}",
                        key,
                        String::from_utf8_lossy(&output.stderr).trim()
                    ),
                    Err(err) => eprintln!("media key {:?} failed: {err}", key),
                }
                if self
                    .drawer
                    .as_ref()
                    .is_some_and(|drawer| drawer.tab == chrome::DrawerTab::Quick)
                    && let Err(err) = self.draw_drawer()
                {
                    eprintln!("drawer redraw failed: {err:?}");
                }
            }
        }
    }

    /// Begin a slider drag with a press at `x` on `track`.
    fn begin_slider(&mut self, kind: SliderKind, track: Region, x: f64) {
        let percent = chrome::slider_percent(track, x);
        self.slider_drag = Some(SliderDrag {
            kind,
            track,
            last: percent,
        });
        eprintln!("slider {:?} grabbed at {percent}%", kind);
        // A press is also the first position: clicking the middle of the track
        // has to jump the level there, not wait for a motion event that may
        // never come.
        self.commit_slider(kind, percent);
    }

    /// Move the active drag to `x` and commit when the whole percent changes.
    fn drag_slider(&mut self, x: f64) {
        let Some(drag) = self.slider_drag.as_ref() else {
            return;
        };
        let kind = drag.kind;
        let percent = chrome::slider_percent(drag.track, x);
        if percent == drag.last {
            return;
        }
        if let Some(drag) = self.slider_drag.as_mut() {
            drag.last = percent;
        }
        self.commit_slider(kind, percent);
    }

    /// Send a level to the device and record it so the next paint agrees.
    ///
    /// A failure is logged rather than shown: the slider's own value snapping
    /// back to the device's real level *is* the feedback, and a desktop that
    /// put an error toast on every pixel of a drag over a missing sink would be
    /// worse than one that quietly does nothing.
    fn commit_slider(&mut self, kind: SliderKind, percent: u8) {
        match kind {
            SliderKind::Volume => {
                let audio = aurora_audio::Audio::new();
                match audio.set_volume(percent) {
                    Ok(()) => {
                        let muted = self
                            .volume_cache
                            .state()
                            .is_some_and(|snapshot| snapshot.muted);
                        self.volume_cache.store(aurora_audio::Snapshot {
                            volume: percent,
                            muted,
                        });
                        eprintln!("volume set to {percent}%");
                    }
                    Err(err) => eprintln!("volume set to {percent}% failed: {err}"),
                }
            }
            SliderKind::Brightness => {
                let Some(device) = self.brightness_cache.state().cloned() else {
                    return;
                };
                let raw = (u64::from(percent) * u64::from(device.max) / 100) as u32;
                let path = std::env::var_os("AURORA_POWER")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("aurora-power"));
                let result = std::process::Command::new(&path)
                    .args([
                        "brightness",
                        &percent.to_string(),
                        "--device",
                        &device.device,
                        "--max",
                        &device.max.to_string(),
                    ])
                    .output();
                match result {
                    Ok(output) if output.status.success() => {
                        self.brightness_cache.store(raw);
                        eprintln!("brightness set to {percent}%");
                    }
                    Ok(output) => eprintln!(
                        "brightness set to {percent}% failed: {}",
                        String::from_utf8_lossy(&output.stderr).trim()
                    ),
                    Err(err) => eprintln!("brightness set to {percent}% failed: {err}"),
                }
            }
        }
        // The drawer's OSD is the level readout; repaint it in place.
        if let Err(err) = self.draw_drawer() {
            eprintln!("drawer redraw failed: {err:?}");
        }
    }

    /// Close the drawer and its veil, animating when motion is allowed.
    fn close_drawer(&mut self) {
        let reduce_motion = self.settings.reduce_motion;
        if let Some(drawer) = self.drawer.as_mut() {
            if drawer.closing {
                return;
            }
            drawer.closing = true;
            drawer.appear.set_target(0.0);
            if reduce_motion {
                drawer.appear.snap_to(0.0);
            } else {
                drawer
                    .surface
                    .set_keyboard_interactivity(KeyboardInteractivity::None);
                drawer.surface.commit();
            }
        }
        if let Some(veil) = self.veil.as_mut() {
            veil.closing = true;
            veil.appear.set_target(0.0);
            if reduce_motion {
                veil.appear.snap_to(0.0);
            }
        }
        if reduce_motion {
            if let Some(drawer) = self.drawer.take() {
                Shell::destroy_overlay_acrylic(drawer.acrylic);
            }
            self.veil = None;
            eprintln!("smart centre closed");
        }
    }

    /// Whether the drawer's open animation is still running.
    fn drawer_animating(&self) -> bool {
        self.drawer
            .as_ref()
            .is_some_and(|drawer| !drawer.appear.is_settled())
            || self
                .veil
                .as_ref()
                .is_some_and(|veil| !veil.appear.is_settled())
    }

    /// Advance the drawer's springs and drop it once closed.
    fn tick_drawer(&mut self, dt: f32) {
        let mut finished = false;
        if let Some(drawer) = self.drawer.as_mut() {
            drawer.appear.step(dt);
            if drawer.closing && drawer.appear.is_settled() {
                finished = true;
            }
        }
        let mut veil_finished = false;
        if let Some(veil) = self.veil.as_mut() {
            veil.appear.step(dt);
            if veil.closing && veil.appear.is_settled() {
                veil_finished = true;
            }
        }
        if finished && let Some(drawer) = self.drawer.take() {
            Shell::destroy_overlay_acrylic(drawer.acrylic);
            eprintln!("smart centre closed");
        }
        if veil_finished {
            self.veil = None;
        }
    }

    /// The drawer covers the whole output height and 402 px of its width.
    fn drawer_size(&self) -> (u32, u32) {
        let (width, height) = self.screen_size;
        (width.max(1), height.max(1))
    }

    /// `.veil` only dims the desktop. `.drawer` owns the moving blur.
    fn draw_veil(&mut self) -> Result<()> {
        let Some(veil) = self.veil.as_ref() else {
            return Ok(());
        };
        if !veil.configured {
            return Ok(());
        }
        let (width, height) = (veil.width.max(1) as i32, veil.height.max(1) as i32);
        let alpha = veil.appear.position().clamp(0.0, 1.0);
        let mut canvas = Canvas::new_transparent(width, height);
        // `rgba(2,5,6,.28)` from the design, scaled by the open animation.
        let [r, g, b, _] = [0x02u8, 0x05, 0x06, 255u8];
        canvas.fill_rect(
            0,
            0,
            width,
            height,
            TextColor::rgba(r, g, b, (0.28 * 255.0 * alpha).round() as u8),
        );
        let Some(veil) = self.veil.as_mut() else {
            return Ok(());
        };
        Shell::submit_pixels(&veil.surface, &mut veil.pool, width, height, canvas, 1.0)
    }

    /// Paint the calendar flyout.
    ///
    /// The panel is the design's `.cal`: a 16 px rounded glass card with a
    /// month heading, two arrows, a Monday-first week row, 28 px day cells, the
    /// selected day's events and a footer. Everything is drawn at the shadow
    /// offset, because the surface carries a 12 px transparent ring for the
    /// shadow.
    fn draw_calendar(&mut self) -> Result<()> {
        let palette = self.palette();
        let Some(panel) = self.calendar.as_ref().filter(|panel| panel.configured) else {
            return Ok(());
        };
        let width = panel.width as i32;
        let (year, month, selected) = (panel.year, panel.month, panel.selected);
        let appear = panel.appear.position().clamp(0.0, 1.0);
        let shadow = CALENDAR_SHADOW;
        let scale = self.settings.text_size.factor();
        let px = |value| (value as f32 * scale).round() as i32;
        let style = |font, line| TextStyle::new(font * scale, line * scale, "Inter");
        let [r, g, b, a] = aurora_common::theme::Theme::from(&self.settings).focus;
        let focus_ink = TextColor::rgba(r, g, b, a);

        let today = chrono::Local::now().date_naive();
        let agenda = aurora_ics::Agenda::load(&self.settings);
        let marked: Vec<_> = (1..=calendar::days_in_month(year, month))
            .filter(|&day| {
                chrono::NaiveDate::from_ymd_opt(year, month, day)
                    .is_some_and(|date| !agenda.on(date).is_empty())
            })
            .collect();
        let grid = calendar_month_grid(
            year,
            month,
            Some((today.year(), today.month(), today.day())),
            &marked,
        );
        let rows = (grid.days.len() / 7) as i32;
        let entries = chrono::NaiveDate::from_ymd_opt(year, month, selected)
            .map(|date| agenda.on(date))
            .unwrap_or_default();
        let content_w = calendar::WIDTH - 2 * px(calendar::PAD);
        let empty =
            aurora_common::i18n_apps::calendar::t(aurora_common::i18n_apps::calendar::Key::Empty);
        let empty_height = if entries.is_empty() {
            self.text
                .measure_wrapped_styled(empty, style(9.5, 13.0), (content_w - 12) as f32)
        } else {
            0
        };
        let layout = calendar::Layout::new(
            scale,
            rows,
            entries.len(),
            empty_height,
            self.screen_size.1 as i32,
        );
        let focus = match panel.focus {
            Some(CalendarControl::Events) if layout.event_scroll_max == 0 => {
                Some(CalendarControl::Open)
            }
            focus => focus,
        };
        let event_scroll = panel.event_scroll.clamp(0, layout.event_scroll_max);
        let height = layout.height + shadow * 2;
        let resize = panel.height != height as u32;
        let mut canvas = Canvas::new_transparent(width, height);
        let offset = ((1.0 - appear) * -6.0).round() as i32;
        let panel = Region::new(shadow, shadow + offset, calendar::WIDTH, layout.height);
        // A soft shadow under the panel: three stacked rounded rects with
        // decreasing alpha, which is the cheapest thing that reads as the
        // design's `0 20px 60px`.
        for (index, alpha) in [(3_i32, 18u8), (2, 30), (1, 46)] {
            canvas.fill_rounded_rect(
                (panel.x - f64::from(index)) as f32,
                (panel.y + f64::from(index) * 2.0) as f32,
                (panel.width + f64::from(index) * 2.0) as f32,
                (panel.height + f64::from(index)) as f32,
                calendar::RADIUS + index as f32,
                TextColor::rgba(0x02, 0x05, 0x06, alpha),
            );
        }
        // The glass card. `reduce_transparency` raises the alpha in the token
        // table, so an opaque card needs no second branch here; the extra fill
        // under it is the glass hue at full strength so a light theme's panel
        // does not read as a hole in the desktop.
        canvas.fill_rounded_rect(
            panel.x as f32,
            panel.y as f32,
            panel.width as f32,
            panel.height as f32,
            calendar::RADIUS,
            palette.launcher_bg,
        );
        canvas.stroke_rounded_rect(
            panel.x as f32,
            panel.y as f32,
            panel.width as f32,
            panel.height as f32,
            calendar::RADIUS,
            palette.glass_border,
        );

        let content_x = panel.x as i32 + layout.pad;
        let top = panel.y as i32;
        let nav_y = top + layout.pad + i32::from(scale == 1.0);
        let next = Region::new(
            content_x + content_w - layout.nav,
            nav_y,
            layout.nav,
            layout.nav,
        );
        let previous = Region::new(
            next.x as i32 - layout.nav - calendar::NAV_GAP,
            nav_y,
            layout.nav,
            layout.nav,
        );
        self.text.draw_styled(
            &mut canvas,
            &i18n::month_year(year, month),
            content_x,
            nav_y + (layout.nav - px(16)) / 2,
            (previous.x as i32 - content_x - 8) as f32,
            style(11.5, 16.0).weight(WEIGHT_TITLE),
            palette.text,
        );
        for (control, region, glyph) in [
            (CalendarControl::Previous, previous, "‹"),
            (CalendarControl::Next, next, "›"),
        ] {
            if scale == 1.0 {
                canvas.fill_rounded_rect(
                    region.x as f32,
                    region.y as f32,
                    region.width as f32,
                    region.height as f32,
                    5.0,
                    palette.button_dim,
                );
            }
            let arrow = style(13.0, 16.0);
            let label_w = self.text.measure_styled(glyph, arrow).ceil() as i32;
            self.text.draw_styled(
                &mut canvas,
                glyph,
                region.x as i32 + (layout.nav - label_w) / 2,
                nav_y + (layout.nav - px(16)) / 2,
                layout.nav as f32,
                arrow,
                palette.secondary,
            );
            if focus == Some(control) {
                paint_control_highlight(&mut canvas, region, 5.0, false, true, focus_ink, &palette);
            }
        }

        let week_start = usize::from(week_starts_sunday(i18n::language())) * 6;
        let usable = content_w - 6 * calendar::DAY_GAP;
        let column = |index| {
            let left = index * usable / 7;
            (
                content_x + left + index * calendar::DAY_GAP,
                (index + 1) * usable / 7 - left,
            )
        };
        let week_style = style(8.0, 11.0);
        for index in 0..7 {
            let label = i18n::weekday_short((week_start + index) % 7);
            let label = label.strip_prefix('周').unwrap_or(label);
            let (x, width) = column(index as i32);
            let label_width = self.text.measure_styled(label, week_style).ceil() as i32;
            self.text.draw_styled(
                &mut canvas,
                label,
                x + (width - label_width) / 2,
                top + layout.week_y,
                width as f32,
                week_style,
                palette.tertiary,
            );
        }

        let mut day_hits = Vec::with_capacity(grid.days.len());
        for (index, day) in grid.days.iter().enumerate() {
            let (x, width) = column((index % 7) as i32);
            let y = top + layout.grid_y + (index / 7) as i32 * (layout.day + calendar::DAY_GAP);
            let cell = Region::new(x, y, width, layout.day);
            day_hits.push((cell, day.day));
            let Some(number) = day.day else {
                continue;
            };
            let ink = if day.today {
                canvas.fill_rounded_rect(
                    x as f32,
                    y as f32,
                    width as f32,
                    layout.day as f32,
                    5.0,
                    palette.accent,
                );
                palette.on_accent
            } else if selected == number {
                canvas.stroke_rounded_rect(
                    x as f32,
                    y as f32,
                    width as f32,
                    layout.day as f32,
                    5.0,
                    focus_ink,
                );
                focus_ink
            } else {
                palette.secondary
            };
            let label = number.to_string();
            let mut day_style = style(9.5, 13.0);
            if day.today {
                day_style = day_style.weight(WEIGHT_STRONG);
            } else if selected == number {
                day_style = day_style.weight(WEIGHT_LABEL);
            }
            let label_w = self.text.measure_styled(&label, day_style).ceil() as i32;
            self.text.draw_styled(
                &mut canvas,
                &label,
                x + (width - label_w) / 2,
                y + (layout.day - px(13)) / 2,
                width as f32,
                day_style,
                ink,
            );
            if day.has_event {
                canvas.fill_rounded_rect(
                    (cell.x + cell.width / 2.0) as f32 - 1.5,
                    (y + layout.day - 7) as f32,
                    3.0,
                    3.0,
                    1.5,
                    if day.today {
                        palette.on_accent
                    } else {
                        palette.accent
                    },
                );
            }
            if focus == Some(CalendarControl::Day(number)) {
                let focus_ink = if day.today {
                    palette.on_accent
                } else {
                    focus_ink
                };
                paint_control_highlight(&mut canvas, cell, 5.0, false, true, focus_ink, &palette);
            }
        }

        let events = Region::new(
            content_x,
            top + layout.event_y,
            content_w,
            layout.event_height,
        );
        let mut list = Canvas::new_transparent(content_w, layout.event_height);
        list.fill_rect(0, -event_scroll, content_w, 1, palette.hairline);
        if entries.is_empty() {
            self.text.draw_styled(
                &mut list,
                empty,
                6,
                9 - event_scroll,
                (content_w - 12) as f32,
                style(9.5, 13.0),
                palette.tertiary,
            );
        }
        let title = style(9.5, 13.0).weight(WEIGHT_LABEL);
        let time = style(8.0, 11.0);
        let text_x = px(6) + 3 + px(8);
        let right_pad = px(6) + i32::from(layout.event_scroll_max > 0) * 6;
        let text_w = (content_w - text_x - right_pad) as f32;
        for (index, entry) in entries.iter().enumerate() {
            let y = 1 + layout.event_gap + index as i32 * (layout.event_row + layout.event_gap)
                - event_scroll;
            if y + layout.event_row <= 0 {
                continue;
            }
            if y >= layout.event_height {
                break;
            }
            let bar = if index == 1 {
                TextColor::rgba(0x6F, 0xA8, 0xFF, 255)
            } else {
                palette.accent
            };
            list.fill_rounded_rect(
                px(6) as f32,
                (y + (layout.event_row - 22) / 2) as f32,
                3.0,
                22.0,
                2.0,
                bar,
            );
            let text_y = y + (layout.event_row - px(13) - px(11) - 1) / 2;
            let label = self.text.rasterize_styled(
                &entry.event.title,
                title,
                palette.text.as_rgba(),
                text_w,
            );
            list.blend_bitmap(&label, text_x, text_y);
            self.text.draw_styled(
                &mut list,
                &entry.event.time_label(),
                text_x,
                text_y + px(13) + 1,
                text_w,
                time,
                palette.tertiary,
            );
        }
        if layout.event_scroll_max > 0 {
            let h = layout.event_height;
            let thumb = (h * h / (h + layout.event_scroll_max)).clamp(h.min(8), h);
            let y = (h - thumb) * event_scroll / layout.event_scroll_max;
            list.fill_rect(content_w - 3, y, 3, thumb, palette.hairline);
        }
        canvas.blend_canvas(&list, content_x, events.y as i32);
        if focus == Some(CalendarControl::Events) {
            paint_control_highlight(&mut canvas, events, 2.0, false, true, focus_ink, &palette);
        }

        let foot_style = style(8.5, 12.0);
        let foot_y = top + layout.footer_y;
        let open_label = i18n::t(TextKey::CalendarOpen);
        let open_w = self.text.measure_styled(open_label, foot_style).ceil() as i32;
        let open = Region::new(
            content_x + content_w - open_w - 16,
            foot_y - (20 - layout.footer_height).max(0) / 2,
            open_w + 16,
            layout.footer_height.max(20),
        );
        let label_y = foot_y + (layout.footer_height - px(12)) / 2;
        self.text.draw_styled(
            &mut canvas,
            &i18n::today_date(today.month(), today.day()),
            content_x,
            label_y,
            (open.x as i32 - content_x - 8) as f32,
            foot_style,
            palette.tertiary,
        );
        self.text.draw_styled(
            &mut canvas,
            open_label,
            open.x as i32 + 8,
            label_y,
            (open_w + 1) as f32,
            foot_style,
            palette.secondary,
        );
        if focus == Some(CalendarControl::Open) {
            paint_control_highlight(&mut canvas, open, 5.0, false, true, focus_ink, &palette);
        }

        let dump = aurora_text::LayoutDump::from_env();
        if dump.enabled() {
            let screen_w = self.screen_size.0 as i32;
            let (x, top) = calendar::panel_origin(screen_w);
            let place = |name, region: Region| {
                dump.rect(
                    name,
                    aurora_text::layout::Rect::new(
                        (x as f64 + region.x - f64::from(shadow)) as f32,
                        (top as f64 + region.y - f64::from(shadow)) as f32,
                        region.width as f32,
                        region.height as f32,
                    ),
                );
            };
            place("calendar.flyout.panel", panel);
            place("calendar.flyout.previous", previous);
            place("calendar.flyout.events", events);
            place("calendar.footer_open", open);
            place(
                "calendar.flyout.grid",
                Region::new(
                    content_x,
                    panel.y as i32 + layout.grid_y,
                    content_w,
                    rows * (layout.day + calendar::DAY_GAP) - calendar::DAY_GAP,
                ),
            );
            if let Some(control) = focus {
                let rect = match control {
                    CalendarControl::Previous => Some(previous),
                    CalendarControl::Next => Some(next),
                    CalendarControl::Events => Some(events),
                    CalendarControl::Open => Some(open),
                    CalendarControl::Day(day) => day_hits
                        .iter()
                        .find_map(|(rect, number)| (*number == Some(day)).then_some(*rect)),
                };
                if let Some(rect) = rect {
                    place(&format!("calendar.flyout.focus.{control:?}"), rect);
                }
            }
        }

        let stride = width * 4;
        let Some(calendar) = self.calendar.as_mut() else {
            return Ok(());
        };
        if resize {
            calendar.height = height as u32;
            calendar.surface.set_size(calendar.width, calendar.height);
            let region = smithay_client_toolkit::compositor::Region::new(&self.compositor_state)?;
            region.add(shadow, shadow, calendar::WIDTH, layout.height);
            calendar
                .surface
                .wl_surface()
                .set_input_region(Some(region.wl_region()));
        }
        calendar.days = day_hits;
        calendar.previous = previous;
        calendar.next = next;
        calendar.open_app = open;
        calendar.events = events;
        calendar.event_scroll = event_scroll;
        calendar.event_scroll_max = layout.event_scroll_max;
        calendar.focus = focus;
        calendar.feedback.paint(
            &mut canvas,
            &aurora_common::theme::Theme::from(&self.settings),
            calendar
                .days
                .iter()
                .filter(|(_, day)| day.is_some())
                .map(|(r, _)| r.rounded(6.))
                .chain([previous.rounded(6.), next.rounded(6.), open.rounded(6.)]),
        );
        let pixels = canvas.into_pixels();
        let (buffer, shm_canvas) = calendar
            .pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .context("creating calendar buffer")?;
        let dst = shm_canvas.as_chunks_mut::<4>().0;
        let src = pixels.as_chunks::<4>().0;
        for (dst, src) in dst.iter_mut().zip(src.iter()) {
            let alpha = (f32::from(src[3]) * appear).round() as u32;
            dst[0] = (src[2] as u32 * alpha / 255) as u8;
            dst[1] = (src[1] as u32 * alpha / 255) as u8;
            dst[2] = (src[0] as u32 * alpha / 255) as u8;
            dst[3] = alpha as u8;
        }
        calendar
            .surface
            .wl_surface()
            .damage_buffer(0, 0, width, height);
        buffer
            .attach_to(calendar.surface.wl_surface())
            .context("attaching calendar buffer")?;
        calendar.surface.commit();
        Ok(())
    }

    /// Paint the drawer: header, tab strip, and the active pane.
    fn draw_drawer(&mut self) -> Result<()> {
        self.dnd_switch.begin_frame(self.settings.reduce_motion);
        let palette = self.palette();
        let Some(drawer) = self.drawer.as_ref() else {
            return Ok(());
        };
        if !drawer.configured {
            return Ok(());
        }
        let (width, height) = (drawer.width.max(1) as i32, drawer.height.max(1) as i32);
        let tab = drawer.tab;
        let appear = drawer.appear.position().clamp(0.0, 1.0);
        // The design slides the panel in 26 px while it fades; do the same by
        // shifting the whole canvas right by the remaining distance.
        let slide = ((1.0 - appear) * 26.0).round() as i32;
        let mut canvas = Canvas::new_transparent(width, height);
        let quick = tab == chrome::DrawerTab::Quick;
        let notifications = tab == chrome::DrawerTab::Notifications;
        let scale = self.settings.text_size.factor();
        let focus = drawer.focus;
        let mut body_scroll = drawer.scrollable.scroll;
        let pointer = drawer.pointer;
        let layout = chrome::drawer_layout(width, height, scale);
        let mut chrome_regions: Vec<(Region, DrawerAction)> = Vec::new();
        let mut pane_regions: Vec<(Region, DrawerAction)> = Vec::new();

        // The panel itself: strong glass, a left hairline, no radius. Drawn at
        // x = slide so the whole surface slides, and the strip left of it stays
        // transparent.
        canvas.fill_rect(slide, 0, width, height, palette.launcher_bg);
        canvas.fill_rect(slide, 0, 1, height, palette.glass_border);

        let shift = |region: Region| {
            Region::from_floats(
                region.x + slide as f64,
                region.y,
                region.width,
                region.height,
            )
        };

        // Header: orb, two lines of title, close button.
        let orb = shift(layout.orb);
        canvas.fill_rounded_rect_with(
            orb.x as f32,
            orb.y as f32,
            orb.width as f32,
            orb.height as f32,
            9.0,
            |x, y| {
                let t = ((x - orb.x as f32 + y - orb.y as f32)
                    / (orb.width as f32 + orb.height as f32))
                    .clamp(0.0, 1.0);
                let (a, b, u) = if t < 0.55 {
                    ((0x40u8, 0x6Eu8, 0xFFu8), (0x8Bu8, 0x5Cu8, 0xF6u8), t / 0.55)
                } else {
                    (
                        (0x8Bu8, 0x5Cu8, 0xF6u8),
                        (0x22u8, 0xC5u8, 0x8Au8),
                        (t - 0.55) / 0.45,
                    )
                };
                let mix = |p: u8, q: u8| (p as f32 + (q as f32 - p as f32) * u).round() as u8;
                TextColor::rgba(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2), 255)
            },
        );
        self.paint_system_icon(
            &mut canvas,
            "aurora",
            Region::from_floats(orb.x + 6.0, orb.y + 6.0, 16.0, 16.0),
            TextColor::rgba(255, 255, 255, 255),
        );
        let title = self.text.rasterize_styled(
            i18n::t(TextKey::DrawerTitle),
            TextStyle::new(12.5 * scale, 16.0 * scale, "Inter").weight(WEIGHT_TITLE),
            palette.text.as_rgba(),
            layout.title.width as f32,
        );
        canvas.blend_bitmap(
            &title,
            (layout.title.x as i32) + slide,
            layout.title.y as i32,
        );
        let subtitle = self.text.rasterize_styled(
            i18n::t(TextKey::DrawerSubtitle),
            TextStyle::new(8.5 * scale, 11.0 * scale, "Inter"),
            palette.tertiary.as_rgba(),
            layout.subtitle.width as f32,
        );
        canvas.blend_bitmap(
            &subtitle,
            (layout.subtitle.x as i32) + slide,
            layout.subtitle.y as i32,
        );

        let close = shift(layout.close);
        if scale == 1.0 {
            canvas.fill_rounded_rect(
                close.x as f32,
                close.y as f32,
                close.width as f32,
                close.height as f32,
                6.0,
                palette.button_dim,
            );
        }
        let close_glyph =
            self.text
                .rasterize("×", 15.0, 17.0, "Inter", palette.secondary.as_rgba(), 24.0);
        canvas.blend_bitmap(
            &close_glyph,
            close.x as i32 + (close.width as i32 - 10) / 2,
            close.y as i32 + (close.height as i32 - 17) / 2,
        );
        chrome_regions.push((close, DrawerAction::Close));

        // Tab strip: a recessed track with the active tab raised on it.
        let track = shift(layout.track);
        canvas.fill_rounded_rect(
            track.x as f32,
            track.y as f32,
            track.width as f32,
            track.height as f32,
            8.0,
            palette.card,
        );
        let unread = self.history.unread();
        for (index, region) in layout.tabs.iter().enumerate() {
            let region = shift(*region);
            let active = chrome::DrawerTab::CHOICES
                .get(index)
                .is_some_and(|candidate| *candidate == tab);
            if active {
                canvas.fill_rounded_rect(
                    region.x as f32,
                    region.y as f32,
                    region.width as f32,
                    region.height as f32,
                    6.0,
                    palette.launcher_bg,
                );
            }
            let label = chrome::DrawerTab::CHOICES[index].label();
            let style = TextStyle::new(9.5 * scale, 12.0 * scale, "Inter").weight(if active {
                WEIGHT_LABEL
            } else {
                WEIGHT_BODY
            });
            // `.dr-tabs .badge` shares the tab's centre alignment with its label.
            let badge = (index == 1 && unread > 0).then(|| unread.to_string());
            let badge_style =
                TextStyle::new(7.0 * scale, 10.0 * scale, "Inter").weight(TextWeight::BOLD);
            let badge_h = chrome::drawer_px(12, scale);
            let badge_w = badge.as_ref().map_or(0, |count| {
                (self.text.measure_styled(count, badge_style).ceil() as i32 + 6).max(badge_h)
            });
            let badge_space = badge_w + 5 * i32::from(badge.is_some());
            let label_limit = (region.width as i32 - badge_space).max(1);
            let text_width =
                (self.text.measure_styled(label, style).ceil() as i32).min(label_limit);
            let text_x = region.x as i32 + (region.width as i32 - text_width - badge_space) / 2;
            let bitmap = self.text.rasterize_styled(
                label,
                style,
                if active {
                    palette.text.as_rgba()
                } else {
                    palette.tertiary.as_rgba()
                },
                label_limit as f32,
            );
            canvas.blend_bitmap(
                &bitmap,
                text_x,
                region.y as i32 + (region.height as i32 - chrome::drawer_px(12, scale)) / 2,
            );
            if let Some(count) = badge {
                let x = text_x + text_width + 5;
                let y = region.y as i32 + (region.height as i32 - badge_h) / 2;
                canvas.fill_rounded_rect(
                    x as f32,
                    y as f32,
                    badge_w as f32,
                    badge_h as f32,
                    badge_h as f32 / 2.0,
                    palette.accent,
                );
                let badge_label = self.text.rasterize_styled(
                    &count,
                    badge_style,
                    palette.on_accent.as_rgba(),
                    badge_w as f32,
                );
                let width = self.text.measure_styled(&count, badge_style).ceil() as i32;
                canvas.blend_bitmap(
                    &badge_label,
                    x + (badge_w - width) / 2,
                    y + (badge_h - chrome::drawer_px(10, scale)) / 2,
                );
                if notifications {
                    dump_region("notifications.badge", Region::new(x, y, badge_w, badge_h));
                }
            }
            chrome_regions.push((region, DrawerAction::Tab(index)));
        }

        // The active pane.
        let pane = shift(layout.pane);
        let body_content = match tab {
            chrome::DrawerTab::Ai => {
                // The bordered prototype takes one pixel from the left padding.
                let inset = i32::from(scale > 1.0);
                let pane = Region::new(
                    pane.x as i32 + inset,
                    pane.y as i32,
                    pane.width as i32 - inset,
                    pane.height as i32,
                );
                // `.ai-scroll` ends above the pinned `.ai-footer`.
                let footer_height = chrome::drawer_px(30, scale);
                let footer_y = height - chrome::DRAWER_BOTTOM_PAD - footer_height;
                let viewport_height =
                    (footer_y - pane.y as i32 - chrome::drawer_px(10, scale)).max(0);
                let viewport =
                    Region::from_floats(pane.x, pane.y, pane.width, f64::from(viewport_height));
                let content_pane =
                    Region::from_floats(pane.x, pane.y - f64::from(body_scroll), pane.width, 0.0);
                let footer = Region::new(pane.x as i32, footer_y, pane.width as i32, footer_height);
                let mut clipped = Canvas::new_transparent(width, height);
                let mut controls = Vec::new();
                let bottom = self.paint_drawer_ai(
                    &mut clipped,
                    content_pane,
                    &palette,
                    &mut controls,
                    scale,
                );
                let max_scroll = (bottom - content_pane.y as i32 - viewport_height).max(0);
                let focused = controls.iter().find(|(_, action)| Some(*action) == focus);
                let mut scroll = body_scroll.min(max_scroll);
                let mut revised_focus = focus;
                if let Some((region, action)) = focused {
                    let reveal = match action {
                        DrawerAction::AiUndo => Region::from_floats(
                            region.x,
                            region.y - f64::from(chrome::drawer_px(4, scale)),
                            region.width,
                            f64::from(chrome::drawer_px(chrome::DRAWER_HISTORY_H, scale)),
                        ),
                        DrawerAction::AiPrompt(index) if *index >= ai_suggestions().len() => {
                            // `.ctx-card` keeps its padding visible below the focused chip.
                            Region::from_floats(
                                region.x,
                                region.y,
                                region.width,
                                region.height + f64::from(chrome::drawer_px(9, scale)),
                            )
                        }
                        DrawerAction::AiCancelRun | DrawerAction::AiBackgroundRun => {
                            // `.ai-run-actions` sits 14 px above the end of the card.
                            Region::from_floats(
                                region.x,
                                region.y,
                                region.width,
                                region.height + f64::from(chrome::drawer_px(14, scale)),
                            )
                        }
                        _ => *region,
                    };
                    scroll = drawer_reveal(reveal, viewport, body_scroll, max_scroll);
                } else if focus.is_some_and(|action| {
                    !matches!(
                        action,
                        DrawerAction::Close | DrawerAction::Tab(_) | DrawerAction::AiShowHistory
                    )
                }) {
                    // A completed run or an expired undo can remove the focused control.
                    revised_focus = Some(DrawerAction::AiFocus);
                    scroll = 0;
                }
                if scroll != body_scroll || focus != revised_focus {
                    let drawer = self.drawer.as_mut().expect("drawer is open");
                    drawer.focus = revised_focus;
                    drawer.scrollable.scroll = scroll;
                    return self.draw_drawer();
                }
                if let Some((region, action)) = focused {
                    self.drawer_focus_ring(&mut clipped, *region, *action, &palette);
                    dump_region("ai.focus", *region);
                    if aurora_text::LayoutDump::from_env().enabled() {
                        eprintln!("ai focus {action:?} scroll={body_scroll}");
                    }
                }
                blend_drawer_body(&mut canvas, clipped, width, height, viewport);
                self.paint_ai_footer(&mut canvas, footer, &palette, &mut pane_regions, scale);
                dump_region("ai.viewport", viewport);
                dump_region("ai.footer", footer);
                DrawerScrollContent {
                    viewport,
                    max_scroll,
                    tracks: None,
                    controls,
                }
            }
            chrome::DrawerTab::Notifications => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_secs());
                let mut groups = [Vec::new(), Vec::new()];
                for (index, notice) in self.history.notices.iter().enumerate().rev() {
                    groups[usize::from(!notice.is_recent(now))].push(index);
                }
                let layout = chrome::notification_layout(
                    pane,
                    height,
                    scale,
                    groups.each_ref().map(Vec::len),
                    body_scroll,
                );
                let viewport = layout.viewport;
                let content = DrawerScrollContent {
                    viewport,
                    max_scroll: layout.max_scroll,
                    tracks: None,
                    controls: notification_controls(&layout, &groups, scale),
                };
                let focused = content
                    .controls
                    .iter()
                    .find(|(_, action)| Some(*action) == focus);
                if let Some((region, action)) = focused {
                    let whole_row = if let DrawerAction::DismissNotice(index) = action {
                        content
                            .controls
                            .iter()
                            .find_map(|(row, action)| {
                                (*action == DrawerAction::Notice(*index)).then_some(*row)
                            })
                            .unwrap_or(*region)
                    } else {
                        *region
                    };
                    body_scroll =
                        drawer_reveal(whole_row, viewport, layout.scroll, layout.max_scroll);
                    if body_scroll != layout.scroll {
                        self.drawer
                            .as_mut()
                            .expect("drawer is open")
                            .scrollable
                            .scroll = body_scroll;
                        return self.draw_drawer();
                    }
                } else {
                    body_scroll = layout.scroll;
                }
                let mut clipped =
                    (layout.max_scroll > 0).then(|| Canvas::new_transparent(width, height));
                let body_canvas = clipped.as_mut().unwrap_or(&mut canvas);
                self.paint_drawer_notifications(
                    body_canvas,
                    &layout,
                    &groups,
                    &palette,
                    NotificationPaint {
                        scale,
                        now,
                        focus,
                        pointer,
                    },
                );
                if let Some((region, action)) = focused {
                    self.drawer_focus_ring(body_canvas, *region, *action, &palette);
                    dump_region("notifications.focus", *region);
                    if aurora_text::LayoutDump::from_env().enabled() {
                        eprintln!("notifications focus {action:?} scroll={body_scroll}");
                    }
                }
                if let Some(clipped) = clipped {
                    blend_drawer_body(&mut canvas, clipped, width, height, viewport);
                }
                self.paint_notification_footer(
                    &mut canvas,
                    layout.footer,
                    &palette,
                    &mut pane_regions,
                    scale,
                );
                dump_region("notifications.viewport", viewport);
                dump_region("notifications.footer", layout.footer);
                content
            }
            chrome::DrawerTab::Quick => {
                let layout = chrome::quick_layout(
                    pane,
                    height,
                    scale,
                    self.media.snapshot.is_some(),
                    body_scroll,
                );
                let viewport = layout.viewport;
                body_scroll = layout.scroll;
                let mut body = Vec::new();
                // On short outputs only the body is clipped. A partial row
                // must never paint over the tabs or the pinned footer.
                let mut clipped =
                    (layout.max_scroll > 0).then(|| Canvas::new_transparent(width, height));
                let body_canvas = clipped.as_mut().unwrap_or(&mut canvas);
                self.paint_drawer_quick(body_canvas, &layout, &palette, &mut body, scale);
                if let Some((region, action)) =
                    body.iter().find(|(_, action)| Some(*action) == focus)
                {
                    let scroll = drawer_reveal(*region, viewport, body_scroll, layout.max_scroll);
                    if scroll != body_scroll {
                        self.drawer
                            .as_mut()
                            .expect("drawer is open")
                            .scrollable
                            .scroll = scroll;
                        return self.draw_drawer();
                    }
                    self.drawer_focus_ring(body_canvas, *region, *action, &palette);
                    if aurora_text::LayoutDump::from_env().enabled() {
                        eprintln!("quick focus {action:?} scroll={body_scroll}");
                        dump_region("quick.focus", *region);
                    }
                }
                if let Some(clipped) = clipped {
                    blend_drawer_body(&mut canvas, clipped, width, height, viewport);
                }
                self.paint_quick_footer(
                    &mut canvas,
                    layout.footer,
                    &palette,
                    &mut pane_regions,
                    scale,
                );
                dump_region("quick.viewport", viewport);
                dump_region("quick.footer", layout.footer);
                DrawerScrollContent {
                    viewport,
                    max_scroll: layout.max_scroll,
                    tracks: Some(layout.tracks),
                    controls: body,
                }
            }
        };
        if let Some((region, action)) = chrome_regions
            .iter()
            .chain(&pane_regions)
            .find(|(_, action)| Some(*action) == focus)
        {
            self.drawer_focus_ring(&mut canvas, *region, *action, &palette);
            if aurora_text::LayoutDump::from_env().enabled() {
                if quick {
                    eprintln!("quick focus {action:?} scroll={body_scroll}");
                    dump_region("quick.focus", *region);
                } else if notifications {
                    eprintln!("notifications focus {action:?} scroll={body_scroll}");
                    dump_region("notifications.focus", *region);
                } else {
                    eprintln!("ai focus {action:?} scroll={body_scroll}");
                    dump_region("ai.focus", *region);
                }
            }
        }

        let Some(drawer) = self.drawer.as_mut() else {
            return Ok(());
        };
        if let Some(acrylic) = &drawer.acrylic {
            acrylic.set_region(
                f64::from(slide),
                0.0,
                f64::from(width - slide),
                f64::from(height),
            );
            acrylic.set_enabled(i32::from(
                !self.settings.opaque_panels()
                    && appear > 0.0
                    && (acrylic.version() >= 2 || appear == 1.0),
            ));
            if acrylic.version() >= 2 {
                acrylic.set_opacity(f64::from(appear));
            }
        }
        let fixed = chrome_regions
            .iter()
            .chain(&pane_regions)
            .map(|(r, a)| (*r, a));
        let scrolling = body_content
            .controls
            .iter()
            .rev()
            .map(|(r, a)| (r.clipped(body_content.viewport), a));
        let controls = fixed
            .chain(scrolling)
            .filter_map(|(r, action)| match action {
                DrawerAction::Slider(_) | DrawerAction::AiFocus => None,
                DrawerAction::Notice(_) => Some(r.custom()),
                // Notifications use Dnd for a switch instead of a tile.
                DrawerAction::Switch(_)
                | DrawerAction::Dnd
                | DrawerAction::Dark
                | DrawerAction::Miracast
                    if quick =>
                {
                    Some(r.rounded(QUICK_TILE_RADIUS))
                }
                _ => Some(r.rounded(6.)),
            });
        drawer.feedback.paint(
            &mut canvas,
            &aurora_common::theme::Theme::from(&self.settings),
            controls,
        );
        // A theme reload can lag behind the compositor's pointer position.
        // Report the settled drawer frame for the headless scene.
        if quick
            && aurora_text::LayoutDump::from_env().enabled()
            && appear == 1.0
            && !drawer.feedback.animating()
            && let Some((tile, _)) = body_content
                .controls
                .iter()
                .find(|(_, action)| *action == DrawerAction::Dnd)
        {
            eprintln!(
                "quick feedback dark={} accent={} reduce_motion={} reduce_transparency={} dnd_hover={}",
                self.settings.dark,
                self.settings.accent,
                self.settings.reduce_motion,
                self.settings.reduce_transparency,
                drawer.feedback.opacity(tile.clipped(body_content.viewport)) > 0.,
            );
        }
        if self.dnd_switch.animating() {
            drawer.feedback.request_frame();
        }
        drawer.chrome_regions = chrome_regions;
        drawer.pane_regions = pane_regions;
        drawer.scrollable.data = Some(body_content);
        drawer.scrollable.scroll = body_scroll;
        Shell::submit_pixels(
            &drawer.surface,
            &mut drawer.pool,
            width,
            height,
            canvas,
            appear,
        )
    }

    fn drawer_focus_ring(
        &self,
        canvas: &mut Canvas,
        region: Region,
        action: DrawerAction,
        palette: &ShellPalette,
    ) {
        let [r, g, b, a] = aurora_common::theme::Theme::from(&self.settings).focus;
        let radius = match action {
            DrawerAction::Dnd
                if self
                    .drawer
                    .as_ref()
                    .is_some_and(|drawer| drawer.tab == chrome::DrawerTab::Notifications) =>
            {
                8.0
            }
            DrawerAction::Switch(_)
            | DrawerAction::Dnd
            | DrawerAction::Dark
            | DrawerAction::Miracast => QUICK_TILE_RADIUS,
            DrawerAction::Slider(_) => 2.0,
            DrawerAction::QuickConnection(_) => 7.0,
            DrawerAction::Media(_) => 5.0,
            DrawerAction::OpenSettings | DrawerAction::Lock => 8.0,
            DrawerAction::Notice(_) => 8.0,
            DrawerAction::DismissNotice(_) | DrawerAction::ClearAll => 5.0,
            DrawerAction::AiFocus => 10.0,
            DrawerAction::AiSend => 7.0,
            DrawerAction::AiShowHistory => 9.0,
            _ => 6.0,
        };
        let focus = if action == DrawerAction::AiSend {
            TextColor::rgba(255, 255, 255, 255)
        } else if self.settings.high_contrast {
            palette.text
        } else {
            TextColor::rgba(r, g, b, a)
        };
        if action == DrawerAction::Media(MediaControl::PlayPause) {
            // `.mctrl .play:focus-visible` uses the glyph colour across the filled circle.
            let inset = Region::from_floats(
                region.x + 2.0,
                region.y + 2.0,
                region.width - 4.0,
                region.height - 4.0,
            );
            paint_control_highlight(
                canvas,
                inset,
                inset.width as f32 * 0.5,
                false,
                true,
                palette.win,
                palette,
            );
        } else {
            paint_control_highlight(canvas, region, radius, false, true, focus, palette);
        }
    }

    /// Paint the scrollable AI content and return its bottom in drawer coordinates.
    fn paint_drawer_ai(
        &mut self,
        canvas: &mut Canvas,
        pane: Region,
        palette: &ShellPalette,
        regions: &mut Vec<(Region, DrawerAction)>,
        scale: f32,
    ) -> i32 {
        let (x, y, width) = (pane.x as i32, pane.y as i32, pane.width as i32);
        let accent = palette.accent;
        let px = |value| chrome::drawer_px(value, scale);
        let style = |size, line| TextStyle::new(size * scale, line * scale, "Inter");
        let focused = self
            .drawer
            .as_ref()
            .is_some_and(|drawer| drawer.focus == Some(DrawerAction::AiFocus));

        // `.ai-card`, `.ai-title`, `.ai-input` and `.ai-chips` flow inside 11 px padding.
        let pad = px(11);
        let title_y = y + pad;
        let input = Region::new(x + pad, title_y + px(28) + px(9), width - 2 * pad, px(44));
        let chips_y = input.y as i32 + px(44) + px(8);
        let (chips, chips_bottom) = self.ai_chip_regions(
            Region::new(x + pad, chips_y, width - 2 * pad, 0),
            ai_suggestions().map(i18n::ai_chip_label),
            AiChipStyle::Suggestion,
            scale,
        );
        let note_y = chips_bottom + px(8);
        let card = Region::new(x, y, width, note_y + px(10) + pad - y);
        dump_region("ai.card", card);
        canvas.fill_rounded_rect_with(
            card.x as f32,
            card.y as f32,
            card.width as f32,
            card.height as f32,
            14.0,
            |px, _| {
                let t = ((px - card.x as f32) / card.width as f32).clamp(0.0, 1.0);
                let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
                if self.settings.high_contrast {
                    palette.hairline
                } else {
                    TextColor::rgba(mix(0x40, 0x22), mix(0x6E, 0xC5), mix(0xFF, 0x8A), 150)
                }
            },
        );
        let [r, g, b, _] = palette.launcher_bg.as_rgba();
        canvas.fill_rounded_rect(
            card.x as f32 + 1.0,
            card.y as f32 + 1.0,
            card.width as f32 - 2.0,
            card.height as f32 - 2.0,
            13.0,
            TextColor::rgba(r, g, b, 255),
        );

        // Title row: 28 px orb, "你好，aurora", "需要我做什么？".
        let orb = Region::new(x + pad, title_y, px(28), px(28));
        canvas.fill_rounded_rect_with(
            orb.x as f32,
            orb.y as f32,
            orb.width as f32,
            orb.height as f32,
            9.0,
            |px, py| {
                let t = ((px - orb.x as f32 + py - orb.y as f32) / (2.0 * orb.width as f32))
                    .clamp(0.0, 1.0);
                let (a, b, u) = if t < 0.55 {
                    ((0x40u8, 0x6Eu8, 0xFFu8), (0x8Bu8, 0x5Cu8, 0xF6u8), t / 0.55)
                } else {
                    (
                        (0x8Bu8, 0x5Cu8, 0xF6u8),
                        (0x22u8, 0xC5u8, 0x8Au8),
                        (t - 0.55) / 0.45,
                    )
                };
                let mix = |p: u8, q: u8| (p as f32 + (q as f32 - p as f32) * u).round() as u8;
                TextColor::rgba(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2), 255)
            },
        );
        self.paint_system_icon(
            canvas,
            "aurora",
            Region::new(orb.x as i32 + px(7), title_y + px(7), px(14), px(14)),
            TextColor::rgba(255, 255, 255, 255),
        );
        let title = self.text.rasterize_styled(
            i18n::t(TextKey::AiGreeting),
            style(10.5, 14.0).weight(WEIGHT_TITLE),
            palette.text.as_rgba(),
            (width - pad - px(36) - pad) as f32,
        );
        let title_x = x + pad + px(28) + px(8);
        canvas.blend_bitmap(&title, title_x, title_y);
        let subtitle = self.text.rasterize_styled(
            i18n::t(TextKey::AiQuestion),
            style(8.5, 11.0),
            palette.tertiary.as_rgba(),
            (x + width - pad - title_x) as f32,
        );
        canvas.blend_bitmap(&subtitle, title_x, title_y + px(15));

        // 44 px input with the gradient send button.
        dump_region("ai.input", input);
        canvas.fill_rounded_rect(
            input.x as f32,
            input.y as f32,
            input.width as f32,
            input.height as f32,
            10.0,
            palette.card,
        );
        canvas.stroke_rounded_rect(
            input.x as f32,
            input.y as f32,
            input.width as f32,
            input.height as f32,
            10.0,
            palette.hairline,
        );
        let text_x = input.x as i32 + px(10);
        let send_size = px(26);
        let send_x = (input.x + input.width) as i32 - px(8) - send_size;
        let text_rect = InputRect::new(
            text_x,
            input.y as i32 + (px(44) - px(14)) / 2,
            send_x - px(7) - text_x,
            px(14),
        );
        let input_style = InputStyle {
            font_size: 9.5 * scale,
            line_height: 14.0 * scale,
            family: "Inter",
            text: palette.text,
            placeholder: palette.tertiary,
            background: TextColor::rgba(0, 0, 0, 0),
            border: TextColor::rgba(0, 0, 0, 0),
            accent,
            radius: 0.0,
            padding: 0.0,
        };
        let caret_x = draw_text_input(
            canvas,
            &mut self.text,
            &mut self.ai.input,
            text_rect,
            &input_style,
            false,
            i18n::t(TextKey::AiPlaceholder),
        );
        if focused {
            canvas.fill_rect(
                caret_x.min(text_rect.x + text_rect.width - 2),
                text_rect.y + px(2),
                2,
                px(10),
                palette.text,
            );
        }
        let send = Region::new(
            send_x,
            input.y as i32 + (px(44) - send_size) / 2,
            send_size,
            send_size,
        );
        canvas.fill_rounded_rect_with(
            send.x as f32,
            send.y as f32,
            send.width as f32,
            send.height as f32,
            7.0,
            |px, _| {
                let t = ((px - send.x as f32) / send.width as f32).clamp(0.0, 1.0);
                let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
                TextColor::rgba(mix(0x40, 0x8B), mix(0x6E, 0x5C), mix(0xFF, 0xF6), 255)
            },
        );
        let arrow_size = px(12);
        self.paint_system_icon(
            canvas,
            "arrow-right",
            Region::new(
                send_x + (send_size - arrow_size) / 2,
                send.y as i32 + (send_size - arrow_size) / 2,
                arrow_size,
                arrow_size,
            ),
            TextColor::rgba(255, 255, 255, 255),
        );
        regions.push((input, DrawerAction::AiFocus));
        regions.push((send, DrawerAction::AiSend));

        self.paint_ai_chips(canvas, &chips, palette, AiChipStyle::Suggestion, scale);
        regions.extend(
            chips
                .iter()
                .enumerate()
                .map(|(index, (region, _))| (*region, DrawerAction::AiPrompt(index))),
        );

        self.paint_system_icon(
            canvas,
            "shield",
            Region::new(x + pad, note_y, px(10), px(10)),
            accent,
        );
        let note = self.text.rasterize_styled(
            i18n::t(TextKey::AiPreviewNote),
            style(8.0, 10.0),
            palette.tertiary.as_rgba(),
            (width - 2 * pad - px(13)) as f32,
        );
        canvas.blend_bitmap(&note, x + pad + px(13), note_y);

        let mut next_y = (card.y + card.height) as i32 + px(10);

        // Progress card. An error replaces the bar with its reason rather than
        // pretending the plan succeeded.
        if let Some(error) = self.ai.error.as_deref() {
            let (detail, lines) = self.text.rasterize_wrapped_styled(
                error,
                style(8.5, 11.0),
                palette.tertiary.as_rgba(),
                (width - 2 * px(10)) as f32,
                4,
            );
            let error_height = (px(26) + px(11) * lines as i32 + px(9)).max(px(58));
            let error_card = Region::new(x, next_y, width, error_height);
            dump_region("ai.error", error_card);
            canvas.fill_rounded_rect(
                error_card.x as f32,
                error_card.y as f32,
                error_card.width as f32,
                error_card.height as f32,
                10.0,
                palette.card,
            );
            canvas.stroke_rounded_rect(
                error_card.x as f32,
                error_card.y as f32,
                error_card.width as f32,
                error_card.height as f32,
                10.0,
                palette.hairline,
            );
            let heading = self.text.rasterize_styled(
                i18n::t(TextKey::AiErrorHeading),
                style(9.5, 12.0).weight(WEIGHT_LABEL),
                palette.danger.as_rgba(),
                (width - 2 * px(10)) as f32,
            );
            canvas.blend_bitmap(&heading, x + px(10), next_y + px(9));
            canvas.blend_bitmap(&detail, x + px(10), next_y + px(26));
            next_y += error_height + px(10);
        } else if let Some((summary, count_line, completed, current, ratio)) = self
            .ai
            .run
            .as_ref()
            .filter(|run| !run.background)
            .map(|run| {
                let count_line = if run.is_move_plan() {
                    // The service emits one MoveFiles action per file, so
                    // done/total is a real file count (design `.ai-progress
                    // span`: "已移动 7 / 12 个文件").
                    i18n::two(TextKey::AiMoveCount, run.done, run.total)
                } else {
                    i18n::three(
                        TextKey::AiStepsDone,
                        run.done,
                        run.total,
                        run.completed_detail()
                            .unwrap_or_else(|| i18n::t(TextKey::AiPreparing)),
                    )
                };
                let ratio = if run.total == 0 {
                    0.0
                } else {
                    (run.done as f32 / run.total as f32).clamp(0.0, 1.0)
                };
                (
                    run.plan.summary.clone(),
                    count_line,
                    run.completed_detail().map(str::to_string),
                    run.current_detail(),
                    ratio,
                )
            })
        {
            let layout = chrome::ai_progress_layout(pane, next_y, scale);
            dump_region("ai.progress", layout.card);
            canvas.fill_rounded_rect(
                layout.card.x as f32,
                layout.card.y as f32,
                layout.card.width as f32,
                layout.card.height as f32,
                10.0,
                palette.card,
            );
            canvas.stroke_rounded_rect(
                layout.card.x as f32,
                layout.card.y as f32,
                layout.card.width as f32,
                layout.card.height as f32,
                10.0,
                palette.hairline,
            );
            // The 22 px tile is the delivered PNG's flat purple-to-blue
            // square (#7C5EF7 → #4667F0), not the prompt card's three-stop
            // orb.
            canvas.fill_rounded_rect_with(
                layout.orb.x as f32,
                layout.orb.y as f32,
                layout.orb.width as f32,
                layout.orb.height as f32,
                6.0,
                |px, py| {
                    let t = ((px - layout.orb.x as f32 + py - layout.orb.y as f32)
                        / (2.0 * layout.orb.width as f32))
                        .clamp(0.0, 1.0);
                    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
                    TextColor::rgba(mix(0x7C, 0x46), mix(0x5E, 0x67), mix(0xF7, 0xF0), 0xFF)
                },
            );
            let heading = self.text.rasterize_styled(
                &i18n::one(TextKey::AiRunning, summary),
                style(9.5, 12.0).weight(WEIGHT_LABEL),
                palette.text.as_rgba(),
                layout.heading.width as f32,
            );
            canvas.blend_bitmap(&heading, layout.heading.x as i32, layout.heading.y as i32);
            let count = self.text.rasterize_styled(
                &count_line,
                style(8.5, 11.0),
                palette.tertiary.as_rgba(),
                layout.count.width as f32,
            );
            canvas.blend_bitmap(&count, layout.count.x as i32, layout.count.y as i32);
            canvas.fill_rounded_rect(
                layout.bar.x as f32,
                layout.bar.y as f32,
                layout.bar.width as f32,
                layout.bar.height as f32,
                2.0,
                palette.hairline,
            );
            if ratio > 0.0 {
                canvas.fill_rounded_rect(
                    layout.bar.x as f32,
                    layout.bar.y as f32,
                    layout.bar.width as f32 * ratio,
                    layout.bar.height as f32,
                    2.0,
                    accent,
                );
            }
            // The last completed action, exactly as the service reported it.
            if let Some(completed) = completed {
                self.paint_system_icon(canvas, "check", layout.completed_icon, accent);
                let line = self.text.rasterize_styled(
                    &completed,
                    style(8.5, 14.0),
                    palette.secondary.as_rgba(),
                    layout.completed.width as f32,
                );
                canvas.blend_bitmap(&line, layout.completed.x as i32, layout.completed.y as i32);
            }
            // The action in flight: the delivered screenshot's "…" marker and
            // the next plan action's real filename.
            if let Some(current) = current {
                for dot in 0..3 {
                    canvas.fill_rounded_rect(
                        layout.current_icon.x as f32 + dot as f32 * 4.0 * scale,
                        layout.current_icon.y as f32 + 8.0 * scale,
                        2.0,
                        2.0,
                        1.0,
                        accent,
                    );
                }
                let line = self.text.rasterize_styled(
                    &current,
                    style(8.5, 14.0),
                    palette.secondary.as_rgba(),
                    layout.current.width as f32,
                );
                canvas.blend_bitmap(&line, layout.current.x as i32, layout.current.y as i32);
            }
            let button_style = style(8.5, 11.0).weight(WEIGHT_LABEL);
            for (button, label, action) in [
                (
                    layout.cancel,
                    i18n::t(TextKey::AiUndo),
                    DrawerAction::AiCancelRun,
                ),
                (
                    layout.background,
                    i18n::t(TextKey::AiRunBackground),
                    DrawerAction::AiBackgroundRun,
                ),
            ] {
                canvas.fill_rounded_rect(
                    button.x as f32,
                    button.y as f32,
                    button.width as f32,
                    button.height as f32,
                    8.0,
                    palette.card,
                );
                canvas.stroke_rounded_rect(
                    button.x as f32,
                    button.y as f32,
                    button.width as f32,
                    button.height as f32,
                    8.0,
                    palette.hairline,
                );
                let label_width = (self.text.measure_styled(label, button_style).ceil() as i32)
                    .min(button.width as i32);
                let bitmap = self.text.rasterize_styled(
                    label,
                    button_style,
                    accent.as_rgba(),
                    button.width as f32,
                );
                canvas.blend_bitmap(
                    &bitmap,
                    button.x as i32 + (button.width as i32 - label_width) / 2,
                    button.y as i32 + (button.height as i32 - px(11)) / 2,
                );
                regions.push((button, action));
            }
            next_y += px(chrome::AI_PROGRESS_H) + px(chrome::AI_PROGRESS_GAP);
        }

        // History: the service's real completed plans, newest first.
        let section_y = next_y + px(15);
        let heading = self.text.rasterize_styled(
            i18n::t(TextKey::AiRecent),
            style(10.0, 13.0).weight(WEIGHT_TITLE),
            palette.text.as_rgba(),
            200.0,
        );
        canvas.blend_bitmap(&heading, x + 2, section_y);
        let count_text = if self.ai.show_all_history {
            i18n::t(TextKey::CategoryAll)
        } else {
            i18n::t(TextKey::Today)
        };
        let count_style = style(8.5, 13.0);
        let count_width = self.text.measure_styled(count_text, count_style).ceil() as i32;
        let count = self.text.rasterize_styled(
            count_text,
            count_style,
            palette.tertiary.as_rgba(),
            count_width as f32 + 2.0,
        );
        canvas.blend_bitmap(&count, x + width - count_width - 2, section_y);

        let limit = if self.ai.show_all_history { 8 } else { 3 };
        let rows: Vec<AiHistoryEntry> = self.ai.history.iter().take(limit).cloned().collect();
        let mut row_y = section_y + px(13) + px(7);
        if rows.is_empty() {
            let empty = self.text.rasterize_styled(
                i18n::t(TextKey::AiEmpty),
                style(8.5, 12.0),
                palette.tertiary.as_rgba(),
                width as f32 - 4.0,
            );
            canvas.blend_bitmap(&empty, x + 2, row_y + px(4));
            dump_region(
                "ai.history.empty",
                Region::new(x + 2, row_y, width - 4, px(26)),
            );
            row_y += px(26);
        }
        // Only the newest `Done` with a service undo offer gets the control,
        // and only for five minutes. The trailing column fits either time or undo.
        let undo_plan_id = self.ai_undo_row().map(|entry| entry.plan_id.clone());
        for (index, entry) in rows.iter().enumerate() {
            let row_height = px(chrome::DRAWER_HISTORY_H);
            let row = Region::new(x + 2, row_y, width - 4, row_height);
            if aurora_text::LayoutDump::from_env().enabled() {
                dump_region(&format!("ai.history.row.{index}"), row);
            }
            let undo = undo_plan_id.as_deref() == Some(entry.plan_id.as_str());
            let meta = if undo {
                i18n::t(TextKey::AiUndo).to_owned()
            } else {
                ai_age_label(entry.time)
            };
            let meta_style = if undo {
                style(8.5, 10.0).weight(WEIGHT_LABEL)
            } else {
                style(7.5, 10.0)
            };
            let meta_width =
                (self.text.measure_styled(&meta, meta_style).ceil() as i32 + 2).min(px(80));
            let meta_x = (row.x + row.width) as i32 - meta_width - px(4);
            let text_x = row.x as i32 + px(20);
            let text_width = (meta_x - px(8) - text_x) as f32;
            self.paint_system_icon(
                canvas,
                "check",
                Region::new(
                    row.x as i32 + px(4),
                    row_y + (row_height - px(12)) / 2,
                    px(12),
                    px(12),
                ),
                accent,
            );
            let title = self.text.rasterize_styled(
                &entry.summary,
                style(9.5, 12.0).weight(WEIGHT_LABEL),
                palette.text.as_rgba(),
                text_width,
            );
            let text_y = row_y + (row_height - px(24)) / 2;
            canvas.blend_bitmap(&title, text_x, text_y);
            let detail = self.text.rasterize_styled(
                if entry.detail.is_empty() {
                    &entry.status
                } else {
                    &entry.detail
                },
                style(8.0, 11.0),
                palette.tertiary.as_rgba(),
                text_width,
            );
            canvas.blend_bitmap(&detail, text_x, text_y + px(13));
            let meta_bitmap = self.text.rasterize_styled(
                &meta,
                meta_style,
                if undo { accent } else { palette.tertiary }.as_rgba(),
                meta_width as f32,
            );
            canvas.blend_bitmap(&meta_bitmap, meta_x, row_y + px(6));
            if undo {
                let button = Region::new(
                    meta_x - px(4),
                    row_y + px(4),
                    meta_width + 2 * px(4),
                    px(18),
                );
                regions.push((button, DrawerAction::AiUndo));
            }
            row_y += row_height;
        }

        // Context card: the focused window, which is the real local context
        // this shell has (the design's Files folder comes through the same
        // window title).
        if !self.ai.show_all_history {
            let context_section = row_y + px(15);
            let context_heading = self.text.rasterize_styled(
                i18n::t(TextKey::AiContext),
                style(10.0, 13.0).weight(WEIGHT_TITLE),
                palette.text.as_rgba(),
                200.0,
            );
            canvas.blend_bitmap(&context_heading, x + 2, context_section);
            let focused = self
                .windows
                .iter()
                .find(|window| Some(window.id) == self.active)
                .map(|window| {
                    (
                        if window.title.is_empty() {
                            chrome::app_display_name(&window.app_id)
                        } else {
                            window.title.clone()
                        },
                        chrome::app_display_name(&window.app_id),
                        window.app_id.clone(),
                    )
                });
            let (ctx_title, ctx_sub, ctx_app) = focused.unwrap_or_else(|| {
                (
                    i18n::t(TextKey::AiDesktop).to_string(),
                    i18n::t(TextKey::AiNoFocusedWindow).to_string(),
                    String::new(),
                )
            });
            let context_top = context_section + px(13) + px(7);
            let context_left = x + px(10);
            let context_title_y = context_top + px(9);
            let (chips, chips_bottom) = self.ai_chip_regions(
                Region::new(
                    context_left,
                    context_title_y + px(28) + px(1),
                    width - 2 * px(10),
                    0,
                ),
                ai_context_prompts().map(i18n::ai_chip_label),
                AiChipStyle::Context,
                scale,
            );
            row_y = chips_bottom + px(9);
            let context = Region::new(x, context_top, width, row_y - context_top);
            dump_region("ai.context", context);
            canvas.fill_rounded_rect(
                context.x as f32,
                context.y as f32,
                context.width as f32,
                context.height as f32,
                11.0,
                palette.card,
            );
            canvas.stroke_rounded_rect(
                context.x as f32,
                context.y as f32,
                context.width as f32,
                context.height as f32,
                11.0,
                palette.hairline,
            );
            let side = px(24);
            let tile = Region::new(
                context_left,
                context_title_y + (px(28) - side) / 2,
                side,
                side,
            );
            let entry_index = self
                .apps
                .entries()
                .iter()
                .position(|entry| entry.id == ctx_app);
            let icon = entry_index.and_then(|index| self.app_icon(LauncherAction::Desktop(index)));
            match icon {
                Some(icon) => {
                    let icon = resize_icon(&icon, side, side);
                    blit_rgba(canvas, &icon, tile.x as i32, tile.y as i32, side, side);
                }
                None => {
                    canvas.fill_rounded_rect(
                        tile.x as f32,
                        tile.y as f32,
                        side as f32,
                        side as f32,
                        7.0,
                        palette.accent,
                    );
                    let initial = self.text.rasterize_styled(
                        &ctx_title
                            .chars()
                            .next()
                            .unwrap_or('A')
                            .to_uppercase()
                            .to_string(),
                        style(10.0, 12.0).weight(WEIGHT_LABEL),
                        palette.on_accent.as_rgba(),
                        side as f32,
                    );
                    canvas.blend_bitmap(&initial, tile.x as i32 + px(8), tile.y as i32 + px(6));
                }
            }
            let context_text_x = context_left + side + px(9);
            let context_text_w = (x + width - px(10) - context_text_x) as f32;
            let title = self.text.rasterize_styled(
                &ctx_title,
                style(9.5, 12.0).weight(WEIGHT_LABEL),
                palette.text.as_rgba(),
                context_text_w,
            );
            canvas.blend_bitmap(&title, context_text_x, context_title_y);
            let sub = self.text.rasterize_styled(
                &ctx_sub,
                style(8.0, 11.0),
                palette.tertiary.as_rgba(),
                context_text_w,
            );
            canvas.blend_bitmap(&sub, context_text_x, context_title_y + px(13));

            self.paint_ai_chips(canvas, &chips, palette, AiChipStyle::Context, scale);
            regions.extend(chips.iter().enumerate().map(|(index, (region, _))| {
                (
                    *region,
                    DrawerAction::AiPrompt(ai_suggestions().len() + index),
                )
            }));
        }
        row_y
    }

    fn paint_ai_footer(
        &mut self,
        canvas: &mut Canvas,
        foot: Region,
        palette: &ShellPalette,
        regions: &mut Vec<(Region, DrawerAction)>,
        scale: f32,
    ) {
        let px = |value| chrome::drawer_px(value, scale);
        canvas.fill_rounded_rect(
            foot.x as f32,
            foot.y as f32,
            foot.width as f32,
            foot.height as f32,
            9.0,
            palette.card,
        );
        canvas.stroke_rounded_rect(
            foot.x as f32,
            foot.y as f32,
            foot.width as f32,
            foot.height as f32,
            9.0,
            palette.hairline,
        );
        let label = if self.ai.show_all_history {
            i18n::t(TextKey::AiHideHistory)
        } else {
            i18n::t(TextKey::AiShowHistory)
        };
        let label_style = TextStyle::new(9.5 * scale, 14.0 * scale, "Inter").weight(WEIGHT_LABEL);
        let max_label_width = foot.width as i32 - px(20) - 8;
        let label_width =
            (self.text.measure_styled(label, label_style).ceil() as i32).min(max_label_width);
        let group_width = label_width + px(20);
        self.paint_system_icon(
            canvas,
            "clock",
            Region::new(
                foot.x as i32 + (foot.width as i32 - group_width) / 2,
                foot.y as i32 + (foot.height as i32 - px(12)) / 2,
                px(12),
                px(12),
            ),
            palette.secondary,
        );
        let bitmap = self.text.rasterize_styled(
            label,
            label_style,
            palette.secondary.as_rgba(),
            label_width as f32 + 2.0,
        );
        canvas.blend_bitmap(
            &bitmap,
            foot.x as i32 + (foot.width as i32 - group_width) / 2 + px(20),
            foot.y as i32 + (foot.height as i32 - px(14)) / 2,
        );
        regions.push((foot, DrawerAction::AiShowHistory));
    }

    fn ai_chip_regions(
        &mut self,
        area: Region,
        labels: [&'static str; 3],
        kind: AiChipStyle,
        scale: f32,
    ) -> ([(Region, &'static str); 3], i32) {
        let px = |value| chrome::drawer_px(value, scale);
        let (height, pad, font, _) = kind.metrics();
        let style = TextStyle::new(font * scale, 11.0 * scale, "Inter");
        let left = area.x as i32;
        let (mut x, mut y) = (left, area.y as i32);
        let height = px(height);
        let gap = px(4);
        let chips = labels.map(|label| {
            let width = (self.text.measure_styled(label, style).ceil() as i32 + 2 * px(pad))
                .min(area.width as i32);
            if x != left && x + width > left + area.width as i32 {
                x = left;
                y += height + gap;
            }
            let region = Region::new(x, y, width, height);
            x += width + gap;
            (region, label)
        });
        (chips, y + height)
    }

    fn paint_ai_chips(
        &mut self,
        canvas: &mut Canvas,
        chips: &[(Region, &'static str); 3],
        palette: &ShellPalette,
        kind: AiChipStyle,
        scale: f32,
    ) {
        let (_, pad, font, radius) = kind.metrics();
        let pad = chrome::drawer_px(pad, scale);
        let line = chrome::drawer_px(11, scale);
        let style = TextStyle::new(font * scale, 11.0 * scale, "Inter");
        for (region, label) in chips {
            let (x, y, width, height) = (
                region.x as f32,
                region.y as f32,
                region.width as f32,
                region.height as f32,
            );
            canvas.fill_rounded_rect(x, y, width, height, radius, palette.card);
            canvas.stroke_rounded_rect(x, y, width, height, radius, palette.hairline);
            let bitmap = self.text.rasterize_styled(
                label,
                style,
                palette.secondary.as_rgba(),
                width - 2.0 * pad as f32,
            );
            canvas.blend_bitmap(
                &bitmap,
                x as i32 + pad,
                y as i32 + (height as i32 - line) / 2,
            );
        }
    }

    fn paint_drawer_notifications(
        &mut self,
        canvas: &mut Canvas,
        layout: &chrome::NotificationLayout,
        groups: &[Vec<usize>; 2],
        palette: &ShellPalette,
        paint: NotificationPaint,
    ) {
        let scale = paint.scale;
        let dnd = layout.dnd;
        let (x, y, width, height) = (
            dnd.x as i32,
            dnd.y as i32,
            dnd.width as i32,
            dnd.height as i32,
        );
        dump_region("notifications.dnd", dnd);
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            width as f32,
            height as f32,
            8.0,
            palette.card,
        );
        // `prototype.html .dnd-row`: two centred text lines, then the fixed switch.
        let title_line = chrome::drawer_px(13, scale);
        let detail_line = chrome::drawer_px(11, scale);
        let label_y = y + (height - title_line - detail_line - 1) / 2;
        let label_width = (width - 44).max(1) as f32;
        let label = self.text.rasterize_styled(
            i18n::t(TextKey::NotificationsDnd),
            TextStyle::new(9.5 * scale, 13.0 * scale, "Inter").weight(WEIGHT_LABEL),
            palette.text.as_rgba(),
            label_width,
        );
        canvas.blend_bitmap(&label, x + 5, label_y);
        let detail = self.text.rasterize_styled(
            i18n::t(TextKey::NotificationsDndDetail),
            TextStyle::new(8.0 * scale, 11.0 * scale, "Inter"),
            palette.tertiary.as_rgba(),
            label_width,
        );
        canvas.blend_bitmap(&detail, x + 5, label_y + title_line + 1);
        let switch_x = x + width - 31;
        let switch_y = y + (height - 15) / 2;
        canvas.fill_rounded_rect(
            switch_x as f32,
            switch_y as f32,
            26.0,
            15.0,
            8.0,
            if self.dnd {
                palette.accent
            } else {
                palette.button
            },
        );
        if self.settings.high_contrast && !self.dnd {
            // `.dnd-row .sw:not(.on)` needs an edge even when the off
            // fill and the card resolve to the same light surface.
            canvas.stroke_rounded_rect(
                switch_x as f32,
                switch_y as f32,
                26.0,
                15.0,
                8.0,
                palette.text,
            );
        }
        let position = self.dnd_switch.position((), self.dnd);
        let knob_x =
            aurora_ui::switch_thumb(Region::new(switch_x, switch_y, 26, 15), 11, 2, position).x
                as f32;
        let knob_y = (switch_y + 2) as f32;
        canvas.fill_rounded_rect(
            knob_x,
            knob_y,
            11.0,
            11.0,
            5.5,
            TextColor::rgba(255, 255, 255, 255),
        );
        if self.settings.high_contrast && !self.settings.dark {
            canvas.stroke_rounded_rect(knob_x, knob_y, 11.0, 11.0, 5.5, palette.text);
        }

        for (group, indices) in groups.iter().enumerate() {
            let Some(heading) = layout.headings[group] else {
                continue;
            };
            let (name, label) = match (group, layout.empty.is_some()) {
                (_, true) => ("empty", TextKey::DrawerNotifications),
                (0, false) => ("today", TextKey::Today),
                _ => ("earlier", TextKey::NotificationsEarlier),
            };
            dump_region(&format!("notifications.section.{name}"), heading);
            let unread = indices
                .iter()
                .filter(|index| !self.history.notices[**index].read)
                .count();
            let meta = if layout.empty.is_some() {
                i18n::one(TextKey::NotificationsCount, 0)
            } else if unread > 0 {
                i18n::one(TextKey::NotificationsUnread, unread)
            } else {
                String::new()
            };
            let label_style =
                TextStyle::new(10.0 * scale, 13.0 * scale, "Inter").weight(WEIGHT_TITLE);
            let meta_style = TextStyle::new(8.5 * scale, 13.0 * scale, "Inter");
            let meta_width = self.text.measure_styled(&meta, meta_style).ceil() as i32;
            let left = self.text.rasterize_styled(
                i18n::t(label),
                label_style,
                palette.text.as_rgba(),
                (heading.width as f32 - meta_width as f32 - 8.0).max(1.0),
            );
            canvas.blend_bitmap(&left, heading.x as i32, heading.y as i32);
            if !meta.is_empty() {
                let right = self.text.rasterize_styled(
                    &meta,
                    meta_style,
                    palette.tertiary.as_rgba(),
                    meta_width.max(1) as f32,
                );
                canvas.blend_bitmap(
                    &right,
                    (heading.x + heading.width) as i32 - meta_width,
                    heading.y as i32,
                );
            }
            for (&row, &index) in layout.rows[group].iter().zip(indices) {
                if row.y < layout.viewport.y + layout.viewport.height
                    && row.y + row.height > layout.viewport.y
                {
                    self.paint_notification_row(
                        canvas,
                        row,
                        index,
                        palette,
                        layout.viewport,
                        paint,
                    );
                }
            }
        }
        if let Some(empty) = layout.empty {
            dump_region("notifications.empty", empty);
            let center = (empty.x + empty.width / 2.0) as i32;
            let y = empty.y as i32 + 26; // `.notif-empty`
            self.paint_status_icon(
                canvas,
                "bell",
                Region::new(center - 11, y, 22, 22),
                22,
                palette.tertiary,
            );
            let title_y = y + 22 + 6;
            for (label, style, color, y) in [
                (
                    TextKey::NotificationsEmpty,
                    TextStyle::new(9.5 * scale, 13.0 * scale, "Inter").weight(WEIGHT_LABEL),
                    palette.secondary,
                    title_y,
                ),
                (
                    TextKey::NotificationsEmptyDetail,
                    TextStyle::new(8.0 * scale, 11.0 * scale, "Inter"),
                    palette.tertiary,
                    title_y + title_line + 4,
                ),
            ] {
                let label = i18n::t(label);
                let width = self.text.measure_styled(label, style).ceil() as i32;
                let line =
                    self.text
                        .rasterize_styled(label, style, color.as_rgba(), width.max(1) as f32);
                canvas.blend_bitmap(&line, center - width / 2, y);
            }
        }
    }

    fn paint_notification_row(
        &mut self,
        canvas: &mut Canvas,
        row: Region,
        index: usize,
        palette: &ShellPalette,
        viewport: Region,
        paint: NotificationPaint,
    ) {
        let scale = paint.scale;
        let (x, y, width, height) = (
            row.x as i32,
            row.y as i32,
            row.width as i32,
            row.height as i32,
        );
        let notice = &self.history.notices[index];
        let unread = !notice.read;
        let hovered = paint
            .pointer
            .is_some_and(|(px, py)| viewport.contains(px, py) && row.contains(px, py));
        let focused = matches!(paint.focus, Some(DrawerAction::Notice(i) | DrawerAction::DismissNotice(i)) if i == index);
        let [r, g, b, _] = palette.accent.as_rgba();
        if unread || hovered {
            canvas.fill_rounded_rect(
                x as f32,
                y as f32,
                width as f32,
                height as f32,
                8.0,
                if hovered {
                    palette.card
                } else {
                    TextColor::rgba(r, g, b, 15)
                },
            );
        }
        let icon = notice_icon(&notice.app);
        let body = if notice.body.is_empty() {
            &notice.app
        } else {
            &notice.body
        };
        let stamp = notice.stamp(paint.now);

        // `prototype.html .notif-open`: padding 5, 28 px icon, 8 px gap,
        // then 4 px unread dot and 5 px gap. The time and dismissal columns
        // keep independent widths so even a long title cannot push them out.
        let text_x = x + 50;
        let stamp_width = chrome::drawer_px(40, scale);
        let dismiss = notification_dismiss_region(row, scale);
        let text_width = (dismiss.x as i32 - 8 - stamp_width - text_x).max(1) as f32;
        let title_style = TextStyle::new(9.5 * scale, 12.0 * scale, "Inter").weight(WEIGHT_LABEL);
        let body_style = TextStyle::new(8.5 * scale, 11.0 * scale, "Inter");
        let lines = if scale > 1.0 { 2 } else { 1 };
        let (title, title_lines) = self.text.rasterize_wrapped_styled(
            &notice.title,
            title_style,
            palette.text.as_rgba(),
            text_width,
            lines,
        );
        let (body, body_lines) = self.text.rasterize_wrapped_styled(
            body,
            body_style,
            palette.tertiary.as_rgba(),
            text_width,
            lines,
        );
        let title_h = (title_lines as f32 * title_style.line_height).round() as i32;
        let body_h = (body_lines as f32 * body_style.line_height).round() as i32;
        let text_y = y + (height - title_h - body_h - 2) / 2;
        if unread {
            let dot_y = text_y + chrome::drawer_px(6, scale) - 2;
            canvas.fill_rounded_rect(
                (text_x - 9) as f32,
                dot_y as f32,
                4.0,
                4.0,
                2.0,
                if self.settings.high_contrast {
                    palette.text
                } else {
                    palette.accent
                },
            );
        }
        canvas.blend_bitmap(&title, text_x, text_y);
        canvas.blend_bitmap(&body, text_x, text_y + title_h + 2);
        let style = TextStyle::new(7.5 * scale, 10.0 * scale, "Inter").tabular(true);
        let stamp_bitmap = self.text.rasterize_styled(
            &stamp,
            style,
            palette.tertiary.as_rgba(),
            stamp_width as f32,
        );
        let rendered_width = self.text.measure_styled(&stamp, style).ceil() as i32;
        canvas.blend_bitmap(&stamp_bitmap, dismiss.x as i32 - 8 - rendered_width, y + 4);
        let tile = Region::new(x + 5, y + (height - 28) / 2, 28, 28);
        if let Some(image) = (icon != "bell").then(|| self.dock_icon(icon, 28)).flatten() {
            blit_rgba(canvas, &image, tile.x as i32, tile.y as i32, 28, 28);
        } else {
            canvas.fill_rounded_rect(tile.x as f32, tile.y as f32, 28.0, 28.0, 8.0, palette.card);
            stroke_dashed_rounded_rect(canvas, tile, 8.0, palette.hairline);
            self.paint_status_icon(canvas, "bell", tile, 14, palette.tertiary);
        }
        if hovered || focused {
            self.paint_status_icon(canvas, "close", dismiss, 12, palette.tertiary);
        }
        dump_region(&format!("notifications.row.{index}"), row);
        dump_region(&format!("notifications.dismiss.{index}"), dismiss);
        if aurora_text::LayoutDump::from_env().enabled() {
            eprintln!("notifications lines index={index} title={title_lines} body={body_lines}");
        }
    }

    fn paint_notification_footer(
        &mut self,
        canvas: &mut Canvas,
        footer: Region,
        palette: &ShellPalette,
        controls: &mut Vec<(Region, DrawerAction)>,
        scale: f32,
    ) {
        let (x, y, w, h) = (
            footer.x as i32,
            footer.y as i32,
            footer.width as i32,
            footer.height as i32,
        );
        // `prototype.html .notif-footer`: clear is a 22 px target with 6 px padding.
        let label = i18n::t(TextKey::NotificationsClearAll);
        let style = TextStyle::new(8.5 * scale, 11.0 * scale, "Inter");
        let label_width = self.text.measure_styled(label, style).ceil() as i32;
        let clear_h = chrome::drawer_px(22, scale);
        let clear_y = y + (h - clear_h) / 2;
        let enabled = !self.history.notices.is_empty();
        let mut color = palette.tertiary.as_rgba();
        if !enabled {
            // Match `.clear-btn:disabled` on the drawer surface. Glyph
            // rasterization applies its own coverage to this colour.
            let background = palette.launcher_bg.as_rgba();
            for (channel, surface) in color[..3].iter_mut().zip(background) {
                *channel = (u16::from(*channel) + u16::from(surface)).div_ceil(2) as u8;
            }
        }
        let clear = self
            .text
            .rasterize_styled(label, style, color, label_width.max(1) as f32);
        canvas.blend_bitmap(
            &clear,
            x + 6,
            clear_y + (clear_h - chrome::drawer_px(11, scale)) / 2,
        );
        if enabled {
            controls.push((
                Region::new(x, clear_y, label_width + 12, clear_h),
                DrawerAction::ClearAll,
            ));
        }

        let label = i18n::t(TextKey::NotificationsSettings);
        let style = TextStyle::new(10.0 * scale, 13.0 * scale, "Inter");
        let label_width = self.text.measure_styled(label, style).ceil() as i32;
        // `.btn`: 12 px side padding, 12 px icon and 5 px gap.
        let button_w = label_width + 41;
        let button_x = x + w - button_w;
        let button = Region::new(button_x, y, button_w, h);
        canvas.fill_rounded_rect(
            button_x as f32,
            y as f32,
            button_w as f32,
            h as f32,
            8.0,
            palette.card,
        );
        self.paint_status_icon(
            canvas,
            "settings",
            Region::new(button_x + 12, y, 12, h),
            12,
            palette.secondary,
        );
        let settings_text = self.text.rasterize_styled(
            label,
            style,
            palette.secondary.as_rgba(),
            label_width.max(1) as f32,
        );
        canvas.blend_bitmap(
            &settings_text,
            button_x + 29,
            y + (h - chrome::drawer_px(13, scale)) / 2,
        );
        controls.push((button, DrawerAction::OpenSettings));
    }

    /// The quick-settings pane: six toggle tiles, two sliders and the actions.
    fn paint_drawer_quick(
        &mut self,
        canvas: &mut Canvas,
        layout: &chrome::QuickLayout,
        palette: &ShellPalette,
        regions: &mut Vec<(Region, DrawerAction)>,
        scale: f32,
    ) {
        let pane = layout.body;
        let (x, width) = (pane.x as i32, pane.width as i32);
        let px = |size| chrome::drawer_px(size, scale);
        use quick_settings::Control;

        let network = self.network_summary();
        let bluetooth = self.bluetooth_summary();
        let accessory_accent = palette.accent;
        let dark = self.settings.dark;

        // Six tiles: Wi-Fi, Bluetooth, DND, dark, cast, power saving. The
        // design's `.q-tile` is a 66 px column: a 26 px icon box centred over
        // a 9 px/550 label, not the old icon-left/title-right row.
        let tiles = chrome::drawer_tiles(pane, 6, scale);
        let switches = [
            (
                "wifi",
                "Wi-Fi",
                self.quick_settings.powered(Control::Wifi),
                Some(DrawerAction::Switch(Control::Wifi)),
            ),
            (
                "bt",
                i18n::t(TextKey::QuickBluetooth),
                self.quick_settings.powered(Control::Bluetooth),
                Some(DrawerAction::Switch(Control::Bluetooth)),
            ),
            (
                "dnd",
                i18n::t(TextKey::QuickDnd),
                Some(self.dnd),
                Some(DrawerAction::Dnd),
            ),
            (
                "moon",
                i18n::t(TextKey::QuickDark),
                Some(dark),
                Some(DrawerAction::Dark),
            ),
            (
                "cast",
                i18n::t(TextKey::QuickCast),
                std::path::Path::new(quick_settings::MIRACAST_PROGRAM)
                    .is_file()
                    .then(|| self.quick_settings.wifi_direct())
                    .flatten()
                    .map(|connected| {
                        connected && self.running_app(quick_settings::MIRACAST_APP_ID).is_some()
                    }),
                Some(DrawerAction::Miracast),
            ),
            (
                "battery",
                i18n::t(TextKey::QuickPowerSaving),
                self.quick_settings.powered(Control::PowerSaver),
                Some(DrawerAction::Switch(Control::PowerSaver)),
            ),
        ];
        let tile_label = TextStyle::new(9.0 * scale, 12.0 * scale, "Inter").weight(TextWeight(550));
        for (tile, (glyph, title, state, action)) in tiles.iter().zip(switches) {
            if aurora_text::LayoutDump::from_env().enabled() {
                dump_region(&format!("quick.tile.{glyph}"), *tile);
            }
            let active = state.unwrap_or(false);
            // `.q-tile.disabled` in component-spec.md keeps the label and
            // glyph visible at .4 opacity and has no activation region.
            let tint = |color: TextColor| {
                let [r, g, b, a] = color.as_rgba();
                TextColor::rgba(
                    r,
                    g,
                    b,
                    if state.is_none() {
                        (u16::from(a) * 2 / 5) as u8
                    } else {
                        a
                    },
                )
            };
            let background = if active {
                TextColor::rgba(
                    accessory_accent.r(),
                    accessory_accent.g(),
                    accessory_accent.b(),
                    36,
                )
            } else {
                palette.card
            };
            canvas.fill_rounded_rect(
                tile.x as f32,
                tile.y as f32,
                tile.width as f32,
                tile.height as f32,
                QUICK_TILE_RADIUS,
                tint(background),
            );
            if active {
                canvas.stroke_rounded_rect(
                    tile.x as f32,
                    tile.y as f32,
                    tile.width as f32,
                    tile.height as f32,
                    QUICK_TILE_RADIUS,
                    TextColor::rgba(
                        accessory_accent.r(),
                        accessory_accent.g(),
                        accessory_accent.b(),
                        107,
                    ),
                );
            }
            let label_h = px(12);
            let gap = px(4);
            let icon_y = tile.y as i32 + (tile.height as i32 - 26 - label_h - gap) / 2;
            let icon_box = Region::from_floats(
                tile.x + (tile.width - 26.0) * 0.5,
                f64::from(icon_y),
                26.0,
                26.0,
            );
            canvas.fill_rounded_rect(
                icon_box.x as f32,
                icon_box.y as f32,
                26.0,
                26.0,
                7.0,
                if active {
                    palette.accent
                } else {
                    let well = if dark {
                        TextColor::rgba(255, 255, 255, 18)
                    } else {
                        TextColor::rgba(11, 26, 22, 13)
                    };
                    tint(well)
                },
            );
            self.paint_system_icon(
                canvas,
                glyph,
                Region::from_floats(icon_box.x + 6.5, icon_box.y + 6.5, 13.0, 13.0),
                if active {
                    palette.on_accent
                } else {
                    tint(palette.secondary)
                },
            );
            let available = (tile.width as f32 - 8.0).max(1.0);
            let text_width = self
                .text
                .measure_styled(title, tile_label)
                .ceil()
                .min(available) as i32;
            let bitmap = self.text.rasterize_styled(
                title,
                tile_label,
                if active {
                    palette.text.as_rgba()
                } else {
                    tint(palette.secondary).as_rgba()
                },
                available,
            );
            canvas.blend_bitmap(
                &bitmap,
                tile.x as i32 + (tile.width as i32 - text_width) / 2,
                icon_y + 26 + gap,
            );
            if state.is_some()
                && let Some(action) = action
            {
                regions.push((*tile, action));
            }
        }

        // Two level sliders over the real device state. The design's `.slider`
        // has no word caption: a 13 px icon, the 4 px track and the value.
        let volume = self.volume_cache.state();
        let brightness = self.brightness_cache.state().map(|device| device.percent());
        let levels = [
            (SliderKind::Brightness, brightness, "brightness"),
            (SliderKind::Volume, volume.map(|v| v.volume), "volume"),
        ];
        for (row, (kind, level, glyph)) in levels.into_iter().enumerate() {
            // A dragging slider shows where the pointer put it, not the cached
            // device value: the write is asynchronous, and a slider that
            // snapped back under the finger would feel broken.
            let shown = self
                .slider_drag
                .as_ref()
                .filter(|drag| drag.kind == kind)
                .map(|drag| drag.last)
                .or(level);
            let row_h = px(chrome::SLIDER_ROW_H);
            let track = layout.tracks[row];
            let row_y = track.y as i32 - (row_h - chrome::SLIDER_TRACK_H) / 2;
            if aurora_text::LayoutDump::from_env().enabled() {
                dump_region(&format!("quick.slider.{glyph}"), track);
            }
            self.paint_system_icon(
                canvas,
                glyph,
                Region::new(x + 3, row_y + (row_h - 13) / 2, 13, 13),
                if level.is_some() {
                    palette.secondary
                } else {
                    palette.tertiary
                },
            );

            // The track, then the filled part, then a white thumb.
            canvas.fill_rounded_rect(
                track.x as f32,
                track.y as f32,
                track.width as f32,
                track.height as f32,
                2.0,
                TextColor::rgba(140, 150, 165, 61),
            );
            if let Some(percent) = shown {
                let thumb_x = chrome::slider_thumb_x(track, percent);
                canvas.fill_rounded_rect(
                    track.x as f32,
                    track.y as f32,
                    (thumb_x - track.x) as f32,
                    track.height as f32,
                    2.0,
                    palette.accent,
                );
                let thumb = chrome::SLIDER_THUMB as f32;
                let thumb_left = thumb_x as f32 - thumb * 0.5;
                let thumb_top = track.y as f32 - (thumb - track.height as f32) * 0.5;
                canvas.fill_rounded_rect(
                    thumb_left,
                    thumb_top,
                    thumb,
                    thumb,
                    thumb * 0.5,
                    TextColor::rgba(255, 255, 255, 255),
                );
                if self.settings.high_contrast || !dark {
                    canvas.stroke_rounded_rect(
                        thumb_left,
                        thumb_top,
                        thumb,
                        thumb,
                        thumb * 0.5,
                        if self.settings.high_contrast {
                            palette.text
                        } else {
                            palette.tertiary
                        },
                    );
                }
            }
            // The readout: the level, or a dash when there is no device. A
            // slider without a device is still draggable in appearance only;
            // the hit test below skips it.
            let value_text = match shown {
                Some(percent) => format!("{percent}%"),
                None => "—".to_string(),
            };
            let value_style = TextStyle::new(8.5 * scale, 11.0 * scale, "Inter").tabular(true);
            let value_w = px(chrome::SLIDER_VALUE_W);
            let value_width = self.text.measure_styled(&value_text, value_style).ceil() as i32;
            let value_bitmap = self.text.rasterize_styled(
                &value_text,
                value_style,
                palette.tertiary.as_rgba(),
                value_w as f32,
            );
            canvas.blend_bitmap(
                &value_bitmap,
                (track.x + track.width) as i32 + chrome::SLIDER_VALUE_GAP + value_w - value_width,
                row_y + (row_h - px(11)) / 2,
            );
            if level.is_some() {
                regions.push((
                    Region::new(x, row_y, width, row_h),
                    DrawerAction::Slider(kind),
                ));
            }
        }

        // Media card: `prototype.html`'s `.media-card` when a player exists,
        // `shell-states.html`'s `.media-empty` when none does. The empty strip
        // is 52 px, dashed, and deliberately has no album tile or transport
        // buttons; the following section moves up by the real card height.
        let snapshot = self.media.snapshot.clone();
        let art = self.media.art.clone();
        let media = layout.media;
        let (media_y, media_h) = (media.y as i32, media.height as i32);
        dump_region("quick.media", media);

        if let Some(snapshot) = snapshot.as_ref() {
            canvas.fill_rounded_rect(
                media.x as f32,
                media.y as f32,
                media.width as f32,
                media.height as f32,
                chrome::MEDIA_RADIUS,
                palette.card,
            );
            canvas.stroke_rounded_rect(
                media.x as f32,
                media.y as f32,
                media.width as f32,
                media.height as f32,
                chrome::MEDIA_RADIUS,
                palette.hairline,
            );
            let album = chrome::media_album(media);
            if let Some(art) = art.as_ref() {
                blit_cover(
                    canvas,
                    art,
                    album.x as i32,
                    album.y as i32,
                    chrome::MEDIA_ALBUM,
                    chrome::MEDIA_ALBUM_RADIUS,
                );
            } else {
                paint_album_placeholder(canvas, album, chrome::MEDIA_ALBUM_RADIUS);
            }

            // `.media-card` is `box-sizing:border-box`: border 1 + padding 9 +
            // album 34 + gap 9 puts the text at x+53, not x+52.
            let controls = chrome::media_controls(media, scale);
            let text_x = media.x as i32
                + chrome::MEDIA_BORDER
                + chrome::MEDIA_PAD
                + chrome::MEDIA_ALBUM
                + chrome::MEDIA_PAD;
            let text_width = (controls[0].x - f64::from(text_x) - 9.0).max(1.0) as f32;
            let text_y = media_y + (media_h - px(12) - px(11) - 1) / 2;
            let media_title = self.text.rasterize_styled(
                &snapshot.title,
                TextStyle::new(9.5 * scale, 12.0 * scale, "Inter").weight(WEIGHT_LABEL),
                palette.text.as_rgba(),
                text_width,
            );
            canvas.blend_bitmap(&media_title, text_x, text_y);
            let media_sub = self.text.rasterize_styled(
                &snapshot.subtitle(),
                TextStyle::new(8.0 * scale, 11.0 * scale, "Inter"),
                palette.tertiary.as_rgba(),
                text_width,
            );
            canvas.blend_bitmap(&media_sub, text_x, text_y + px(12) + 1);

            // `.mctrl`: previous, play/pause, next. The design's glyphs are
            // 11 px, and the `.play` triangle is 9 px. `Can*` decides both the
            // ink and whether the button has a hit region at all; a click the
            // player forbids must do nothing rather than produce a D-Bus error.
            let actions = [
                MediaControl::Previous,
                MediaControl::PlayPause,
                MediaControl::Next,
            ];
            let glyphs = [("prev", false), ("play", true), ("next", false)];
            let playing = snapshot.status == aurora_mpris::PlaybackStatus::Playing;
            for (index, (button, (glyph, is_play))) in
                controls.iter().zip(glyphs.iter()).enumerate()
            {
                let action = actions[index];
                let allowed = snapshot.allows(action);
                if *is_play {
                    // `.mctrl .play`: the text colour becomes the circle and
                    // `--win` becomes the glyph. A disabled circle keeps the
                    // shape but drops to the card's button tint.
                    canvas.fill_rounded_rect(
                        button.x as f32,
                        button.y as f32,
                        button.width as f32,
                        button.height as f32,
                        button.width as f32 * 0.5,
                        if allowed {
                            palette.text
                        } else {
                            palette.button
                        },
                    );
                    let glyph = if playing { "pause" } else { "play" };
                    self.paint_status_icon(
                        canvas,
                        glyph,
                        *button,
                        9,
                        if allowed {
                            palette.win
                        } else {
                            palette.tertiary
                        },
                    );
                } else {
                    self.paint_status_icon(
                        canvas,
                        glyph,
                        *button,
                        11,
                        if allowed {
                            palette.secondary
                        } else {
                            palette.tertiary
                        },
                    );
                }
                if allowed {
                    regions.push((*button, DrawerAction::Media(action)));
                }
            }
        } else {
            // `.media-empty`: 52 px, radius 10, 1 px dashed `--hairline`, a
            // 26 px `--card` icon well and the note glyph at 12 px. No album
            // and no controls; the design removes the whole transport strip.
            stroke_dashed_rounded_rect(canvas, media, chrome::MEDIA_EMPTY_RADIUS, palette.hairline);
            let icon = chrome::media_empty_icon(media);
            canvas.fill_rounded_rect(
                icon.x as f32,
                icon.y as f32,
                icon.width as f32,
                icon.height as f32,
                chrome::MEDIA_EMPTY_ICON_RADIUS,
                palette.card,
            );
            self.paint_status_icon(
                canvas,
                "music",
                icon,
                chrome::MEDIA_EMPTY_GLYPH,
                palette.tertiary,
            );
            let text_x = media.x as i32 + chrome::MEDIA_EMPTY_TEXT_X;
            let text_y = media_y + (media_h - 2 * px(11) - 1) / 2;
            let text_width =
                (media.width - f64::from(chrome::MEDIA_EMPTY_TEXT_X) - 11.0).max(40.0) as f32;
            let title = self.text.rasterize_styled(
                i18n::t(TextKey::QuickMediaEmpty),
                TextStyle::new(8.5 * scale, 11.0 * scale, "Inter").weight(WEIGHT_LABEL),
                palette.secondary.as_rgba(),
                text_width,
            );
            canvas.blend_bitmap(&title, text_x, text_y);
            // The delivery's full sentence ("…打开音乐或视频后显示控制。") has
            // no nine-language string yet. Use the existing short line rather
            // than inventing translations; the missing copy is a design TODO.
            let body = self.text.rasterize_styled(
                i18n::t(TextKey::LockNoPlayer),
                TextStyle::new(8.5 * scale, 11.0 * scale, "Inter"),
                palette.tertiary.as_rgba(),
                text_width,
            );
            canvas.blend_bitmap(&body, text_x, text_y + px(11) + 1);
        }

        // Connection section: the design's `.dr-sec` and two 42 px rows.
        let connections_y = layout.connections_heading;
        let heading = self.text.rasterize_styled(
            i18n::t(TextKey::DrawerConnections),
            TextStyle::new(10.0 * scale, 13.0 * scale, "Inter").weight(WEIGHT_TITLE),
            palette.text.as_rgba(),
            width as f32 * 0.38,
        );
        canvas.blend_bitmap(&heading, x + 2, connections_y);
        let note_style = TextStyle::new(8.5 * scale, 13.0 * scale, "Inter");
        let note_width = self
            .text
            .measure_styled(&network, note_style)
            .ceil()
            .min(width as f32 * 0.6) as i32;
        let note = self.text.rasterize_styled(
            &network,
            note_style,
            palette.tertiary.as_rgba(),
            note_width.max(1) as f32,
        );
        canvas.blend_bitmap(&note, x + width - note_width - 2, connections_y);

        let connected = !network.starts_with("Offline");
        let connection_rows = [
            (
                "monitor",
                network.clone(),
                if connected {
                    i18n::one(TextKey::Connected, &network)
                } else {
                    i18n::t(TextKey::WifiOffline).to_string()
                },
                if connected {
                    i18n::t(TextKey::DrawerStable)
                } else {
                    i18n::t(TextKey::NotConnected)
                },
            ),
            (
                "bt",
                i18n::t(TextKey::QuickBluetooth).to_string(),
                bluetooth
                    .clone()
                    .unwrap_or_else(|| i18n::t(TextKey::NoBluetoothDevice).to_string()),
                if self.quick_settings.powered(Control::Bluetooth) == Some(true) {
                    i18n::t(TextKey::On)
                } else {
                    i18n::t(TextKey::Off)
                },
            ),
        ];
        for (index, (glyph, title, detail, right)) in connection_rows.iter().enumerate() {
            let row = layout.connections[index];
            let row_h = row.height as i32;
            let tile = Region::new(row.x as i32 + 4, row.y as i32 + (row_h - 24) / 2, 24, 24);
            canvas.fill_rounded_rect(tile.x as f32, tile.y as f32, 24.0, 24.0, 7.0, palette.card);
            self.paint_system_icon(
                canvas,
                glyph,
                Region::new(tile.x as i32 + 5, tile.y as i32 + 5, 14, 14),
                palette.secondary,
            );
            let right_style = TextStyle::new(7.5 * scale, 10.0 * scale, "Inter");
            let right_width = self
                .text
                .measure_styled(right, right_style)
                .ceil()
                .min(row.width as f32 * 0.4) as i32;
            let text_width = (row.width as i32 - 36 - right_width - 10).max(1) as f32;
            let text_y = row.y as i32 + (row_h - px(12) - px(11) - 1) / 2;
            let title_bitmap = self.text.rasterize_styled(
                title,
                TextStyle::new(9.5 * scale, 12.0 * scale, "Inter").weight(WEIGHT_LABEL),
                palette.text.as_rgba(),
                text_width,
            );
            canvas.blend_bitmap(&title_bitmap, row.x as i32 + 36, text_y);
            let detail_bitmap = self.text.rasterize_styled(
                detail,
                TextStyle::new(8.0 * scale, 11.0 * scale, "Inter"),
                palette.tertiary.as_rgba(),
                text_width,
            );
            canvas.blend_bitmap(&detail_bitmap, row.x as i32 + 36, text_y + px(12) + 1);
            let right_bitmap = self.text.rasterize_styled(
                right,
                right_style,
                palette.tertiary.as_rgba(),
                (right_width + 2) as f32,
            );
            canvas.blend_bitmap(
                &right_bitmap,
                (row.x + row.width) as i32 - right_width - 2,
                row.y as i32 + px(7),
            );
            regions.push((row, DrawerAction::QuickConnection(index)));
            if aurora_text::LayoutDump::from_env().enabled() {
                dump_region(&format!("quick.connection.{index}"), row);
            }
        }
    }

    fn paint_quick_footer(
        &mut self,
        canvas: &mut Canvas,
        footer: Region,
        palette: &ShellPalette,
        regions: &mut Vec<(Region, DrawerAction)>,
        scale: f32,
    ) {
        let (x, y, width, height) = (
            footer.x as i32,
            footer.y as i32,
            footer.width as i32,
            footer.height as i32,
        );
        let gap = 6; // `prototype.html .quick-footer`
        let first = (width - gap) / 2;
        for (index, (glyph, title, action)) in [
            (
                "settings",
                i18n::t(TextKey::QuickAllSettings),
                DrawerAction::OpenSettings,
            ),
            ("lock", i18n::t(TextKey::QuickLock), DrawerAction::Lock),
        ]
        .into_iter()
        .enumerate()
        {
            let button = if index == 0 {
                Region::new(x, y, first, height)
            } else {
                Region::new(x + first + gap, y, width - first - gap, height)
            };
            canvas.fill_rounded_rect(
                button.x as f32,
                button.y as f32,
                button.width as f32,
                button.height as f32,
                8.0,
                palette.card,
            );
            let style = TextStyle::new(10.0 * scale, 13.0 * scale, "Inter");
            let text_width = self
                .text
                .measure_styled(title, style)
                .ceil()
                .min((button.width as f32 - 25.0).max(1.0)) as i32;
            let group_width = 12 + 5 + text_width;
            let start = button.x as i32 + (button.width as i32 - group_width) / 2;
            self.paint_system_icon(
                canvas,
                glyph,
                Region::new(start, y + (height - 12) / 2, 12, 12),
                palette.secondary,
            );
            let bitmap = self.text.rasterize_styled(
                title,
                style,
                palette.text.as_rgba(),
                (text_width + 2) as f32,
            );
            canvas.blend_bitmap(
                &bitmap,
                start + 17,
                y + (height - chrome::drawer_px(13, scale)) / 2,
            );
            regions.push((button, action));
        }
    }

    // --- AI tab and permission modal --------------------------------------

    /// Ask the service for the history once per drawer visit.
    fn request_ai_history(&mut self) {
        if self.ai.history_requested {
            return;
        }
        let Some(client) = self.ai.client.as_ref() else {
            return;
        };
        match client.send(&AiRequest::History { limit: 20 }) {
            Ok(()) => self.ai.history_requested = true,
            Err(error) => self.ai.error = Some(i18n::error(TextKey::AiHistoryReadFailed, error)),
        }
    }

    /// Send a prompt to the planner. The reply arrives on the calloop channel.
    fn submit_ai(&mut self, prompt: String) {
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        let Some(client) = self.ai.client.as_ref() else {
            self.ai.error = Some(i18n::t(TextKey::AiNotRunning).to_string());
            let _ = self.draw_drawer();
            return;
        };
        match client.send(&AiRequest::Plan { prompt }) {
            Ok(()) => {
                self.ai.error = None;
                self.ai.input.clear();
                eprintln!("ai plan requested");
            }
            Err(error) => self.ai.error = Some(i18n::error(TextKey::AiPlanFailed, error)),
        }
        if let Err(error) = self.draw_drawer() {
            eprintln!("drawer draw failed: {error:?}");
        }
    }

    /// Take the poller's latest answer.
    ///
    /// The card reads the snapshot on every frame; this only stores it and
    /// leaves a line the integration test can assert on. Logging on change
    /// rather than per poll keeps a quiet session quiet while still proving
    /// the player name, track and state reached the shell.
    fn handle_media_event(&mut self, event: media::Event) {
        let changed = self.media.snapshot != event.snapshot || !self.media.reported;
        self.media.reported = true;
        self.media.snapshot = event.snapshot;
        self.media.art = event.art;
        if !changed {
            return;
        }
        match &self.media.snapshot {
            Some(snapshot) => eprintln!(
                "media card: player={} status={} title={:?} artist={:?} album={:?}",
                snapshot.player,
                snapshot.status.as_str(),
                snapshot.title,
                snapshot.artists.join(", "),
                snapshot.album.as_deref().unwrap_or("")
            ),
            None => eprintln!("media card: none"),
        }
    }

    fn handle_ai_event(&mut self, event: ai_client::Event, qh: &QueueHandle<Self>) {
        // Set when a `Progress` line changed the card; the draw below is what
        // makes the new count visible, so the scene test waits for the "drawn"
        // line rather than the state-only one.
        let mut drawn_progress = None;
        match event {
            ai_client::Event::Disconnected => {
                self.ai.client = None;
                self.ai.pending = None;
                self.ai.run = None;
                self.ai.undo = None;
                self.ai.history_requested = false;
                self.ai.error = Some(i18n::t(TextKey::AiDisconnected).to_string());
                self.close_ai_modal();
            }
            ai_client::Event::Response(response) => {
                match *response {
                    AiResponse::Plan { plan, nonce } => {
                        self.ai.error = None;
                        self.ai.pending = Some(AiPending {
                            plan: plan.clone(),
                            nonce: nonce.clone(),
                        });
                        if let Err(error) = self.open_ai_modal(plan, qh) {
                            self.ai.pending = None;
                            self.ai.error = Some(i18n::error(TextKey::AiApprovalFailed, error));
                        }
                    }
                    AiResponse::Started { total, .. } => {
                        if let Some(run) = self.ai.run.as_mut() {
                            run.done = 0;
                            run.total = total;
                            eprintln!(
                                "ai progress: done=0 total={total} summary={:?}",
                                run.plan.summary
                            );
                        }
                    }
                    AiResponse::Progress {
                        plan_id,
                        done,
                        total,
                        detail,
                    } => {
                        // A plan can only belong to the run the shell approved;
                        // an old service event must not replace a newer plan's
                        // card.
                        if let Some(run) = self.ai.run.as_mut()
                            && run.plan.id == plan_id
                        {
                            run.done = done;
                            run.total = total;
                            run.recent.push(detail.clone());
                            if run.recent.len() > 2 {
                                run.recent.remove(0);
                            }
                            eprintln!(
                                "ai progress: done={done} total={total} detail={detail:?} background={}",
                                run.background
                            );
                            drawn_progress = Some(done);
                        }
                    }
                    AiResponse::Done {
                        plan_id,
                        summary,
                        undo,
                    } => {
                        let ours = self
                            .ai
                            .run
                            .as_ref()
                            .is_some_and(|run| run.plan.id == plan_id);
                        if ours || self.ai.run.is_none() {
                            self.ai.run = None;
                        }
                        self.ai.pending = None;
                        self.close_ai_modal();
                        // Only the newest completion may claim the undo row;
                        // an older offer is superseded by this one whether or
                        // not the service still holds it.
                        self.ai.undo = undo.map(|_| AiUndo {
                            plan_id: plan_id.clone(),
                            at: Instant::now(),
                        });
                        self.ai.history_requested = false;
                        self.request_ai_history();
                        eprintln!(
                            "ai done: plan={plan_id} summary={summary:?} undo={}",
                            self.ai.undo.is_some()
                        );
                        self.show_notification(
                            "Aurora AI".to_string(),
                            i18n::one(TextKey::AiCompleted, summary),
                            qh,
                        );
                    }
                    AiResponse::Cancelled { plan_id, detail } => {
                        if self
                            .ai
                            .run
                            .as_ref()
                            .is_some_and(|run| run.plan.id == plan_id)
                        {
                            self.ai.run = None;
                        }
                        self.ai.pending = None;
                        self.close_ai_modal();
                        eprintln!("ai cancelled: {detail}");
                        self.ai.history_requested = false;
                        self.request_ai_history();
                    }
                    AiResponse::Error { plan_id, message } => {
                        // An execution error closes the modal; a planning error
                        // has no modal yet and just appears in the tab.
                        if self.ai.pending.as_ref().is_some_and(|pending| {
                            plan_id.as_deref() == Some(pending.plan.id.as_str())
                        }) || plan_id.is_none()
                        {
                            self.ai.pending = None;
                            self.close_ai_modal();
                        }
                        if self
                            .ai
                            .run
                            .as_ref()
                            .is_some_and(|run| plan_id.as_deref() == Some(run.plan.id.as_str()))
                        {
                            self.ai.run = None;
                        }
                        // A failed undo leaves the offer in the service no
                        // longer usable; drop the control rather than repeat it.
                        if self
                            .ai
                            .undo
                            .as_ref()
                            .is_some_and(|undo| plan_id.as_deref() == Some(undo.plan_id.as_str()))
                        {
                            self.ai.undo = None;
                        }
                        self.ai.error = Some(message);
                        self.ai.history_requested = false;
                        self.request_ai_history();
                    }
                    AiResponse::History { entries } => {
                        self.ai.history = entries;
                        self.ai.history_requested = false;
                    }
                    AiResponse::Undone { plan_id, detail } => {
                        if self
                            .ai
                            .undo
                            .as_ref()
                            .is_some_and(|undo| undo.plan_id == plan_id)
                        {
                            self.ai.undo = None;
                        }
                        self.ai.error = None;
                        eprintln!("ai undone: {detail}");
                        self.ai.history_requested = false;
                        self.request_ai_history();
                        self.show_notification(
                            "Aurora AI".to_string(),
                            i18n::one(TextKey::AiUndoCompleted, detail),
                            qh,
                        );
                    }
                }
            }
        }
        if let Err(error) = self.draw_drawer() {
            eprintln!("drawer draw failed: {error:?}");
        } else if let Some(done) = drawn_progress {
            // Send the new drawer buffer before the test's control-socket
            // barrier; the calloop dispatch flushes after this callback, which
            // is too late for a screenshot taken in the same frame.
            let _ = self.wayland.flush();
            #[cfg(debug_assertions)]
            if std::env::var_os("AURORA_AI_TEST_SYNC").is_some() {
                debug_sync_drawer();
            }
            eprintln!("ai progress drawn: done={done}");
        }
        if self.ai.modal.is_some()
            && let Err(error) = self.draw_ai_modal()
        {
            eprintln!("AI modal draw failed: {error:?}");
        }
    }

    fn open_ai_modal(&mut self, plan: AiPlan, qh: &QueueHandle<Self>) -> Result<()> {
        if self.ai.modal.is_some() {
            self.close_ai_modal();
        }
        let (width, height) = self.screen_size;
        let surface = self.compositor_state.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("aurora-ai-modal"),
            None,
        );
        // The scrim must cover the whole output. An unanchored surface with an
        // explicit size can be composited as a centred rectangle (which is
        // what the first screenshot showed); all four anchors plus 0x0 asks
        // layer-shell for the output size itself.
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_size(0, 0);
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.commit();
        let pool = SlotPool::new((width as usize * height as usize * 4).max(1), &self.shm)
            .context("creating the AI modal pool")?;
        let card_height = 187 + 34 * plan.steps.len().max(1) as i32;
        let card = Region::new(
            (width as i32 - 520) / 2,
            (height as i32 - card_height) / 2,
            520,
            card_height,
        );
        self.ai.modal = Some(AiModal {
            feedback: aurora_ui::Feedback::default(),
            surface: layer,
            pool,
            width,
            height,
            plan,
            regions: Vec::new(),
            card,
            focus: AiModalAction::Cancel,
            configured: false,
        });
        eprintln!("ai modal open");
        Ok(())
    }

    fn close_ai_modal(&mut self) {
        if self.ai.modal.take().is_some() {
            eprintln!("ai modal closed");
        }
        // Destroying the exclusive modal clears the compositor's layer focus.
        // Re-assert the drawer's exclusive interactivity so the prompt field
        // keeps receiving keys after a cancel or a completed plan.
        if let Some(drawer) = self.drawer.as_mut() {
            drawer
                .surface
                .set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            drawer.surface.commit();
        }
    }

    /// Cancel the pending plan both locally and in the service.
    fn cancel_ai(&mut self) {
        if let Some(pending) = self.ai.pending.take()
            && let Some(client) = self.ai.client.as_ref()
            && let Err(error) = client.send(&AiRequest::Cancel {
                plan_id: pending.plan.id.clone(),
            })
        {
            eprintln!("ai cancel failed: {error}");
        }
        self.close_ai_modal();
        if let Err(error) = self.draw_drawer() {
            eprintln!("drawer draw failed: {error:?}");
        }
    }

    /// The progress card's 撤销: stop the running plan and let the service
    /// roll back what it already completed.
    fn cancel_ai_run(&mut self) {
        let Some(run) = self.ai.run.take() else {
            return;
        };
        let plan_id = run.plan.id;
        match self.ai.client.as_ref() {
            Some(client) => match client.send(&AiRequest::Cancel {
                plan_id: plan_id.clone(),
            }) {
                Ok(()) => eprintln!("ai cancel requested: {plan_id}"),
                Err(error) => {
                    self.ai.error = Some(i18n::error(TextKey::AiExecFailed, error));
                }
            },
            None => self.ai.error = Some(i18n::t(TextKey::AiDisconnected).to_string()),
        }
        // The service's Cancelled response refreshes the history with the
        // rolled-back entry; the card itself is gone immediately so a second
        // click cannot aim at a stale plan.
        self.ai.history_requested = false;
        self.request_ai_history();
        if let Err(error) = self.draw_drawer() {
            eprintln!("drawer draw failed: {error:?}");
        }
    }

    /// 后台运行: hide the card and let the plan finish. The run stays in
    /// `self.ai.run` so Progress can update the count and the completion toast
    /// still fires, but `background` keeps the card out of the pane.
    fn background_ai_run(&mut self) {
        let Some(run) = self.ai.run.as_mut() else {
            return;
        };
        run.background = true;
        eprintln!("ai run backgrounded: {}", run.plan.id);
        if let Err(error) = self.draw_drawer() {
            eprintln!("drawer draw failed: {error:?}");
        }
    }

    /// Reverse the newest completed plan from its history row.
    fn undo_ai(&mut self) {
        let Some(undo) = self.ai.undo.take() else {
            return;
        };
        match self.ai.client.as_ref() {
            Some(client) => match client.send(&AiRequest::Undo {
                plan_id: undo.plan_id.clone(),
            }) {
                Ok(()) => eprintln!("ai undo requested: {}", undo.plan_id),
                Err(error) => {
                    self.ai.error = Some(i18n::error(TextKey::AiExecFailed, error));
                }
            },
            None => self.ai.error = Some(i18n::t(TextKey::AiDisconnected).to_string()),
        }
        if let Err(error) = self.draw_drawer() {
            eprintln!("drawer draw failed: {error:?}");
        }
    }

    /// The newest history row, when it is the plan the service offered to undo
    /// and the five-minute promise has not expired.
    fn ai_undo_row(&self) -> Option<&AiHistoryEntry> {
        let undo = self.ai.undo.as_ref()?;
        if undo.at.elapsed() > AI_UNDO_WINDOW {
            return None;
        }
        self.ai
            .history
            .first()
            .filter(|entry| entry.plan_id == undo.plan_id && entry.status == "done")
    }

    fn allow_ai(&mut self) {
        let Some(pending) = self.ai.pending.take() else {
            self.close_ai_modal();
            return;
        };
        if let Some(client) = self.ai.client.as_ref() {
            let request = AiRequest::Execute {
                plan_id: pending.plan.id.clone(),
                nonce: pending.nonce.clone(),
            };
            match client.send(&request) {
                Ok(()) => {
                    // Keep the plan: the card paints its summary and the next
                    // action's real path while the service works through it.
                    self.ai.run = Some(AiRun::new(pending.plan));
                    self.ai.error = None;
                    eprintln!("ai execute approved");
                }
                Err(error) => self.ai.error = Some(i18n::error(TextKey::AiExecFailed, error)),
            }
        } else {
            self.ai.error = Some(i18n::t(TextKey::AiDisconnected).to_string());
        }
        self.close_ai_modal();
        if let Err(error) = self.draw_drawer() {
            eprintln!("drawer draw failed: {error:?}");
        }
    }

    fn draw_ai_modal(&mut self) -> Result<()> {
        let Some(modal) = self.ai.modal.as_ref() else {
            return Ok(());
        };
        let (width, height) = (modal.width as i32, modal.height as i32);
        let card = modal.card;
        let focus = modal.focus;
        let plan = modal.plan.clone();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let palette = self.palette();
        let mut canvas = Canvas::new_transparent(width, height);
        canvas.fill_rect(0, 0, width, height, TextColor::rgba(0x02, 0x05, 0x06, 0x80));
        canvas.fill_rounded_rect(
            card.x as f32,
            card.y as f32,
            card.width as f32,
            card.height as f32,
            20.0,
            TextColor::rgba(
                theme.glass_strong[0],
                theme.glass_strong[1],
                theme.glass_strong[2],
                theme.glass_strong[3],
            ),
        );
        canvas.stroke_rounded_rect(
            card.x as f32,
            card.y as f32,
            card.width as f32,
            card.height as f32,
            20.0,
            palette.glass_border,
        );

        let mut regions = Vec::new();
        let x = card.x as i32;
        let y = card.y as i32;
        let accent = palette.accent;

        // Header: 32 px orb, two title lines, close button.
        let orb = Region::new(x + 18, y + 18, 32, 32);
        canvas.fill_rounded_rect_with(
            orb.x as f32,
            orb.y as f32,
            orb.width as f32,
            orb.height as f32,
            10.0,
            |px, py| {
                let t = ((px - orb.x as f32 + py - orb.y as f32) / 64.0).clamp(0.0, 1.0);
                let (a, b, u) = if t < 0.55 {
                    ((0x40u8, 0x6Eu8, 0xFFu8), (0x8Bu8, 0x5Cu8, 0xF6u8), t / 0.55)
                } else {
                    (
                        (0x8Bu8, 0x5Cu8, 0xF6u8),
                        (0x22u8, 0xC5u8, 0x8Au8),
                        (t - 0.55) / 0.45,
                    )
                };
                let mix = |p: u8, q: u8| (p as f32 + (q as f32 - p as f32) * u).round() as u8;
                TextColor::rgba(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2), 255)
            },
        );
        self.paint_system_icon(
            &mut canvas,
            "aurora",
            Region::new(orb.x as i32 + 8, orb.y as i32 + 8, 16, 16),
            TextColor::rgba(255, 255, 255, 255),
        );
        let title = self.text.rasterize_styled(
            i18n::t(TextKey::AiModalTitle),
            TextStyle::new(13.0, 17.0, "Inter").weight(WEIGHT_TITLE),
            palette.text.as_rgba(),
            360.0,
        );
        canvas.blend_bitmap(&title, x + 60, y + 17);
        let subtitle = self.text.rasterize_styled(
            i18n::t(TextKey::AiModalSubtitle),
            TextStyle::new(9.0, 12.0, "Inter"),
            palette.tertiary.as_rgba(),
            260.0,
        );
        canvas.blend_bitmap(&subtitle, x + 60, y + 35);

        let close = Region::new(card.x as i32 + card.width as i32 - 42, y + 18, 24, 24);
        canvas.fill_rounded_rect(
            close.x as f32,
            close.y as f32,
            close.width as f32,
            close.height as f32,
            6.0,
            palette.button_dim,
        );
        let close_glyph =
            self.text
                .rasterize("×", 15.0, 17.0, "Inter", palette.secondary.as_rgba(), 24.0);
        canvas.blend_bitmap(&close_glyph, close.x as i32 + 7, close.y as i32 + 3);
        regions.push((close, AiModalAction::Close));

        // The query, verbatim.
        let query = Region::new(x + 18, y + 60, card.width as i32 - 36, 32);
        canvas.fill_rounded_rect(
            query.x as f32,
            query.y as f32,
            query.width as f32,
            query.height as f32,
            9.0,
            palette.card,
        );
        canvas.stroke_rounded_rect(
            query.x as f32,
            query.y as f32,
            query.width as f32,
            query.height as f32,
            9.0,
            palette.hairline,
        );
        let prompt = self.text.rasterize_styled(
            &plan.prompt,
            TextStyle::new(10.5, 16.0, "Inter"),
            palette.secondary.as_rgba(),
            query.width as f32 - 22.0,
        );
        canvas.blend_bitmap(&prompt, query.x as i32 + 11, query.y as i32 + 9);

        // The plan's steps, one 34 px row each. The service generates four
        // steps for the tidy plan with real counts and paths; the label gets
        // whatever room the scope leaves, so it is ellipsized by its own
        // boundary rather than running under the buttons.
        let mut step_y = query.y as i32 + 32 + 10;
        for step in &plan.steps {
            let icon = Region::new(x + 18, step_y + 11, 12, 12);
            self.paint_system_icon(
                &mut canvas,
                match step.icon.as_str() {
                    "search" => "search",
                    "folder" => "folder",
                    "arrow-right" => "arrow-right",
                    "download" => "download",
                    "shield" => "shield",
                    "image" => "image",
                    "monitor" => "monitor",
                    _ => "settings",
                },
                icon,
                accent,
            );
            let scope_style = TextStyle::new(8.0, 11.0, "Inter");
            let scope_width = self.text.measure_styled(&step.scope, scope_style).ceil() as i32;
            // 18 px card edge + 38 px label start + a 12 px gap before the
            // right-aligned scope.
            let label_width = (card.width as i32 - 38 - 18 - scope_width - 12).max(120);
            let label = self.text.rasterize_styled(
                &step.label,
                TextStyle::new(9.5, 14.0, "Inter"),
                palette.secondary.as_rgba(),
                label_width as f32,
            );
            canvas.blend_bitmap(&label, x + 38, step_y + 10);
            let scope = self.text.rasterize_styled(
                &step.scope,
                scope_style,
                palette.tertiary.as_rgba(),
                160.0,
            );
            canvas.blend_bitmap(
                &scope,
                x + card.width as i32 - 18 - scope_width,
                step_y + 12,
            );
            step_y += 34;
        }

        // The scope note. A plan that moves or renames real files must not
        // claim to stay inside the App Space: the delivered ai-plan screen
        // itself shows ~/下载 → ~/文稿/项目 while its footer says App Space.
        let note_y = step_y + 9;
        self.paint_system_icon(
            &mut canvas,
            "shield",
            Region::new(x + 18, note_y + 1, 11, 11),
            accent,
        );
        let note = self.text.rasterize_styled(
            i18n::t(ai_modal_scope_key(&plan)),
            TextStyle::new(8.5, 12.0, "Inter"),
            palette.tertiary.as_rgba(),
            card.width as f32 - 54.0,
        );
        canvas.blend_bitmap(&note, x + 34, note_y);

        // Footer buttons: cancel on the left of allow, both right-aligned.
        let foot_y = note_y + 12 + 14;
        let allow_style = TextStyle::new(10.0, 14.0, "Inter").weight(WEIGHT_LABEL);
        let allow_text = i18n::t(TextKey::AiAllow);
        let allow_text_width = self.text.measure_styled(allow_text, allow_style).ceil() as i32;
        let allow = Region::new(
            x + card.width as i32 - 18 - (allow_text_width + 42),
            foot_y,
            allow_text_width + 42,
            30,
        );
        canvas.fill_rounded_rect(
            allow.x as f32,
            allow.y as f32,
            allow.width as f32,
            allow.height as f32,
            8.0,
            accent,
        );
        self.paint_system_icon(
            &mut canvas,
            "check",
            Region::new(allow.x as i32 + 10, allow.y as i32 + 9, 12, 12),
            palette.on_accent,
        );
        let allow_label =
            self.text
                .rasterize_styled(allow_text, allow_style, palette.on_accent.as_rgba(), 160.0);
        canvas.blend_bitmap(&allow_label, allow.x as i32 + 28, allow.y as i32 + 8);
        regions.push((allow, AiModalAction::Allow));

        let cancel_style = TextStyle::new(10.0, 14.0, "Inter");
        let cancel_text = i18n::t(TextKey::AiCancel);
        let cancel_width = self.text.measure_styled(cancel_text, cancel_style).ceil() as i32 + 24;
        let cancel = Region::new(allow.x as i32 - 7 - cancel_width, foot_y, cancel_width, 30);
        canvas.fill_rounded_rect(
            cancel.x as f32,
            cancel.y as f32,
            cancel.width as f32,
            cancel.height as f32,
            8.0,
            palette.card,
        );
        let cancel_label = self.text.rasterize_styled(
            cancel_text,
            cancel_style,
            palette.secondary.as_rgba(),
            80.0,
        );
        canvas.blend_bitmap(
            &cancel_label,
            cancel.x as i32 + (cancel.width as i32 - cancel_width + 24) / 2,
            cancel.y as i32 + 8,
        );
        regions.push((cancel, AiModalAction::Cancel));

        if let Some((region, _)) = regions.iter().find(|(_, action)| *action == focus) {
            let [r, g, b, a] = theme.focus;
            let ring = if focus == AiModalAction::Allow {
                palette.on_accent
            } else {
                TextColor::rgba(r, g, b, a)
            };
            paint_control_highlight(&mut canvas, *region, 8.0, false, true, ring, &palette);
            dump_region("ai.modal.focus", *region);
            if aurora_text::LayoutDump::from_env().enabled() {
                eprintln!("ai modal focus {focus:?}");
            }
        }

        let stride = width * 4;
        let Some(modal) = self.ai.modal.as_mut() else {
            return Ok(());
        };
        modal.regions = regions;
        modal.feedback.paint(
            &mut canvas,
            &aurora_common::theme::Theme::from(&self.settings),
            modal.regions.iter().map(|(r, _)| r.rounded(8.)),
        );
        let pixels = canvas.into_pixels();
        let (buffer, shm_canvas) = modal
            .pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .context("creating the AI modal buffer")?;
        let dst = shm_canvas.as_chunks_mut::<4>().0;
        let src = pixels.as_chunks::<4>().0;
        for (dst, src) in dst.iter_mut().zip(src.iter()) {
            let alpha = src[3] as u32;
            dst[0] = (src[2] as u32 * alpha / 255) as u8;
            dst[1] = (src[1] as u32 * alpha / 255) as u8;
            dst[2] = (src[0] as u32 * alpha / 255) as u8;
            dst[3] = alpha as u8;
        }
        modal
            .surface
            .wl_surface()
            .damage_buffer(0, 0, width, height);
        buffer
            .attach_to(modal.surface.wl_surface())
            .context("attaching the AI modal buffer")?;
        modal.surface.commit();
        Ok(())
    }

    /// Run a click in the smart centre (drawer or veil).
    fn network_summary(&self) -> String {
        if self.quick_settings.network_line.is_empty() {
            return "Offline".to_owned();
        }
        self.quick_settings.network_line.clone()
    }

    fn bluetooth_summary(&self) -> Option<String> {
        self.quick_settings.bluetooth.as_ref()?.summary()
    }

    fn update_quick_settings(&mut self, event: quick_settings::Event, qh: &QueueHandle<Self>) {
        use quick_settings::Control;

        if self.quick_settings != event.snapshot {
            self.quick_settings = event.snapshot;
            self.dirty = true;
            if self
                .drawer
                .as_ref()
                .is_some_and(|drawer| drawer.tab == chrome::DrawerTab::Quick)
                && let Err(err) = self.draw_drawer()
            {
                eprintln!("drawer redraw failed: {err:?}");
            }
        }
        if let Some((control, result)) = event.result {
            self.quick_switch_pending = false;
            if let Err(err) = result {
                let label = match control {
                    Control::Wifi => "Wi-Fi",
                    Control::Bluetooth => i18n::t(TextKey::QuickBluetooth),
                    Control::PowerSaver => i18n::t(TextKey::QuickPowerSaving),
                };
                eprintln!("quick settings {control:?} failed: {err:#}");
                self.show_notification(label.to_string(), err.to_string(), qh);
            }
        }
    }

    fn drawer_key(&mut self, key: Keysym, qh: &QueueHandle<Self>) {
        if self.modifiers.ctrl || self.modifiers.alt || self.modifiers.logo {
            return;
        }
        let Some(drawer) = self.drawer.as_mut().filter(|drawer| !drawer.closing) else {
            return;
        };
        let controls: Vec<_> = drawer
            .chrome_regions
            .iter()
            .chain(
                drawer
                    .scrollable
                    .data
                    .iter()
                    .flat_map(|body| &body.controls),
            )
            .chain(&drawer.pane_regions)
            .map(|(_, action)| *action)
            .collect();
        if controls.is_empty() {
            return;
        }
        let current = controls
            .iter()
            .position(|action| Some(*action) == drawer.focus);
        if let Some(DrawerAction::Slider(kind)) = current.map(|index| controls[index])
            && matches!(
                key,
                Keysym::Left
                    | Keysym::Right
                    | Keysym::Up
                    | Keysym::Down
                    | Keysym::Home
                    | Keysym::End
                    | Keysym::Page_Up
                    | Keysym::Page_Down
            )
        {
            let level = match kind {
                SliderKind::Brightness => {
                    self.brightness_cache.state().map(|device| device.percent())
                }
                SliderKind::Volume => self.volume_cache.state().map(|volume| volume.volume),
            };
            if let Some(level) = level {
                let next = match key {
                    Keysym::Home => 0,
                    Keysym::End => 100,
                    Keysym::Page_Up => level.saturating_add(10).min(100),
                    Keysym::Page_Down => level.saturating_sub(10),
                    Keysym::Left | Keysym::Down => level.saturating_sub(1),
                    _ => level.saturating_add(1).min(100),
                };
                if next != level {
                    self.commit_slider(kind, next);
                }
            }
            return;
        }
        let step = |index: usize, direction: isize| {
            (index as isize + direction).rem_euclid(controls.len() as isize) as usize
        };
        let next = match key {
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                if self.modifiers.shift || key == Keysym::ISO_Left_Tab {
                    current.map_or(controls.len() - 1, |index| step(index, -1))
                } else {
                    current.map_or(0, |index| step(index, 1))
                }
            }
            Keysym::Home => 0,
            Keysym::End => controls.len() - 1,
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                if let Some(index) = current {
                    if controls[index] == DrawerAction::Tab(0)
                        && drawer.tab == chrome::DrawerTab::Ai
                    {
                        drawer.focus = Some(DrawerAction::AiFocus);
                        let _ = self.draw_drawer();
                        return;
                    }
                    self.activate_drawer(controls[index], qh);
                }
                return;
            }
            Keysym::Left | Keysym::Right | Keysym::Up | Keysym::Down => {
                let Some(index) = current else { return };
                let direction = if matches!(key, Keysym::Left | Keysym::Up) {
                    -1
                } else {
                    1
                };
                let horizontal = matches!(key, Keysym::Left | Keysym::Right);
                let tiles = [
                    DrawerAction::Switch(quick_settings::Control::Wifi),
                    DrawerAction::Switch(quick_settings::Control::Bluetooth),
                    DrawerAction::Dnd,
                    DrawerAction::Dark,
                    DrawerAction::Miracast,
                    DrawerAction::Switch(quick_settings::Control::PowerSaver),
                ];
                if drawer.tab == chrome::DrawerTab::Quick
                    && let Some(tile) = tiles.iter().position(|action| *action == controls[index])
                {
                    let columns = chrome::DRAWER_TILE_COLUMNS as isize;
                    let stride = if horizontal {
                        direction
                    } else {
                        direction * columns
                    };
                    let mut neighbor = tile as isize + stride;
                    let mut target = if horizontal {
                        index
                    } else {
                        step(index, direction)
                    };
                    while (0..tiles.len() as isize).contains(&neighbor)
                        && (!horizontal || neighbor / columns == tile as isize / columns)
                    {
                        if let Some(index) = controls
                            .iter()
                            .position(|action| *action == tiles[neighbor as usize])
                        {
                            target = index;
                            break;
                        }
                        neighbor += stride;
                    }
                    target
                } else if let DrawerAction::Tab(tab) = controls[index]
                    && horizontal
                {
                    1 + (tab as isize + direction)
                        .rem_euclid(chrome::DrawerTab::CHOICES.len() as isize)
                        as usize
                } else {
                    step(index, direction)
                }
            }
            _ => return,
        };
        drawer.focus = Some(controls[next]);
        if let Err(err) = self.draw_drawer() {
            eprintln!("drawer redraw failed: {err:?}");
        }
    }

    fn activate_drawer(&mut self, action: DrawerAction, qh: &QueueHandle<Self>) {
        match action {
            DrawerAction::Close => self.close_drawer(),
            // Sliders need either a pointer position or an adjustment key.
            DrawerAction::Slider(_) => {}
            DrawerAction::Tab(index) => {
                if let Some(tab) = chrome::DrawerTab::CHOICES.get(index)
                    && let Some(drawer) = self.drawer.as_mut()
                {
                    if drawer.tab != *tab {
                        drawer.scrollable = DrawerScroll::default();
                        drawer.pointer = None;
                    }
                    drawer.tab = *tab;
                    if *tab == chrome::DrawerTab::Ai {
                        if drawer.focus.is_none() {
                            drawer.focus = Some(DrawerAction::AiFocus);
                        }
                        self.ai.history_requested = false;
                    }
                    if let Err(err) = self.draw_drawer() {
                        eprintln!("drawer redraw failed: {err:?}");
                    }
                }
                if chrome::DrawerTab::CHOICES.get(index) == Some(&chrome::DrawerTab::Ai) {
                    self.request_ai_history();
                }
            }
            DrawerAction::AiFocus => {
                if let Some(drawer) = self.drawer.as_mut() {
                    drawer.focus = Some(DrawerAction::AiFocus);
                }
                self.request_ai_history();
                let _ = self.draw_drawer();
            }
            DrawerAction::AiSend => {
                let prompt = self.ai.input.text().to_string();
                self.submit_ai(prompt);
            }
            DrawerAction::AiPrompt(index) => {
                let suggestions = ai_suggestions();
                let prompt = if let Some(key) = suggestions.get(index) {
                    Some(*key)
                } else {
                    ai_context_prompts()
                        .get(index.saturating_sub(suggestions.len()))
                        .copied()
                };
                if let Some(key) = prompt {
                    self.ai.show_all_history = false;
                    self.submit_ai(i18n::t(key).to_string());
                }
            }
            DrawerAction::AiShowHistory => {
                self.ai.show_all_history = !self.ai.show_all_history;
                if self.ai.show_all_history {
                    self.ai.history_requested = false;
                    self.request_ai_history();
                }
                if let Err(err) = self.draw_drawer() {
                    eprintln!("drawer redraw failed: {err:?}");
                }
            }
            DrawerAction::AiCancelRun => self.cancel_ai_run(),
            DrawerAction::AiBackgroundRun => self.background_ai_run(),
            DrawerAction::AiUndo => self.undo_ai(),
            DrawerAction::Dnd => {
                self.dnd = !self.dnd;
                self.edit_settings(|settings| settings.dnd = !settings.dnd);
                self.dnd = self.settings.dnd;
                if let Err(err) = self.draw_drawer() {
                    eprintln!("drawer redraw failed: {err:?}");
                }
                if let Err(err) = self.draw_ribbon_all() {
                    eprintln!("ribbon redraw failed: {err:?}");
                }
            }
            DrawerAction::Dark => {
                self.edit_settings(|settings| settings.dark = !settings.dark);
                self.dirty = true;
                self.update_acrylic();
                if let Err(err) = self.draw_drawer() {
                    eprintln!("drawer redraw failed: {err:?}");
                }
            }
            DrawerAction::Switch(control) => {
                if !self.quick_switch_pending
                    && let Some(tx) = &self.quick_settings_tx
                    && tx.send(control).is_ok()
                {
                    self.quick_switch_pending = true;
                }
            }
            DrawerAction::Miracast => {
                if let Some(id) = self
                    .running_app(quick_settings::MIRACAST_APP_ID)
                    .map(|window| window.id)
                {
                    self.queue_command(ShellCommand::Activate { id });
                    self.close_drawer();
                } else {
                    match Self::spawn_miracast() {
                        Ok(()) => self.close_drawer(),
                        Err(err) => self.show_notification(
                            i18n::t(TextKey::QuickCast).to_string(),
                            err.to_string(),
                            qh,
                        ),
                    }
                }
            }
            DrawerAction::OpenSettings | DrawerAction::QuickConnection(_) => {
                self.launch_action(LauncherAction::Settings);
                self.close_drawer();
            }
            DrawerAction::Lock => self.start_lock_client(),
            DrawerAction::Media(action) => {
                if let Err(err) = self.media.control(action) {
                    eprintln!("media control {} failed: {err:#}", action.label());
                }
                // The poller re-polls immediately after a control, so the
                // icon and title catch up without waiting the full interval.
                if let Err(err) = self.draw_drawer() {
                    eprintln!("drawer redraw failed: {err:?}");
                }
            }
            DrawerAction::ClearAll => {
                self.history.clear();
                if let Some(drawer) = self.drawer.as_mut()
                    && drawer.focus == Some(DrawerAction::ClearAll)
                {
                    drawer.focus = Some(DrawerAction::OpenSettings);
                }
                self.refresh_notification_history();
            }
            DrawerAction::Notice(index) => {
                if let Some(notice) = self.history.notices.get_mut(index)
                    && !notice.read
                {
                    notice.read = true;
                    self.refresh_notification_history();
                }
            }
            DrawerAction::DismissNotice(index) => {
                if index >= self.history.notices.len() {
                    return;
                }
                if let Some(drawer) = self.drawer.as_mut()
                    && drawer.focus == Some(action)
                    && let Some(content) = &drawer.scrollable.data
                {
                    let mut order =
                        content
                            .controls
                            .iter()
                            .filter_map(|(_, action)| match action {
                                DrawerAction::DismissNotice(index) => Some(*index),
                                _ => None,
                            });
                    let mut previous = None;
                    for neighbor in order.by_ref() {
                        if neighbor == index {
                            break;
                        }
                        previous = Some(neighbor);
                    }
                    drawer.focus = Some(order.next().or(previous).map_or(
                        DrawerAction::Dnd,
                        |neighbor| {
                            DrawerAction::DismissNotice(neighbor - usize::from(neighbor > index))
                        },
                    ));
                }
                self.history.notices.remove(index);
                self.refresh_notification_history();
            }
        }
        let _ = qh;
    }

    fn refresh_notification_history(&mut self) {
        self.history.save();
        self.dirty = true;
        if let Err(err) = self.draw_drawer() {
            eprintln!("drawer redraw failed: {err:?}");
        }
    }

    /// Redraw every ribbon (used after a theme change).
    fn draw_ribbon_all(&mut self) -> Result<()> {
        let indices: Vec<usize> = (0..self.ribbons.len()).collect();
        for index in indices {
            self.draw_ribbon(index)?;
        }
        Ok(())
    }

    /// Show the control centre, toggling it if it is already the open overlay.
    fn open_control_centre(&mut self, qh: &QueueHandle<Self>) {
        let already = self
            .launcher
            .as_ref()
            .is_some_and(|launcher| launcher.mode == OverlayMode::Control);
        let result = if already {
            self.close_launcher();
            Ok(())
        } else {
            self.toggle_launcher(OverlayMode::Control, qh)
        };
        if let Err(err) = result {
            eprintln!("overlay toggle failed: {err:?}");
        }
    }

    // --- fullscreen -------------------------------------------------------

    /// Enter or leave fullscreen chrome.
    ///
    /// On entry the ribbon and Dock fade to 0 and the capsule appears; on exit
    /// both fade back and the capsule is dropped. The fade is a spring, so a
    /// second toggle mid-animation reverses from wherever it is instead of
    /// jumping to an endpoint.
    fn set_fullscreen(
        &mut self,
        name: String,
        state: Option<FullscreenWindow>,
        qh: &QueueHandle<Self>,
    ) {
        let entering = state.is_some();
        if !entering && !self.fullscreen_outputs.contains_key(&name) {
            // An output removal on Wayland can beat the IPC exit event.
            return;
        }
        let output = self
            .fullscreen_outputs
            .entry(name.clone())
            .or_insert_with(|| FullscreenOutput {
                window: None,
                chrome_fade: Spring::new(SpringConfig::SNAPPY, 1.0),
                chip: None,
            });
        let same_window = output.window.as_ref().map(|window| window.id)
            == state.as_ref().map(|window| window.id);
        output.window = state;
        let target = if entering { 0.0 } else { 1.0 };
        output.chrome_fade.set_target(target);
        if self.settings.reduce_motion {
            output.chrome_fade.snap_to(target);
        }
        // A late title or app ID still uses the same capsule and idle timer.
        if !same_window && output.chip.take().is_some() {
            eprintln!("fullscreen chip closed");
        }
        if let Some(chip) = output.chip.as_mut() {
            chip.dirty = true;
        }
        if entering {
            self.ensure_chip(&name, qh);
            // The notification remains in history when its toast is cleared.
            if !self.toasts.is_empty() {
                self.clear_toasts();
                eprintln!("notifications hidden for fullscreen");
            }
        }
        self.apply_chrome_input_regions();
        self.set_chrome_acrylic_enabled();
    }

    fn fullscreen_for_output(&self, output: &wl_output::WlOutput) -> Option<&FullscreenOutput> {
        let name = self.output_state.info(output)?.name?;
        self.fullscreen_outputs.get(&name)
    }

    fn output_is_fullscreen(&self, output: &wl_output::WlOutput) -> bool {
        self.fullscreen_for_output(output)
            .is_some_and(|entry| entry.window.is_some())
    }

    fn chrome_opacity(&self, output: &wl_output::WlOutput) -> f32 {
        self.fullscreen_for_output(output)
            .map_or(1.0, |entry| entry.chrome_fade.position().clamp(0.0, 1.0))
    }

    /// Enable or disable the chrome's input regions.
    ///
    /// Fading *pixels* is not enough: a fully transparent surface still takes
    /// clicks. The region is switched off as soon as fullscreen is entered and
    /// back on as soon as it is left — the moments the user acts on — rather
    /// than tracking the spring, because a click during the fade must reach
    /// whichever surface is on top when it lands. Entering: the app should get
    /// it. Leaving: the chrome is coming back and should get it.
    fn apply_chrome_input_regions(&mut self) {
        while self.chrome_input_enabled.len() < self.ribbons.len() {
            self.chrome_input_enabled.push(true);
        }
        for index in 0..self.ribbons.len() {
            let wanted = !self.output_is_fullscreen(&self.ribbons[index].output);
            if self.chrome_input_enabled[index] == wanted {
                continue;
            }
            self.chrome_input_enabled[index] = wanted;
            eprintln!(
                "chrome input {} on output {}",
                if wanted { "enabled" } else { "disabled" },
                self.ribbons[index].output_index
            );
            // An empty region means "nothing here is interactive"; a region
            // with no rectangles is exactly wl_region's semantics for that.
            let Ok(region) =
                smithay_client_toolkit::compositor::Region::new(&self.compositor_state)
            else {
                break;
            };
            if wanted {
                region.add(0, 0, self.ribbons[index].width as i32, METRICS.topbar_h);
            }
            self.ribbons[index]
                .surface
                .wl_surface()
                .set_input_region(Some(region.wl_region()));
            self.ribbons[index].surface.commit();
        }

        for index in 0..self.docks.len() {
            let dock = &self.docks[index];
            let wanted = !self.output_is_fullscreen(&dock.output)
                && (!dock.auto_hidden || dock.reveal.target() > 0.0);
            if dock.input_enabled == wanted {
                continue;
            }
            if let Err(error) = self.set_dock_input_region(&dock.surface, dock.height, wanted) {
                eprintln!("could not update Dock input: {error:?}");
                continue;
            }
            dock.surface.commit();
            eprintln!(
                "dock input {} on output {}",
                if wanted { "enabled" } else { "disabled" },
                dock.output_index
            );
            self.docks[index].input_enabled = wanted;
        }
    }

    fn tick_dock_reveal(&mut self, now: Instant, dt: f32) -> bool {
        // prototype.html .dock-autohide: a 350 ms dwell with a separate
        // corridor so moving from the hot edge to the Dock keeps it visible.
        const DWELL: Duration = Duration::from_millis(350);
        let mut changed = false;
        let mut animating = false;
        for index in 0..self.docks.len() {
            let fullscreen = self.output_is_fullscreen(&self.docks[index].output);
            let dock = &mut self.docks[index];
            let output = dock.output_index;
            let menu_on_output = self
                .dock_windows
                .as_ref()
                .is_some_and(|menu| menu.on_output(&dock.output))
                || self
                    .app_menu
                    .as_ref()
                    .and_then(|menu| menu.dock_source.as_ref())
                    .is_some_and(|(source, _, _)| *source == dock.output);
            let hide = self.settings.hide_dock_on_maximize
                && self.maximized_outputs.contains(&output)
                && !fullscreen
                && !self.clip_locked;
            let edge = dock.at_reveal_edge(self.dock_edge);
            if !hide || !edge {
                dock.reveal_at = None;
            } else if dock.reveal_at.is_none() {
                dock.reveal_at = Some(now + DWELL);
            }
            let dwell = dock.reveal_at.is_some_and(|deadline| now >= deadline);
            let stay = dock.auto_hidden
                && dock.reveal.target() > 0.0
                && (self.dock_corridor == Some(output) || menu_on_output);
            let target = if !hide || dwell || stay { 1.0 } else { 0.0 };
            if dock.auto_hidden != hide || dock.reveal.target() != target {
                changed = true;
                dock.auto_hidden = hide;
                dock.reveal.set_target(target);
                if target == 0.0 {
                    dock.hover = None;
                }
            }
            if !dock.reveal.is_settled() {
                animating = true;
                if self.settings.reduce_motion {
                    dock.reveal.snap_to(target);
                } else {
                    dock.reveal.step(dt);
                }
            }
        }
        if changed {
            self.apply_chrome_input_regions();
            self.set_chrome_acrylic_enabled();
        }
        changed || animating
    }

    /// Build the fullscreen capsule for the app that just went fullscreen.
    ///
    /// It starts visible: the user has just asked for fullscreen, and the first
    /// thing they need to see is how to get back out. It then hides three
    /// seconds after the pointer last moves, which the main loop drives.
    fn ensure_chip(&mut self, name: &str, qh: &QueueHandle<Self>) {
        let Some(entry) = self.fullscreen_outputs.get_mut(name) else {
            return;
        };
        if entry.window.is_none() || entry.chip.is_some() {
            return;
        }
        let Some(output) = self.output_state.outputs().find(|output| {
            self.output_state
                .info(output)
                .and_then(|info| info.name)
                .as_deref()
                == Some(name)
        }) else {
            return;
        };
        let layout = chrome::fullscreen_chip_layout();
        let pool = match SlotPool::new((layout.width * layout.height * 4) as usize, &self.shm) {
            Ok(pool) => pool,
            Err(err) => {
                eprintln!("could not create the fullscreen chip pool: {err:?}");
                return;
            }
        };
        let surface = self.compositor_state.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("aurora-fullscreen-chip"),
            Some(&output),
        );
        layer.set_anchor(Anchor::TOP | Anchor::RIGHT);
        layer.set_size(layout.width as u32, layout.height as u32);
        layer.set_margin(chrome::FS_CHIP_TOP, chrome::FS_CHIP_RIGHT, 0, 0);
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        // The input region is the capsule itself; the main loop clears it while
        // the capsule is hidden so it cannot swallow a click meant for the app.
        let region = smithay_client_toolkit::compositor::Region::new(&self.compositor_state).ok();
        if let Some(region) = region.as_ref() {
            region.add(0, 0, layout.width, layout.height);
            layer
                .wl_surface()
                .set_input_region(Some(region.wl_region()));
        }
        layer.commit();
        let mut appear = Spring::new(SpringConfig::SNAPPY, 0.0);
        appear.set_target(1.0);
        if self.settings.reduce_motion {
            appear.snap_to(1.0);
        }
        entry.chip = Some(FullscreenChip {
            feedback: aurora_ui::Feedback::default(),
            surface: layer,
            pool,
            width: layout.width as u32,
            height: layout.height as u32,
            configured: false,
            dirty: true,
            buttons: Vec::new(),
            appear,
            shown_at: Instant::now(),
            summoned: true,
            input_enabled: true,
        });
        eprintln!("fullscreen chip opened on {name}");
    }

    /// Paint the capsule: app icon, name, the `Esc` hint and the AI button.
    fn draw_chip(&mut self, name: &str) -> Result<()> {
        let entry = &self.fullscreen_outputs[name];
        let (Some(chip), Some(window)) = (&entry.chip, &entry.window) else {
            return Ok(());
        };
        let (width, height) = (chip.width.max(1) as i32, chip.height.max(1) as i32);
        let app_id = window.app_id.clone();
        let title = window.title.clone();
        let appear = chip.appear.position().clamp(0.0, 1.0);
        // The capsule has its own visibility: it fades in when summoned and
        // out when the pointer has been still. Unlike the chrome fade it can
        // cycle many times inside one fullscreen session, so the two springs
        // are multiplied rather than one replacing the other.
        let chrome = (1.0 - entry.chrome_fade.position()).clamp(0.0, 1.0);
        let alpha = (appear * chrome).clamp(0.0, 1.0);
        if alpha <= 0.001 {
            // Nothing to paint. Clearing the buffer is what actually removes
            // the capsule from the screen; skipping the draw would leave the
            // last frame up.
            let chip = self
                .fullscreen_outputs
                .get_mut(name)
                .and_then(|entry| entry.chip.as_mut())
                .expect("fullscreen chip still exists");
            chip.feedback = aurora_ui::Feedback::default();
            chip.dirty = false;
            let canvas = Canvas::new_transparent(width, height);
            return Shell::submit_pixels(&chip.surface, &mut chip.pool, width, height, canvas, 1.0);
        }
        let layout = chrome::fullscreen_chip_layout();
        let palette = self.palette();
        let mut canvas = Canvas::new_transparent(width, height);
        let tint = |color: TextColor| {
            let [r, g, b, a] = color.as_rgba();
            TextColor::rgba(r, g, b, (a as f32 * alpha).round() as u8)
        };
        // The design slides the capsule down 6 px as it appears, which reads as
        // it dropping out of the screen edge it was summoned from.
        let drop = ((1.0 - appear) * -6.0).round() as i32;
        canvas.fill_rounded_rect(
            0.0,
            drop as f32,
            width as f32,
            height as f32,
            chrome::FS_CHIP_RADIUS,
            tint(palette.launcher_bg),
        );
        canvas.stroke_rounded_rect(
            0.0,
            drop as f32,
            width as f32,
            height as f32,
            chrome::FS_CHIP_RADIUS,
            tint(palette.glass_border),
        );

        // The app's own tile, from the pinned set when it is one of ours,
        // otherwise the accent square the Dock uses as a fallback.
        let icon = chrome::PINNED_APPS
            .iter()
            .find(|(id, _, _)| *id == app_id)
            .and_then(|(_, _, icon)| self.dock_icon(icon, chrome::FS_ICON));
        match icon {
            Some(icon) => blit_rgba(
                &mut canvas,
                &icon,
                layout.icon.x as i32,
                layout.icon.y as i32 + drop,
                chrome::FS_ICON,
                chrome::FS_ICON,
            ),
            None => {
                canvas.fill_rounded_rect(
                    layout.icon.x as f32,
                    layout.icon.y as f32 + drop as f32,
                    chrome::FS_ICON as f32,
                    chrome::FS_ICON as f32,
                    5.0,
                    tint(palette.accent),
                );
            }
        }

        // Name, then the design's muted "全屏" sub-label beside it.
        let label = if title.is_empty() {
            chrome::app_display_name(&app_id)
        } else {
            title
        };
        let bitmap = self.text.rasterize(
            &label,
            CHIP_TITLE_FONT,
            CHIP_TITLE_LINE,
            "Inter",
            tint(palette.text).as_rgba(),
            layout.title.width as f32,
        );
        canvas.blend_bitmap(
            &bitmap,
            layout.title.x as i32,
            layout.title.y as i32 + (height - bitmap.height as i32) / 2 + drop,
        );
        let sub = self.text.rasterize(
            i18n::t(TextKey::Fullscreen),
            9.0,
            12.0,
            "Inter",
            tint(palette.tertiary).as_rgba(),
            layout.subtitle.width as f32,
        );
        canvas.blend_bitmap(
            &sub,
            layout.subtitle.x as i32,
            layout.subtitle.y as i32 + (height - sub.height as i32) / 2 + drop,
        );

        // The exit button: a key cap plus "退出全屏", on the design's 5 px
        // radius. The whole button is the target, not just the label.
        canvas.fill_rounded_rect(
            layout.exit.x as f32,
            layout.exit.y as f32 + drop as f32,
            layout.exit.width as f32,
            layout.exit.height as f32,
            5.0,
            tint(palette.button),
        );
        let keycap = self.text.rasterize(
            "Esc",
            7.5,
            10.0,
            "Inter",
            tint(palette.tertiary).as_rgba(),
            20.0,
        );
        let exit_label = self.text.rasterize(
            i18n::t(TextKey::ExitFullscreen),
            9.0,
            12.0,
            "Inter",
            tint(palette.secondary).as_rgba(),
            44.0,
        );
        // The two are laid out by hand: a 5 px inset, the cap, a 4 px gap, the
        // label. Measuring both would need the rasterizer's advance widths,
        // which this path does not expose.
        let exit_text_y = layout.exit.y as i32 + (layout.exit.height as i32 - 12) / 2;
        canvas.blend_bitmap(&keycap, layout.exit.x as i32 + 5, exit_text_y + drop);
        canvas.blend_bitmap(
            &exit_label,
            layout.exit.x as i32 + 5 + 20,
            exit_text_y + drop,
        );

        // Separator, then the AI button with the Aurora orb.
        canvas.fill_rect(
            layout.separator.x as i32,
            layout.separator.y as i32 + drop,
            layout.separator.width as i32,
            layout.separator.height as i32,
            tint(palette.hairline),
        );
        canvas.fill_rounded_rect(
            layout.ai.x as f32,
            layout.ai.y as f32 + drop as f32,
            layout.ai.width as f32,
            layout.ai.height as f32,
            5.0,
            tint(palette.card),
        );
        let ai = self
            .text
            .rasterize("AI", 9.0, 12.0, "Inter", tint(palette.text).as_rgba(), 16.0);
        canvas.blend_bitmap(
            &ai,
            layout.ai.x as i32 + (layout.ai.width as i32 - ai.width as i32) / 2,
            layout.ai.y as i32 + (layout.ai.height as i32 - ai.height as i32) / 2 + drop,
        );

        let chip = self
            .fullscreen_outputs
            .get_mut(name)
            .and_then(|entry| entry.chip.as_mut())
            .expect("fullscreen chip still exists");
        chip.buttons = vec![(layout.exit, ChipAction::Exit), (layout.ai, ChipAction::Ai)];
        chip.dirty = false;
        chip.feedback.paint(
            &mut canvas,
            &aurora_common::theme::Theme::from(&self.settings),
            chip.buttons.iter().map(|(r, _)| r.rounded(6.)),
        );
        let surface = chip.surface.clone();
        Shell::submit_pixels(&surface, &mut chip.pool, width, height, canvas, 1.0)
    }

    /// Summon the capsule because the pointer reached the top edge.
    ///
    /// The compositor detects the edge crossing and sends `FullscreenEdge`;
    /// this is the shell's half. It does not decide to *hide* on the pointer
    /// leaving the band — the design hides on stillness, not on movement, so
    /// that moving from the edge down to the capsule's own buttons does not
    /// make it disappear on the way.
    ///
    /// `AURORA_CHIP_HOLD=1` pins the capsule open, which the fullscreen test
    /// uses to capture its layout; the 3 s timer is exercised by the scene that
    /// deliberately waits it out.
    fn summon_chip(&mut self, name: &str) {
        let reduce_motion = self.settings.reduce_motion;
        let Some(chip) = self
            .fullscreen_outputs
            .get_mut(name)
            .and_then(|entry| entry.chip.as_mut())
        else {
            return;
        };
        chip.shown_at = Instant::now();
        if chip.summoned {
            return;
        }
        chip.summoned = true;
        chip.appear.set_target(1.0);
        chip.dirty = true;
        if reduce_motion {
            chip.appear.snap_to(1.0);
        }
        eprintln!("fullscreen chip summoned on {name}");
    }

    /// Advance each chrome fade and capsule idle timer, including the frame
    /// where a spring settles so a hidden chip actually clears its buffer.
    fn tick_fullscreen(&mut self, dt: f32) -> bool {
        let reduce_motion = self.settings.reduce_motion;
        // A test can pin the capsule open to capture it. The timer itself is
        // covered by the scene that waits it out, so this is not hiding a gap.
        let hold = std::env::var_os("AURORA_CHIP_HOLD").is_some();
        let mut chrome_changed = false;
        let mut redraw = Vec::new();
        for (name, output) in &mut self.fullscreen_outputs {
            let fading = !output.chrome_fade.is_settled();
            if fading {
                if reduce_motion {
                    output.chrome_fade.snap_to(output.chrome_fade.target());
                } else {
                    output.chrome_fade.step(dt);
                }
                chrome_changed = true;
            }
            let Some(chip) = output.chip.as_mut() else {
                continue;
            };
            if !hold
                && chip.summoned
                && chip.shown_at.elapsed() >= Duration::from_millis(chrome::FS_HIDE_AFTER_MS)
            {
                chip.summoned = false;
                chip.appear.set_target(0.0);
                if reduce_motion {
                    chip.appear.snap_to(0.0);
                }
                chip.dirty = true;
                eprintln!("fullscreen chip hidden on {name}");
            }
            if !chip.appear.is_settled() {
                if reduce_motion {
                    chip.appear.snap_to(chip.appear.target());
                } else {
                    chip.appear.step(dt);
                }
                chip.dirty = true;
            }
            // The input region follows the capsule's *target*, not the spring: a
            // capsule that is fading out must already be click-through, or the
            // last 200 ms of the fade would swallow a click meant for the app.
            let wanted = chip.summoned;
            if chip.input_enabled != wanted
                && Self::set_chip_input(&self.compositor_state, chip, wanted)
            {
                chip.input_enabled = wanted;
            }
            if chip.configured && (fading || chip.dirty || chip.feedback.animating()) {
                redraw.push(name.clone());
            }
        }
        for name in redraw {
            if let Err(err) = self.draw_chip(&name) {
                eprintln!("chip draw failed: {err:?}");
            }
        }
        self.fullscreen_outputs
            .retain(|_, output| output.window.is_some() || !output.chrome_fade.is_settled());
        chrome_changed
    }

    /// Whether an output still needs frames for its chrome or capsule.
    fn fullscreen_animating(&self) -> bool {
        self.fullscreen_outputs.values().any(|output| {
            !output.chrome_fade.is_settled()
                || output
                    .chip
                    .as_ref()
                    .is_some_and(|chip| !chip.appear.is_settled())
        })
    }

    /// Enable or clear the capsule's input region.
    ///
    /// A hidden capsule is transparent but still a surface; leaving its region
    /// in place would let the top-right corner of the screen eat the app's
    /// clicks. The region is built from the layout so it matches exactly what
    /// is painted, and an empty region means "nothing here is interactive".
    fn set_chip_input(compositor: &CompositorState, chip: &FullscreenChip, enabled: bool) -> bool {
        let Ok(region) = smithay_client_toolkit::compositor::Region::new(compositor) else {
            return false;
        };
        if enabled {
            let layout = chrome::fullscreen_chip_layout();
            region.add(0, 0, layout.width, layout.height);
        }
        chip.surface
            .wl_surface()
            .set_input_region(Some(region.wl_region()));
        chip.surface.commit();
        true
    }
}

fn session_app_command(path: &Path) -> Command {
    if path != Path::new("/usr/bin/aurora-term") {
        // The manager cleans the entire shell service cgroup on a crash.
        // Move appd itself too: bwrap deliberately dies with its supervisor.
        // Keep inherited environment, stdio and NoNewPrivileges in the scope.
        let managed = path.parent() == Some(Path::new("/usr/bin"))
            || (cfg!(debug_assertions)
                && env::var("AURORA_TEST_USER_MANAGER").as_deref() == Ok("1"));
        if managed
            && matches!(
                path.file_name().and_then(|s| s.to_str()),
                Some(
                    "aurora-files"
                        | "aurora-settings"
                        | "aurora-calendar"
                        | "aurora-store"
                        | "aurora-appd"
                )
            )
        {
            let mut command = Command::new("/usr/bin/systemd-run");
            command
                .args([
                    "--user",
                    "--scope",
                    "--quiet",
                    "--collect",
                    "--property=PartOf=aurora-session.target",
                    "--",
                ])
                .arg(path);
            return command;
        }
        return Command::new(path);
    }

    // The desktop shell runs with NoNewPrivileges. Starting the packaged
    // Terminal as a user-manager service gives its interactive PTY the same
    // privilege rules as a login shell, including password-gated sudo.
    let mut command = Command::new("/usr/bin/systemd-run");
    command.args([
        "--user",
        "--quiet",
        "--wait",
        "--collect",
        "--property=PartOf=aurora-session.target",
        "--property=NoNewPrivileges=no",
        "--property=OOMScoreAdjust=500",
    ]);
    if let Some(display) = env::var_os("WAYLAND_DISPLAY") {
        command.arg("--setenv").arg({
            let mut assignment = std::ffi::OsString::from("WAYLAND_DISPLAY=");
            assignment.push(display);
            assignment
        });
    }
    command.arg("--").arg(path);
    command
}

#[cfg(test)]
#[test]
fn packaged_apps_use_scopes_and_terminal_uses_a_service() {
    let terminal = session_app_command(Path::new("/usr/bin/aurora-term"));
    assert_eq!(terminal.get_program(), "/usr/bin/systemd-run");
    let args: Vec<_> = terminal
        .get_args()
        .map(|arg| arg.to_str().unwrap())
        .collect();
    assert!(args.contains(&"--user"));
    assert!(!args.contains(&"--scope"));
    assert!(args.contains(&"--property=NoNewPrivileges=no"));
    assert!(args.contains(&"--property=PartOf=aurora-session.target"));
    assert!(args.ends_with(&["--", "/usr/bin/aurora-term"]));

    for app in [
        "aurora-files",
        "aurora-settings",
        "aurora-calendar",
        "aurora-store",
        "aurora-appd",
    ] {
        let path = Path::new("/usr/bin").join(app);
        let command = session_app_command(&path);
        assert_eq!(command.get_program(), "/usr/bin/systemd-run");
        assert!(command.get_args().any(|arg| arg == "--scope"));
        assert!(
            command
                .get_args()
                .any(|arg| arg == "--property=PartOf=aurora-session.target")
        );
        assert_eq!(command.get_args().last(), Some(path.as_os_str()));
    }
    for app in ["/usr/bin/other", "/tmp/development/aurora-term"] {
        let command = session_app_command(Path::new(app));
        assert_eq!(command.get_program(), app);
        assert_eq!(command.get_args().len(), 0);
    }
}

impl KeyboardHandler for Shell {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        if self.dock_windows_key(event.keysym, qh) {
            return;
        }
        if let Some(menu) = self.app_menu.as_mut() {
            match event.keysym {
                Keysym::Right => {
                    let source = menu.dock_source.clone();
                    if let Some((output, action, cell)) = source
                        && let Some(index) =
                            self.docks.iter().position(|dock| dock.output == output)
                        && self
                            .dock_app_id(action)
                            .is_some_and(|app_id| self.app_windows(app_id).next().is_some())
                    {
                        self.close_app_menu();
                        if let Err(error) = self.open_dock_windows(index, action, cell, true, qh) {
                            eprintln!("could not open Dock window list: {error:?}");
                        }
                    }
                }
                Keysym::Escape => self.close_app_menu(),
                Keysym::Return | Keysym::KP_Enter => {
                    let row = menu.selected.or(Some(0));
                    self.activate_app_menu(row);
                }
                Keysym::Up | Keysym::Down | Keysym::Tab | Keysym::ISO_Left_Tab => {
                    let count = menu.row_count();
                    let step = if matches!(event.keysym, Keysym::Up | Keysym::ISO_Left_Tab)
                        || event.keysym == Keysym::Tab && self.modifiers.shift
                    {
                        count - 1
                    } else {
                        1
                    };
                    menu.selected = Some(menu.selected.map_or(0, |row| (row + step) % count));
                    menu.keyboard_focus = true;
                    if let Err(error) = self.draw_app_menu() {
                        eprintln!("app menu draw failed: {error:?}");
                    }
                }
                _ => {}
            }
            return;
        }
        if self.session_menu.is_some() {
            self.session_menu_key(event.keysym, qh);
            return;
        }
        // Keep focus in the topmost permission surface until it is dismissed.
        if let Some(modal) = &mut self.ai.modal {
            let order = [
                AiModalAction::Close,
                AiModalAction::Cancel,
                AiModalAction::Allow,
            ];
            match event.keysym {
                Keysym::Escape => self.cancel_ai(),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    if modal.focus == AiModalAction::Allow {
                        self.allow_ai();
                    } else {
                        self.cancel_ai();
                    }
                }
                Keysym::Tab | Keysym::ISO_Left_Tab => {
                    let index = order
                        .iter()
                        .position(|action| *action == modal.focus)
                        .unwrap_or(1);
                    let step = if self.modifiers.shift || event.keysym == Keysym::ISO_Left_Tab {
                        2
                    } else {
                        1
                    };
                    modal.focus = order[(index + step) % order.len()];
                    let _ = self.draw_ai_modal();
                }
                _ => {}
            }
            return;
        }
        // The clipboard popover takes the keyboard while it is up: Escape
        // closes, and the numbered shortcuts pick an entry by position.
        if self
            .clip_popover
            .as_ref()
            .is_some_and(|panel| !panel.closing)
        {
            match event.keysym {
                Keysym::Escape => self.close_clipboard(),
                Keysym::Up | Keysym::ISO_Left_Tab => self.move_clipboard_focus(-1),
                Keysym::Down => self.move_clipboard_focus(1),
                Keysym::Tab => self.move_clipboard_focus(if self.modifiers.shift { -1 } else { 1 }),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    if let Some(action) = self.clip_popover.as_ref().and_then(|panel| panel.focus) {
                        self.clipboard_action(action);
                    }
                }
                symbol @ (Keysym::_1 | Keysym::_2 | Keysym::_3 | Keysym::_4)
                    if !self.modifiers.ctrl && !self.modifiers.alt && !self.modifiers.logo =>
                {
                    self.use_clipboard_entry((symbol.raw() - Keysym::_1.raw()) as usize);
                }
                _ => {}
            }
            return;
        }
        if self.calendar.as_ref().is_some_and(|panel| !panel.closing) {
            self.calendar_key(event.keysym);
            return;
        }
        // The drawer takes Escape before the launcher: it is the newer surface
        // and, unlike the launcher, holds keyboard focus. On the AI tab it also
        // owns the prompt field, so printable keys and Backspace edit it.
        if let Some(drawer) = &self.drawer {
            if drawer.closing {
                return;
            }
            if event.keysym == Keysym::Escape {
                self.close_drawer();
                eprintln!("smart centre closing");
                return;
            }
            if drawer.tab != chrome::DrawerTab::Ai
                || drawer.focus != Some(DrawerAction::AiFocus)
                || matches!(
                    event.keysym,
                    Keysym::Tab | Keysym::ISO_Left_Tab | Keysym::Up | Keysym::Down
                )
            {
                self.drawer_key(event.keysym, qh);
                return;
            }
            use aurora_text::Movement;
            let redraw = match event.keysym {
                Keysym::Return | Keysym::KP_Enter => {
                    let prompt = self.ai.input.text().to_string();
                    self.submit_ai(prompt);
                    return;
                }
                Keysym::BackSpace => self.ai.input.backspace(),
                Keysym::Delete => self.ai.input.delete_forward(),
                Keysym::Left | Keysym::Right | Keysym::Home | Keysym::End => {
                    let movement = match event.keysym {
                        Keysym::Left => Movement::Left,
                        Keysym::Right => Movement::Right,
                        Keysym::Home => Movement::Home,
                        _ => Movement::End,
                    };
                    self.ai.input.move_caret(movement, self.modifiers.shift);
                    true
                }
                Keysym::a | Keysym::A if self.modifiers.ctrl => {
                    self.ai.input.select_all();
                    true
                }
                _ if !self.modifiers.ctrl && !self.modifiers.alt && !self.modifiers.logo => {
                    event.utf8.as_deref().is_some_and(|text| {
                        !text.is_empty()
                            && text.chars().all(|character| !character.is_control())
                            && self.ai.input.insert_str(text)
                    })
                }
                _ => false,
            };
            if redraw {
                self.request_ai_history();
                if let Err(error) = self.draw_drawer() {
                    eprintln!("drawer draw failed: {error:?}");
                }
            }
            return;
        }
        if self.launcher.is_none() {
            return;
        }
        if self
            .launcher
            .as_ref()
            .is_some_and(|launcher| launcher.closing)
        {
            return;
        }

        match self.launcher.as_ref().map(|launcher| launcher.mode) {
            Some(OverlayMode::Apps) => self.launcher_key(event, qh),
            Some(OverlayMode::Control) => {
                let launcher = self.launcher.as_mut().expect("launcher is open");
                match event.keysym {
                    Keysym::Escape => self.close_launcher(),
                    Keysym::Return | Keysym::KP_Enter => {
                        if let Some((_, action)) = launcher.buttons.get(launcher.selected).cloned()
                        {
                            self.launch_action(action);
                        }
                    }
                    Keysym::Up | Keysym::Down | Keysym::Home => {
                        let step = if event.keysym == Keysym::Up { -1 } else { 1 };
                        launcher.selected = if event.keysym == Keysym::Home {
                            0
                        } else {
                            list_neighbour(launcher.selected, launcher.buttons.len(), step)
                        };
                        if let Err(err) = self.draw_launcher() {
                            eprintln!("control centre redraw failed: {err:?}");
                        }
                    }
                    _ => {}
                }
            }
            _ if event.keysym == Keysym::Escape => self.close_launcher(),
            _ => {}
        }
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }
}

impl ShmHandler for Shell {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Shell {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers![OutputState, SeatState];
}

/// Read the first battery from sysfs. Returns `(percent, charging)`.
fn battery_state() -> Option<(u8, bool)> {
    let entries = fs::read_dir("/sys/class/power_supply").ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_battery = fs::read_to_string(path.join("type"))
            .map(|kind| kind.trim() == "Battery")
            .unwrap_or(false);
        if !is_battery {
            continue;
        }
        let percent = fs::read_to_string(path.join("capacity"))
            .ok()
            .and_then(|value| value.trim().parse::<u8>().ok())
            .unwrap_or(0);
        let charging = fs::read_to_string(path.join("status"))
            .map(|status| {
                let status = status.trim();
                status == "Charging" || status == "Full"
            })
            .unwrap_or(false);
        return Some((percent, charging));
    }
    None
}

/// The default sink's level, cached the same way.
///
/// A `wpctl` spawn per frame would be a process per 16 ms; two seconds is fast
/// enough that a change made by another client (a volume key on the keyboard
/// before the shell handled it, or `pavucontrol`) shows up while the drawer is
/// open, and slow enough to be invisible in the profile.
#[derive(Default)]
struct VolumeCache {
    level: Option<aurora_audio::Snapshot>,
    last_read: Option<Instant>,
}

impl VolumeCache {
    fn state(&mut self) -> Option<aurora_audio::Snapshot> {
        if self
            .last_read
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(2))
        {
            self.last_read = Some(Instant::now());
            // A host with no PipeWire keeps its `None`, so the slider reads as
            // unavailable instead of as a silent 0 %.
            self.level = aurora_audio::Audio::new().status().ok();
        }
        self.level
    }

    /// Record a level the shell just set, so the next paint shows the new
    /// value without waiting for the cache to expire.
    fn store(&mut self, level: aurora_audio::Snapshot) {
        self.level = Some(level);
        self.last_read = Some(Instant::now());
    }
}

/// The panel brightness, cached and refreshed the same way.
///
/// Reading is a couple of sysfs files, so this could be uncached — but the
/// device list is a directory scan, and a drawer repaint must not do that per
/// frame. The cache also gives the drag something to draw against.
#[derive(Default)]
struct BrightnessCache {
    device: Option<aurora_common::backlight::Backlight>,
    last_read: Option<Instant>,
}

impl BrightnessCache {
    fn state(&mut self) -> Option<&aurora_common::backlight::Backlight> {
        if self
            .last_read
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(2))
        {
            self.last_read = Some(Instant::now());
            self.device = aurora_common::backlight::current();
        }
        self.device.as_ref()
    }

    /// Record a level the shell just requested. The sysfs file is only written
    /// by logind a moment later, so without this the slider would snap back to
    /// the old value for a frame or two after every drag.
    fn store(&mut self, current: u32) {
        if let Some(device) = self.device.as_mut() {
            device.current = current.min(device.max);
        }
        self.last_read = Some(Instant::now());
    }
}

/// The sysfs fallback: an interface with operstate `up` wins; otherwise the
/// first wireless interface is reported as present but down.
fn sysfs_network_state() -> String {
    let Ok(entries) = fs::read_dir("/sys/class/net") else {
        return "Offline".to_string();
    };
    let mut wireless = None;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "lo" {
            continue;
        }
        let path = entry.path();
        if path.join("wireless").exists() {
            wireless = Some(name.clone());
        }
        let state = fs::read_to_string(path.join("operstate"))
            .map(|value| value.trim().to_string())
            .unwrap_or_default();
        if state == "up" {
            return if path.join("wireless").exists() {
                format!("Wi-Fi · {name}")
            } else {
                format!("Wired · {name}")
            };
        }
    }
    wireless
        .map(|name| format!("Wi-Fi · {name} (off)"))
        .unwrap_or_else(|| "Offline".to_string())
}

fn clock_string() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

delegate_compositor!(Shell);
delegate_output!(Shell);
delegate_seat!(Shell);
delegate_keyboard!(Shell);
delegate_pointer!(Shell);
delegate_shm!(Shell);
delegate_layer!(Shell);
delegate_registry!(Shell);

impl Dispatch<OrgAuroraAcrylicManagerV1, ()> for Shell {
    fn event(
        _state: &mut Self,
        _proxy: &OrgAuroraAcrylicManagerV1,
        _event: acrylic_protocol::org_aurora_acrylic_manager_v1::Event,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<OrgAuroraAcrylicV1, ()> for Shell {
    fn event(
        _state: &mut Self,
        _proxy: &OrgAuroraAcrylicV1,
        _event: acrylic_protocol::org_aurora_acrylic_v1::Event,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

#[cfg(test)]
mod week_order_tests {
    use super::*;

    #[test]
    fn english_japanese_and_portuguese_start_on_sunday() {
        use i18n::Language;
        assert!(week_starts_sunday(Language::En));
        assert!(week_starts_sunday(Language::Ja));
        assert!(week_starts_sunday(Language::PtBr));
        for language in [
            Language::ZhCn,
            Language::It,
            Language::De,
            Language::Fr,
            Language::Es,
            Language::Ru,
        ] {
            assert!(!week_starts_sunday(language), "{language:?}");
        }
    }

    #[test]
    fn the_sunday_first_grid_moves_the_leading_blanks() {
        use i18n::Language;
        // 2026-12-01 is a Tuesday: Monday-first has one blank, Sunday-first
        // has two, and the grid stays a whole number of weeks.
        i18n::set_language(Language::ZhCn);
        let monday = calendar_month_grid(2026, 12, None, &[]);
        assert_eq!(monday.days[0].day, None);
        assert_eq!(monday.days[1].day, Some(1));
        i18n::set_language(Language::En);
        let sunday = calendar_month_grid(2026, 12, None, &[]);
        assert_eq!(sunday.days[0].day, None);
        assert_eq!(sunday.days[1].day, None);
        assert_eq!(sunday.days[2].day, Some(1));
        assert_eq!(sunday.days.len() % 7, 0);
        // 2026-11-01 is a Sunday: it is the first cell, and the six Monday-
        // first blanks move to the end.
        let november = calendar_month_grid(2026, 11, None, &[]);
        assert_eq!(november.days[0].day, Some(1));
        assert_eq!(november.days.len() % 7, 0);
        // A 28-day February starting on Monday has no trailing blank in a
        // Monday-first grid; rebuilding must not drop a day.
        let february = calendar_month_grid(2027, 2, None, &[]);
        assert_eq!(february.days[0].day, None, "Sunday is blank");
        assert_eq!(february.days[1].day, Some(1), "Monday is the 1st");
        assert_eq!(february.days.len(), 35);
        assert_eq!(
            february.days.iter().filter(|day| day.day.is_some()).count(),
            28
        );
        i18n::set_language(Language::ZhCn);
    }
}

#[cfg(test)]
mod ai_scope_tests {
    use super::*;
    use aurora_ai::{DisplayAction, SettingKey};

    fn one_action(action: AiAction) -> AiPlan {
        AiPlan {
            id: "test-plan".to_string(),
            prompt: "test".to_string(),
            summary: "test".to_string(),
            actions: vec![action],
            steps: Vec::new(),
            writes: Vec::new(),
            network: false,
            undo: None,
            created: 0,
        }
    }

    #[test]
    fn file_plans_promise_the_real_folders_not_the_app_space() {
        let moving = one_action(AiAction::MoveFiles {
            items: vec![PathBuf::from("/home/aurora/下载/设计笔记.md")],
            destination: PathBuf::from("/home/aurora/文稿/项目"),
        });
        assert_eq!(ai_modal_scope_key(&moving), TextKey::AiModalScopeFiles);
        let renaming = one_action(AiAction::RenameFile {
            path: PathBuf::from("/home/aurora/下载/路线图.txt"),
            name: "路线图-最终.txt".to_string(),
        });
        assert_eq!(ai_modal_scope_key(&renaming), TextKey::AiModalScopeFiles);
    }

    #[test]
    fn settings_and_read_only_plans_keep_the_app_space_line() {
        let setting = one_action(AiAction::ToggleSetting {
            key: SettingKey::Dark,
            value: false,
        });
        assert_eq!(ai_modal_scope_key(&setting), TextKey::AiModalScope);
        let display = one_action(AiAction::Display {
            action: DisplayAction::EnableSecond,
        });
        assert_eq!(ai_modal_scope_key(&display), TextKey::AiModalScope);
    }
}
