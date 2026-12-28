//! Native scene-tree candidate panel, right-click candidate menu, and floating
//! status capsule built with `aurora_ui::flex::Element` (`taffy`) + `aurora-scene`.
//!
//! Layout metrics and colour tokens map 1:1 to
//! `D:\githubs\Aurora_Design\aurora-studio\ime-v2.css` and `docs/ime-v2.md`.

use aurora_common::{settings::Settings, theme::Theme};
use aurora_scene::{CursorHint, Fill, Label, Node, NodeState, Semantics, TextAlign};
use aurora_text::{TextRenderer, TextStyle, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_TITLE};
use aurora_ui::flex::{Element, LayoutAlignItems, LayoutJustify, layout_to_scene};
use serde::{Deserialize, Serialize};

/// Orientation of the candidate list (`.ime-panel` / `.ime-panel.ime-vertical`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CandidateLayout {
    #[default]
    Horizontal,
    Vertical,
}

/// One candidate entry in the panel (`.ime-cand`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CandidateItem {
    pub label: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    /// True when this candidate came from optional Cloud Pinyin.
    #[serde(default)]
    pub cloud: bool,
}

/// Floating status capsule state (`.ime-capsule`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CapsuleState {
    pub lang_label: String,
    pub chinese_active: bool,
    pub punct_label: String,
    pub trad_label: String,
    pub mode_label: String,
    pub net_active: bool,
    #[serde(skip)]
    pub hovered: Option<HitTarget>,
}

impl Default for CapsuleState {
    fn default() -> Self {
        Self::localized(
            true,
            true,
            false,
            crate::rime::RimeSchema::RimeIce,
            false,
            false,
            false,
        )
    }
}

impl CapsuleState {
    /// Build a localized [`CapsuleState`] using the active `aurora-i18n`
    /// language (no hardcoded CJK literals in Rust).
    pub fn localized(
        chinese_active: bool,
        punct_chinese: bool,
        traditional: bool,
        schema: crate::rime::RimeSchema,
        cloud_active: bool,
        safe_mode: bool,
        net_active: bool,
    ) -> Self {
        use aurora_i18n::common::{Key, t};
        let lang_label = if chinese_active {
            t(Key::ImeLangZh)
        } else {
            t(Key::ImeLangEn)
        };
        let punct_label = if punct_chinese {
            t(Key::ImePunctZh)
        } else {
            t(Key::ImePunctEn)
        };
        let trad_label = if traditional {
            t(Key::ImeTradTrad)
        } else {
            t(Key::ImeTradSim)
        };
        let mode_label = if !chinese_active {
            t(Key::ImeModeEnglish)
        } else if safe_mode {
            t(Key::ImeModeSafe)
        } else if cloud_active {
            t(Key::ImeModeCloud)
        } else {
            use crate::rime::RimeSchema;
            match schema {
                RimeSchema::RimeIce => t(Key::ImeModePinyin),
                RimeSchema::DoublePinyinFlypy => t(Key::ImeModeFlypy),
                RimeSchema::DoublePinyin => t(Key::ImeModeSogou),
                RimeSchema::DoublePinyinMspy => t(Key::ImeModeMspy),
                RimeSchema::DoublePinyinAbc => t(Key::ImeModeAbc),
            }
        };
        Self {
            lang_label,
            chinese_active,
            punct_label,
            trad_label,
            mode_label,
            net_active,
            hovered: None,
        }
    }
}

/// Complete immutable state snapshot rendered by the trusted candidate panel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CandidateState {
    pub preedit: String,
    pub preedit_cursor: usize,
    /// Optional syllable segments for segmented preedit highlighting (`.ime-seg`).
    #[serde(default)]
    pub preedit_segments: Vec<String>,
    #[serde(default)]
    pub active_segment: usize,
    pub aux_up: String,
    pub candidates: Vec<CandidateItem>,
    pub selected: usize,
    pub hovered: Option<usize>,
    pub layout: CandidateLayout,
    pub has_prev: bool,
    pub has_next: bool,
    pub engine_label: String,
    /// True when optional Cloud Pinyin or an active third-party engine has
    /// network access enabled; displays a visible amber `NET` badge.
    pub engine_network_allowed: bool,
    pub safe_mode: bool,
    /// True when the focused client cannot render inline preedit (e.g. a
    /// legacy X11 app) and the panel must show a fallback preedit row.
    #[serde(default)]
    pub show_preedit_fallback: bool,
    /// Optional right-click candidate context menu anchored at candidate index.
    #[serde(default)]
    pub context_menu_index: Option<usize>,
    /// Optional short cloud badge glyph/text (e.g. "NET" or localized).
    #[serde(default)]
    pub cloud_badge_label: String,
    /// Optional short hint footer line (`.ime-foot-hint`).
    #[serde(default)]
    pub footer_hint: String,
    /// Localized context menu captions: `(pin, add_phrase, delete)`.
    #[serde(default)]
    pub menu_labels: Option<(String, String, String)>,
}

impl Default for CandidateState {
    fn default() -> Self {
        Self {
            preedit: String::new(),
            preedit_cursor: 0,
            preedit_segments: Vec::new(),
            active_segment: 0,
            aux_up: String::new(),
            candidates: Vec::new(),
            selected: 0,
            hovered: None,
            layout: CandidateLayout::Horizontal,
            has_prev: false,
            has_next: false,
            engine_label: "Rime".to_string(),
            engine_network_allowed: false,
            safe_mode: false,
            show_preedit_fallback: false,
            context_menu_index: None,
            cloud_badge_label: "NET".to_string(),
            footer_hint: String::new(),
            menu_labels: None,
        }
    }
}

/// Semantic hit target returned by `hit_target_from_name`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitTarget {
    Candidate(usize),
    PrevPage,
    NextPage,
    MenuPin(usize),
    MenuAddPhrase(usize),
    MenuDelete(usize),
    CapsuleLang,
    CapsulePunct,
    CapsuleTrad,
    CapsuleMode,
}

/// Output rectangle (logical pixels) used to clamp candidate panel placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputBounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Cursor rectangle (logical pixels in output space).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

const EDGE_MARGIN: i32 = 8;
const CURSOR_GAP: i32 = 6;
/// Default inset from the bottom-right corner of the work area (`.ime-capsule`
/// in `ime-v2.js`: `right: 22px; bottom: 22px`).
const CAPSULE_MARGIN: i32 = 22;
/// Elevated bottom inset when the candidate panel occupies the bottom-right
/// corner (`ime-v2.js` edge scene: `bottom: 124px`).
const CAPSULE_LIFTED_BOTTOM: i32 = 124;

/// Compute the floating status capsule's top-left `(x, y)` in logical output
/// coordinates (bottom-right of `output`, lifting above `candidate_rect` if
/// they would overlap).
pub fn place_capsule(
    capsule_size: (i32, i32),
    output: OutputBounds,
    candidate_rect: Option<(i32, i32, i32, i32)>,
) -> (i32, i32) {
    let (cw, ch) = (capsule_size.0.max(1), capsule_size.1.max(1));
    let min_x = output.x + EDGE_MARGIN;
    let max_x = (output.x + output.width - cw - EDGE_MARGIN).max(min_x);
    let x = (output.x + output.width - cw - CAPSULE_MARGIN).clamp(min_x, max_x);

    let min_y = output.y + EDGE_MARGIN;
    let max_y = (output.y + output.height - ch - EDGE_MARGIN).max(min_y);
    let default_y = (output.y + output.height - ch - CAPSULE_MARGIN).clamp(min_y, max_y);

    if let Some((px, py, pw, ph)) = candidate_rect {
        let overlaps = x < px + pw + EDGE_MARGIN
            && x + cw + EDGE_MARGIN > px
            && default_y < py + ph + EDGE_MARGIN
            && default_y + ch + EDGE_MARGIN > py;
        if overlaps {
            let lifted_y = (output.y + output.height - ch - CAPSULE_LIFTED_BOTTOM)
                .min(py - ch - EDGE_MARGIN)
                .clamp(min_y, max_y);
            return (x, lifted_y);
        }
    }
    (x, default_y)
}

/// Compute the panel's top-left `(x, y)` in logical output coordinates so it
/// follows `cursor` (preferring below, flipping above when overflowing the
/// bottom) and stays strictly inside `output` (`.ime-panel` spec).
pub fn place_panel(cursor: CursorRect, panel_size: (i32, i32), output: OutputBounds) -> (i32, i32) {
    let (pw, ph) = (panel_size.0.max(1), panel_size.1.max(1));
    let min_x = output.x + EDGE_MARGIN;
    let max_x = (output.x + output.width - pw - EDGE_MARGIN).max(min_x);
    let x = cursor.x.clamp(min_x, max_x);

    let min_y = output.y + EDGE_MARGIN;
    let max_y = (output.y + output.height - ph - EDGE_MARGIN).max(min_y);
    let below = cursor.y + cursor.height + CURSOR_GAP;
    let above = cursor.y - ph - CURSOR_GAP;
    let y = if below + ph + EDGE_MARGIN <= output.y + output.height {
        below
    } else if above >= min_y {
        above
    } else {
        below.clamp(min_y, max_y)
    };
    (x, y.clamp(min_y, max_y))
}

/// Measured scene tree + logical dimensions for one [`CandidateState`] or
/// [`CapsuleState`].
pub struct BuiltPanel {
    pub root: Node,
    pub rects: std::collections::HashMap<String, aurora_scene::Rect>,
    pub width: i32,
    pub height: i32,
}

fn warn_colors(dark: bool) -> ([u8; 4], [u8; 4], [u8; 4]) {
    if dark {
        (
            [0xF5, 0xB9, 0x4C, 42],  // --ime-warn-bg
            [0xF5, 0xB9, 0x4C, 136], // --ime-warn-line
            [0xF5, 0xB9, 0x4C, 255], // --ime-warn
        )
    } else {
        (
            [0xB4, 0x6C, 0x0C, 34],
            [0xB4, 0x6C, 0x0C, 112],
            [0x9C, 0x5B, 0x08, 255],
        )
    }
}

fn panel_bg_color(theme: &Theme, settings: &Settings) -> [u8; 4] {
    let mut bg = theme.surface;
    bg[3] = if settings.reduce_transparency {
        255
    } else {
        238
    };
    bg
}

fn centered_label(text: impl Into<String>, style: TextStyle, color: [u8; 4]) -> Element {
    Element::label(
        Label::new(text, style)
            .color(color)
            .align(TextAlign::Center)
            .single_line()
            .vertical_center(),
    )
}

fn display_candidate_label(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed.strip_suffix('.').unwrap_or(trimmed)
}

/// Build an `aurora-scene` tree via `aurora_ui::flex` (`taffy`) for `state`.
///
/// Horizontal layout renders a single compact candidate row (`1 词 ... 7 词 | ◀ ▶`)
/// because composing text is rendered inline inside the focused text field.
/// Selected candidates display a soft highlight pill with a left accent bar.
/// A compact preedit header row is shown only as a fallback when a client
/// cannot render inline preedit (`show_preedit_fallback` or empty candidates).
pub fn build_candidate_scene(
    state: &CandidateState,
    settings: &Settings,
    text: &mut TextRenderer,
) -> BuiltPanel {
    let theme = Theme::from(settings);
    let s = settings.text_size.factor();
    let px = |v: f32| (v * s).round();

    let preedit_style = TextStyle::new(12.0 * s, 16.0 * s, "Inter").weight(WEIGHT_LABEL);
    let aux_style = TextStyle::new(10.0 * s, 14.0 * s, "Inter").weight(WEIGHT_BODY);
    let pager_style = TextStyle::new(11.0 * s, 14.0 * s, "Inter").weight(WEIGHT_LABEL);
    let num_style = TextStyle::new(12.0 * s, 16.0 * s, "Inter").weight(WEIGHT_LABEL);
    let num_sel_style = TextStyle::new(12.0 * s, 16.0 * s, "Inter").weight(WEIGHT_TITLE);
    let cand_style = TextStyle::new(13.5 * s, 18.0 * s, "Inter").weight(WEIGHT_LABEL);
    let cand_sel_style = TextStyle::new(13.5 * s, 18.0 * s, "Inter").weight(WEIGHT_TITLE);
    let comment_style = TextStyle::new(10.0 * s, 14.0 * s, "Inter").weight(WEIGHT_BODY);
    let cloud_style = TextStyle::new(8.5 * s, 12.0 * s, "Inter").weight(WEIGHT_TITLE);
    let hint_style = TextStyle::new(9.5 * s, 13.0 * s, "Inter").weight(WEIGHT_BODY);
    let menu_style = TextStyle::new(11.5 * s, 16.0 * s, "Inter").weight(WEIGHT_LABEL);

    let (warn_bg, _warn_line, warn_fg) = warn_colors(settings.dark);
    let panel_bg = panel_bg_color(&theme, settings);

    let pad_x = px(8.0);
    let pad_y = px(6.0);
    let panel_gap = px(5.0);
    let head_h = px(22.0);
    let pager_sz = px(24.0);
    let pager_gap = px(2.0);
    let item_h = px(30.0);
    let item_pad_x = px(9.0);
    let item_gap = px(4.0);
    let indicator_w = 3.0f32;
    let indicator_gap = px(5.0);

    let selected_idx =
        (!state.candidates.is_empty()).then(|| state.selected.min(state.candidates.len() - 1));
    let show_preedit_row = (state.show_preedit_fallback || state.candidates.is_empty())
        && (!state.preedit.is_empty() || !state.aux_up.is_empty());

    let segs: Vec<&str> = if !state.preedit_segments.is_empty() {
        state.preedit_segments.iter().map(String::as_str).collect()
    } else if !state.preedit.is_empty() {
        state
            .preedit
            .split('\'')
            .filter(|p| !p.is_empty())
            .collect()
    } else {
        Vec::new()
    };

    let preedit_display = if !state.preedit.is_empty() {
        state.preedit.as_str()
    } else if !state.aux_up.is_empty() {
        state.aux_up.as_str()
    } else {
        " "
    };

    let head_w = if show_preedit_row {
        let mut preedit_w = 0.0f32;
        if !segs.is_empty() {
            for (idx, seg) in segs.iter().enumerate() {
                preedit_w += text.measure_styled(seg, preedit_style).ceil() + px(4.0);
                if idx + 1 < segs.len() {
                    preedit_w += text.measure_styled("'", aux_style).ceil() + px(2.0);
                }
            }
            preedit_w += 4.0;
        } else {
            preedit_w = text.measure_styled(preedit_display, preedit_style).ceil() + px(6.0);
        }
        let aux_w = if !state.aux_up.is_empty() && !state.preedit.is_empty() {
            text.measure_styled(&state.aux_up, aux_style).ceil() + px(6.0)
        } else {
            0.0
        };
        preedit_w + aux_w
    } else {
        0.0
    };

    let cloud_tag_owned;
    let cloud_tag = if state.cloud_badge_label.is_empty() {
        cloud_tag_owned = aurora_i18n::common::t(aurora_i18n::common::Key::ImeCloudTag);
        cloud_tag_owned.as_str()
    } else {
        state.cloud_badge_label.as_str()
    };
    let cloud_tag_w = text.measure_styled(cloud_tag, cloud_style).ceil() + px(8.0);

    let pager_w = pager_sz * 2.0 + pager_gap;
    let divider_w = 1.0f32;

    let cand_widths: Vec<f32> = state
        .candidates
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let selected = selected_idx == Some(idx);
            let st = if selected { cand_sel_style } else { cand_style };
            let nst = if selected { num_sel_style } else { num_style };
            let label = display_candidate_label(&item.label);
            let num_w = text.measure_styled(label, nst).ceil().max(px(10.0));
            let word_w = text.measure_styled(&item.text, st).ceil();
            let comment_w = if item.comment.is_empty() {
                0.0
            } else {
                text.measure_styled(&item.comment, comment_style).ceil() + px(4.0)
            };
            let cw = if item.cloud {
                cloud_tag_w + px(4.0)
            } else {
                0.0
            };
            let ind_w = if selected {
                indicator_w + indicator_gap
            } else {
                0.0
            };
            let left_pad = if selected { px(5.0) } else { item_pad_x };
            left_pad + ind_w + num_w + px(5.0) + word_w + comment_w + cw + item_pad_x
        })
        .collect();

    let (cands_w, cands_h) = match state.layout {
        CandidateLayout::Horizontal => {
            let sum: f32 = cand_widths.iter().sum::<f32>()
                + item_gap * (cand_widths.len().saturating_sub(1) as f32);
            let row_w = if state.candidates.is_empty() {
                pager_w
            } else {
                sum + px(6.0) + divider_w + px(6.0) + pager_w
            };
            (
                row_w,
                if state.candidates.is_empty() {
                    0.0
                } else {
                    item_h
                },
            )
        }
        CandidateLayout::Vertical => {
            let max_w = cand_widths
                .iter()
                .copied()
                .fold(0.0f32, f32::max)
                .max(pager_w);
            let sum_h = item_h * (state.candidates.len() as f32)
                + px(3.0) * (state.candidates.len().saturating_sub(1) as f32);
            (max_w, sum_h)
        }
    };

    let hint_w = if state.footer_hint.is_empty() {
        0.0
    } else {
        text.measure_styled(&state.footer_hint, hint_style).ceil()
    };
    let hint_h = if state.footer_hint.is_empty() {
        0.0
    } else {
        px(14.0)
    };

    let min_panel_w = match state.layout {
        CandidateLayout::Horizontal => px(140.0),
        CandidateLayout::Vertical => px(200.0),
    };
    let max_panel_w = match state.layout {
        CandidateLayout::Horizontal => px(860.0),
        CandidateLayout::Vertical => px(380.0),
    };
    let inner_w = head_w
        .max(cands_w)
        .max(hint_w)
        .max(min_panel_w - 2.0 * pad_x)
        .min(max_panel_w - 2.0 * pad_x);
    let panel_w = (inner_w + 2.0 * pad_x).round() as i32;

    let mut panel_h = pad_y * 2.0;
    let mut sections = 0usize;
    if show_preedit_row {
        panel_h += head_h;
        sections += 1;
    }
    if !state.candidates.is_empty() {
        if sections > 0 {
            panel_h += panel_gap + 1.0 + panel_gap;
        }
        panel_h += cands_h;
        if state.layout == CandidateLayout::Vertical {
            panel_h += panel_gap + pager_sz;
        }
        sections += 1;
    }
    if hint_h > 0.0 {
        if sections > 0 {
            panel_h += panel_gap;
        }
        panel_h += hint_h;
    }
    if sections == 0 && hint_h == 0.0 {
        panel_h += item_h;
    }
    let panel_h = panel_h.round() as i32;

    let menu_idx = state
        .context_menu_index
        .filter(|&idx| idx < state.candidates.len());
    let menu_w = px(176.0).round() as i32;
    let menu_item_h = px(30.0);
    let menu_pad = px(5.0);
    let menu_h = (menu_pad * 2.0 + menu_item_h * 3.0 + 9.0).round() as i32;
    let total_w = panel_w.max(menu_w);
    let total_h = if menu_idx.is_some() {
        panel_h + 6 + menu_h
    } else {
        panel_h
    };

    // ---- Pager controls (◀ ▶ only, matching the single-row bar) ----
    let mut prev_btn = Element::row()
        .w(pager_sz)
        .h(pager_sz)
        .radius(6.0)
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::CENTER)
        .name("ime-page-prev")
        .cursor(if state.has_prev {
            CursorHint::Pointer
        } else {
            CursorHint::Default
        })
        .semantics(Semantics::new("button", "Previous page").disabled(!state.has_prev))
        .child(centered_label(
            "◀",
            pager_style,
            if state.has_prev {
                theme.text
            } else {
                theme.text_3
            },
        ));
    if state.has_prev {
        prev_btn = prev_btn.interactive();
    }

    let mut next_btn = Element::row()
        .w(pager_sz)
        .h(pager_sz)
        .radius(6.0)
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::CENTER)
        .name("ime-page-next")
        .cursor(if state.has_next {
            CursorHint::Pointer
        } else {
            CursorHint::Default
        })
        .semantics(Semantics::new("button", "Next page").disabled(!state.has_next))
        .child(centered_label(
            "▶",
            pager_style,
            if state.has_next {
                theme.text
            } else {
                theme.text_3
            },
        ));
    if state.has_next {
        next_btn = next_btn.interactive();
    }

    let pager_row = Element::row()
        .align_items(LayoutAlignItems::CENTER)
        .gap(pager_gap)
        .flex_shrink(0.0)
        .name("ime-pager")
        .child(prev_btn)
        .child(next_btn);

    // ---- Panel body (.ime-panel) ----
    let mut panel_el = Element::column()
        .w(panel_w as f32)
        .h(panel_h as f32)
        .px(pad_x)
        .py(pad_y)
        .gap(panel_gap)
        .bg(panel_bg)
        .radius(10.0)
        .border(theme.hairline, 1.0)
        .clip()
        .name("ime-panel");

    if show_preedit_row {
        let mut preedit_row = Element::row()
            .w_full()
            .h(head_h)
            .align_items(LayoutAlignItems::CENTER)
            .gap(px(2.0))
            .name("ime-preedit")
            .semantics(Semantics::new("text", preedit_display));

        if !segs.is_empty() {
            for (idx, seg) in segs.iter().enumerate() {
                let active = idx == state.active_segment;
                let seg_w = text.measure_styled(seg, preedit_style).ceil() + px(4.0);
                let mut seg_el = Element::row()
                    .w(seg_w)
                    .h(px(18.0))
                    .radius(4.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(LayoutJustify::CENTER)
                    .child(
                        Element::text(*seg, preedit_style)
                            .text_color(if active { theme.focus } else { theme.text })
                            .single_line()
                            .vertical_center(),
                    );
                if active {
                    seg_el = seg_el.fill(Fill::AccentSoft);
                }
                preedit_row = preedit_row.child(seg_el);
                if idx + 1 < segs.len() {
                    preedit_row = preedit_row.child(
                        Element::text("'", aux_style)
                            .text_color(theme.text_3)
                            .single_line()
                            .vertical_center(),
                    );
                }
            }
            preedit_row = preedit_row.child(
                Element::box_()
                    .w(2.0)
                    .h(px(14.0))
                    .radius(1.0)
                    .fill(Fill::Accent)
                    .name("ime-caret"),
            );
        } else {
            preedit_row = preedit_row.child(
                Element::text(preedit_display, preedit_style)
                    .text_color(theme.text)
                    .single_line()
                    .vertical_center(),
            );
        }
        if !state.aux_up.is_empty() && !state.preedit.is_empty() {
            preedit_row = preedit_row.child(
                Element::text(&state.aux_up, aux_style)
                    .text_color(theme.text_3)
                    .single_line()
                    .vertical_center(),
            );
        }
        panel_el = panel_el.child(preedit_row);
    }

    if !state.candidates.is_empty() {
        if show_preedit_row {
            panel_el = panel_el.child(
                Element::box_()
                    .w_full()
                    .h(1.0)
                    .bg(theme.hairline)
                    .name("ime-sep"),
            );
        }

        let mut cands_el = match state.layout {
            CandidateLayout::Horizontal => Element::row()
                .flex_1()
                .h(cands_h)
                .align_items(LayoutAlignItems::CENTER)
                .gap(item_gap),
            CandidateLayout::Vertical => Element::column().w_full().h(cands_h).gap(px(3.0)),
        }
        .name("ime-cands");

        for (idx, item) in state.candidates.iter().enumerate() {
            let selected = selected_idx == Some(idx);
            let hovered = state.hovered == Some(idx);
            let st = if selected { cand_sel_style } else { cand_style };
            let nst = if selected { num_sel_style } else { num_style };
            let label = display_candidate_label(&item.label);
            let mut row = Element::row()
                .h(item_h)
                .padding(
                    0.0,
                    item_pad_x,
                    0.0,
                    if selected { px(5.0) } else { item_pad_x },
                )
                .gap(px(5.0))
                .radius(7.0)
                .align_items(LayoutAlignItems::CENTER)
                .name(format!("ime-cand-{idx}"))
                .interactive()
                .cursor(CursorHint::Pointer)
                .state(NodeState {
                    selected,
                    focused: hovered,
                    ..Default::default()
                })
                .semantics(Semantics::new("option", format!("{label} {}", item.text)));
            row = match state.layout {
                CandidateLayout::Horizontal => row.w(cand_widths[idx]),
                CandidateLayout::Vertical => row.w_full(),
            };
            if selected {
                row = row.fill(Fill::AccentSoft).child(
                    Element::box_()
                        .w(indicator_w)
                        .h(px(16.0))
                        .radius(1.5)
                        .fill(Fill::Accent)
                        .name("ime-cand-indicator"),
                );
            } else if hovered {
                row = row.bg(theme.card_hover());
            }

            row = row
                .child(
                    Element::text(label, nst)
                        .text_color(if selected { theme.text } else { theme.text_3 })
                        .single_line()
                        .vertical_center(),
                )
                .child(
                    Element::text(&item.text, st)
                        .text_color(if selected { theme.text } else { theme.text_2 })
                        .single_line()
                        .vertical_center(),
                );

            if !item.comment.is_empty() {
                row = row.child(
                    Element::text(&item.comment, comment_style)
                        .text_color(theme.text_3)
                        .single_line()
                        .vertical_center(),
                );
            }
            if item.cloud {
                row = row.child(
                    Element::row()
                        .w(cloud_tag_w)
                        .h(px(15.0))
                        .radius(4.0)
                        .bg(warn_bg)
                        .align_items(LayoutAlignItems::CENTER)
                        .justify_content(LayoutJustify::CENTER)
                        .name(format!("ime-cand-cloud-{idx}"))
                        .child(centered_label(cloud_tag, cloud_style, warn_fg)),
                );
            }
            cands_el = cands_el.child(row);
        }

        match state.layout {
            CandidateLayout::Horizontal => {
                let single_bar = Element::row()
                    .w_full()
                    .h(cands_h)
                    .align_items(LayoutAlignItems::CENTER)
                    .gap(px(6.0))
                    .name("ime-bar")
                    .child(cands_el)
                    .child(
                        Element::box_()
                            .w(divider_w)
                            .h(px(18.0))
                            .bg(theme.hairline)
                            .flex_shrink(0.0)
                            .name("ime-pager-sep"),
                    )
                    .child(pager_row);
                panel_el = panel_el.child(single_bar);
            }
            CandidateLayout::Vertical => {
                panel_el = panel_el.child(cands_el).child(
                    Element::row()
                        .w_full()
                        .h(pager_sz)
                        .align_items(LayoutAlignItems::CENTER)
                        .justify_content(LayoutJustify::END)
                        .child(pager_row),
                );
            }
        }
    }

    if !state.footer_hint.is_empty() {
        panel_el = panel_el.child(
            Element::row()
                .w_full()
                .h(hint_h)
                .align_items(LayoutAlignItems::CENTER)
                .name("ime-foot-hint")
                .child(
                    Element::text(&state.footer_hint, hint_style)
                        .text_color(theme.text_3)
                        .single_line()
                        .vertical_center(),
                ),
        );
    }

    let root_el = if let Some(idx) = menu_idx {
        let (pin_lbl, phrase_lbl, del_lbl) = state.menu_labels.clone().unwrap_or_else(|| {
            (
                aurora_i18n::common::t(aurora_i18n::common::Key::ImeMenuPin),
                aurora_i18n::common::t(aurora_i18n::common::Key::ImeMenuAddPhrase),
                format!(
                    "{} (Ctrl+{})",
                    aurora_i18n::common::t(aurora_i18n::common::Key::ImeMenuDelete),
                    idx + 1
                ),
            )
        });
        let menu_el = Element::column()
            .w(menu_w as f32)
            .h(menu_h as f32)
            .p(menu_pad)
            .gap(2.0)
            .bg(panel_bg)
            .radius(11.0)
            .border(theme.hairline, 1.0)
            .clip()
            .name("ime-menu")
            .absolute()
            .inset(Some((panel_h + 6) as f32), None, None, Some(px(12.0)))
            .child(
                Element::row()
                    .w_full()
                    .h(menu_item_h)
                    .px(px(9.0))
                    .radius(7.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .interactive()
                    .cursor(CursorHint::Pointer)
                    .name(format!("ime-menu-pin-{idx}"))
                    .semantics(Semantics::new("menuitem", pin_lbl.clone()))
                    .child(
                        Element::text(pin_lbl, menu_style)
                            .text_color(theme.text)
                            .single_line()
                            .vertical_center(),
                    ),
            )
            .child(
                Element::row()
                    .w_full()
                    .h(menu_item_h)
                    .px(px(9.0))
                    .radius(7.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .interactive()
                    .cursor(CursorHint::Pointer)
                    .name(format!("ime-menu-phrase-{idx}"))
                    .semantics(Semantics::new("menuitem", phrase_lbl.clone()))
                    .child(
                        Element::text(phrase_lbl, menu_style)
                            .text_color(theme.text)
                            .single_line()
                            .vertical_center(),
                    ),
            )
            .child(Element::box_().w_full().h(1.0).bg(theme.hairline))
            .child(
                Element::row()
                    .w_full()
                    .h(menu_item_h)
                    .px(px(9.0))
                    .radius(7.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .interactive()
                    .cursor(CursorHint::Pointer)
                    .name(format!("ime-menu-delete-{idx}"))
                    .semantics(Semantics::new("menuitem", del_lbl.clone()))
                    .child(
                        Element::text(del_lbl, menu_style)
                            .text_color(theme.danger)
                            .single_line()
                            .vertical_center(),
                    ),
            );
        Element::column()
            .w(total_w as f32)
            .h(total_h as f32)
            .relative()
            .name("ime-panel-host")
            .child(panel_el)
            .child(menu_el)
    } else {
        panel_el
    };

    let laid_out = layout_to_scene(root_el, total_w, total_h, Some(text));
    BuiltPanel {
        root: laid_out.root,
        rects: laid_out.rects,
        width: total_w,
        height: total_h,
    }
}

/// Build an `aurora-scene` tree for the floating IME status capsule
/// (`.ime-capsule` in `ime-v2.css`): language toggle, punctuation toggle,
/// simplified/traditional toggle, active mode, and optional amber `NET` badge.
pub fn build_capsule_scene(
    state: &CapsuleState,
    settings: &Settings,
    text: &mut TextRenderer,
) -> BuiltPanel {
    let theme = Theme::from(settings);
    let s = settings.text_size.factor();
    let px = |v: f32| (v * s).round();

    let btn_style = TextStyle::new(11.0 * s, 15.0 * s, "Inter").weight(WEIGHT_TITLE);
    let badge_style = TextStyle::new(9.5 * s, 13.0 * s, "Inter").weight(WEIGHT_TITLE);
    let (warn_bg, warn_line, warn_fg) = warn_colors(settings.dark);
    let bg = panel_bg_color(&theme, settings);

    let cap_h = px(34.0);
    let btn_h = px(24.0);
    let pad_x = px(6.0);
    let gap = px(2.0);
    let div_w = 5.0; // 1px hairline + 2px horizontal margin on each side (.ime-cap-div)

    let btn_w = |label: &str, text: &mut TextRenderer| -> f32 {
        (text.measure_styled(label, btn_style).ceil() + px(14.0)).max(px(26.0))
    };
    let lang_w = btn_w(&state.lang_label, text);
    let punct_w = btn_w(&state.punct_label, text);
    let trad_w = btn_w(&state.trad_label, text);
    let mode_w = btn_w(&state.mode_label, text);
    let net_w = if state.net_active {
        text.measure_styled("NET", badge_style).ceil() + px(12.0)
    } else {
        0.0
    };

    let width = (pad_x * 2.0
        + lang_w
        + div_w
        + punct_w
        + trad_w
        + div_w
        + mode_w
        + if net_w > 0.0 { net_w + gap + 3.0 } else { 0.0 }
        + gap * 5.0)
        .round() as i32;
    let height = cap_h.round() as i32;

    let make_btn = |name: &str, label: &str, w: f32, active: bool, target: HitTarget| {
        let hovered = state.hovered == Some(target);
        let text_color = if active {
            theme.focus
        } else if hovered {
            theme.text
        } else {
            theme.text_2
        };
        let mut el = Element::row()
            .w(w)
            .h(btn_h)
            .radius(btn_h * 0.5)
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .interactive()
            .cursor(CursorHint::Pointer)
            .name(name)
            .semantics(Semantics::new("button", label))
            .child(centered_label(label, btn_style, text_color));
        if active {
            el = el.fill(Fill::AccentSoft);
        } else if hovered {
            el = el.bg(theme.card_hover());
        }
        el
    };

    let divider = || {
        Element::row()
            .w(div_w)
            .h(px(14.0))
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .child(Element::box_().w(1.0).h(px(14.0)).bg(theme.hairline))
    };

    let mut root_el = Element::row()
        .w(width as f32)
        .h(cap_h)
        .px(pad_x)
        .gap(gap)
        .align_items(LayoutAlignItems::CENTER)
        .bg(bg)
        .radius(cap_h * 0.5)
        .border(theme.hairline, 1.0)
        .clip()
        .name("ime-capsule")
        .child(make_btn(
            "ime-cap-lang",
            &state.lang_label,
            lang_w,
            state.chinese_active,
            HitTarget::CapsuleLang,
        ))
        .child(divider())
        .child(make_btn(
            "ime-cap-punct",
            &state.punct_label,
            punct_w,
            false,
            HitTarget::CapsulePunct,
        ))
        .child(make_btn(
            "ime-cap-trad",
            &state.trad_label,
            trad_w,
            false,
            HitTarget::CapsuleTrad,
        ))
        .child(divider())
        .child(make_btn(
            "ime-cap-mode",
            &state.mode_label,
            mode_w,
            false,
            HitTarget::CapsuleMode,
        ));

    if state.net_active {
        root_el = root_el.child(
            Element::row()
                .w(net_w)
                .h(px(19.0))
                .radius(5.0)
                .bg(warn_bg)
                .border(warn_line, 1.0)
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .name("ime-capsule-net-badge")
                .semantics(Semantics::new("status", "NET"))
                .child(centered_label("NET", badge_style, warn_fg)),
        );
    }

    let laid_out = layout_to_scene(root_el, width, height, Some(text));
    BuiltPanel {
        root: laid_out.root,
        rects: laid_out.rects,
        width,
        height,
    }
}

/// Map a hit-tested scene node name back to a semantic [`HitTarget`].
pub fn hit_target_from_name(name: &str) -> Option<HitTarget> {
    match name {
        "ime-page-prev" => Some(HitTarget::PrevPage),
        "ime-page-next" => Some(HitTarget::NextPage),
        "ime-cap-lang" => Some(HitTarget::CapsuleLang),
        "ime-cap-punct" => Some(HitTarget::CapsulePunct),
        "ime-cap-trad" => Some(HitTarget::CapsuleTrad),
        "ime-cap-mode" => Some(HitTarget::CapsuleMode),
        _ => {
            if let Some(i) = name.strip_prefix("ime-cand-").and_then(|s| s.parse().ok()) {
                return Some(HitTarget::Candidate(i));
            }
            if let Some(i) = name
                .strip_prefix("ime-menu-pin-")
                .and_then(|s| s.parse().ok())
            {
                return Some(HitTarget::MenuPin(i));
            }
            if let Some(i) = name
                .strip_prefix("ime-menu-phrase-")
                .and_then(|s| s.parse().ok())
            {
                return Some(HitTarget::MenuAddPhrase(i));
            }
            if let Some(i) = name
                .strip_prefix("ime-menu-delete-")
                .and_then(|s| s.parse().ok())
            {
                return Some(HitTarget::MenuDelete(i));
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::settings::TextSize;

    fn find_named<'a>(node: &'a Node, name: &str) -> Option<&'a Node> {
        if node.name.as_deref() == Some(name) {
            return Some(node);
        }
        node.children.iter().find_map(|c| find_named(c, name))
    }

    fn sample_state(layout: CandidateLayout) -> CandidateState {
        CandidateState {
            preedit: "ji'guang".into(),
            preedit_cursor: 8,
            preedit_segments: vec!["ji".into(), "guang".into()],
            active_segment: 0,
            aux_up: String::new(),
            candidates: vec![
                CandidateItem {
                    label: "1.".into(),
                    text: "极光".into(),
                    comment: String::new(),
                    cloud: true,
                },
                CandidateItem {
                    label: "2.".into(),
                    text: "激光".into(),
                    comment: String::new(),
                    cloud: false,
                },
                CandidateItem {
                    label: "3.".into(),
                    text: "集光".into(),
                    comment: String::new(),
                    cloud: false,
                },
            ],
            selected: 0,
            hovered: Some(1),
            layout,
            has_prev: false,
            has_next: true,
            engine_label: "Rime".into(),
            engine_network_allowed: true,
            safe_mode: false,
            show_preedit_fallback: false,
            context_menu_index: None,
            cloud_badge_label: "NET".into(),
            footer_hint: String::new(),
            menu_labels: None,
        }
    }

    #[test]
    fn panel_clamps_strictly_inside_output_and_flips_above_bottom_edge() {
        let out = OutputBounds {
            x: 88,
            y: 32,
            width: 1352,
            height: 868,
        };
        let (x, y) = place_panel(
            CursorRect {
                x: 400,
                y: 200,
                width: 2,
                height: 20,
            },
            (280, 74),
            out,
        );
        assert_eq!((x, y), (400, 226));

        let (x, y) = place_panel(
            CursorRect {
                x: 1390,
                y: 860,
                width: 2,
                height: 20,
            },
            (280, 74),
            out,
        );
        assert!(x + 280 <= out.x + out.width - EDGE_MARGIN);
        assert!(y < 860, "expected panel to flip above cursor, got y={y}");
        assert!(y >= out.y + EDGE_MARGIN);

        let (x, _) = place_panel(
            CursorRect {
                x: 10,
                y: 120,
                width: 2,
                height: 20,
            },
            (240, 74),
            out,
        );
        assert_eq!(x, out.x + EDGE_MARGIN);
    }

    #[test]
    fn horizontal_vertical_context_menu_and_capsule_scene_trees_build_and_hit_test() {
        let mut renderer = TextRenderer::new();
        for text_size in [TextSize::Normal, TextSize::Large, TextSize::Larger] {
            for dark in [true, false] {
                let settings = Settings {
                    dark,
                    text_size,
                    ..Settings::default()
                };
                let theme = Theme::from(&settings);
                for layout in [CandidateLayout::Horizontal, CandidateLayout::Vertical] {
                    let mut state = sample_state(layout);
                    state.context_menu_index = Some(1);
                    let built = build_candidate_scene(&state, &settings, &mut renderer);
                    assert!(built.width >= 140);
                    assert!(built.height >= 120);
                    let snap = built.root.snapshot(&theme);
                    let cand0 = built.rects.get("ime-cand-0").expect("candidate 0 rect");
                    let hit = snap
                        .hit_info(cand0.left + 4, cand0.top + 4)
                        .expect("hit candidate 0");
                    assert_eq!(
                        hit.name.as_deref().and_then(hit_target_from_name),
                        Some(HitTarget::Candidate(0))
                    );
                    assert!(find_named(&built.root, "ime-cand-indicator").is_some());
                    assert!(find_named(&built.root, "ime-page-prev").is_some());
                    assert!(find_named(&built.root, "ime-page-next").is_some());
                    assert!(find_named(&built.root, "ime-preedit").is_none());
                    assert!(find_named(&built.root, "ime-engine-badge").is_none());
                    assert!(find_named(&built.root, "ime-network-badge").is_none());
                    assert!(find_named(&built.root, "ime-menu-pin-1").is_some());
                    assert!(find_named(&built.root, "ime-menu-delete-1").is_some());
                }

                // Single-row horizontal bar without context menu stays compact (~42px at 1x)
                // and clamps an out-of-range selection cleanly.
                let mut single = sample_state(CandidateLayout::Horizontal);
                single.selected = 99;
                let single_built = build_candidate_scene(&single, &settings, &mut renderer);
                assert!(find_named(&single_built.root, "ime-bar").is_some());
                assert!(find_named(&single_built.root, "ime-cand-indicator").is_some());
                assert!(find_named(&single_built.root, "ime-preedit").is_none());

                // Legacy non-inline clients can still request the fallback preedit row.
                single.show_preedit_fallback = true;
                let fallback_built = build_candidate_scene(&single, &settings, &mut renderer);
                assert!(find_named(&fallback_built.root, "ime-preedit").is_some());

                let cap = build_capsule_scene(
                    &CapsuleState {
                        net_active: true,
                        ..Default::default()
                    },
                    &settings,
                    &mut renderer,
                );
                assert!(cap.width >= 120);
                assert!(cap.height >= 34);
                assert!(find_named(&cap.root, "ime-cap-lang").is_some());
                assert!(find_named(&cap.root, "ime-capsule-net-badge").is_some());
            }
        }
    }

    #[test]
    fn capsule_placement_anchors_bottom_right_and_lifts_for_candidate_overlap() {
        let out = OutputBounds {
            x: 88,
            y: 32,
            width: 1352,
            height: 868,
        };
        let (x, y) = place_capsule((160, 34), out, None);
        assert_eq!(x, 88 + 1352 - 160 - CAPSULE_MARGIN);
        assert_eq!(y, 32 + 868 - 34 - CAPSULE_MARGIN);

        // Candidate panel near the bottom-right corner lifts the capsule clear.
        let (lx, ly) = place_capsule((160, 34), out, Some((1180, 820, 240, 42)));
        assert_eq!(lx, x);
        assert!(ly + 34 <= 820 - EDGE_MARGIN);
    }

    #[test]
    fn capsule_localized_labels_follow_active_language() {
        use aurora_common::i18n::Language;
        aurora_i18n::set_language(Language::ZhCn);
        let zh = CapsuleState::localized(
            true,
            true,
            false,
            crate::rime::RimeSchema::RimeIce,
            false,
            false,
            false,
        );
        assert_eq!(
            zh.lang_label,
            aurora_i18n::common::t(aurora_i18n::common::Key::ImeLangZh)
        );
        assert_eq!(
            zh.punct_label,
            aurora_i18n::common::t(aurora_i18n::common::Key::ImePunctZh)
        );
        assert_eq!(
            zh.trad_label,
            aurora_i18n::common::t(aurora_i18n::common::Key::ImeTradSim)
        );
        assert_eq!(
            zh.mode_label,
            aurora_i18n::common::t(aurora_i18n::common::Key::ImeModePinyin)
        );

        aurora_i18n::set_language(Language::En);
        let en = CapsuleState::localized(
            false,
            false,
            true,
            crate::rime::RimeSchema::DoublePinyinFlypy,
            false,
            false,
            false,
        );
        assert_eq!(en.lang_label, "EN");
        assert_eq!(en.punct_label, ".");
        assert_eq!(en.trad_label, "TC");
        assert_eq!(en.mode_label, "English");
    }
}
