//! The two persistent shell surfaces: the 32 px top ribbon and the 62 px Dock.
//!
//! Both used to be one 600×64 bottom panel. Splitting them is what makes the
//! design's work area (left 88, top 32) mean anything: the compositor reserves
//! exactly the strips these two surfaces occupy.
//!
//! Everything in this module is pure layout — no Wayland, no canvas. The
//! shell owns the surfaces and paints them; the geometry lives here so it can
//! be unit-tested against the design specification, which is where the two
//! subtle rules are: the right-hand group of the ribbon grows leftwards
//! (so it stays on screen at any width), and the Dock's height is the sum of
//! its cells (so a missing Flatpak shrinks it instead of leaving a gap).

use crate::l10n;
use aurora_common::theme::{METRICS, Theme};

/// Top-left rectangle in surface-local logical pixels.
pub use aurora_ui::Region;

// --- ribbon ---------------------------------------------------------------

/// Distance from the surface edge to the first and last control.
const RIBBON_PAD: i32 = 12;
/// A workspace chip. The design's `.ws-chip` is `min-width:20px; padding:0 6px`
/// with a 4 px gap between the active dot and the number, so an active chip is
/// 26 px wide and an inactive one 20.
const CHIP_W: i32 = 26;
const CHIP_H: i32 = 20;
const CHIP_GAP: i32 = 3;
/// Tray and tool buttons; the design's `.tb-tool` / `.tray` boxes.
const TOOL_W: i32 = 24;
const TRAY_W: i32 = 25;
// .ai-chip has two 1px borders, 7px insets, 11px sparkle, 5px gap
// and the 10px Inter label in the 1440px desktop delivery.
const AI_INSETS: i32 = 2 * (1 + 7) + 11 + 5;

// CSS budgets 10px for the AI label at 100%. Its ink can also occupy
// the two border pixels inside the chip without moving the clock.
pub fn ai_label_slot(scale: f32, measured: i32) -> i32 {
    ((10. * scale).round() as i32).max(measured - 2)
}

pub fn ai_style(scale: f32) -> aurora_text::TextStyle {
    aurora_text::TextStyle::new(9.5 * scale, 12. * scale, "Inter").weight(aurora_text::WEIGHT_TITLE)
}
// .c-right and .user-btn spacing from prototype.html.
const TRAY_GAP: i32 = 2;
const USER_TAIL: i32 = 5 + 10 + 4;
const USER_INSET: i32 = 3 + 1;
const AI_H: i32 = 23;
/// prototype.html .c-time has 7 px of padding at each end of a single line.
pub const CLOCK_PAD: i32 = 7;
const AVATAR_W: i32 = 24;

/// prototype.html .c-time inherits Inter and uses 10.5 px tabular digits.
/// Preserve the shell's existing 13 px line box during backend comparison.
pub fn clock_style(scale: f32) -> aurora_text::TextStyle {
    aurora_text::TextStyle::new(10.5 * scale, 13. * scale, "Inter").tabular(true)
}

pub fn clock_line(clock: Region, height: i32, style: aurora_text::TextStyle) -> Region {
    let line_height = style.line_height.ceil() as i32;
    let y = ((height as f32 - style.line_height) * 0.5).round() as i32;
    Region::new(
        clock.x as i32 + CLOCK_PAD,
        y,
        clock.width as i32 - 2 * CLOCK_PAD,
        line_height,
    )
}

/// The ribbon's controls, in surface-local coordinates.
///
/// `width` is the surface width the compositor assigned, which for an
/// anchored left+right layer is the whole output width.
pub struct RibbonLayout {
    pub chips: Vec<Region>,
    pub app_name: Region,
    pub search: Region,
    pub overview: Region,
    pub clock: Region,
    pub ai: Region,
    pub wifi: Region,
    pub volume: Region,
    pub battery: Region,
    pub bell: Region,
    pub avatar: Region,
}

/// Third-party SNI tray layout inside `.c-right`, placed immediately to the
/// left of `#clockBtn` (`prototype.html` `.app-tray`, `.app-tray-sep`,
/// `.tray-app`, `.tray-overflow`).
#[derive(Clone, Debug, PartialEq)]
pub struct AppTrayLayout {
    pub items: Vec<Region>,
    pub overflow: Option<Region>,
    pub separator: Option<Region>,
    /// Leftmost pixel occupied by the third-party tray (or `clock_x` when empty).
    pub left_edge: i32,
}

/// Inline cap from `docs/system-tray.md`: 4 items at ≥960 px, 2 items on narrow outputs.
pub fn app_tray_inline_cap(output_width: i32) -> usize {
    if output_width < 960 { 2 } else { 4 }
}

/// Lay out the third-party SNI tray to the left of `clock_x`.
///
/// When `item_count == 0`, returns an empty layout with `left_edge == clock_x`
/// so every existing ribbon and calendar coordinate stays pixel-identical.
pub fn app_tray_layout(
    output_width: i32,
    clock_x: i32,
    item_count: usize,
    overflow_label_width: i32,
) -> AppTrayLayout {
    if item_count == 0 {
        return AppTrayLayout {
            items: Vec::new(),
            overflow: None,
            separator: None,
            left_edge: clock_x,
        };
    }
    let cap = app_tray_inline_cap(output_width);
    let visible = item_count.min(cap);
    // `.c-right` gap (2) + `.app-tray-sep` right margin (3) + sep width (1).
    let sep_x = clock_x - TRAY_GAP - 3 - 1;
    let separator = Region::new(sep_x, 10, 1, 12);
    // `.app-tray-sep` left margin (3) + `.app-tray` gap (2).
    let mut right = sep_x - 3 - TRAY_GAP;

    let overflow = if item_count > cap {
        let width = (overflow_label_width + 10).max(TRAY_W);
        let region = Region::new(right - width, 4, width, 24);
        right = region.x as i32 - TRAY_GAP;
        Some(region)
    } else {
        None
    };

    let mut items = Vec::with_capacity(visible);
    for _ in 0..visible {
        let region = Region::new(right - TRAY_W, 4, TRAY_W, 24);
        right = region.x as i32 - TRAY_GAP;
        items.push(region);
    }
    items.reverse();

    let left_edge = items
        .first()
        .or(overflow.as_ref())
        .map_or(sep_x, |first| first.x as i32);

    AppTrayLayout {
        items,
        overflow,
        separator: Some(separator),
        left_edge,
    }
}

pub fn ribbon_layout(
    width: i32,
    workspace_count: u32,
    active_workspace: u32,
    app_width: i32,
    clock_width: i32,
    ai_label_width: i32,
) -> RibbonLayout {
    let ai_width = AI_INSETS + ai_label_width.max(10);
    let count = workspace_count.clamp(1, 9) as i32;
    let mut chips = Vec::with_capacity(count as usize);
    let mut x = RIBBON_PAD;
    for i in 0..count {
        let chip = if i as u32 != active_workspace {
            20
        } else {
            CHIP_W
        };
        chips.push(Region::new(x, 6, chip, CHIP_H));
        x += chip + CHIP_GAP;
    }
    // .c-topbar gap and .c-app padding-left.
    let app_x = x + 9 - CHIP_GAP + 3;

    // .c-right grows leftwards as the localized date or text size changes.
    let right = width - RIBBON_PAD;
    let avatar = Region::new(right - USER_TAIL - AVATAR_W, 4, AVATAR_W, 24);
    let bell = Region::new(avatar.x as i32 - USER_INSET - 2 - TRAY_W, 4, TRAY_W, 24);
    let battery = Region::new(bell.x as i32 - TRAY_GAP - TRAY_W, 4, TRAY_W, 24);
    let volume = Region::new(battery.x as i32 - TRAY_GAP - TRAY_W, 4, TRAY_W, 24);
    let wifi = Region::new(volume.x as i32 - TRAY_GAP - TRAY_W, 4, TRAY_W, 24);
    let ai = Region::new(wifi.x as i32 - 2 - ai_width, 4, ai_width, AI_H);
    let clock_w = clock_width + 2 * CLOCK_PAD;
    let clock = Region::new(ai.x as i32 - 2 - clock_w, 5, clock_w, 22);

    // .c-topbar has 9 px gaps. Let a long window title give way to the
    // clock before it can overlap either group of buttons.
    let available = clock.x as i32 - app_x - 2 * TOOL_W - 3 * 9;
    let app_w = app_width.min(available.max(0));
    let app_name = Region::new(app_x, 6, app_w, CHIP_H);
    let search = Region::new(app_x + app_w + 9, 5, TOOL_W, 22);
    let overview = Region::new(search.x as i32 + TOOL_W + 9, 5, TOOL_W, 22);

    RibbonLayout {
        chips,
        app_name,
        search,
        overview,
        clock,
        ai,
        wifi,
        volume,
        battery,
        bell,
        avatar,
    }
}

/// Ribbon background: the design's vertical gradient, from the theme's darkest
/// surface at the top to the same hue at roughly half the alpha at the bottom.
///
/// Returned as (top, bottom) so the draw pass can interpolate per row and the
/// test can assert both the direction and that the hue follows the theme.
pub fn ribbon_gradient(theme: &Theme) -> ([u8; 4], [u8; 4]) {
    if theme.high_contrast {
        return (theme.glass, theme.glass);
    }
    if theme.dark {
        let [r, g, b, _] = theme.sidebar;
        ([r, g, b, 224], [r, g, b, 107])
    } else {
        let [r, g, b, _] = theme.surface;
        ([r, g, b, 230], [r, g, b, 128])
    }
}

// --- dock -----------------------------------------------------------------

use aurora_common::settings::{DockPosition, DockSettings};
use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};

/// Input-transparent space on the inward side of the rail.
pub const TOOLTIP_SPACE: i32 = 160;
const CELL: i32 = 44;
const DOCK_GAP: i32 = 7;

/// One row of the Dock.
#[derive(Clone, Debug, PartialEq)]
pub struct DockCell {
    /// The whole hover/click target.
    pub region: Region,
    /// The icon inside it (centred, inset by a couple of pixels).
    pub icon: Region,
    /// True for the smaller bottom group.
    pub compact: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DockLayout {
    pub origin: (i32, i32),
    pub edge: DockPosition,
    pub ratio: f32,
    pub width: i32,
    pub avatar: Region,
    pub pill: Region,
    pub orb: Region,
    pub orb_icon: Region,
    pub separators: [Region; 2],
    /// The pinned application cells, top to bottom.
    pub apps: Vec<DockCell>,
    /// Settings and trash.
    pub bottom: Vec<DockCell>,
    pub height: i32,
}

impl DockLayout {
    pub fn tooltip(&self, cell: Region, w: i32, h: i32) -> Region {
        let p = self.pill;
        let rect = cell.rect();
        let (x, y) = match self.edge {
            DockPosition::Left => ((p.x + p.width) as i32 + 10, rect.center_y() as i32 - h / 2),
            DockPosition::Right => (p.x as i32 - w - 10, rect.center_y() as i32 - h / 2),
            DockPosition::Bottom => (rect.center_x() as i32 - w / 2, p.y as i32 - h - 10),
        };
        Region::new(
            x.clamp(0, (self.width - w).max(0)),
            y.clamp(0, (self.height - h).max(0)),
            w,
            h,
        )
    }
}

// dock-v2.css .dock, .dock-bottom, .side-sep and prototype.html .ava.
// Reserve complete slots for the scrolling app group so keyboard and pointer
// navigation never land on a partially visible app.
pub fn dock_for_output(
    apps: usize,
    settings: bool,
    size: (u32, u32),
    prefs: &DockSettings,
) -> DockLayout {
    let edge = prefs.position;
    let horizontal = edge == DockPosition::Bottom;
    let r = prefs.ratio();
    let rail = prefs.thickness();
    let (sw, sh) = (size.0 as i32, size.1 as i32);
    let limit = if horizontal { sw - 28 } else { sh - 90 };
    let side = CELL as f32 * r;
    let gap = DOCK_GAP as f32 * r;
    let n = 1 + usize::from(settings);
    let fixed = 2. + 18. * r + side + 6. + 3. * gap + 2. + n as f32 * (side - 4. + 4. * r) + 29.;
    let count = apps.min(((limit as f32 - fixed) / (side + gap)).floor() as usize);
    let length = (fixed + count as f32 * (side + gap)).round() as i32;
    let (pw, ph) = if horizontal {
        (length, rail)
    } else {
        (rail, length)
    };
    let (width, height) = if horizontal {
        (pw, ph + TOOLTIP_SPACE)
    } else {
        (pw + TOOLTIP_SPACE, ph)
    };
    let origin = match edge {
        DockPosition::Left => (METRICS.dock_left, METRICS.dock_top),
        DockPosition::Right => (sw - width - METRICS.dock_left, METRICS.dock_top),
        DockPosition::Bottom => ((sw - width) / 2, sh - height - METRICS.dock_left),
    };
    let axis =
        || (if horizontal { E::row() } else { E::column() }).align_items(LayoutAlignItems::CENTER);
    let before = |e: E, v| {
        if horizontal {
            e.margin(0., 0., 0., v)
        } else {
            e.margin(v, 0., 0., 0.)
        }
    };
    let sep = |name| {
        (if horizontal {
            E::box_().size(1., 28.).margin(0., 1., 0., 1.)
        } else {
            E::box_().size(28., 1.).margin(1., 0., 1., 0.)
        })
        .name(name)
    };
    let square = |name: String, s: f32, ic: f32| {
        axis()
            .name(name.clone())
            .size(s, s)
            .flex_shrink(0.)
            .justify_content(LayoutJustify::CENTER)
            .child(E::box_().name(format!("{name}.icon")).size(ic, ic))
    };
    let app = |i: usize, small: bool| {
        let d = if small { 4. } else { 0. };
        square(format!("app{i}"), side - d, 38. * r - d)
    };
    let group = axis()
        .gap(4. * r)
        .flex_shrink(0.)
        .children((0..n).map(|i| app(i + count, true)))
        .child(before(E::box_().name("avatar").size(26., 26.), 3.));
    let pad = 9. * r + 1.;
    let pill = axis()
        .size(pw as f32, ph as f32)
        .name("pill")
        .gap(gap)
        .px(if horizontal { pad } else { 0. })
        .py(if horizontal { 0. } else { pad })
        .child(square("orb".into(), side, 26. * r))
        .child(sep("first"))
        .children((0..count).map(|i| app(i, false)))
        .child(sep("last"))
        .child(before(group, 2.));
    let root = E::row()
        .size(width as f32, height as f32)
        .justify_content(if edge == DockPosition::Right {
            LayoutJustify::END
        } else {
            LayoutJustify::START
        })
        .align_items(LayoutAlignItems::END)
        .child(pill);
    let tree = layout_to_scene(root, width, height, None);
    let rect = |name: &str| {
        let b = tree.rect(name).unwrap();
        Region::new(b.left, b.top, b.right - b.left, b.bottom - b.top)
    };
    let cell = |i| DockCell {
        region: rect(&format!("app{i}")),
        icon: rect(&format!("app{i}.icon")),
        compact: i >= count,
    };
    DockLayout {
        pill: rect("pill"),
        orb: rect("orb"),
        orb_icon: rect("orb.icon"),
        avatar: rect("avatar"),
        separators: [rect("first"), rect("last")],
        apps: (0..count).map(cell).collect(),
        bottom: (count..count + n).map(cell).collect(),
        height,
        width,
        origin,
        ratio: r,
        edge,
    }
}

#[cfg(test)]
pub fn dock_layout(apps: usize, settings: bool) -> DockLayout {
    dock_for_output(apps, settings, (1440, 900), &DockSettings::default())
}

pub const DOCK_SETTINGS_ID: &str = "org.aurora.Settings";

pub fn default_dock_pins() -> Vec<String> {
    PINNED_APPS
        .iter()
        .map(|(id, _, _)| *id)
        .chain([DOCK_SETTINGS_ID])
        .map(str::to_owned)
        .collect()
}

// prototype.html `.app-menu` and `.app-menu button`.
pub const APP_MENU_WIDTH: i32 = 172;
pub const APP_MENU_INSET: i32 = 5;
pub const APP_MENU_ROW_HEIGHT: i32 = 28;

/// prototype.html `.app-menu-sep` / `.tray-menu-sep`: 1 px hairline with 4 px vertical margin.
pub const MENU_SEPARATOR_HEIGHT: i32 = 9;

pub fn app_menu_region_with_separators(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    rows: usize,
    separators: usize,
    scale: f32,
) -> Region {
    const EDGE: i32 = 4;
    let menu_width =
        ((APP_MENU_WIDTH as f32 * scale).round() as i32).min((width - 2 * EDGE).max(1));
    let menu_height = 2 * APP_MENU_INSET
        + rows as i32 * app_menu_row_height(scale)
        + separators as i32 * MENU_SEPARATOR_HEIGHT;
    Region::new(
        (x + EDGE).clamp(EDGE, (width - menu_width - EDGE).max(EDGE)),
        (y + EDGE).clamp(EDGE, (height - menu_height - EDGE).max(EDGE)),
        menu_width,
        menu_height,
    )
}

/// Anchor a ribbon dropdown (`.tray-menu` / `.tray-overflow-menu`) at `top: 36px`,
/// right-aligned to `anchor_right_x` and clamped ≥ 4 px inside the output.
pub fn tray_menu_region(
    anchor_right_x: i32,
    width: i32,
    height: i32,
    rows: usize,
    separators: usize,
    scale: f32,
) -> Region {
    const EDGE: i32 = 4;
    const TOP: i32 = 36;
    let menu_width =
        ((APP_MENU_WIDTH as f32 * scale).round() as i32).min((width - 2 * EDGE).max(1));
    let menu_height = 2 * APP_MENU_INSET
        + rows as i32 * app_menu_row_height(scale)
        + separators as i32 * MENU_SEPARATOR_HEIGHT;
    Region::new(
        (anchor_right_x - menu_width).clamp(EDGE, (width - menu_width - EDGE).max(EDGE)),
        TOP.clamp(EDGE, (height - menu_height - EDGE).max(EDGE)),
        menu_width,
        menu_height,
    )
}

pub fn app_menu_row_height(scale: f32) -> i32 {
    (APP_MENU_ROW_HEIGHT as f32 * scale).round() as i32
}

/// The pinned Dock applications, in the design's order: `(app id, label,
/// icon name)`.
///
/// These are identities, not registry lookups: the Dock shows the same six
/// cells whether or not a Flatpak is installed, so a missing app falls back to
/// an initial-letter tile instead of silently dropping out of the bar. The
/// launcher still resolves the real desktop entry when it launches.
///
/// The two Flatpak ids are the ones the image ships (`scripts/build-local-
/// flatpak-repo.sh`).
pub const PINNED_APPS: [(&str, &str, &str); 6] = [
    ("org.aurora.Files", "Files", "files"),
    ("org.aurora.Terminal", "Terminal", "terminal"),
    ("org.aurora.Editor", "Editor", "editor"),
    ("org.aurora.Store", "Store", "store"),
    ("org.chromium.Chromium", "Chromium", "browser"),
    ("org.gnome.Loupe", "Loupe", "photos"),
];

/// Older Aurora desktop entries and Chromium's X11 class use these aliases.
pub fn canonical_app_id(id: &str) -> &str {
    let id = id.strip_suffix(".desktop").unwrap_or(id);
    match id {
        "aurora-files" => "org.aurora.Files",
        "aurora-term" => "org.aurora.Terminal",
        "aurora-editor" => "org.aurora.Editor",
        "aurora-store" => "org.aurora.Store",
        "aurora-settings" => "org.aurora.Settings",
        "chromium" | "Chromium" | "chromium-browser" => "org.chromium.Chromium",
        _ => id,
    }
}

/// The app id's own name, for the ribbon's current-application label.
///
/// `org.aurora.Files` reads as `Files`, `org.chromium.Chromium` as `Chromium`.
/// A Flatpak app id is reverse-DNS and the last component is the product name
/// by convention, which is the best available answer without a desktop entry.
pub fn app_display_name(app_id: &str) -> String {
    let last = app_id.rsplit('.').next().unwrap_or(app_id).trim();
    if last.is_empty() {
        return app_id.to_string();
    }
    last.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::settings::Settings;

    #[cfg(feature = "skia-clock-test")]
    #[test]
    fn skia_clock_migration() {
        let dir = std::path::PathBuf::from(
            std::env::var_os("AURORA_TEST_FONT_DIR").expect("run just skia-clock"),
        );
        let skia = aurora_text::TextRenderer::from_dir(&dir).unwrap();
        let mut measurements = Vec::new();
        let mut new_strip = image::RgbaImage::new(1440, 32 * 18);
        for scale in [1., 1.25, 1.5] {
            let style = clock_style(scale);
            for date in ["12月4日 周五", "Fri, Dec 4"] {
                let mut previous = None;
                for time in ["15:08", "11:11", "00:00"] {
                    let text = format!("{date} · {time}");
                    let width = skia.measure_styled(&text, style).ceil() as i32;
                    let measured = skia.measure_styled("AI", ai_style(scale)).ceil() as i32;
                    let label = ai_label_slot(scale, measured);
                    assert!(measured <= label + 2);
                    let layout = ribbon_layout(1440, 4, 0, 64, width, label);
                    let line = clock_line(layout.clock, METRICS.topbar_h, style);
                    assert_eq!(layout.clock.x + layout.clock.width + 2., layout.ai.x);
                    assert!(layout.ai.width >= (AI_INSETS + label) as f64);
                    assert_eq!(layout.clock.height, 22.);
                    assert_eq!(line.width as i32, width);
                    assert!(
                        line.y >= layout.clock.y
                            && line.y + line.height <= layout.clock.y + layout.clock.height
                    );
                    if let Some(prev) = previous {
                        assert_eq!(width, prev, "clock jumps when digits change");
                    }
                    previous = Some(width);
                    let mut paragraph = skia.layout(&text, style, [255; 4], width as f32, true);
                    assert_eq!(paragraph.unresolved_glyphs(), Some(0));
                    assert!(
                        !paragraph.did_exceed_max_lines(),
                        "{text} truncated at {width}"
                    );
                    let bitmap = skia.try_single_line(&text, style, [255; 4]).unwrap();
                    assert_eq!(bitmap.width as i32, width);
                    assert!(bitmap.pixels.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
                    let row = measurements.len() as i32 * METRICS.topbar_h;
                    let image =
                        image::RgbaImage::from_raw(bitmap.width, bitmap.height, bitmap.pixels)
                            .unwrap();
                    image::imageops::replace(
                        &mut new_strip,
                        &image,
                        line.x as i64,
                        i64::from(row) + line.y as i64,
                    );
                    measurements.push(serde_json::json!({"text":text,"font_size":style.font_size,
                    "text_scale":scale,"skia_width":width,
                    "clock_right":layout.clock.x + layout.clock.width,"line_x":line.x,"line_y":line.y,"line_height":style.line_height}));
                }
            }
        }

        if let Some(dir) = std::env::var_os("AURORA_CLOCK_REPORT") {
            let dir = std::path::PathBuf::from(dir);
            new_strip.save(dir.join("skia.png")).unwrap();
            std::fs::write(
                dir.join("metrics.json"),
                serde_json::to_vec_pretty(&measurements).unwrap(),
            )
            .unwrap();
        }
    }

    #[test]
    fn the_ribbon_left_group_starts_at_the_padding_and_the_chips_do_not_overlap() {
        let layout = ribbon_layout(1440, 4, 0, 32, 104, 10);
        assert_eq!(layout.chips.len(), 4);
        assert_eq!(layout.chips[0], Region::new(12, 6, 26, 20));
        for pair in layout.chips.windows(2) {
            let gap = pair[1].x - (pair[0].x + pair[0].width);
            assert_eq!(gap, 3.0, "chip gap changed");
            assert!(
                pair[0].x + pair[0].width <= pair[1].x,
                "chips overlap: {pair:?}"
            );
        }
        // The app name follows the chips with the design's 9 px gap, then the
        // two tool buttons.
        let last_chip = layout.chips.last().unwrap();
        assert_eq!(last_chip.width, 20.);
        assert_eq!(layout.app_name.x, 119.);
        for i in 0..4 {
            let shifted = ribbon_layout(1440, 4, i, 32, 104, 10);
            assert_eq!(shifted.chips[i as usize].width, 26.);
            assert_eq!(shifted.app_name, layout.app_name);
        }
        assert_eq!(layout.search.x, layout.app_name.x + 32.0 + 9.0);
        assert_eq!(layout.overview.x, layout.search.x + 24.0 + 9.0);
    }

    #[test]
    fn the_right_hand_group_is_pinned_to_the_right_edge_at_any_width() {
        for width in [1280, 1440, 1920, 3840] {
            let layout = ribbon_layout(width, 4, 0, 32, 104, 10);
            assert_eq!(
                layout.avatar.x + layout.avatar.width,
                width as f64 - 12.0 - f64::from(USER_TAIL),
                "the user button must sit 12 px from the right edge at {width}"
            );
            // Left to right: clock, AI, wifi, volume, battery, bell, avatar.
            let order = [
                layout.clock,
                layout.ai,
                layout.wifi,
                layout.volume,
                layout.battery,
                layout.bell,
                layout.avatar,
            ];
            for pair in order.windows(2) {
                assert!(
                    pair[0].x + pair[0].width <= pair[1].x,
                    "the right group overlaps at width {width}: {pair:?}"
                );
            }
        }
    }

    #[test]
    fn a_narrow_output_keeps_the_right_group_on_screen() {
        let layout = ribbon_layout(800, 4, 0, 900, 230, 10);
        assert_eq!(layout.clock.width, 244.0);
        assert_eq!(layout.clock.x + layout.clock.width, 800.0 - 213.);
        assert_eq!(
            layout.overview.x + layout.overview.width + 9.0,
            layout.clock.x
        );
        assert!(layout.app_name.width > 0.0);
        assert_eq!(
            layout.app_name.x + layout.app_name.width + 9.0,
            layout.search.x
        );
        assert!(layout.clock.y >= 0.0 && layout.clock.y + layout.clock.height <= 32.0);
        for region in [
            layout.ai,
            layout.wifi,
            layout.volume,
            layout.battery,
            layout.bell,
            layout.avatar,
        ] {
            assert!(
                region.y + region.height <= 32.0,
                "a control is taller than the ribbon: {region:?}"
            );
        }
    }

    #[test]
    fn the_ribbon_gradient_follows_the_theme_and_fades_downwards() {
        let mut settings = Settings::default();
        let dark = Theme::from(&settings);
        let (top, bottom) = ribbon_gradient(&dark);
        assert_eq!(top[3], 224, "the dark ribbon starts at the design's 88 %");
        assert_eq!(bottom[3], 107, "and ends at the design's 42 %");
        assert_eq!(&top[..3], &dark.sidebar[..3], "the hue must be the theme's");

        settings.dark = false;
        let light = Theme::from(&settings);
        let (top, bottom) = ribbon_gradient(&light);
        assert_eq!(&top[..3], &light.surface[..3]);
        assert!(
            top[3] > bottom[3],
            "the gradient must fade downwards in both themes"
        );
    }

    #[test]
    fn the_dock_ends_after_the_avatar_with_all_six_apps() {
        let layout = dock_layout(6, true);
        assert_eq!(layout.height, 516);
        assert_eq!(layout.pill.height, 516.0);
    }

    #[test]
    fn the_dock_shrinks_when_an_app_is_not_installed() {
        let four = dock_layout(4, true);
        assert_eq!(four.height, 516 - 2 * (CELL + DOCK_GAP));
        // Every cell still sits inside the pill.
        for cell in four.apps.iter().chain(four.bottom.iter()) {
            assert!(
                cell.region.y >= four.orb.y + four.orb.height
                    && cell.region.y + cell.region.height <= four.height as f64,
                "a cell escaped the pill: {cell:?}"
            );
        }
        assert!(four.bottom.len() == 2);
        let avatar = four.avatar;
        assert_eq!(four.height as f64 - avatar.y - avatar.height, 10.0);
    }

    #[test]
    fn each_dock_cell_centres_its_icon() {
        let layout = dock_layout(6, true);
        let cell = &layout.apps[0];
        assert_eq!(
            cell.icon.x,
            (METRICS.dock_w - METRICS.dock_icon) as f64 / 2.0
        );
        assert_eq!(cell.icon.width, METRICS.dock_icon as f64);
        assert_eq!(
            cell.icon.y - cell.region.y,
            (CELL - METRICS.dock_icon) as f64 / 2.0
        );
        let compact = &layout.bottom[0];
        assert!(compact.compact);
        assert_eq!(compact.icon.width, 34.0);
        assert_eq!(compact.icon.y - compact.region.y, 3.0);
    }

    #[test]
    fn the_dock_tooltip_starts_clear_of_the_pill() {
        let layout = dock_layout(6, true);
        let tip = layout.tooltip(layout.apps[2].region, 70, 26);
        let (x, y) = (tip.x, tip.y + 13.);
        assert_eq!(x, METRICS.dock_w as f64 + 10.0);
        assert_eq!(y, layout.apps[2].region.y + 22.0);
        // The strip reserved for it is inside the surface.
        assert!(
            x + 12.0 < (METRICS.dock_w + TOOLTIP_SPACE) as f64,
            "the tooltip would be clipped"
        );
    }

    #[test]
    fn the_dock_top_matches_the_metrics_gap() {
        // 76 = 32 ribbon + 44 of breathing space. The dock must start below
        // the ribbon, or its first cell would sit under the titlebar area.
        assert_eq!(METRICS.dock_top, 76);
        assert_eq!(dock_layout(6, true).pill.y, 0.0, "the pill is the surface");
    }

    #[test]
    fn app_names_come_from_the_last_component_of_the_id() {
        assert_eq!(app_display_name("org.aurora.Files"), "Files");
        assert_eq!(app_display_name("org.chromium.Chromium"), "Chromium");
        assert_eq!(app_display_name("flatpak"), "flatpak");
        assert_eq!(app_display_name(""), "");
    }

    #[test]
    fn the_pinned_apps_are_unique_and_carry_a_label_and_an_icon() {
        // A duplicate id would make two cells point at one window, and an
        // empty icon name would silently draw an initial-letter tile in the
        // image we ship.
        let mut seen = std::collections::HashSet::new();
        for (app_id, label, icon) in PINNED_APPS {
            assert!(seen.insert(app_id), "duplicate pinned app {app_id}");
            assert!(!label.is_empty(), "{app_id} has no label");
            assert!(!icon.is_empty(), "{app_id} has no icon");
            // The icon name must be the file stem the asset installer writes.
            assert!(
                !icon.contains('.') && !icon.contains('/'),
                "{app_id}: {icon} is not a bare icon name"
            );
        }
        assert_eq!(PINNED_APPS.len(), 6, "the design pins six cells");
    }
}

// --- launcher -------------------------------------------------------------

/// The launcher's content column, from design-spec §7.4.
///
/// The overlay is fullscreen but the *content* is a 1040 px column starting
/// 86 px down, centred. That is the difference between this launcher and a
/// command palette: the design is explicit that it is not a 700 px box.
// prototype.html .launch-inner, .launch-search, .launch-chips and .app-tile.
pub const LAUNCH_W: i32 = 1040;
pub const LAUNCH_TOP: i32 = 86;
pub const LAUNCH_SEARCH_W: i32 = 580;
pub const LAUNCH_SEARCH_H: i32 = 54;
pub const LAUNCH_CHIP_H: i32 = 28;
/// The design's 12 px horizontal padding around a two-character chip label.
pub const LAUNCH_CHIP_W: i32 = 46;
pub const LAUNCH_RECENT_H: i32 = 56;
#[cfg(test)]
pub const LAUNCH_TILE_H: i32 = 100;
pub const LAUNCH_COLUMNS: i32 = 6;
/// The AI card only appears when a search matched nothing.
pub const LAUNCH_AI_H: i32 = 72;

/// Application grid columns from \`prototype.html\`'s \`.app-grid\`.
pub fn launcher_columns(width: i32, scale: f32) -> usize {
    if scale > 1.0 && width < 900 {
        4
    } else {
        LAUNCH_COLUMNS as usize
    }
}

/// Everything the launcher paints, in surface-local coordinates.
pub struct LaunchLayout {
    /// Ornamental orb beside the title.
    pub orb: Region,
    pub title: Region,
    /// The `Esc` hint at the top right of the content column.
    pub esc: Region,
    pub search: Region,
    pub chips: Vec<Region>,
    /// Section label above the recent cards.
    pub recent_label: Region,
    pub recent: Vec<Region>,
    /// Section label above the app grid.
    pub apps_label: Region,
    pub tiles: Vec<Region>,
    /// Page dots, centred under the grid.
    pub dots: Vec<Region>,
    pub prev: Region,
    pub next: Region,
    /// The full-width "hand this to Aurora AI" card, shown only on no results.
    pub ai: Region,
    pub page_size: usize,
}

/// The launcher's content column: `(left, width)`.
///
/// Shared by the grid layout and the search-results list so both start on the
/// same pixel; a query must not visibly shift the column sideways.
fn launcher_column(width: i32) -> (i32, i32) {
    let column = (width - 80).clamp(360, LAUNCH_W).min((width - 8).max(50));
    ((width - column) / 2, column)
}

/// Lay the launcher out for `width` x `height` (the surface size), `chips`
/// categories, `recent` card count and `tiles` result count.
///
/// Pure geometry: the shell paints exactly these rectangles and hit-tests the
/// same ones, so a chip cannot be drawn in one place and clicked in another.
/// The column is centred, and clamped to the surface so a smaller-than-design
/// output shrinks the layout instead of clipping it.
#[cfg(test)]
pub fn launch_layout(
    width: i32,
    height: i32,
    chips: usize,
    recent: usize,
    tiles: usize,
) -> LaunchLayout {
    launch_layout_paged(width, height, chips, recent, tiles, tiles)
}

/// [`launch_layout`] with the total result count for the page dots.
///
/// `visible` tiles are the current page; `total` is what the whole result set
/// contains. The design has no page dots for its 12 applications, so the dots
/// only appear when paging is actually needed — and then they sit directly
/// under the grid, not pinned to the bottom of the screen.
#[cfg(test)]
pub fn launch_layout_paged(
    width: i32,
    height: i32,
    chips: usize,
    recent: usize,
    visible: usize,
    total: usize,
) -> LaunchLayout {
    let widths = vec![LAUNCH_CHIP_W; chips];
    launch_layout_paged_widths(width, height, &widths, recent, visible, total, 1.0)
}

/// [`launch_layout_paged`] with measured chip widths.
///
/// The design's 46 px chip fits two Chinese characters; an English label or a
/// pseudo-locale can be wider, so the shell measures each label and passes the
/// widths in. The minimum keeps the design's size for short labels.
pub fn launch_layout_paged_widths(
    width: i32,
    height: i32,
    chip_widths: &[i32],
    recent: usize,
    visible: usize,
    total: usize,
    scale: f32,
) -> LaunchLayout {
    let (left, column) = launcher_column(width);
    let scaled = |value: i32| (value as f32 * scale).round() as i32;
    let top = if scale > 1.0 && height <= 700 {
        24
    } else {
        LAUNCH_TOP.min((height - 240).max(24))
    };
    let head_h = 34.max(scaled(24));
    let search_h = scaled(LAUNCH_SEARCH_H);
    let chip_h = scaled(LAUNCH_CHIP_H);
    let recent_h = scaled(LAUNCH_RECENT_H);
    let tile_h = 85 + scaled(15); // .app-tile: 20 padding + 56 icon + 9 gap + name
    let columns = launcher_columns(width, scale) as i32;

    let head_inset = 4;
    let orb = Region::new(left + head_inset, top + (head_h - 34) / 2, 34, 34);
    let title = Region::new(
        orb.x as i32 + 45,
        top + (head_h - scaled(24)) / 2,
        (column - 150).max(1),
        scaled(24),
    );
    let esc_w = if scale > 1.0 { scaled(76) } else { 60 };
    let esc_right = left + column - head_inset;
    let esc = Region::new(
        esc_right - esc_w,
        top + (head_h - scaled(20)) / 2,
        esc_w,
        scaled(20),
    );

    let search_top = top + head_h + 20;
    let search = Region::new(left, search_top, LAUNCH_SEARCH_W.min(column), search_h);

    let mut chip_top = search_top + search_h + 14;
    let mut chip_regions = Vec::with_capacity(chip_widths.len());
    let mut chip_x = left + 2;
    for width in chip_widths {
        let width = (*width).clamp(LAUNCH_CHIP_W, column - 4);
        if chip_x > left + 2 && chip_x + width > left + column - 2 {
            chip_top += chip_h + 6;
            chip_x = left + 2;
        }
        chip_regions.push(Region::new(chip_x, chip_top, width, chip_h));
        chip_x += width + 6;
    }

    // The design's vertical flow: `.launch-sec` inherits `line-height: 1.45`
    // (`11px * 1.45 ≈ 16 px`), a 9 px gap, then its cards/grid; sections are
    // 22 px apart. Match Chromium's exact 16 px line box, 6 px `.app-grid`
    // row gap and `repeat(6, 1fr)` remainder distribution.
    let label_h = scaled(16);
    let label_gap = 9;
    let section_gap = 22;
    let list_top = chip_top + chip_h + 22;
    let recent_label = Region::new(left + 4, list_top, column - 8, label_h);
    let mut recent_regions = Vec::with_capacity(recent);
    let mut apps_top = list_top;
    if recent > 0 {
        let cards_top = list_top + label_h + label_gap;
        let gap = 8;
        let card_w = (column - gap * (recent as i32 - 1)) / recent.max(1) as i32;
        for index in 0..recent {
            let x = left + index as i32 * (card_w + gap);
            recent_regions.push(Region::new(x, cards_top, card_w, recent_h));
        }
        apps_top = cards_top + recent_h + section_gap;
    }

    let apps_label = Region::new(left + 4, apps_top, column - 8, label_h);
    let grid_top = apps_top + label_h + label_gap;
    let gap = 6;
    let row_step = tile_h + gap;
    let rows = if scale > 1.0 {
        ((height - grid_top - 30 + gap) / row_step).clamp(1, 4)
    } else {
        // Preserve the default-size launcher pager and arrow positions.
        let used = 322 + if recent > 0 { LAUNCH_RECENT_H + 8 } else { 0 };
        ((height - used) / tile_h).clamp(1, 4)
    };
    let per_page = (columns * rows) as usize;
    let tile_w = ((column - gap * (columns - 1)) as f32 / columns as f32)
        .round()
        .max(1.0) as i32;
    let col_step = (column + gap) as f32 / columns as f32;
    let mut tile_regions = Vec::with_capacity(visible);
    for index in 0..visible {
        let column_index = index as i32 % columns;
        let row_index = index as i32 / columns;
        if row_index >= rows {
            break;
        }
        let x = left + (column_index as f32 * col_step).round() as i32;
        tile_regions.push(Region::new(
            x,
            grid_top + row_index * row_step,
            tile_w,
            tile_h,
        ));
    }

    // The AI card sits where the grid would be, so the two never overlap.
    let ai = Region::new(
        left,
        if scale > 1.0 { list_top } else { grid_top },
        column,
        scaled(LAUNCH_AI_H),
    );

    let used_rows = if tile_regions.is_empty() {
        0
    } else {
        (tile_regions.len() as i32 + columns - 1) / columns
    };
    let grid_bottom = grid_top + (used_rows * row_step - (row_step - tile_h)).max(0);
    let pages = total.max(1).div_ceil(per_page).max(1);
    let dots_top = grid_bottom + 6;
    let dot_gap = 14;
    let mut dots = Vec::new();
    let mut prev = Region::new(left, dots_top, 32, 20);
    let mut next = Region::new(left, dots_top, 32, 20);
    if pages > 1 {
        let total_width = pages as i32 * dot_gap;
        let start = (width - total_width) / 2 + 4;
        for index in 0..pages {
            dots.push(Region::new(start + index as i32 * dot_gap, dots_top, 6, 6));
        }
        prev = Region::new(start - 40, dots_top - 4, 28, 20);
        next = Region::new(start + total_width + 14, dots_top - 4, 28, 20);
    }

    LaunchLayout {
        orb,
        title,
        esc,
        search,
        chips: chip_regions,
        recent_label,
        recent: recent_regions,
        apps_label,
        tiles: tile_regions,
        dots,
        prev,
        next,
        ai,
        page_size: per_page,
    }
}

/// A section of the launcher's search results: its group index and heading.
pub struct SearchGroupLayout {
    pub group: usize,
    pub header: Region,
    pub rows: Vec<(usize, Region)>,
}

pub const SEARCH_HEADER_H: i32 = 24;
pub const SEARCH_ROW_H: i32 = 44;
pub const SEARCH_ROW_GAP: i32 = 2;

/// Show whole rows from the search offset. When the list starts partway
/// through a group, repeat that group's heading so its source stays visible.
pub fn search_layout(
    grid: &LaunchLayout,
    height: i32,
    counts: &[usize],
    scale: f32,
    mut offset: usize,
) -> Vec<SearchGroupLayout> {
    let left = grid.orb.x as i32 - 4;
    let column = grid.recent_label.width as i32 + 8;
    let mut y = grid.recent_label.y as i32;
    let bottom = height - (44.0 * scale).round() as i32;
    let header_h = (SEARCH_HEADER_H as f32 * scale).round() as i32;
    let row_h = (SEARCH_ROW_H as f32 * scale).round() as i32;
    let mut groups = Vec::new();
    for (group, &count) in counts.iter().enumerate() {
        if offset >= count {
            offset -= count;
            continue;
        }
        if y + header_h + row_h > bottom {
            break;
        }
        let header = Region::new(left, y, column, header_h);
        y += header_h;
        let mut rows = Vec::new();
        for index in offset..count {
            if y + row_h > bottom {
                break;
            }
            rows.push((index, Region::new(left, y, column, row_h)));
            y += row_h + SEARCH_ROW_GAP;
        }
        groups.push(SearchGroupLayout {
            group,
            header,
            rows,
        });
        offset = 0;
    }
    groups
}

/// Which grid tile a keyboard arrow should move to.
///
/// The design asks for `←↑→↓` to move through the grid, with `Home`/`End`
/// jumping to the ends. Movement is by column, so `↓` from the last row stays
/// put rather than wrapping to the next page — wrapping would make a six-wide
/// grid feel like a list.
pub fn grid_neighbour(
    index: usize,
    count: usize,
    columns: usize,
    delta_x: i32,
    delta_y: i32,
) -> usize {
    if count == 0 {
        return 0;
    }
    let index = index.min(count - 1);
    let column = (index % columns) as i32;
    let row = (index / columns) as i32;
    let target_column = (column + delta_x).clamp(0, columns as i32 - 1);
    let target_row = (row + delta_y).max(0);
    let target = target_row as usize * columns + target_column as usize;
    if target >= count { index } else { target }
}

#[cfg(test)]
mod launcher_tests {
    use super::*;

    #[test]
    fn the_content_column_is_1040_and_starts_86_px_down() {
        let layout = launch_layout(1440, 900, 5, 4, 12);
        assert_eq!(layout.search.width, 580.0, "the design's search width");
        assert_eq!(layout.search.height, 54.0);
        // Centred: (1440 - 1040) / 2 = 200; `.launch-head` adds `padding: 0 4px`.
        assert_eq!(layout.orb.x, 204.0);
        assert_eq!(layout.orb.y, 86.0);
        assert_eq!(layout.title.x, 249.0, "34 px orb + 11 px gap");
        // The Esc hint is at the right edge of the column.
        assert_eq!(layout.esc.x + layout.esc.width, 200.0 + 1040.0 - 4.0);
    }

    #[test]
    fn a_wider_chip_label_pushes_the_next_chip_right() {
        // The design's 46 px chip fits two Chinese characters; English labels
        // are measured and may be wider. The minimum still applies to short
        // labels, and the row keeps the 6 px gap.
        let widths = [46, 62, 46, 46, 46];
        let layout = launch_layout_paged_widths(1440, 900, &widths, 4, 12, 12, 1.0);
        assert_eq!(layout.chips[1].width, 62.0);
        assert_eq!(layout.chips[2].x - layout.chips[1].x, 68.0);
        assert_eq!(layout.chips[0].width, LAUNCH_CHIP_W as f64);
    }

    #[test]
    fn six_columns_of_tiles_fit_the_column() {
        let layout = launch_layout(1440, 900, 5, 4, 12);
        assert_eq!(layout.tiles.len(), 12, "the design draws 12 tiles");
        // First row: six tiles, all inside the column.
        for tile in layout.tiles.iter().take(6) {
            assert!(tile.x >= 200.0);
            assert!(tile.x + tile.width <= 200.0 + 1040.0);
        }
        // Second row starts below the first with the 6 px CSS gap.
        assert_eq!(
            layout.tiles[6].y - layout.tiles[0].y,
            (LAUNCH_TILE_H + 6) as f64
        );
        // Columns advance by the tile width plus the 6 px gap.
        let step = layout.tiles[1].x - layout.tiles[0].x;
        assert_eq!(step, layout.tiles[0].width + 6.0);
    }

    #[test]
    fn a_smaller_output_shrinks_the_column_instead_of_clipping_it() {
        // 1024x600 is below the design's reference size.
        let layout = launch_layout(1024, 600, 5, 4, 12);
        assert!(layout.orb.x >= 0.0, "the column must not run off the left");
        assert!(layout.esc.x + layout.esc.width <= 1024.0);
        assert!(layout.tiles.iter().all(|t| t.y + t.height <= 600.0));
        // The search shrinks to the column, never wider than it.
        assert!(layout.search.width <= 1024.0 - 80.0);
    }

    #[test]
    fn the_ai_card_occupies_the_grid_area_rather_than_overlapping_it() {
        let layout = launch_layout(1440, 900, 5, 0, 0);
        assert_eq!(layout.tiles.len(), 0);
        // The section is a 16 px line box followed by a 9 px gap.
        assert_eq!(layout.ai.y, layout.apps_label.y + 25.0);
        assert_eq!(layout.ai.width, 1040.0, "the card is full width");
    }

    #[test]
    fn without_recent_items_the_grid_moves_up() {
        let with = launch_layout(1440, 900, 5, 4, 12);
        let without = launch_layout(1440, 900, 5, 0, 12);
        assert!(
            without.tiles[0].y < with.tiles[0].y,
            "an empty recent section must not leave a hole"
        );
        assert!(without.recent.is_empty());
    }

    #[test]
    fn the_rows_leave_room_for_pagination() {
        // At every size the last tile plus the dots must fit.
        for (w, h) in [(1280, 800), (1440, 900), (1920, 1080), (3840, 2160)] {
            let layout = launch_layout(w, h, 5, 4, 12);
            let last = layout.tiles.last().unwrap();
            assert!(
                last.y + last.height + 40.0 <= h as f64,
                "{w}x{h}: the grid clips pagination"
            );
        }
    }

    #[test]
    fn launcher_centres_two_rows_of_icon_and_name_tiles() {
        let layout = launch_layout(1440, 900, 5, 4, 12);
        assert_eq!(layout.tiles.len(), 12);
        assert!(layout.tiles.iter().all(|tile| tile.height == 100.0));
        assert!(layout.dots.is_empty(), "one page needs no page dots");
    }

    #[test]
    fn page_dots_sit_under_the_grid() {
        // 4 rows x 6 columns = 24 tiles per page; 48 results need two pages.
        let layout = launch_layout_paged(1440, 900, 5, 0, 24, 48);
        assert_eq!(layout.dots.len(), 2, "two pages get two dots");
        let grid_bottom = layout.tiles.last().unwrap().y + LAUNCH_TILE_H as f64;
        assert!(layout.dots[0].y >= grid_bottom);
        assert!(layout.dots[0].y + 6.0 <= 900.0);
    }

    #[test]
    fn chips_do_not_overlap_and_share_a_height() {
        let layout = launch_layout(1440, 900, 5, 4, 12);
        assert_eq!(layout.chips.len(), 5);
        for chip in &layout.chips {
            assert_eq!(chip.height, LAUNCH_CHIP_H as f64);
        }
        for pair in layout.chips.windows(2) {
            assert_eq!(pair[1].x - (pair[0].x + pair[0].width), 6.0);
        }
    }

    #[test]
    fn keyboard_movement_is_by_column_without_wrapping() {
        // 12 tiles, 6 columns. Index 0 is top-left, 11 is bottom-right.
        assert_eq!(grid_neighbour(0, 12, 6, 1, 0), 1, "right");
        assert_eq!(grid_neighbour(1, 12, 6, -1, 0), 0, "left");
        assert_eq!(grid_neighbour(0, 12, 6, 0, 1), 6, "down one row");
        assert_eq!(grid_neighbour(6, 12, 6, 0, -1), 0, "up one row");
        // At the edges it stays put rather than wrapping.
        assert_eq!(grid_neighbour(0, 12, 6, -1, 0), 0, "left edge");
        assert_eq!(grid_neighbour(5, 12, 6, 1, 0), 5, "right edge of the row");
        assert_eq!(grid_neighbour(11, 12, 6, 0, 1), 11, "bottom edge");
        // `down` from a partial last row lands on the nearest existing tile
        // rather than jumping past the end.
        assert_eq!(grid_neighbour(6, 8, 6, 0, 1), 6, "no ninth tile to move to");
        assert_eq!(grid_neighbour(7, 8, 6, 0, 1), 7);
        assert_eq!(grid_neighbour(0, 0, 6, 1, 0), 0, "empty grid");
    }

    #[test]
    fn search_rows_start_where_the_grid_section_does() {
        let grid = launch_layout(1440, 900, 5, 4, 12);
        let search = search_layout(&grid, 900, &[2, 1, 2], 1.0, 0);
        assert_eq!(search[0].header.x + 4.0, grid.recent_label.x);
        assert_eq!(search[0].header.y, grid.recent_label.y);
        assert_eq!(search[0].header.width, 1040.0);
    }

    #[test]
    fn search_keeps_group_headings_and_whole_rows_above_the_footer() {
        for (width, height) in [(1440, 900), (1024, 600), (800, 600)] {
            let grid = launch_layout(width, height, 5, 0, 0);
            let sections = search_layout(&grid, height, &[4, 0, 4, 5], 1.0, 0);
            let mut bottom = grid.recent_label.y;
            for section in sections {
                assert_ne!(section.group, 1);
                assert!(section.header.y >= bottom);
                assert_eq!(section.header.height, 24.0);
                bottom = section.header.y + section.header.height;
                for (_, row) in section.rows {
                    assert_eq!(row.y, bottom);
                    assert_eq!(row.height, 44.0);
                    assert_eq!(row.width, section.header.width);
                    assert!(row.y + row.height <= f64::from(height - 44));
                    bottom = row.y + row.height + 2.0;
                }
            }
        }
    }

    #[test]
    fn large_text_reflows_the_grid_and_search_rows() {
        let grid = launch_layout_paged_widths(1440, 900, &[62; 5], 4, 12, 12, 1.5);
        assert_eq!(grid.search, Region::new(200, 142, 580, 81));
        assert_eq!(grid.chips[0].height, 42.0);
        assert_eq!(grid.recent[0].height, 84.0);
        assert_eq!(grid.tiles[0].height, 108.0);
        assert_eq!(grid.tiles[6].y - grid.tiles[0].y, 114.0);
        assert_eq!(grid.tiles.len(), 12);

        let compact = launch_layout_paged_widths(800, 600, &[62; 5], 4, 12, 12, 1.5);
        assert_eq!(compact.search, Region::new(40, 80, 580, 81));
        assert_eq!(compact.page_size, 4);
        assert_eq!(grid_neighbour(0, 12, 4, 0, 1), 4);
        let groups = search_layout(&compact, 600, &[4, 4, 5], 1.5, 10);
        assert_eq!(groups[0].group, 2);
        assert_eq!(groups[0].header.height, 36.0);
        assert_eq!(groups[0].rows[0].0, 2);
        assert_eq!(groups[0].rows[0].1.height, 66.0);
        assert_eq!(groups[0].rows.len(), 3);
        let last = groups[0].rows.last().unwrap().1;
        assert!(last.y + last.height <= 534.0);
        assert!(search_layout(&compact, 600, &[], 1.5, 0).is_empty());
    }
}

// --- smart centre drawer ---------------------------------------------------

/// The drawer's width from design-spec §7.5: full height, flush to the right
/// edge, no rounded corners.
pub const DRAWER_W: i32 = 402;
/// Padding inside the drawer.
const DRAWER_PAD: i32 = 16;

/// The three tabs.
const DRAWER_TAB_H: i32 = 26;
pub const DRAWER_HISTORY_H: i32 = 42;
/// Quick-setting tiles: 3 columns x 2 rows, 66 px tall like `.q-tile`.
pub const DRAWER_TILE_COLUMNS: i32 = 3;
pub const DRAWER_TILE_H: i32 = 66;
const DRAWER_FOOT_H: i32 = 30; // `prototype.html .dr-foot .btn`
const DRAWER_FOOT_PAD: i32 = 10; // `.dr-foot`
pub const DRAWER_BOTTOM_PAD: i32 = 14; // `.drawer`
const QUICK_MEDIA_GAP: i32 = 8; // `.media-card` / `.media-empty`
const QUICK_SECTION_TOP: i32 = 15; // `.dr-sec`
pub const QUICK_SECTION_LINE: i32 = 13;
const QUICK_SECTION_BOTTOM: i32 = 5;

pub fn drawer_px(px: i32, scale: f32) -> i32 {
    (px as f32 * scale).round() as i32
}

/// Which pane the drawer is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawerTab {
    Ai,
    Notifications,
    Quick,
}

impl DrawerTab {
    pub const CHOICES: [DrawerTab; 3] = [DrawerTab::Ai, DrawerTab::Notifications, DrawerTab::Quick];

    pub fn label(self) -> String {
        match self {
            DrawerTab::Ai => "AI".to_string(),
            DrawerTab::Notifications => l10n::t(l10n::Key::DrawerNotifications),
            DrawerTab::Quick => l10n::t(l10n::Key::DrawerQuick),
        }
    }
}

/// The drawer's fixed chrome. The panes below the tabs are laid out by the
/// shell because their height depends on how much content each one has.
pub struct DrawerLayout {
    pub orb: Region,
    pub title: Region,
    pub subtitle: Region,
    pub close: Region,
    pub track: Region,
    pub tabs: Vec<Region>,
    /// Where the active pane starts, and how much room it has.
    pub pane: Region,
}

/// Lay out the drawer's header and tab strip.
///
/// `width` is the drawer surface width (402 at the design size) and `height`
/// the output height. The surface is anchored to the top-right and full
/// height, so the height is what the pane gets to fill.
pub fn drawer_layout(width: i32, height: i32, scale: f32) -> DrawerLayout {
    let left = DRAWER_PAD + i32::from(scale > 1.0);
    // `.dr-head` keeps the orb fixed while its two text lines and close target grow.
    let head_h = if scale > 1.0 {
        drawer_px(32, scale)
    } else {
        28
    };
    let close_side = drawer_px(24, scale);
    let close_x = width - DRAWER_PAD - close_side;
    let text_x = left + 37;
    let text_w = (close_x - text_x - 9).max(1);
    let title_h = drawer_px(16, scale);
    let subtitle_h = drawer_px(11, scale);
    let title_y = DRAWER_PAD
        + if scale > 1.0 {
            (head_h - title_h - subtitle_h - 1) / 2
        } else {
            2
        };
    let subtitle_y = if scale > 1.0 {
        title_y + title_h + 1
    } else {
        DRAWER_PAD + 17
    };
    let orb = Region::new(left, DRAWER_PAD + (head_h - 28) / 2, 28, 28);
    let title = Region::new(text_x, title_y, text_w, title_h);
    let subtitle = Region::new(text_x, subtitle_y, text_w, subtitle_h);
    let close = Region::new(
        close_x,
        DRAWER_PAD + (head_h - close_side) / 2,
        close_side,
        close_side,
    );

    // `.dr-tabs` follows the header with its 11 px gap.
    let tabs_top = DRAWER_PAD + head_h + 11;
    let tab_h = drawer_px(DRAWER_TAB_H, scale);
    let track = Region::new(left, tabs_top, width - left - DRAWER_PAD, tab_h + 4);
    let tab_w = (track.width as i32 - 4 - 2 * i32::from(scale > 1.0)) / 3;
    let mut tabs = Vec::with_capacity(3);
    for index in 0..3 {
        tabs.push(Region::new(
            left + 2 + index * (tab_w + 1),
            tabs_top + 2,
            tab_w,
            tab_h,
        ));
    }

    let pane_top = tabs_top + tab_h + 4 + 12;
    let pane = Region::new(
        DRAWER_PAD,
        pane_top,
        width - 2 * DRAWER_PAD,
        (height - pane_top - DRAWER_PAD).max(0),
    );

    DrawerLayout {
        orb,
        title,
        subtitle,
        close,
        track,
        tabs,
        pane,
    }
}

pub struct QuickLayout {
    pub body: Region,
    pub viewport: Region,
    pub footer: Region,
    pub media: Region,
    pub tracks: [Region; 2],
    pub connections_heading: i32,
    pub connections: [Region; 2],
    pub scroll: i32,
    pub max_scroll: i32,
}

fn drawer_body(pane: Region, height: i32, scale: f32) -> (Region, Region) {
    // `.drawer` counts its left border and has a 32 px minimum heading.
    let x = pane.x as i32 + 1;
    let top = pane.y as i32 + if scale > 1.0 { 0 } else { 4 };
    let width = pane.width as i32 - 1;
    let footer_h = drawer_px(DRAWER_FOOT_H, scale);
    let footer = Region::new(x, height - DRAWER_BOTTOM_PAD - footer_h, width, footer_h);
    let viewport = Region::new(
        x,
        top,
        width,
        (footer.y as i32 - DRAWER_FOOT_PAD - top).max(0),
    );
    (viewport, footer)
}

pub struct NotificationLayout {
    pub viewport: Region,
    pub footer: Region,
    pub dnd: Region,
    pub headings: [Option<Region>; 2],
    pub rows: [Vec<Region>; 2],
    pub empty: Option<Region>,
    pub scroll: i32,
    pub max_scroll: i32,
}

pub fn notification_layout(
    pane: Region,
    height: i32,
    scale: f32,
    counts: [usize; 2],
    scroll: i32,
) -> NotificationLayout {
    const DND_H: i32 = 42; // `prototype.html .dnd-row`
    const ROW_H: i32 = 52; // `.notif` at 100%
    const LARGE_ROW_H: i32 = 60; // `.notif` with up to four text lines
    const EMPTY_FIXED_H: i32 = 84; // `.notif-empty`: 52 padding, 22 icon, 6 + 4 gaps
    let (viewport, footer) = drawer_body(pane, height, scale);
    let (x, top, width) = (viewport.x as i32, viewport.y as i32, viewport.width as i32);
    let dnd_h = drawer_px(DND_H, scale);
    let row_h = drawer_px(if scale > 1.0 { LARGE_ROW_H } else { ROW_H }, scale);
    let heading_h = drawer_px(QUICK_SECTION_LINE, scale);
    let section_h = QUICK_SECTION_TOP + heading_h + QUICK_SECTION_BOTTOM;
    let empty = counts == [0, 0];
    let empty_h = EMPTY_FIXED_H + heading_h + drawer_px(11, scale);
    let content_h = dnd_h
        + if empty {
            section_h + empty_h
        } else {
            counts.iter().filter(|count| **count > 0).count() as i32 * section_h
                + counts.iter().sum::<usize>() as i32 * row_h
        };
    let max_scroll = (content_h - viewport.height as i32).max(0);
    let scroll = scroll.clamp(0, max_scroll);
    let y = top - scroll;
    let dnd = Region::new(x, y, width, dnd_h);
    let mut next_y = y + dnd_h;
    let mut headings = [None; 2];
    let rows = std::array::from_fn(|group| {
        if counts[group] == 0 && !(group == 0 && empty) {
            return Vec::new();
        }
        headings[group] = Some(Region::new(
            x + 2,
            next_y + QUICK_SECTION_TOP,
            width - 4,
            heading_h,
        ));
        next_y += section_h;
        (0..counts[group])
            .map(|_| {
                let row = Region::new(x, next_y, width, row_h);
                next_y += row_h;
                row
            })
            .collect()
    });
    NotificationLayout {
        viewport,
        footer,
        dnd,
        headings,
        rows,
        empty: empty.then(|| Region::new(x, next_y, width, empty_h)),
        scroll,
        max_scroll,
    }
}

pub fn quick_layout(
    pane: Region,
    height: i32,
    scale: f32,
    has_player: bool,
    scroll: i32,
) -> QuickLayout {
    let (viewport, footer) = drawer_body(pane, height, scale);
    let (x, top, width) = (viewport.x as i32, viewport.y as i32, viewport.width as i32);
    let media_h = drawer_px(if has_player { MEDIA_H } else { MEDIA_EMPTY_H }, scale);
    let row_h = drawer_px(DRAWER_HISTORY_H, scale);
    let heading_h = drawer_px(QUICK_SECTION_LINE, scale);
    let media_top =
        slider_block_top(viewport, scale) + 2 * drawer_px(SLIDER_ROW_H, scale) + QUICK_MEDIA_GAP;
    let heading_top = media_top + media_h + QUICK_SECTION_TOP;
    let connections_top = heading_top + heading_h + QUICK_SECTION_BOTTOM;
    let max_scroll = (connections_top + 2 * row_h - top - viewport.height as i32).max(0);
    let scroll = scroll.clamp(0, max_scroll);
    let body = Region::new(x, top - scroll, width, viewport.height as i32);
    QuickLayout {
        body,
        viewport,
        footer,
        media: Region::new(x, media_top - scroll, width, media_h),
        tracks: [slider_track(body, 0, scale), slider_track(body, 1, scale)],
        connections_heading: heading_top - scroll,
        connections: [0, 1].map(|index| {
            Region::new(
                x + 2,
                connections_top - scroll + index * row_h,
                width - 4,
                row_h,
            )
        }),
        scroll,
        max_scroll,
    }
}

/// The quick-settings tile grid: 3 columns, two rows, 6 px gaps.
pub fn drawer_tiles(pane: Region, count: usize, scale: f32) -> Vec<Region> {
    let gap = 6;
    let tile_h = drawer_px(DRAWER_TILE_H, scale);
    let width = (pane.width as i32 - gap * (DRAWER_TILE_COLUMNS - 1)) / DRAWER_TILE_COLUMNS;
    (0..count)
        .map(|index| {
            let column = index as i32 % DRAWER_TILE_COLUMNS;
            let row = index as i32 / DRAWER_TILE_COLUMNS;
            Region::new(
                pane.x as i32 + column * (width + gap),
                pane.y as i32 + row * (tile_h + gap),
                width,
                tile_h,
            )
        })
        .collect()
}

// --- AI progress card ------------------------------------------------------

/// The executing-plan card from `screens/shell/ai-progress-dark.png` (402x134:
/// the 370 px pane plus the drawer's 16 px padding on each side).
///
/// The delivered prototype's `.ai-progress` only defines the heading, count
/// and 3 px bar; the PNG adds the 22 px gradient tile, two file lines and the
/// 撤销 / 后台运行 pair. Its measurements are the source for these numbers:
/// the card is exactly the pane width, the bar spans it edge to edge, and the
/// two 26 px buttons are (370 - 8) / 2 = 181 wide.
pub const AI_PROGRESS_H: i32 = 134;
pub const AI_PROGRESS_BUTTON_H: i32 = 26;
/// `.ai-progress{margin-top:10px}`: the gap above the card and between it and
/// the history section.
pub const AI_PROGRESS_GAP: i32 = 10;

/// The AI progress card's clickable and painted sub-regions.
pub struct AiProgressLayout {
    pub card: Region,
    /// The 22 px gradient tile at the card's top left.
    pub orb: Region,
    pub heading: Region,
    pub count: Region,
    /// The 3 px accent track, `.ai-bar`.
    pub bar: Region,
    pub completed_icon: Region,
    pub completed: Region,
    pub current_icon: Region,
    pub current: Region,
    pub cancel: Region,
    pub background: Region,
}

/// Lay out the progress card at `top` inside `pane`.
///
/// Scale the anchors in `prototype.html .ai-progress` while the pane and the
/// 8 px gap between the two buttons keep their widths.
pub fn ai_progress_layout(pane: Region, top: i32, scale: f32) -> AiProgressLayout {
    let x = pane.x as i32;
    let width = pane.width as i32;
    let px = |value| drawer_px(value, scale);
    let button_width = (width - 8) / 2;
    AiProgressLayout {
        card: Region::new(x, top, width, px(AI_PROGRESS_H)),
        orb: Region::new(x, top + px(16), px(22), px(22)),
        heading: Region::new(x + px(29), top + px(14), width - px(29), px(12)),
        count: Region::new(x + px(29), top + px(30), width - px(29), px(11)),
        bar: Region::new(x, top + px(50), width, px(3)),
        completed_icon: Region::new(x, top + px(62), px(12), px(12)),
        completed: Region::new(x + px(13), top + px(60), width - px(13), px(14)),
        current_icon: Region::new(x, top + px(76), px(12), px(12)),
        current: Region::new(x + px(13), top + px(74), width - px(13), px(14)),
        cancel: Region::new(x, top + px(94), button_width, px(AI_PROGRESS_BUTTON_H)),
        background: Region::new(
            x + button_width + 8,
            top + px(94),
            width - button_width - 8,
            px(AI_PROGRESS_BUTTON_H),
        ),
    }
}

// --- fullscreen capsule ---------------------------------------------------

/// The design's `.app-fs-chip`: 32 px tall, 9 px radius, 10 px from the top
/// and 12 px from the right.
pub const FS_CHIP_H: i32 = 32;
pub const FS_CHIP_TOP: i32 = 10;
pub const FS_CHIP_RIGHT: i32 = 12;
pub const FS_CHIP_RADIUS: f32 = 9.0;
/// Inner geometry: an 18 px app tile, then the name, the "全屏" sub-label, the
/// exit button, a 1 px separator and the AI button.
pub const FS_ICON: i32 = 18;
pub const FS_PAD_LEFT: i32 = 8;
pub const FS_PAD_RIGHT: i32 = 7;
pub const FS_GAP: i32 = 7;
pub const FS_BUTTON_H: i32 = 22;
pub const FS_SEPARATOR_W: i32 = 1;
/// Room reserved for the title so the capsule does not resize as apps are
/// focused; a long title is ellipsized instead.
pub const FS_TITLE_W: i32 = 96;
/// "全屏" + the AI glyph: 26 px of text at 9 px in the design's font.
pub const FS_SUB_W: i32 = 26;
pub const FS_AI_W: i32 = 30;
/// The `Esc 退出全屏` button: a 7.5 px key cap plus 9 px text.
pub const FS_EXIT_W: i32 = 78;
/// How long the capsule stays up after the pointer last moved.
pub const FS_HIDE_AFTER_MS: u64 = 3000;

/// The capsule's rectangles, in surface-local coordinates.
pub struct FullscreenChipLayout {
    pub width: i32,
    pub height: i32,
    pub icon: Region,
    pub title: Region,
    pub subtitle: Region,
    pub exit: Region,
    pub separator: Region,
    pub ai: Region,
}

/// Lay out the fullscreen capsule.
///
/// Fixed width on purpose: the capsule appears over an app the user is looking
/// at, and a capsule that changed width every time the focused window changed
/// title would move the exit button under the pointer. The title is clipped to
/// its slot instead.
pub fn fullscreen_chip_layout() -> FullscreenChipLayout {
    let width = FS_PAD_LEFT
        + FS_ICON
        + FS_GAP
        + FS_TITLE_W
        + FS_GAP
        + FS_SUB_W
        + FS_GAP
        + FS_EXIT_W
        + FS_GAP
        + FS_SEPARATOR_W
        + FS_GAP
        + FS_AI_W
        + FS_PAD_RIGHT;
    let mid = (FS_CHIP_H - FS_ICON) / 2;
    let icon = Region::new(FS_PAD_LEFT, mid, FS_ICON, FS_ICON);
    let title_x = FS_PAD_LEFT + FS_ICON + FS_GAP;
    let title = Region::new(title_x, 0, FS_TITLE_W, FS_CHIP_H);
    let sub_x = title_x + FS_TITLE_W + FS_GAP;
    let subtitle = Region::new(sub_x, 0, FS_SUB_W, FS_CHIP_H);
    let exit_x = sub_x + FS_SUB_W + FS_GAP;
    let exit = Region::new(
        exit_x,
        (FS_CHIP_H - FS_BUTTON_H) / 2,
        FS_EXIT_W,
        FS_BUTTON_H,
    );
    let sep_x = exit_x + FS_EXIT_W + FS_GAP;
    let separator = Region::new(sep_x, (FS_CHIP_H - 14) / 2, FS_SEPARATOR_W, 14);
    let ai_x = sep_x + FS_SEPARATOR_W + FS_GAP;
    let ai = Region::new(ai_x, (FS_CHIP_H - FS_BUTTON_H) / 2, FS_AI_W, FS_BUTTON_H);
    FullscreenChipLayout {
        width,
        height: FS_CHIP_H,
        icon,
        title,
        subtitle,
        exit,
        separator,
        ai,
    }
}

#[cfg(test)]
mod chip_tests {
    use super::*;

    #[test]
    fn the_capsule_matches_the_designs_box() {
        let layout = fullscreen_chip_layout();
        assert_eq!(layout.height, 32, "the design's 32 px chip");
        assert_eq!(FS_CHIP_TOP, 10);
        assert_eq!(FS_CHIP_RIGHT, 12);
        assert_eq!(FS_CHIP_RADIUS, 9.0_f32);
        // The width is the sum of its parts, so a wider button cannot silently
        // overlap the title: 8 pad + 18 icon + 7 + 96 title + 7 + 26 sub +
        // 7 + 78 exit + 7 + 1 rule + 7 + 30 AI + 7 pad.
        assert_eq!(layout.width, 299);
    }

    #[test]
    fn the_controls_do_not_overlap_and_stay_inside_the_capsule() {
        let layout = fullscreen_chip_layout();
        let ordered = [
            layout.icon,
            layout.title,
            layout.subtitle,
            layout.exit,
            layout.separator,
            layout.ai,
        ];
        for pair in ordered.windows(2) {
            assert!(
                pair[0].x + pair[0].width <= pair[1].x,
                "{} overlaps {}",
                pair[0].x + pair[0].width,
                pair[1].x
            );
        }
        let last = &layout.ai;
        assert_eq!(
            last.x + last.width,
            f64::from(layout.width - FS_PAD_RIGHT),
            "the AI button ends at the right padding"
        );
    }

    #[test]
    fn the_buttons_are_vertically_centred() {
        let layout = fullscreen_chip_layout();
        for button in [layout.exit, layout.ai] {
            let centre = button.y + button.height / 2.0;
            assert!((centre - f64::from(FS_CHIP_H) / 2.0).abs() < 0.001);
        }
    }

    #[test]
    fn the_capsule_sits_just_inside_the_screen_edge() {
        // The summon band itself is `aurora_common::theme::pointer_at_top_edge`
        // and is tested there, because the compositor is what evaluates it.
        // What belongs here is the design's placement: 10 px from the top and
        // 12 from the right, so the capsule appears exactly where the pointer
        // was summoned from.
        assert_eq!(FS_CHIP_TOP, 10);
        assert_eq!(FS_CHIP_RIGHT, 12);
    }
}

// --- toasts ---------------------------------------------------------------

/// The design's notification toast: 336 px wide with 11 px padding.
pub const TOAST_W: i32 = 336;
pub const TOAST_PAD: i32 = 11;
pub const TOAST_RADIUS: f32 = 14.0;
/// The 30 px app icon at the leading edge.
pub const TOAST_ICON: i32 = 30;
pub const TOAST_ICON_RADIUS: f32 = 8.0;
/// The close button in the top-right corner.
pub const TOAST_CLOSE: i32 = 18;
/// The 2 px countdown bar along the bottom edge.
pub const TOAST_LIFE_H: i32 = 2;
/// Dark title line, body line, and the 2 px gap between them.
pub const TOAST_TITLE_H: i32 = 13;
pub const TOAST_BODY_H: i32 = 12;
/// A toast body is clipped after two lines: three would push the stack over
/// the bottom of the work area on a 800 px-high output.
pub const TOAST_MAX_BODY_LINES: i32 = 2;
/// Space between stacked toasts.
pub const TOAST_GAP: i32 = 8;
/// Distance from the output's right and bottom edges.
pub const TOAST_MARGIN: i32 = 16;

/// Height of a toast whose body wraps to `lines` lines.
///
/// The icon is 30 px tall and the design keeps 11 px above and below it, so
/// even a one-line toast is 52 px: the icon, not the text, sets the floor.
pub fn toast_height(lines: i32) -> i32 {
    let text =
        TOAST_PAD * 2 + TOAST_TITLE_H + 2 + lines.clamp(1, TOAST_MAX_BODY_LINES) * TOAST_BODY_H;
    text.max(TOAST_PAD * 2 + TOAST_ICON)
}

/// Bottom margins for a stack of toasts, oldest first.
///
/// The newest toast sits against the corner and pushes the older ones up, which
/// is the order the design's bottom-anchored flex column produces: a new
/// notification appears at the bottom rather than jumping in above the rest.
pub fn toast_stack(heights: &[i32]) -> Vec<i32> {
    let mut offsets = vec![0; heights.len()];
    let mut bottom = TOAST_MARGIN;
    for (index, height) in heights.iter().enumerate().rev() {
        offsets[index] = bottom;
        bottom += height + TOAST_GAP;
    }
    offsets
}

// --- quick-settings sliders ------------------------------------------------

/// A slider row's height, matching the design's 34 px `.slider`.
pub const SLIDER_ROW_H: i32 = 34;
/// The track: 4 px tall, with a 2 px radius and a 12 px thumb.
pub const SLIDER_TRACK_H: i32 = 4;
pub const SLIDER_THUMB: i32 = 12;
/// Left gutter for the 13 px icon, its 3 px inset and the 8 px gap to the
/// track. The design's `.slider` has no text caption — the icon and the track's
/// position carry the meaning.
pub const SLIDER_ICON_W: i32 = 24;
/// Right gutter for the 8 px gap and the "42%" readout, so the thumb never
/// sits under it.
pub const SLIDER_VALUE_GAP: i32 = 8;
pub const SLIDER_VALUE_W: i32 = 26;
/// `prototype.html .slider` has 3 px horizontal padding on both sides.
const SLIDER_RIGHT_PAD: i32 = 3;

/// `prototype.html .q-grid` has a 6 px gap between its two rows. The
/// first `.slider` follows immediately below it.
///
/// The sliders are not at the top of the pane — the six tiles are — so the row
/// geometry has to be anchored to the block. Painting and hit-testing both go
/// through [`slider_track`], which is what keeps them in agreement.
pub fn slider_block_top(pane: Region, scale: f32) -> i32 {
    pane.y as i32 + 2 * drawer_px(DRAWER_TILE_H, scale) + 6
}

/// The draggable part of a slider row: the `y` is the track's, not the row's.
///
/// The design's `.slider input[type=range]` is `flex:1;height:4px`; a 12 px
/// thumb is painted on top and may overflow the track, which is why the hit
/// test widens this rect rather than using it verbatim.
pub fn slider_track(pane: Region, row: usize, scale: f32) -> Region {
    let row_h = drawer_px(SLIDER_ROW_H, scale);
    let value_w = drawer_px(SLIDER_VALUE_W, scale);
    let row_top = slider_block_top(pane, scale) + row as i32 * row_h;
    Region::new(
        pane.x as i32 + SLIDER_ICON_W,
        row_top + (row_h - SLIDER_TRACK_H) / 2,
        (pane.width as i32 - SLIDER_ICON_W - SLIDER_VALUE_GAP - value_w - SLIDER_RIGHT_PAD).max(1),
        SLIDER_TRACK_H,
    )
}

/// The rect a pointer must be inside to grab a slider.
///
/// Taller than the track by enough to reach the 12 px thumb comfortably, and
/// extended left by half a thumb so the 0 % end is as easy to hit as the
/// middle. Hit-testing this instead of the 4 px track is the difference
/// between a slider that works and one that needs pixel hunting.
pub fn slider_hit(track: Region) -> Region {
    Region::from_floats(
        track.x - f64::from(SLIDER_THUMB) * 0.5,
        track.y - f64::from(SLIDER_THUMB) * 0.5,
        track.width + f64::from(SLIDER_THUMB),
        f64::from(SLIDER_THUMB).max(track.height + f64::from(SLIDER_THUMB)),
    )
}

/// The percentage a pointer at surface-x `x` selects on `track`.
///
/// Clamped to both ends: a drag that leaves the drawer must pin the slider at
/// 0 or 100 rather than produce an out-of-range value the audio call would
/// reject. The thumb's half-width is *not* subtracted, so the ends of the
/// track are exactly 0 % and 100 % — the thumb overhangs the track like the
/// design's does.
pub fn slider_percent(track: Region, x: f64) -> u8 {
    if track.width <= 0.0 {
        return 0;
    }
    let fraction = (x - track.x) / track.width;
    (fraction.clamp(0.0, 1.0) * 100.0).round() as u8
}

/// The x of a slider's thumb centre for `percent`.
pub fn slider_thumb_x(track: Region, percent: u8) -> f64 {
    let fraction = f64::from(percent.min(100)) / 100.0;
    track.x + track.width * fraction
}

// --- media card -----------------------------------------------------------
//
// The quick-settings card is `prototype.html`'s `.media-card`: 54 px high,
// 11 px radius, `padding:0 9px`, `gap:9px`, and `box-sizing:border-box`, so
// its 1 px border sits outside the padding. The album tile is `.album`
// (34×34, radius 8) and the transport strip is `.mctrl` (gap 1, regular
// buttons 23×23, `.play` a 25×25 circle). The no-player state is
// `shell-states.html`'s `.media-empty`: 52 px high, radius 10, a 1 px dashed
// border and a 26 px icon well. The numbers below are those declarations, so
// painting and hit-testing cannot drift from the design.

pub const MEDIA_H: i32 = 54;
pub const MEDIA_RADIUS: f32 = 11.0;
pub const MEDIA_BORDER: i32 = 1;
pub const MEDIA_PAD: i32 = 9;
pub const MEDIA_ALBUM: i32 = 34;
pub const MEDIA_ALBUM_RADIUS: f32 = 8.0;
pub const MEDIA_BUTTON: i32 = 23;
pub const MEDIA_PLAY: i32 = 25;

/// `.media-empty`: the design's no-player strip.
pub const MEDIA_EMPTY_H: i32 = 52;
pub const MEDIA_EMPTY_RADIUS: f32 = 10.0;
pub const MEDIA_EMPTY_PAD: i32 = 10;
pub const MEDIA_EMPTY_GAP: i32 = 8;
pub const MEDIA_EMPTY_ICON: i32 = 26;
pub const MEDIA_EMPTY_ICON_RADIUS: f32 = 7.0;
pub const MEDIA_EMPTY_GLYPH: i32 = 12;

/// The 34 px album tile at `border + padding` from the card's edge.
pub fn media_album(media: Region) -> Region {
    Region::from_floats(
        media.x + f64::from(MEDIA_BORDER + MEDIA_PAD),
        media.y + (media.height - f64::from(MEDIA_ALBUM)) * 0.5,
        f64::from(MEDIA_ALBUM),
        f64::from(MEDIA_ALBUM),
    )
}

/// The three transport buttons, left to right: previous, play/pause, next.
///
/// `.mctrl` is `margin-left:auto; gap:1px`, so the strip is flush with the
/// card's `border + padding` right inset rather than positioned from the album
/// tile.
pub fn media_controls(media: Region, scale: f32) -> [Region; 3] {
    let side = f64::from(drawer_px(MEDIA_BUTTON, scale));
    let play_side = f64::from(drawer_px(MEDIA_PLAY, scale));
    let right = media.x + media.width - f64::from(MEDIA_BORDER + MEDIA_PAD);
    let next = Region::from_floats(
        right - side,
        media.y + (media.height - side) * 0.5,
        side,
        side,
    );
    let play = Region::from_floats(
        next.x - 1.0 - play_side,
        media.y + (media.height - play_side) * 0.5,
        play_side,
        play_side,
    );
    let previous = Region::from_floats(play.x - 1.0 - side, next.y, side, side);
    [previous, play, next]
}

/// The `.media-empty` icon well and text origin.
///
/// `border + padding` is 11 px, the well is 26 px and the flex `gap` is 8 px,
/// so the text starts 45 px inside the card.
pub fn media_empty_icon(media: Region) -> Region {
    Region::from_floats(
        media.x + f64::from(MEDIA_BORDER + MEDIA_EMPTY_PAD),
        media.y + (media.height - f64::from(MEDIA_EMPTY_ICON)) * 0.5,
        f64::from(MEDIA_EMPTY_ICON),
        f64::from(MEDIA_EMPTY_ICON),
    )
}

pub const MEDIA_EMPTY_TEXT_X: i32 =
    MEDIA_BORDER + MEDIA_EMPTY_PAD + MEDIA_EMPTY_ICON + MEDIA_EMPTY_GAP;

#[cfg(test)]
mod media_tests {
    use super::*;

    #[test]
    fn the_media_card_matches_the_design_metrics() {
        // The quick-settings pane at 1440×900: 402 px drawer, 16 px padding.
        let media = Region::new(16, 331, 370, MEDIA_H);
        assert_eq!(MEDIA_H, 54);
        assert_eq!(MEDIA_PAD, 9);
        assert_eq!(MEDIA_ALBUM, 34);
        let album = media_album(media);
        assert_eq!(album.x, media.x + 10.0, "1 px border + 9 px padding");
        assert_eq!(album.y, media.y + 10.0);
        assert_eq!(album.width, 34.0);
    }

    #[test]
    fn the_empty_card_is_the_shell_states_strip() {
        let media = Region::new(16, 331, 370, MEDIA_EMPTY_H);
        assert_eq!(MEDIA_EMPTY_H, 52);
        assert_eq!(MEDIA_EMPTY_RADIUS, 10.0);
        let icon = media_empty_icon(media);
        assert_eq!(icon.x, media.x + 11.0, "1 px border + 10 px padding");
        assert_eq!(icon.y, media.y + 13.0);
        assert_eq!(icon.width, 26.0);
        assert_eq!(MEDIA_EMPTY_TEXT_X, 45, "11 + 26 + 8");
    }

    #[test]
    fn the_transport_strip_ends_at_the_card_padding() {
        let media = Region::new(16, 331, 370, MEDIA_H);
        let [previous, play, next] = media_controls(media, 1.0);
        // 23 + 1 + 25 + 1 + 23 = 73 px wide, ending at border + padding.
        assert_eq!(next.x + next.width, media.x + media.width - 10.0);
        assert_eq!(play.x + play.width + 1.0, next.x);
        assert_eq!(previous.x + previous.width + 1.0, play.x);
        // The 25 px circle is vertically centred in the 54 px card.
        assert_eq!(play.y, media.y + (54.0 - 25.0) * 0.5);
        assert_eq!(play.height, 25.0);
        assert_eq!(previous.height, 23.0);
    }
}

#[cfg(test)]
mod slider_tests {
    use super::*;

    fn pane() -> Region {
        // The 402 px drawer's pane: 16 px padding, so 370 px wide.
        Region::new(16, 200, 370, 600)
    }

    #[test]
    fn the_two_sliders_are_one_row_apart() {
        let first = slider_track(pane(), 0, 1.0);
        let second = slider_track(pane(), 1, 1.0);
        assert_eq!(second.y - first.y, SLIDER_ROW_H as f64);
        assert_eq!(first.x, second.x);
        assert_eq!(first.width, second.width);
    }

    #[test]
    fn the_track_leaves_an_icon_and_a_readout() {
        let track = slider_track(pane(), 0, 1.0);
        // The design's `.slider` is padding 3 + 13 px icon + 8 px gap.
        assert_eq!(track.x, pane().x + SLIDER_ICON_W as f64);
        assert_eq!(SLIDER_ICON_W, 24, "3 + 13 + 8");
        // The right edge stops 8 + 26 + 3 px before the pane's for the value.
        assert_eq!(
            track.x + track.width,
            pane().x + pane().width
                - SLIDER_VALUE_GAP as f64
                - SLIDER_VALUE_W as f64
                - SLIDER_RIGHT_PAD as f64
        );
        // The track is centred in its row.
        let row_centre = slider_block_top(pane(), 1.0) as f64 + SLIDER_ROW_H as f64 / 2.0;
        assert!((track.y + track.height / 2.0 - row_centre).abs() < 0.001);
    }

    #[test]
    fn the_sliders_start_below_the_tiles_not_at_the_pane_top() {
        // The pane's first content is the six quick-setting tiles; a slider
        // anchored to the pane's own top would be painted over them.
        let top = slider_block_top(pane(), 1.0);
        let tiles_bottom = pane().y as i32 + 2 * DRAWER_TILE_H + 6;
        assert!(
            top >= tiles_bottom,
            "the slider block ({top}) overlaps the tiles, which end at {tiles_bottom}"
        );
        assert_eq!(slider_track(pane(), 0, 1.0).y as i32, top + 15);
        let quick = quick_layout(drawer_layout(DRAWER_W, 900, 1.0).pane, 900, 1.0, true, 0).body;
        assert_eq!(slider_track(quick, 0, 1.0).y, 254.0);
        assert_eq!(slider_track(quick, 1, 1.0).y, 288.0);
    }

    #[test]
    fn the_hit_target_is_taller_than_the_four_pixel_track() {
        let track = slider_track(pane(), 0, 1.0);
        let hit = slider_hit(track);
        assert!(
            hit.height >= f64::from(SLIDER_THUMB),
            "a 4 px track alone is not grabbable: {}",
            hit.height
        );
        // It still starts inside the row rather than overlapping the row above.
        let row_top = pane().y + 0.0;
        assert!(hit.y >= row_top);
        // And it reaches past both ends of the track by half a thumb, so the
        // 0 % and 100 % positions are reachable.
        assert!(hit.x < track.x);
        assert!(hit.x + hit.width > track.x + track.width);
    }

    #[test]
    fn the_percentage_maps_the_track_ends_to_zero_and_one_hundred() {
        let track = slider_track(pane(), 0, 1.0);
        assert_eq!(slider_percent(track, track.x), 0);
        assert_eq!(slider_percent(track, track.x + track.width), 100);
        assert_eq!(slider_percent(track, track.x + track.width / 2.0), 50);
        // A drag that leaves the drawer pins at the ends instead of going out
        // of range.
        assert_eq!(slider_percent(track, track.x - 500.0), 0);
        assert_eq!(slider_percent(track, track.x + track.width + 500.0), 100);
    }

    #[test]
    fn a_click_on_the_thumb_paints_the_same_value_back() {
        // The round trip that matters: reading the thumb's position and
        // dragging to that exact x must not shift the level by a point. A
        // half-pixel error here is visible as jitter on every press.
        let track = slider_track(pane(), 0, 1.0);
        for percent in [0, 1, 17, 50, 65, 99, 100] {
            let x = slider_thumb_x(track, percent);
            assert_eq!(
                slider_percent(track, x),
                percent,
                "percent {percent} did not round-trip"
            );
        }
    }

    #[test]
    fn a_zero_width_track_cannot_divide_by_zero() {
        let track = Region::new(0, 0, 0, SLIDER_TRACK_H);
        assert_eq!(slider_percent(track, 10.0), 0);
        assert_eq!(slider_thumb_x(track, 50), 0.0);
    }
}

#[cfg(test)]
mod toast_tests {
    use super::*;

    #[test]
    fn the_toast_matches_the_designs_box() {
        assert_eq!(TOAST_W, 336);
        assert_eq!(TOAST_PAD, 11);
        assert_eq!(TOAST_RADIUS, 14.0_f32);
        assert_eq!(TOAST_ICON, 30);
        assert_eq!(TOAST_GAP, 8);
        assert_eq!(TOAST_MARGIN, 16);
    }

    #[test]
    fn the_icon_sets_the_minimum_height() {
        // A short body does not shrink the toast below icon + padding.
        assert_eq!(toast_height(1), 52);
        assert_eq!(toast_height(0), 52);
    }

    #[test]
    fn each_extra_line_adds_exactly_one_line() {
        // The cap is two body lines, so that is as tall as a toast gets.
        assert_eq!(
            toast_height(2),
            TOAST_PAD * 2 + TOAST_TITLE_H + 2 + 2 * TOAST_BODY_H
        );
        // One to two lines adds 9 px rather than a full 12: a one-line toast
        // is already at the 30 px icon's 52 px floor, so its first body line
        // shares the space the icon reserves.
        assert_eq!(toast_height(2) - toast_height(1), 9);
        // More than the cap is clipped, not stacked forever: three cards plus
        // gaps must stay inside a 800 px output.
        assert_eq!(toast_height(9), toast_height(TOAST_MAX_BODY_LINES));
    }

    #[test]
    fn the_newest_toast_sits_against_the_corner() {
        let offsets = toast_stack(&[52, 61, 52]);
        assert_eq!(offsets[2], TOAST_MARGIN);
        assert_eq!(offsets[1], TOAST_MARGIN + 52 + TOAST_GAP);
        assert_eq!(offsets[0], TOAST_MARGIN + 52 + TOAST_GAP + 61 + TOAST_GAP);
    }

    #[test]
    fn an_empty_stack_has_no_margins() {
        assert!(toast_stack(&[]).is_empty());
        // A lone toast is always the one against the corner.
        assert_eq!(toast_stack(&[61]), vec![TOAST_MARGIN]);
    }
}

#[cfg(test)]
mod drawer_tests {
    use super::*;

    #[test]
    fn the_drawer_is_402_wide_with_a_28_px_orb_and_a_close_button() {
        let layout = drawer_layout(DRAWER_W, 900, 1.0);
        assert_eq!(DRAWER_W, 402);
        assert_eq!(layout.orb.width, 28.0);
        assert_eq!(layout.orb.height, 28.0);
        assert_eq!(layout.orb.x, 16.0, "16 px padding");
        assert_eq!(layout.orb.y, 16.0);
        // The close button hugs the right padding.
        assert_eq!(layout.close.x + layout.close.width, 402.0 - 16.0);
        assert!(layout.title.x > layout.orb.x + layout.orb.width);
        assert_eq!(layout.subtitle.y, layout.title.y + 15.0);
    }

    #[test]
    fn three_equal_tabs_fill_the_width_under_the_header() {
        let layout = drawer_layout(DRAWER_W, 900, 1.0);
        assert_eq!(layout.tabs.len(), 3);
        for tab in &layout.tabs {
            assert_eq!(tab.height, DRAWER_TAB_H as f64);
            assert!(tab.x >= 16.0);
            assert!(tab.x + tab.width <= 402.0 - 16.0);
        }
        // Equal widths within a pixel (integer division).
        let widths: Vec<i32> = layout.tabs.iter().map(|tab| tab.width as i32).collect();
        let spread = widths.iter().max().unwrap() - widths.iter().min().unwrap();
        assert!(
            spread <= 1,
            "tab widths differ by more than a pixel: {widths:?}"
        );
        // The strip starts below the 28 px orb.
        assert!(layout.tabs[0].y > 16.0 + 28.0);
    }

    #[test]
    fn the_pane_fills_the_rest_of_the_output() {
        let layout = drawer_layout(DRAWER_W, 900, 1.0);
        // The pane starts below the tab strip and ends at the bottom padding.
        assert!(layout.pane.y > layout.tabs[0].y + DRAWER_TAB_H as f64);
        assert_eq!(layout.pane.y as i32 + layout.pane.height as i32, 900 - 16);
        assert_eq!(layout.pane.width as i32, 402 - 32);
    }

    #[test]
    fn a_short_output_never_produces_a_negative_pane() {
        // A 320 px tall output is below anything the design targets, but the
        // drawer is full height, so the subtraction must not go negative.
        let layout = drawer_layout(DRAWER_W, 320, 1.0);
        assert!(layout.pane.height >= 0.0);
    }

    #[test]
    fn quick_setting_tiles_form_three_columns_and_two_rows() {
        let layout = drawer_layout(DRAWER_W, 900, 1.0);
        let tiles = drawer_tiles(quick_layout(layout.pane, 900, 1.0, true, 0).body, 6, 1.0);
        assert_eq!(tiles.len(), 6);
        assert_eq!(
            (tiles[0].x, tiles[0].y, tiles[0].width),
            (17.0, 101.0, 119.0)
        );
        // First row: three tiles at the same y, advancing by width + 6.
        assert_eq!(tiles[0].y, tiles[1].y);
        assert_eq!(tiles[1].y, tiles[2].y);
        let step = tiles[1].x - tiles[0].x;
        assert_eq!(step, tiles[0].width + 6.0);
        // Second row starts one tile height lower.
        assert_eq!(tiles[3].y - tiles[0].y, DRAWER_TILE_H as f64 + 6.0);
        // The right edge of the third column stays inside the pane.
        let last = &tiles[2];
        assert!(last.x + last.width <= layout.pane.x + layout.pane.width + 0.5);
    }

    #[test]
    fn the_progress_card_is_the_pane_width_and_134_tall() {
        let layout = drawer_layout(DRAWER_W, 900, 1.0);
        let progress = ai_progress_layout(layout.pane, 260, 1.0);
        // The delivered `ai-progress-dark.png` is 402x134: 370 px of card plus
        // the drawer's 16 px padding on each side.
        assert_eq!(progress.card.width as i32, 370);
        assert_eq!(progress.card.height as i32, AI_PROGRESS_H);
        assert_eq!(AI_PROGRESS_H, 134);
        assert_eq!(progress.card.x, layout.pane.x);
        assert_eq!(progress.card.y, 260.0);
        // The bar spans the card minus nothing: `.ai-bar` fills `.ai-progress`,
        // which is the full 370 px pane in the delivered PNG.
        assert_eq!(progress.bar.x, progress.card.x);
        assert_eq!(progress.bar.width, progress.card.width);
        assert_eq!(progress.bar.height, 3.0);
    }

    #[test]
    fn the_progress_buttons_are_equal_and_inside_the_card() {
        let layout = drawer_layout(DRAWER_W, 900, 1.0);
        let progress = ai_progress_layout(layout.pane, 260, 1.0);
        assert_eq!(progress.cancel.width as i32, 181);
        assert_eq!(progress.background.width as i32, 181);
        assert_eq!(progress.cancel.width, progress.background.width);
        assert_eq!(progress.cancel.height as i32, 26);
        assert_eq!(progress.cancel.height, progress.background.height);
        // 8 px apart, ending at the card's right edge.
        assert_eq!(
            progress.background.x - (progress.cancel.x + progress.cancel.width),
            8.0
        );
        assert_eq!(
            progress.background.x + progress.background.width,
            progress.card.x + progress.card.width
        );
        // Both sit 14 px above the card's bottom edge.
        assert_eq!(
            progress.cancel.y + progress.cancel.height,
            progress.card.y + progress.card.height - 14.0
        );
    }

    #[test]
    fn the_progress_lines_sit_between_the_bar_and_the_buttons() {
        let layout = drawer_layout(DRAWER_W, 900, 1.0);
        let progress = ai_progress_layout(layout.pane, 260, 1.0);
        assert_eq!(progress.completed_icon.y, 322.0);
        assert_eq!(progress.current_icon.y, 336.0);
        // A 14 px line pitch, and the current line clears the completed one.
        assert_eq!(progress.current_icon.y - progress.completed_icon.y, 14.0);
        // Neither line reaches the buttons at 354.
        assert!(progress.current.y + progress.current.height <= progress.cancel.y);
        // The heading and count hang off the tile's right edge (22 + 7 gap).
        assert_eq!(progress.heading.x, progress.orb.x + 29.0);
        assert_eq!(progress.count.x, progress.heading.x);
    }

    #[test]
    fn notification_groups_reflow_and_scroll_between_fixed_chrome() {
        for (scale, top, dnd_h, row_h) in [
            (1.0, 101.0, 42.0, 52.0),
            (1.25, 116.0, 53.0, 75.0),
            (1.5, 130.0, 63.0, 90.0),
        ] {
            let pane = drawer_layout(DRAWER_W, 900, scale).pane;
            let layout = notification_layout(pane, 900, scale, [3, 1], 0);
            assert_eq!(
                (
                    layout.dnd.x,
                    layout.dnd.y,
                    layout.dnd.width,
                    layout.dnd.height
                ),
                (17.0, top, 369.0, dnd_h)
            );
            assert_eq!(layout.rows[0].len(), 3);
            assert_eq!(layout.rows[1].len(), 1);
            assert_eq!(layout.rows[0][0].height, row_h);
            assert_eq!(layout.footer.y + layout.footer.height, 886.0);
            assert_eq!(layout.max_scroll, 0);
        }
        let pane = drawer_layout(DRAWER_W, 600, 1.5).pane;
        let end = notification_layout(pane, 600, 1.5, [5, 2], i32::MAX);
        let last = end.rows[1][1];
        assert_eq!(end.scroll, end.max_scroll);
        assert_eq!(last.y + last.height, end.viewport.y + end.viewport.height);
        assert_eq!(end.footer.y, 541.0);
        let empty = notification_layout(pane, 600, 1.5, [0, 0], end.scroll);
        assert_eq!(empty.scroll, 0);
        assert!(empty.empty.is_some());
        assert!(empty.headings[1].is_none());
    }

    #[test]
    fn the_three_tabs_are_the_designs_three() {
        assert_eq!(DrawerTab::CHOICES.len(), 3);
        let labels: Vec<String> = DrawerTab::CHOICES.iter().map(|tab| tab.label()).collect();
        assert_eq!(labels, ["AI", "通知", "快捷设置"]);
    }

    #[test]
    fn app_tray_is_empty_with_zero_items_and_collapses_at_design_caps() {
        let empty = app_tray_layout(1440, 1109, 0, 0);
        assert!(empty.items.is_empty());
        assert!(empty.overflow.is_none());
        assert!(empty.separator.is_none());
        assert_eq!(empty.left_edge, 1109);

        let two = app_tray_layout(1440, 1109, 2, 0);
        assert_eq!(two.items.len(), 2);
        assert!(two.overflow.is_none());
        assert!(two.separator.is_some());
        assert_eq!(two.items[0].width, 25.0);
        assert_eq!(two.items[0].height, 24.0);
        assert!(two.items[0].x < two.items[1].x);
        assert!(two.items[1].x + two.items[1].width < two.separator.unwrap().x);

        let wide_overflow = app_tray_layout(1440, 1109, 6, 14);
        assert_eq!(wide_overflow.items.len(), 4);
        assert!(wide_overflow.overflow.is_some());
        assert!(wide_overflow.left_edge < 1109);

        let narrow_overflow = app_tray_layout(800, 480, 6, 14);
        assert_eq!(narrow_overflow.items.len(), 2);
        assert!(narrow_overflow.overflow.is_some());

        let menu = tray_menu_region(1080, 1440, 900, 3, 1, 1.0);
        assert_eq!(menu.y, 36.0);
        assert_eq!(menu.width, 172.0);
        assert_eq!(menu.x + menu.width, 1080.0);
        assert_eq!(
            menu.height,
            (2 * APP_MENU_INSET + 3 * APP_MENU_ROW_HEIGHT + MENU_SEPARATOR_HEIGHT) as f64
        );
    }
}
