//! Colour and geometry tokens shared by every Aurora surface.
//!
//! Before this module each crate carried its own palette: the compositor
//! cleared to `(0.055, 0.062, 0.08)`, the shell drew `(18, 20, 27, 140)` for
//! its panel and the lock screen painted a third gradient. They drifted. The
//! values here are the single source of truth from the Studio design
//! (`design/aurora-studio/docs/design-spec.md` §2–§3), and the rule is that
//! components read a token instead of writing a literal.
//!
//! Colours are `[u8; 4]` RGBA rather than a renderer type: `aurora-common` is
//! linked by the compositor, the shell, the sandbox launcher and the update
//! service, and must stay dependency-light. Callers convert with
//! `TextColor::rgba(t.r, t.g, t.b, t.a)`.
//!
//! The accent is *not* fixed here: it comes from [`crate::settings::Settings`]
//! and differs between the dark and light tables, so [`Theme::from`] is the
//! constructor components should use.

use crate::settings::Settings;

/// Accent palette for the dark theme: star blue, star violet, mint, amber.
///
/// Index 2 used to be the old green `#22C58A`; the redesign replaces it with
/// mint. A settings file that already stores `accent: 2` keeps the index and
/// picks up the new colour — that migration is documented in
/// `linux_ai/docs/ui-redesign-plan.md` Q8.
pub const ACCENTS: [[u8; 3]; 4] = [
    [0x40, 0x6E, 0xFF], // star blue
    [0x8B, 0x5C, 0xF6], // star violet
    [0x3D, 0xDB, 0xA0], // mint (dark)
    [0xF5, 0x9E, 0x0B], // amber
];

/// The same four accents for the light theme. Only mint changes: `#3DDBA0` on
/// white is too pale to carry text, so the light table uses `#0E9B6C`.
pub const ACCENTS_LIGHT: [[u8; 3]; 4] = [
    [0x40, 0x6E, 0xFF],
    [0x8B, 0x5C, 0xF6],
    [0x0E, 0x9B, 0x6C], // mint (light)
    [0xF5, 0x9E, 0x0B],
];

// stage-three.html --accent-text and --focus. Keep the preference's index
// and adapt its shade to the active background for contrast.
const ACCESSIBLE_ACCENTS: [[u8; 3]; 4] = [
    [111, 168, 255],
    [167, 139, 250],
    [61, 219, 160],
    [245, 185, 76],
];
const ACCESSIBLE_ACCENTS_LIGHT: [[u8; 3]; 4] =
    [[29, 79, 147], [98, 65, 157], [8, 99, 68], [121, 80, 0]];

/// Text colour placed on top of a filled accent surface.
///
/// The design's formula is a luma threshold: bright accents (mint, amber) take
/// a near-black ink, dark accents (blue, violet) take white. Doing this with a
/// constant would make at least two of the four accents unreadable.
pub fn on_accent(rgb: [u8; 3]) -> [u8; 4] {
    const INK: [u8; 4] = [0x04, 0x14, 0x0D, 0xFF];
    const WHITE: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xFF];
    let luma = 0.299 * rgb[0] as f32 + 0.587 * rgb[1] as f32 + 0.114 * rgb[2] as f32;
    if luma > 130.0 { INK } else { WHITE }
}

/// Relative luminance as WCAG defines it (sRGB → linear → Y).
///
/// Kept separate from the design's luma shortcut above: `on_accent` is a design
/// decision that must match the prototype, while contrast checks must use the
/// real formula or they will pass colours that fail in practice.
fn relative_luminance(rgb: [u8; 3]) -> f32 {
    fn channel(value: u8) -> f32 {
        let c = value as f32 / 255.0;
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2])
}

/// WCAG contrast ratio between two opaque colours, 1.0–21.0.
pub fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f32 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (lighter, darker) = if la > lb { (la, lb) } else { (lb, la) };
    (lighter + 0.05) / (darker + 0.05)
}

/// One theme's complete colour set.
///
/// Field names follow the CSS token names in the design spec so a reviewer can
/// diff a screenshot against the table without a translation layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
    pub reduce_motion: bool,
    pub high_contrast: bool,
    /// The desktop backdrop under everything else.
    pub ink: [u8; 4],
    /// Windows, editors, cards.
    pub surface: [u8; 4],
    /// One step deeper than `surface`: terminals, gutters.
    pub surface_2: [u8; 4],
    pub titlebar: [u8; 4],
    /// File manager and settings sidebars.
    pub sidebar: [u8; 4],
    pub text: [u8; 4],
    pub text_2: [u8; 4],
    pub text_3: [u8; 4],
    pub accent: [u8; 4],
    pub focus: [u8; 4],
    pub on_accent: [u8; 4],
    /// 14 % accent, for selected rows and chips.
    pub accent_soft: [u8; 4],
    pub hairline: [u8; 4],
    /// The 1 px border around a window: `--glass-border`.
    ///
    /// Deliberately separate from `hairline`: the design's frame border is a
    /// stronger white (dark) / near-black (light) line than the titlebar's
    /// bottom rule, and reusing the hairline made the border 5–9 levels too
    /// dark against the mockup.
    pub glass_border: [u8; 4],
    /// Dock and ribbon glass.
    pub glass: [u8; 4],
    /// Drawers, panels, menus. Opaque enough to read text over any wallpaper.
    pub glass_strong: [u8; 4],
    pub danger: [u8; 4],
    pub warning: [u8; 4],
    pub info: [u8; 4],
}

impl Theme {
    /// Studio --scrim below the ribbon in .dock-panel.expose.
    pub fn scrim(&self) -> [u8; 4] {
        if self.dark {
            [2, 5, 6, 133]
        } else {
            [232, 240, 236, 153]
        }
    }

    /// Build the theme a settings file describes.
    pub fn from(settings: &Settings) -> Self {
        let table = if settings.dark {
            ACCESSIBLE_ACCENTS
        } else {
            ACCESSIBLE_ACCENTS_LIGHT
        };
        let [fr, fg, fb] = table[settings.accent.min(table.len() - 1)];
        let focus = [fr, fg, fb, 255];
        let [r, g, b] = if settings.high_contrast {
            [fr, fg, fb]
        } else {
            settings.accent_rgb(settings.dark)
        };
        let accent = [r, g, b, 0xFF];
        let on_accent = on_accent([r, g, b]);
        // Reduce transparency keeps the glass hue but raises alpha to 255, so
        // panels stay legible when the acrylic blur is switched off.
        let solid = settings.opaque_panels();

        let mut theme = if settings.dark {
            Self {
                dark: true,
                reduce_motion: settings.reduce_motion,
                high_contrast: settings.high_contrast,
                ink: [0x04, 0x07, 0x0A, 0xFF],
                surface: [0x0C, 0x12, 0x16, 0xFF],
                surface_2: [0x09, 0x0E, 0x11, 0xFF],
                titlebar: [0x10, 0x19, 0x1D, 0xFF],
                sidebar: [0x09, 0x0F, 0x12, 0xFF],
                text: [0xED, 0xF6, 0xF2, 0xFF],
                text_2: [0xA9, 0xBD, 0xB5, 0xFF],
                text_3: [0x72, 0x87, 0x7F, 0xFF],
                accent,
                focus,
                on_accent,
                accent_soft: [r, g, b, 36],
                hairline: [0xFF, 0xFF, 0xFF, 20],
                glass_border: [0xFF, 0xFF, 0xFF, 26],
                glass: [0x0E, 0x15, 0x18, 0xBD],
                glass_strong: [0x0C, 0x12, 0x16, 0xF2],
                danger: [0xFF, 0x6B, 0x6B, 0xFF],
                warning: [0xF5, 0xB9, 0x4C, 0xFF],
                info: [0x6F, 0xA8, 0xFF, 0xFF],
            }
        } else {
            Self {
                dark: false,
                reduce_motion: settings.reduce_motion,
                high_contrast: settings.high_contrast,
                ink: [0xF4, 0xF8, 0xF6, 0xFF],
                surface: [0xFF, 0xFF, 0xFF, 0xFF],
                surface_2: [0xF7, 0xFA, 0xF9, 0xFF],
                titlebar: [0xF4, 0xF8, 0xF6, 0xFF],
                sidebar: [0xEF, 0xF5, 0xF2, 0xFF],
                text: [0x0B, 0x1A, 0x16, 0xFF],
                text_2: [0x52, 0x66, 0x5F, 0xFF],
                text_3: [0x87, 0x95, 0x8F, 0xFF],
                accent,
                focus,
                on_accent,
                accent_soft: [r, g, b, 36],
                hairline: [0x0B, 0x1A, 0x16, 23],
                glass_border: [0x0B, 0x1A, 0x16, 23],
                glass: [0xFF, 0xFF, 0xFF, 0xBD],
                glass_strong: [0xFF, 0xFF, 0xFF, 0xF2],
                danger: [0xD9, 0x35, 0x35, 0xFF],
                warning: [0xB4, 0x6F, 0x00, 0xFF],
                info: [0x1D, 0x5F, 0xD6, 0xFF],
            }
        };

        if theme.high_contrast {
            theme.apply_high_contrast();
        } else if solid {
            theme.glass[3] = 0xFF;
            theme.glass_strong[3] = 0xFF;
        }
        theme
    }

    fn apply_high_contrast(&mut self) {
        // stage-three.html :root[data-contrast=true] and its light override.
        let (surface, titlebar, sidebar, text, secondary, muted, border, selection) = if self.dark {
            (
                [11, 16, 19, 255],
                [22, 30, 34, 255],
                [17, 24, 27, 255],
                [255; 4],
                [228, 236, 232, 255],
                [196, 209, 204, 255],
                [134, 155, 145, 255],
                [41, 63, 55, 255],
            )
        } else {
            (
                [255; 4],
                [238, 243, 240, 255],
                [244, 247, 245, 255],
                [3, 19, 13, 255],
                [37, 57, 50, 255],
                [56, 76, 67, 255],
                [98, 119, 108, 255],
                [220, 236, 228, 255],
            )
        };
        self.surface = surface;
        self.surface_2 = sidebar;
        self.titlebar = titlebar;
        self.sidebar = sidebar;
        self.text = text;
        self.text_2 = secondary;
        self.text_3 = muted;
        self.hairline = border;
        self.glass_border = border;
        self.glass = sidebar;
        self.glass_strong = surface;
        self.accent_soft = selection;
    }

    // settings.html .sw, .slider .track, .empty and .key-test.
    pub const SWITCH_OFF: [u8; 4] = [140, 150, 165, 82];
    pub const RANGE_TRACK: [u8; 4] = [140, 150, 165, 64];
    pub const CONTROL_THUMB: [u8; 4] = [255; 4];
    pub const TEST_FIELD: [u8; 4] = [255, 255, 255, 4];

    /// The design's `--card` over `--win`: 5 % of the text colour into the
    /// window surface, opaque.
    ///
    /// Every app that draws a card needs this one composite, and the three
    /// that had their own palette each picked a different grey. Deriving it
    /// from the tokens is what makes "a card is one step off the window" true
    /// in both themes instead of a number someone typed once.
    pub fn card(&self) -> [u8; 4] {
        if self.high_contrast {
            return if self.dark {
                [23, 33, 37, 255]
            } else {
                [245, 248, 246, 255]
            };
        }
        self.tint_over_window(0.05)
    }

    /// prototype.html --card and --card-hover. Composite over the actual
    /// parent (titlebar, popup or sidebar) instead of assuming --win.
    pub fn studio_card(&self, hovered: bool) -> [u8; 4] {
        if self.high_contrast {
            return if hovered {
                self.card_hover()
            } else {
                self.card()
            };
        }
        if self.dark {
            [255, 255, 255, if hovered { 27 } else { 17 }]
        } else {
            [11, 26, 22, if hovered { 20 } else { 11 }]
        }
    }

    /// editor-v2.css --sub has higher contrast than --text-3.
    pub fn editor_secondary(&self) -> [u8; 4] {
        if self.high_contrast {
            self.text_3
        } else if self.dark {
            [0x8f, 0xa4, 0x9d, 255]
        } else {
            [0x5b, 0x70, 0x69, 255]
        }
    }

    /// settings.html --card over another card, with its original alpha.
    pub fn card_overlay(&self) -> [u8; 4] {
        if self.dark {
            [255, 255, 255, 13]
        } else {
            [11, 26, 22, 11]
        }
    }

    /// The design's `--card-hover`: 8 % of the text colour, for a row under the
    /// pointer or a control that is not the primary one.
    pub fn card_hover(&self) -> [u8; 4] {
        if self.high_contrast {
            return if self.dark {
                [35, 51, 54, 255]
            } else {
                [227, 237, 231, 255]
            };
        }
        self.tint_over_window(0.08)
    }

    /// `.win-controls button:hover{background:var(--card)}` composited over
    /// the titlebar.
    ///
    /// The control cell lives inside `.titlebar`, so the 6.5 % white (dark) /
    /// 4.5 % `#0B1A16` (light) `--card` must be blended over `--titlebar`
    /// rather than over `--win`. `card()` would paint the wrong backdrop and
    /// read one step too dark, which is what the pixel review caught.
    pub fn titlebar_hover(&self) -> [u8; 4] {
        if self.high_contrast {
            return self.card_hover();
        }
        let (tint, alpha) = if self.dark {
            ([0xFF, 0xFF, 0xFF], 0.065)
        } else {
            ([0x0B, 0x1A, 0x16], 0.045)
        };
        let blend = |backdrop: u8, tint: u8| {
            (f32::from(backdrop) * (1.0 - alpha) + f32::from(tint) * alpha).round() as u8
        };
        [
            blend(self.titlebar[0], tint[0]),
            blend(self.titlebar[1], tint[1]),
            blend(self.titlebar[2], tint[2]),
            0xFF,
        ]
    }

    /// `alpha` of the text colour composited onto the window surface.
    fn tint_over_window(&self, alpha: f32) -> [u8; 4] {
        let blend = |surface: u8, text: u8| {
            (f32::from(surface) * (1.0 - alpha) + f32::from(text) * alpha).round() as u8
        };
        [
            blend(self.surface[0], self.text[0]),
            blend(self.surface[1], self.text[1]),
            blend(self.surface[2], self.text[2]),
            0xFF,
        ]
    }
}

/// Layout constants from design-spec §2.
///
/// These live in one struct because they are coupled: the workspace starts at
/// `dock_left + dock_w + gap`, so changing the Dock width without changing the
/// workspace origin would put either a gap or an overlap beside it. A test
/// pins that relationship.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// Height of the top workspace ribbon.
    pub topbar_h: i32,
    /// Width of the left Dock.
    pub dock_w: i32,
    /// Distance from the left edge to the Dock.
    pub dock_left: i32,
    /// Distance from the top edge to the Dock: 76, which is the 32 px ribbon
    /// plus 44 px of breathing space, so the pill floats in the gap.
    pub dock_top: i32,
    /// Gap between the Dock and a maximised window.
    pub dock_gap: i32,
    /// Left edge of the workspace area (`dock_left + dock_w + dock_gap`).
    pub work_left: i32,
    /// Top edge of the workspace area, under the ribbon.
    pub work_top: i32,
    pub window_radius: f32,
    pub titlebar_h: i32,
    /// Window control hit area (fullscreen / minimise / maximise / close).
    pub control: i32,
    pub launcher_w: i32,
    pub launcher_search_w: i32,
    pub drawer_w: i32,
    pub panel_radius: f32,
    pub list_row: i32,
    /// Square size of a Dock icon, and of the launcher orb above it.
    pub dock_icon: i32,
    pub dock_orb: i32,
    /// Icon size in the launcher grid.
    pub launcher_icon: i32,
    /// Rows at the top of the screen that summon the fullscreen capsule.
    ///
    /// Shared because two processes need the same number: the compositor sees
    /// the pointer and decides when it crossed, and the shell decides what to
    /// show. A band defined twice would drift.
    pub fullscreen_band: i32,
}

/// The one set of metrics this release ships. The struct exists so a future
/// scale factor or "large text" mode can produce a different one without
/// touching call sites.
pub const METRICS: Metrics = Metrics {
    topbar_h: 32,
    dock_w: 62,
    dock_left: 14,
    dock_top: 76,
    dock_gap: 12,
    work_left: 88,
    work_top: 32,
    window_radius: 10.0,
    titlebar_h: 34,
    control: 34,
    launcher_w: 1040,
    launcher_search_w: 580,
    drawer_w: 402,
    panel_radius: 20.0,
    list_row: 44,
    dock_icon: 38,
    dock_orb: 44,
    launcher_icon: 56,
    // The design's "指针移到屏幕上缘" band: two rows is enough to grab the
    // pointer at the edge without stealing clicks from an app's own top bar.
    fullscreen_band: 2,
};

/// Whether a pointer at logical `y` is in the top summon band.
///
/// The design's "指针移到屏幕上缘" rule. It lives here rather than in the shell
/// because two processes evaluate it: the compositor sees the pointer and
/// decides when it crossed, and the shell decides what to show. One function
/// means the two cannot disagree about where the edge is.
pub fn pointer_at_top_edge(y: f64) -> bool {
    y >= 0.0 && y < f64::from(METRICS.fullscreen_band)
}

#[cfg(test)]
mod tests;
