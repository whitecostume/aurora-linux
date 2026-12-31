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

/// Lay out the third-party SNI tray to the left of `clock_x` via `taffy` Flex.
///
/// Matches `prototype.html` `.app-tray`, `.app-tray-sep`, `.tray-app`, `.tray-overflow`.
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
    let has_overflow = item_count > cap;

    let mut tray = E::row()
        .size(clock_x.max(1) as f32, METRICS.topbar_h as f32)
        .justify_content(LayoutJustify::END)
        .align_items(LayoutAlignItems::CENTER)
        .padding(0.0, TRAY_GAP as f32, 0.0, 0.0)
        .gap(TRAY_GAP as f32);
    for i in 0..visible {
        tray = tray.child(
            E::box_()
                .name(format!("item.{i}"))
                .size(TRAY_W as f32, 24.0)
                .flex_shrink(0.0),
        );
    }
    if has_overflow {
        let width = (overflow_label_width + 10).max(TRAY_W);
        tray = tray.child(
            E::box_()
                .name("overflow")
                .size(width as f32, 24.0)
                .flex_shrink(0.0),
        );
    }
    // `.app-tray-sep { width: 1px; height: 12px; margin: 0 3px }`
    tray = tray.child(
        E::box_()
            .name("sep")
            .size(1.0, 12.0)
            .margin(0.0, 3.0, 0.0, 3.0)
            .flex_shrink(0.0),
    );

    let tree = layout_to_scene(tray, clock_x.max(1), METRICS.topbar_h, None);
    let rect = |name: &str| {
        let b = tree.rect(name).unwrap();
        Region::new(b.left, b.top, b.width(), b.height())
    };
    let items: Vec<Region> = (0..visible).map(|i| rect(&format!("item.{i}"))).collect();
    let overflow = has_overflow.then(|| rect("overflow"));
    let separator = rect("sep");
    let left_edge = items
        .first()
        .or(overflow.as_ref())
        .map_or(separator.x as i32, |first| first.x as i32);

    AppTrayLayout {
        items,
        overflow,
        separator: Some(separator),
        left_edge,
    }
}

/// Compute one ribbon workspace chip's logical width (`workspaces-v2.css` `.ws-chip`).
///
/// Unnamed chips stay exact `26 px` (active) / `20 px` (inactive). Named chips
/// grow up to `96 px` (`84 px` when compact or `count >= 7`, while non-active
/// chips collapse to number-only `20 px` so the 32 px ribbon never crowds).
pub fn workspace_chip_width(active: bool, name_width: i32, compact: bool) -> i32 {
    if name_width <= 0 || (compact && !active) {
        return if active { CHIP_W } else { 20 };
    }
    let max_w = if compact { 84 } else { 96 };
    let base = if active { 28 } else { 22 };
    (base + 4 + name_width).clamp(if active { CHIP_W } else { 20 }, max_w)
}

/// Lay out the 32 px top ribbon (`prototype.html` `.c-topbar`) via `taffy` Flex.
#[cfg(test)]
pub fn ribbon_layout(
    width: i32,
    workspace_count: u32,
    active_workspace: u32,
    app_width: i32,
    clock_width: i32,
    ai_label_width: i32,
) -> RibbonLayout {
    let count = workspace_count.clamp(1, 9) as usize;
    let chip_widths: Vec<i32> = (0..count)
        .map(|i| {
            if i as u32 == active_workspace {
                CHIP_W
            } else {
                20
            }
        })
        .collect();
    ribbon_layout_with_chip_widths(width, &chip_widths, app_width, clock_width, ai_label_width)
}

/// Lay out the 32 px top ribbon with explicit per-chip widths (supports B20 named chips).
pub fn ribbon_layout_with_chip_widths(
    width: i32,
    chip_widths: &[i32],
    app_width: i32,
    clock_width: i32,
    ai_label_width: i32,
) -> RibbonLayout {
    let ai_width = AI_INSETS + ai_label_width.max(10);
    let count = chip_widths.len().clamp(1, 9);
    let clock_w = clock_width + 2 * CLOCK_PAD;

    // `.ws-chips { display: flex; align-items: center; gap: 3px }`
    let mut ws_chips = E::row()
        .align_items(LayoutAlignItems::CENTER)
        .gap(CHIP_GAP as f32)
        .flex_shrink(0.0);
    for (i, &chip_w) in chip_widths.iter().take(count).enumerate() {
        ws_chips = ws_chips.child(
            E::box_()
                .name(format!("ws.{i}"))
                .size(chip_w.max(20) as f32, CHIP_H as f32)
                .flex_shrink(0.0),
        );
    }

    // `.c-right { margin-left: auto; display: flex; align-items: center; gap: 2px }`
    let right_group = E::row()
        .align_items(LayoutAlignItems::CENTER)
        .gap(TRAY_GAP as f32)
        .flex_shrink(0.0)
        .child(
            E::box_()
                .name("clock")
                .size(clock_w as f32, 22.0)
                .flex_shrink(0.0),
        )
        .child(
            E::box_()
                .name("ai")
                .size(ai_width as f32, AI_H as f32)
                .margin(0.0, 0.0, 1.0, 0.0)
                .flex_shrink(0.0),
        )
        .child(
            E::box_()
                .name("wifi")
                .size(TRAY_W as f32, 24.0)
                .flex_shrink(0.0),
        )
        .child(
            E::box_()
                .name("volume")
                .size(TRAY_W as f32, 24.0)
                .flex_shrink(0.0),
        )
        .child(
            E::box_()
                .name("battery")
                .size(TRAY_W as f32, 24.0)
                .flex_shrink(0.0),
        )
        .child(
            E::box_()
                .name("bell")
                .size(TRAY_W as f32, 24.0)
                .flex_shrink(0.0),
        )
        .child(
            E::box_()
                .name("avatar")
                .size(AVATAR_W as f32, 24.0)
                .margin(0.0, USER_TAIL as f32, 0.0, USER_INSET as f32)
                .flex_shrink(0.0),
        );

    // `.c-topbar { height: 32px; display: flex; align-items: center; gap: 9px; padding: 0 12px }`
    // Let a long window title (`app_name`) shrink before reaching the clock.
    let root = E::row()
        .size(width.max(1) as f32, METRICS.topbar_h as f32)
        .px(RIBBON_PAD as f32)
        .align_items(LayoutAlignItems::CENTER)
        .child(ws_chips)
        .child(
            E::box_()
                .name("app_name")
                .size(app_width.max(0) as f32, CHIP_H as f32)
                .min_w(0.0)
                .flex_shrink(1.0)
                .margin(0.0, 0.0, 0.0, 12.0),
        )
        .child(
            E::box_()
                .name("search")
                .size(TOOL_W as f32, 22.0)
                .margin(0.0, 0.0, 0.0, 9.0)
                .flex_shrink(0.0),
        )
        .child(
            E::box_()
                .name("overview")
                .size(TOOL_W as f32, 22.0)
                .margin(0.0, 0.0, 0.0, 9.0)
                .flex_shrink(0.0),
        )
        .child(E::box_().min_w(9.0).flex_grow(1.0).flex_shrink(0.0))
        .child(right_group);

    let tree = layout_to_scene(root, width.max(1), METRICS.topbar_h, None);
    let rect = |name: &str| {
        let b = tree.rect(name).unwrap();
        Region::new(b.left, b.top, b.width(), b.height())
    };
    let chips = (0..count).map(|i| rect(&format!("ws.{i}"))).collect();

    RibbonLayout {
        chips,
        app_name: rect("app_name"),
        search: rect("search"),
        overview: rect("overview"),
        clock: rect("clock"),
        ai: rect("ai"),
        wifi: rect("wifi"),
        volume: rect("volume"),
        battery: rect("battery"),
        bell: rect("bell"),
        avatar: rect("avatar"),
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

// dock-v2.css .dock, .dock-bottom and .side-sep.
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
    let group_len = n as f32 * (side - 4.) + n.saturating_sub(1) as f32 * (4. * r);
    let fixed = 2. + 18. * r + side + 6. + 3. * gap + 2. + group_len;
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
        .children((0..n).map(|i| app(i + count, true)));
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
mod tests;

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

/// [`launch_layout_paged`] with measured chip widths via `taffy` Flex/Grid.
///
/// Maps `prototype.html` `.launch-inner`, `.launch-head`, `.launch-search`,
/// `.launch-chips`, `.recent-grid`, `.app-grid`, and pagination to Flexbox and
/// CSS Grid.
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
    let columns = launcher_columns(width, scale);
    let esc_w = if scale > 1.0 { scaled(76) } else { 60 };
    let label_h = scaled(16);
    let label_gap = 9;
    let section_gap = 22;

    // Pass 1: header, search bar, wrapped chips, recent section, and section
    // labels via `taffy` Flex/Grid so we know exact `grid_top` for pagination.
    let head = E::row()
        .w_full()
        .h(head_h as f32)
        .px(4.0)
        .align_items(LayoutAlignItems::CENTER)
        .child(E::box_().name("orb").size(34.0, 34.0).flex_shrink(0.0))
        .child(
            E::box_()
                .name("title")
                .size((column - 150).max(1) as f32, scaled(24) as f32)
                .margin(0.0, 0.0, 0.0, 11.0)
                .flex_shrink(0.0),
        )
        .child(E::spacer())
        .child(
            E::box_()
                .name("esc")
                .size(esc_w as f32, scaled(20) as f32)
                .flex_shrink(0.0),
        );

    let mut chips_row = E::row()
        .w_full()
        .wrap()
        .gap(6.0)
        .px(2.0)
        .margin(14.0, 0.0, 0.0, 0.0);
    for (i, &w) in chip_widths.iter().enumerate() {
        let cw = w.clamp(LAUNCH_CHIP_W, (column - 4).max(1));
        chips_row = chips_row.child(
            E::box_()
                .name(format!("chip.{i}"))
                .size(cw as f32, chip_h as f32)
                .flex_shrink(0.0),
        );
    }

    let mut inner = E::column()
        .w(column as f32)
        .margin(top as f32, 0.0, 0.0, left as f32)
        .child(head)
        .child(
            E::box_()
                .name("search")
                .size(LAUNCH_SEARCH_W.min(column) as f32, search_h as f32)
                .margin(20.0, 0.0, 0.0, 0.0),
        )
        .child(chips_row);

    if recent > 0 {
        let mut recent_grid =
            E::grid_fr(recent, 1)
                .w_full()
                .gap(8.0)
                .margin(label_gap as f32, 0.0, 0.0, 0.0);
        for i in 0..recent {
            recent_grid =
                recent_grid.child(E::box_().name(format!("recent.{i}")).h(recent_h as f32));
        }
        inner = inner
            .child(
                E::box_()
                    .name("recent_label")
                    .h(label_h as f32)
                    .margin(22.0, 4.0, 0.0, 4.0),
            )
            .child(recent_grid)
            .child(E::box_().name("apps_label").h(label_h as f32).margin(
                section_gap as f32,
                4.0,
                0.0,
                4.0,
            ));
    } else {
        inner = inner.child(
            E::box_()
                .name("apps_label")
                .h(label_h as f32)
                .margin(22.0, 4.0, 0.0, 4.0),
        );
    }

    let top_tree = layout_to_scene(
        E::column().w(width.max(1) as f32).child(inner),
        width.max(1),
        height.max(1),
        None,
    );
    let top_rect = |name: &str| {
        let b = top_tree.rect(name).unwrap();
        Region::new(b.left, b.top, b.width(), b.height())
    };
    let apps_label = top_rect("apps_label");
    let recent_label = if recent > 0 {
        top_rect("recent_label")
    } else {
        apps_label
    };
    let list_top = recent_label.y as i32;
    let grid_top = apps_label.y as i32 + label_h + label_gap;

    let gap = 6;
    let row_step = tile_h + gap;
    let rows = if scale > 1.0 {
        ((height - grid_top - 30 + gap) / row_step).clamp(1, 4)
    } else {
        // Preserve the default-size launcher pager and arrow positions.
        let used = 322 + if recent > 0 { LAUNCH_RECENT_H + 8 } else { 0 };
        ((height - used) / tile_h).clamp(1, 4)
    };
    let per_page = columns * rows as usize;
    let visible_count = visible.min(per_page);
    let used_rows = visible_count.div_ceil(columns);

    let tile_regions = if visible_count > 0 {
        let mut grid = E::grid_fr(columns, used_rows)
            .w(column as f32)
            .gap(gap as f32);
        for i in 0..visible_count {
            grid = grid.child(
                E::box_()
                    .name(format!("tile.{i}"))
                    .h(tile_h as f32)
                    .independent_width(),
            );
        }
        let grid_tree = layout_to_scene(
            grid,
            column.max(1),
            (used_rows as i32 * row_step).max(1),
            None,
        );
        (0..visible_count)
            .map(|i| {
                let b = grid_tree.rect(&format!("tile.{i}")).unwrap();
                Region::new(left + b.left, grid_top + b.top, b.width(), b.height())
            })
            .collect()
    } else {
        Vec::new()
    };

    // The AI card sits where the grid would be, so the two never overlap.
    let ai = Region::new(
        left,
        if scale > 1.0 { list_top } else { grid_top },
        column,
        scaled(LAUNCH_AI_H),
    );

    let grid_bottom = grid_top + (used_rows as i32 * row_step - (row_step - tile_h)).max(0);
    let pages = total.max(1).div_ceil(per_page).max(1);
    let dots_top = grid_bottom + 6;
    let dot_gap = 14;
    let mut dots = Vec::new();
    let mut prev = Region::new(left, dots_top, 32, 20);
    let mut next = Region::new(left, dots_top, 32, 20);
    if pages > 1 {
        let total_width = pages as i32 * dot_gap;
        let start = (width - total_width) / 2 + 4;
        let mut pager = E::row()
            .w(width.max(1) as f32)
            .h(20.0)
            .align_items(LayoutAlignItems::CENTER);
        pager = pager
            .child(
                E::box_()
                    .name("prev")
                    .size(28.0, 20.0)
                    .margin(0.0, 0.0, 0.0, (start - 40).max(0) as f32)
                    .flex_shrink(0.0),
            )
            .child(
                E::row()
                    .gap(8.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .margin(0.0, 0.0, 0.0, 12.0)
                    .children((0..pages).map(|i| {
                        E::box_()
                            .name(format!("dot.{i}"))
                            .size(6.0, 6.0)
                            .margin(0.0, 0.0, 6.0, 0.0)
                            .flex_shrink(0.0)
                    })),
            )
            .child(
                E::box_()
                    .name("next")
                    .size(28.0, 20.0)
                    .margin(0.0, 0.0, 0.0, 22.0)
                    .flex_shrink(0.0),
            );
        let ptree = layout_to_scene(pager, width.max(1), 20, None);
        let prect = |name: &str| {
            let b = ptree.rect(name).unwrap();
            Region::new(b.left, dots_top - 4 + b.top, b.width(), b.height())
        };
        prev = prect("prev");
        next = prect("next");
        for i in 0..pages {
            dots.push(prect(&format!("dot.{i}")));
        }
    }

    LaunchLayout {
        orb: top_rect("orb"),
        title: top_rect("title"),
        esc: top_rect("esc"),
        search: top_rect("search"),
        chips: (0..chip_widths.len())
            .map(|i| top_rect(&format!("chip.{i}")))
            .collect(),
        recent_label,
        recent: (0..recent)
            .map(|i| top_rect(&format!("recent.{i}")))
            .collect(),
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

/// Show whole rows from the search offset via `taffy` Flex. When the list
/// starts partway through a group, repeat that group's heading so its source
/// stays visible.
pub fn search_layout(
    grid: &LaunchLayout,
    height: i32,
    counts: &[usize],
    scale: f32,
    mut offset: usize,
) -> Vec<SearchGroupLayout> {
    let left = grid.orb.x as i32 - 4;
    let column = grid.recent_label.width as i32 + 8;
    let start_y = grid.recent_label.y as i32;
    let bottom = height - (44.0 * scale).round() as i32;
    let header_h = (SEARCH_HEADER_H as f32 * scale).round() as i32;
    let row_h = (SEARCH_ROW_H as f32 * scale).round() as i32;
    let mut y = start_y;
    let mut specs: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut list = E::column().w(column.max(1) as f32);

    for (group, &count) in counts.iter().enumerate() {
        if offset >= count {
            offset -= count;
            continue;
        }
        if y + header_h + row_h > bottom {
            break;
        }
        let g_idx = specs.len();
        list = list.child(
            E::box_()
                .name(format!("h.{g_idx}"))
                .w_full()
                .h(header_h as f32),
        );
        y += header_h;
        let mut row_indices = Vec::new();
        for index in offset..count {
            if y + row_h > bottom {
                break;
            }
            list = list.child(
                E::box_()
                    .name(format!("r.{g_idx}.{index}"))
                    .w_full()
                    .h(row_h as f32)
                    .margin(0.0, 0.0, SEARCH_ROW_GAP as f32, 0.0),
            );
            row_indices.push(index);
            y += row_h + SEARCH_ROW_GAP;
        }
        specs.push((group, row_indices));
        offset = 0;
    }

    if specs.is_empty() {
        return Vec::new();
    }
    let tree = layout_to_scene(list, column.max(1), (y - start_y).max(1), None);
    let place = |name: &str| {
        let b = tree.rect(name).unwrap();
        Region::new(left + b.left, start_y + b.top, b.width(), b.height())
    };
    specs
        .into_iter()
        .enumerate()
        .map(|(g_idx, (group, row_indices))| SearchGroupLayout {
            group,
            header: place(&format!("h.{g_idx}")),
            rows: row_indices
                .into_iter()
                .map(|index| (index, place(&format!("r.{g_idx}.{index}"))))
                .collect(),
        })
        .collect()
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
mod launcher_tests;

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

/// Lay out the drawer's header and tab strip via `taffy` Flex.
///
/// Matches `prototype.html` `.drawer`, `.dr-head`, `.dr-tabs`, `.dr-pane`.
pub fn drawer_layout(width: i32, height: i32, scale: f32) -> DrawerLayout {
    let left = DRAWER_PAD + i32::from(scale > 1.0);
    // `.dr-head` keeps the orb fixed while its two text lines and close target grow.
    let head_h = if scale > 1.0 {
        drawer_px(32, scale)
    } else {
        28
    };
    let close_side = drawer_px(24, scale);
    let title_h = drawer_px(16, scale);
    let subtitle_h = drawer_px(11, scale);
    let tab_h = drawer_px(DRAWER_TAB_H, scale);

    let text_col = E::column()
        .h_full()
        .flex_1()
        .margin(0.0, 9.0, 0.0, 9.0)
        .justify_content(if scale > 1.0 {
            LayoutJustify::CENTER
        } else {
            LayoutJustify::START
        })
        .child(E::box_().name("title").w_full().h(title_h as f32).margin(
            if scale > 1.0 { 0.0 } else { 2.0 },
            0.0,
            0.0,
            0.0,
        ))
        .child(
            E::box_()
                .name("subtitle")
                .w_full()
                .h(subtitle_h as f32)
                .margin(if scale > 1.0 { 1.0 } else { -1.0 }, 0.0, 0.0, 0.0),
        );

    let head = E::row()
        .w_full()
        .h(head_h as f32)
        .align_items(LayoutAlignItems::CENTER)
        .child(E::box_().name("orb").size(28.0, 28.0).flex_shrink(0.0))
        .child(text_col)
        .child(
            E::box_()
                .name("close")
                .size(close_side as f32, close_side as f32)
                .flex_shrink(0.0),
        );

    let mut track = E::row()
        .name("track")
        .w_full()
        .h((tab_h + 4) as f32)
        .p(2.0)
        .gap(1.0)
        .margin(11.0, 0.0, 0.0, 0.0);
    for i in 0..3 {
        track = track.child(E::box_().name(format!("tab.{i}")).flex_1().h(tab_h as f32));
    }

    let root = E::column()
        .size(width.max(1) as f32, height.max(1) as f32)
        .padding(
            DRAWER_PAD as f32,
            DRAWER_PAD as f32,
            DRAWER_PAD as f32,
            left as f32,
        )
        .child(head)
        .child(track)
        .child(E::box_().name("pane").w_full().flex_1().min_h(0.0).margin(
            12.0,
            0.0,
            0.0,
            (DRAWER_PAD - left) as f32,
        ));

    let tree = layout_to_scene(root, width.max(1), height.max(1), None);
    let rect = |name: &str| {
        let b = tree.rect(name).unwrap();
        Region::new(b.left, b.top, b.width(), b.height())
    };
    let pane_b = tree.rect("pane").unwrap();
    let pane = Region::new(
        DRAWER_PAD,
        pane_b.top,
        (width - 2 * DRAWER_PAD).max(0),
        pane_b.height().max(0),
    );

    DrawerLayout {
        orb: rect("orb"),
        title: rect("title"),
        subtitle: rect("subtitle"),
        close: rect("close"),
        track: rect("track"),
        tabs: (0..3).map(|i| rect(&format!("tab.{i}"))).collect(),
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
    let width = (pane.width as i32 - 1).max(1);
    let footer_h = drawer_px(DRAWER_FOOT_H, scale);
    let total_h = (height - DRAWER_BOTTOM_PAD - top).max(footer_h);
    let col = E::column()
        .size(width as f32, total_h as f32)
        .gap(DRAWER_FOOT_PAD as f32)
        .child(E::box_().name("viewport").w_full().flex_1().min_h(0.0))
        .child(
            E::box_()
                .name("footer")
                .w_full()
                .h(footer_h as f32)
                .flex_shrink(0.0),
        );
    let tree = layout_to_scene(col, width, total_h, None);
    let place = |name: &str| {
        let b = tree.rect(name).unwrap();
        Region::new(x + b.left, top + b.top, b.width(), b.height())
    };
    (place("viewport"), place("footer"))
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
    let (x, top, width) = (
        viewport.x as i32,
        viewport.y as i32,
        (viewport.width as i32).max(1),
    );
    let dnd_h = drawer_px(DND_H, scale);
    let row_h = drawer_px(if scale > 1.0 { LARGE_ROW_H } else { ROW_H }, scale);
    let heading_h = drawer_px(QUICK_SECTION_LINE, scale);
    let empty = counts == [0, 0];
    let empty_h = EMPTY_FIXED_H + heading_h + drawer_px(11, scale);

    let mut col = E::column().w(width as f32).child(
        E::box_()
            .name("dnd")
            .w_full()
            .h(dnd_h as f32)
            .flex_shrink(0.0),
    );
    for (group, &count) in counts.iter().enumerate() {
        if count == 0 && !(group == 0 && empty) {
            continue;
        }
        col = col.child(
            E::box_()
                .name(format!("head.{group}"))
                .h(heading_h as f32)
                .margin(
                    QUICK_SECTION_TOP as f32,
                    2.0,
                    QUICK_SECTION_BOTTOM as f32,
                    2.0,
                )
                .flex_shrink(0.0),
        );
        for i in 0..count {
            col = col.child(
                E::box_()
                    .name(format!("row.{group}.{i}"))
                    .w_full()
                    .h(row_h as f32)
                    .flex_shrink(0.0),
            );
        }
    }
    if empty {
        col = col.child(
            E::box_()
                .name("empty")
                .w_full()
                .h(empty_h as f32)
                .flex_shrink(0.0),
        );
    }

    let tree = layout_to_scene(col, width, 1, None);
    let content_h = tree.content_size.1.max(0);
    let max_scroll = (content_h - viewport.height as i32).max(0);
    let scroll = scroll.clamp(0, max_scroll);
    let y = top - scroll;
    let place = |name: &str| {
        tree.rect(name)
            .map(|b| Region::new(x + b.left, y + b.top, b.width(), b.height()))
    };
    let headings = [place("head.0"), place("head.1")];
    let rows = std::array::from_fn(|group| {
        (0..counts[group])
            .filter_map(|i| place(&format!("row.{group}.{i}")))
            .collect()
    });
    NotificationLayout {
        viewport,
        footer,
        dnd: place("dnd").unwrap(),
        headings,
        rows,
        empty: empty.then(|| place("empty").unwrap()),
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
    let (x, top, width) = (
        viewport.x as i32,
        viewport.y as i32,
        (viewport.width as i32).max(1),
    );
    let tile_h = drawer_px(DRAWER_TILE_H, scale);
    let slider_h = drawer_px(SLIDER_ROW_H, scale);
    let media_h = drawer_px(if has_player { MEDIA_H } else { MEDIA_EMPTY_H }, scale);
    let row_h = drawer_px(DRAWER_HISTORY_H, scale);
    let heading_h = drawer_px(QUICK_SECTION_LINE, scale);

    // `.quick-scroll` vertical Flex column: 2-row `.q-grid`, two `.slider`
    // rows, `.media-card`/`.media-empty`, `.dr-sec`, and 2 `.quick-connection` rows.
    let col = E::column()
        .w(width as f32)
        .child(
            E::box_()
                .name("tiles")
                .w_full()
                .h((2 * tile_h + 6) as f32)
                .flex_shrink(0.0),
        )
        .child(
            E::box_()
                .name("sliders")
                .w_full()
                .h((2 * slider_h) as f32)
                .flex_shrink(0.0),
        )
        .child(
            E::box_()
                .name("media")
                .w_full()
                .h(media_h as f32)
                .margin(QUICK_MEDIA_GAP as f32, 0.0, 0.0, 0.0)
                .flex_shrink(0.0),
        )
        .child(
            E::box_()
                .name("conn_heading")
                .w_full()
                .h(heading_h as f32)
                .margin(
                    QUICK_SECTION_TOP as f32,
                    0.0,
                    QUICK_SECTION_BOTTOM as f32,
                    0.0,
                )
                .flex_shrink(0.0),
        )
        .child(
            E::box_()
                .name("conn.0")
                .h(row_h as f32)
                .margin(0.0, 2.0, 0.0, 2.0)
                .flex_shrink(0.0),
        )
        .child(
            E::box_()
                .name("conn.1")
                .h(row_h as f32)
                .margin(0.0, 2.0, 0.0, 2.0)
                .flex_shrink(0.0),
        );

    let tree = layout_to_scene(col, width, 1, None);
    let content_h = tree.content_size.1.max(0);
    let max_scroll = (content_h - viewport.height as i32).max(0);
    let scroll = scroll.clamp(0, max_scroll);
    let body = Region::new(x, top - scroll, width, viewport.height as i32);
    let place = |name: &str| {
        let b = tree.rect(name).unwrap();
        Region::new(x + b.left, top - scroll + b.top, b.width(), b.height())
    };
    QuickLayout {
        body,
        viewport,
        footer,
        media: place("media"),
        tracks: [slider_track(body, 0, scale), slider_track(body, 1, scale)],
        connections_heading: place("conn_heading").y as i32,
        connections: [place("conn.0"), place("conn.1")],
        scroll,
        max_scroll,
    }
}

/// The quick-settings tile grid (`.q-grid`): 3 columns, two rows, 6 px gaps,
/// laid out with `taffy` CSS Grid (`grid-template-columns: repeat(3, 1fr)`).
pub fn drawer_tiles(pane: Region, count: usize, scale: f32) -> Vec<Region> {
    if count == 0 {
        return Vec::new();
    }
    let gap = 6;
    let tile_h = drawer_px(DRAWER_TILE_H, scale);
    let cols = DRAWER_TILE_COLUMNS as usize;
    let rows = count.div_ceil(cols);
    let mut grid = E::grid_fr(cols, rows)
        .w((pane.width as i32).max(1) as f32)
        .gap(gap as f32);
    for i in 0..count {
        grid = grid.child(E::box_().name(format!("tile.{i}")).h(tile_h as f32));
    }
    let tree = layout_to_scene(
        grid,
        (pane.width as i32).max(1),
        (rows as i32 * (tile_h + gap)).max(1),
        None,
    );
    (0..count)
        .map(|i| {
            let b = tree.rect(&format!("tile.{i}")).unwrap();
            Region::new(
                pane.x as i32 + b.left,
                pane.y as i32 + b.top,
                b.width(),
                b.height(),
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

/// Lay out the progress card at `top` inside `pane` via `taffy` Flex.
///
/// Scale the anchors in `prototype.html .ai-progress` while the pane and the
/// 8 px gap between the two buttons keep their widths.
pub fn ai_progress_layout(pane: Region, top: i32, scale: f32) -> AiProgressLayout {
    let x = pane.x as i32;
    let width = (pane.width as i32).max(1);
    let px = |value| drawer_px(value, scale);
    let card_h = px(AI_PROGRESS_H);

    let header = E::row()
        .w_full()
        .margin(px(14) as f32, 0.0, 0.0, 0.0)
        .child(
            E::box_()
                .name("orb")
                .size(px(22) as f32, px(22) as f32)
                .margin(px(2) as f32, 0.0, 0.0, 0.0)
                .flex_shrink(0.0),
        )
        .child(
            E::column()
                .flex_1()
                .margin(0.0, 0.0, 0.0, px(7) as f32)
                .child(E::box_().name("heading").w_full().h(px(12) as f32))
                .child(E::box_().name("count").w_full().h(px(11) as f32).margin(
                    px(4) as f32,
                    0.0,
                    0.0,
                    0.0,
                )),
        );

    let completed_row = E::row()
        .w_full()
        .h(px(14) as f32)
        .margin(px(7) as f32, 0.0, 0.0, 0.0)
        .child(
            E::box_()
                .name("completed_icon")
                .size(px(12) as f32, px(12) as f32)
                .margin(px(2) as f32, 0.0, 0.0, 0.0)
                .flex_shrink(0.0),
        )
        .child(
            E::box_()
                .name("completed")
                .flex_1()
                .h(px(14) as f32)
                .margin(0.0, 0.0, 0.0, px(1) as f32),
        );

    let current_row = E::row()
        .w_full()
        .h(px(14) as f32)
        .child(
            E::box_()
                .name("current_icon")
                .size(px(12) as f32, px(12) as f32)
                .margin(px(2) as f32, 0.0, 0.0, 0.0)
                .flex_shrink(0.0),
        )
        .child(E::box_().name("current").flex_1().h(px(14) as f32).margin(
            0.0,
            0.0,
            0.0,
            px(1) as f32,
        ));

    let actions = E::row()
        .w_full()
        .gap(8.0)
        .margin(px(6) as f32, 0.0, 0.0, 0.0)
        .child(
            E::box_()
                .name("cancel")
                .flex_1()
                .h(px(AI_PROGRESS_BUTTON_H) as f32),
        )
        .child(
            E::box_()
                .name("background")
                .flex_1()
                .h(px(AI_PROGRESS_BUTTON_H) as f32),
        );

    let card = E::column()
        .name("card")
        .size(width as f32, card_h as f32)
        .child(header)
        .child(
            E::box_()
                .name("bar")
                .w_full()
                .h(px(3) as f32)
                .margin(px(9) as f32, 0.0, 0.0, 0.0),
        )
        .child(completed_row)
        .child(current_row)
        .child(actions);

    let tree = layout_to_scene(card, width, card_h.max(1), None);
    let place = |name: &str| {
        let b = tree.rect(name).unwrap();
        Region::new(x + b.left, top + b.top, b.width(), b.height())
    };
    AiProgressLayout {
        card: place("card"),
        orb: place("orb"),
        heading: place("heading"),
        count: place("count"),
        bar: place("bar"),
        completed_icon: place("completed_icon"),
        completed: place("completed"),
        current_icon: place("current_icon"),
        current: place("current"),
        cancel: place("cancel"),
        background: place("background"),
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
    #[cfg(test)]
    pub icon: Region,
    #[cfg(test)]
    pub title: Region,
    #[cfg(test)]
    pub subtitle: Region,
    pub exit: Region,
    #[cfg(test)]
    pub separator: Region,
    pub ai: Region,
}

/// Lay out the fullscreen capsule (`.app-fs-chip`) via `taffy` Flex.
pub fn fullscreen_chip_layout() -> FullscreenChipLayout {
    let row = E::row()
        .h(FS_CHIP_H as f32)
        .padding(0.0, FS_PAD_RIGHT as f32, 0.0, FS_PAD_LEFT as f32)
        .gap(FS_GAP as f32)
        .align_items(LayoutAlignItems::CENTER)
        .child(E::box_().name("icon").size(FS_ICON as f32, FS_ICON as f32))
        .child(
            E::box_()
                .name("title")
                .size(FS_TITLE_W as f32, FS_CHIP_H as f32),
        )
        .child(
            E::box_()
                .name("subtitle")
                .size(FS_SUB_W as f32, FS_CHIP_H as f32),
        )
        .child(
            E::box_()
                .name("exit")
                .size(FS_EXIT_W as f32, FS_BUTTON_H as f32),
        )
        .child(
            E::box_()
                .name("separator")
                .size(FS_SEPARATOR_W as f32, 14.0),
        )
        .child(
            E::box_()
                .name("ai")
                .size(FS_AI_W as f32, FS_BUTTON_H as f32),
        );
    let tree = layout_to_scene(row, 1000, FS_CHIP_H, None);
    let rect = |name: &str| {
        let b = tree.rect(name).unwrap();
        Region::new(b.left, b.top, b.width(), b.height())
    };
    let ai = rect("ai");
    let width = ai.x as i32 + ai.width as i32 + FS_PAD_RIGHT;
    FullscreenChipLayout {
        width,
        height: FS_CHIP_H,
        #[cfg(test)]
        icon: rect("icon"),
        #[cfg(test)]
        title: rect("title"),
        #[cfg(test)]
        subtitle: rect("subtitle"),
        exit: rect("exit"),
        #[cfg(test)]
        separator: rect("separator"),
        ai,
    }
}

#[cfg(test)]
mod chip_tests;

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

/// The draggable part of a slider row (`prototype.html .slider`) via `taffy` Flex.
pub fn slider_track(pane: Region, row: usize, scale: f32) -> Region {
    let row_h = drawer_px(SLIDER_ROW_H, scale);
    let value_w = drawer_px(SLIDER_VALUE_W, scale);
    let row_top = slider_block_top(pane, scale) + row as i32 * row_h;
    let pane_w = (pane.width as i32).max(1);
    let slider = E::row()
        .size(pane_w as f32, row_h as f32)
        .align_items(LayoutAlignItems::CENTER)
        .child(E::box_().w(SLIDER_ICON_W as f32).flex_shrink(0.0))
        .child(
            E::box_()
                .name("track")
                .flex_1()
                .min_w(1.0)
                .h(SLIDER_TRACK_H as f32),
        )
        .child(
            E::box_()
                .w(value_w as f32)
                .margin(0.0, SLIDER_RIGHT_PAD as f32, 0.0, SLIDER_VALUE_GAP as f32)
                .flex_shrink(0.0),
        );
    let tree = layout_to_scene(slider, pane_w, row_h.max(1), None);
    let b = tree.rect("track").unwrap();
    Region::new(
        pane.x as i32 + b.left,
        row_top + b.top,
        b.width(),
        b.height(),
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

/// The 34 px album tile and three transport buttons in `.media-card` via `taffy` Flex.
fn media_card_tree(media: Region, scale: f32) -> aurora_ui::flex::LayoutOutput {
    let side = drawer_px(MEDIA_BUTTON, scale) as f32;
    let play_side = drawer_px(MEDIA_PLAY, scale) as f32;
    let inset = (MEDIA_BORDER + MEDIA_PAD) as f32;
    let w = (media.width.round() as i32).max(1);
    let h = (media.height.round() as i32).max(1);
    let controls = E::row()
        .gap(1.0)
        .align_items(LayoutAlignItems::CENTER)
        .flex_shrink(0.0)
        .child(E::box_().name("prev").size(side, side))
        .child(E::box_().name("play").size(play_side, play_side))
        .child(E::box_().name("next").size(side, side));
    let card = E::row()
        .size(w as f32, h as f32)
        .px(inset)
        .align_items(LayoutAlignItems::CENTER)
        .child(
            E::box_()
                .name("album")
                .size(MEDIA_ALBUM as f32, MEDIA_ALBUM as f32)
                .flex_shrink(0.0),
        )
        .child(E::spacer())
        .child(controls);
    layout_to_scene(card, w, h, None)
}

/// The 34 px album tile at `border + padding` from the card's edge.
pub fn media_album(media: Region) -> Region {
    let tree = media_card_tree(media, 1.0);
    let b = tree.rect("album").unwrap();
    Region::from_floats(
        media.x + f64::from(b.left),
        media.y + f64::from(b.top),
        f64::from(b.width()),
        f64::from(b.height()),
    )
}

/// The three transport buttons, left to right: previous, play/pause, next.
///
/// `.mctrl` is `margin-left:auto; gap:1px`, laid out by `taffy` Flex.
pub fn media_controls(media: Region, scale: f32) -> [Region; 3] {
    let tree = media_card_tree(media, scale);
    let place = |name: &str| {
        let b = tree.rect(name).unwrap();
        // Preserve exact half-pixel vertical centring for odd-sized circles in
        // even-height cards (e.g. 25 px `.play` inside 54 px `.media-card`).
        Region::from_floats(
            media.x + f64::from(b.left),
            media.y + (media.height - f64::from(b.height())) * 0.5,
            f64::from(b.width()),
            f64::from(b.height()),
        )
    };
    [place("prev"), place("play"), place("next")]
}

/// The `.media-empty` icon well via `taffy` Flex.
pub fn media_empty_icon(media: Region) -> Region {
    let w = (media.width.round() as i32).max(1);
    let h = (media.height.round() as i32).max(1);
    let card = E::row()
        .size(w as f32, h as f32)
        .px((MEDIA_BORDER + MEDIA_EMPTY_PAD) as f32)
        .align_items(LayoutAlignItems::CENTER)
        .child(
            E::box_()
                .name("icon")
                .size(MEDIA_EMPTY_ICON as f32, MEDIA_EMPTY_ICON as f32),
        );
    let tree = layout_to_scene(card, w, h, None);
    let b = tree.rect("icon").unwrap();
    Region::from_floats(
        media.x + f64::from(b.left),
        media.y + f64::from(b.top),
        f64::from(b.width()),
        f64::from(b.height()),
    )
}

pub const MEDIA_EMPTY_TEXT_X: i32 =
    MEDIA_BORDER + MEDIA_EMPTY_PAD + MEDIA_EMPTY_ICON + MEDIA_EMPTY_GAP;

#[cfg(test)]
mod media_tests;

#[cfg(test)]
mod slider_tests;

#[cfg(test)]
mod toast_tests;

#[cfg(test)]
mod drawer_tests;
