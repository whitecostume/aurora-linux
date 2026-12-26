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
}

impl Default for CapsuleState {
    fn default() -> Self {
        Self {
            lang_label: "CN".to_string(),
            chinese_active: true,
            punct_label: ".".to_string(),
            trad_label: "SC".to_string(),
            mode_label: "Pinyin".to_string(),
            net_active: false,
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

/// Build an `aurora-scene` tree via `aurora_ui::flex` (`taffy`) for `state`
/// matching `Aurora_Design/aurora-studio/ime-v2.css` selectors:
/// `.ime-panel`, `.ime-head`, `.ime-preedit`, `.ime-badge-*`, `.ime-pager`,
/// `.ime-cands`, `.ime-cand`, and optional `.ime-menu`.
pub fn build_candidate_scene(
    state: &CandidateState,
    settings: &Settings,
    text: &mut TextRenderer,
) -> BuiltPanel {
    let theme = Theme::from(settings);
    let s = settings.text_size.factor();
    let px = |v: f32| (v * s).round();

    // Typography tokens from ime-v2.css
    let preedit_style = TextStyle::new(12.0 * s, 16.0 * s, "Inter").weight(WEIGHT_LABEL);
    let aux_style = TextStyle::new(10.0 * s, 14.0 * s, "Inter").weight(WEIGHT_BODY);
    let badge_style = TextStyle::new(9.5 * s, 13.0 * s, "Inter").weight(WEIGHT_TITLE);
    let pager_style = TextStyle::new(12.0 * s, 16.0 * s, "Inter").weight(WEIGHT_LABEL);
    let num_style = TextStyle::new(10.5 * s, 14.0 * s, "Inter").weight(WEIGHT_TITLE);
    let cand_style = TextStyle::new(13.0 * s, 18.0 * s, "Inter").weight(WEIGHT_LABEL);
    let cand_sel_style = TextStyle::new(13.0 * s, 18.0 * s, "Inter").weight(WEIGHT_TITLE);
    let comment_style = TextStyle::new(10.0 * s, 14.0 * s, "Inter").weight(WEIGHT_BODY);
    let cloud_style = TextStyle::new(8.5 * s, 12.0 * s, "Inter").weight(WEIGHT_TITLE);
    let hint_style = TextStyle::new(9.5 * s, 13.0 * s, "Inter").weight(WEIGHT_BODY);
    let menu_style = TextStyle::new(11.5 * s, 16.0 * s, "Inter").weight(WEIGHT_LABEL);

    let (warn_bg, warn_line, warn_fg) = warn_colors(settings.dark);
    let panel_bg = panel_bg_color(&theme, settings);

    let pad_x = px(12.0);
    let pad_y = px(10.0);
    let panel_gap = px(6.0);
    let head_h = px(24.0);
    let badge_h = px(19.0);
    let pager_sz = px(22.0);
    let item_h = px(30.0);
    let item_pad_x = px(9.0);
    let item_gap = px(5.0);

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

    let engine_w = text.measure_styled(&state.engine_label, badge_style).ceil() + px(12.0);
    let safe_w = if state.safe_mode {
        text.measure_styled("SAFE", badge_style).ceil() + px(12.0)
    } else {
        0.0
    };
    let net_w = if state.engine_network_allowed {
        text.measure_styled("NET", badge_style).ceil() + px(12.0)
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

    let badges_w = engine_w
        + if safe_w > 0.0 { safe_w + px(5.0) } else { 0.0 }
        + if net_w > 0.0 { net_w + px(5.0) } else { 0.0 };
    let pager_w = pager_sz * 2.0 + px(3.0);
    let head_w = preedit_w + aux_w + px(10.0) + badges_w + px(8.0) + pager_w;

    let cand_widths: Vec<f32> = state
        .candidates
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let st = if idx == state.selected {
                cand_sel_style
            } else {
                cand_style
            };
            let num_w = text
                .measure_styled(&item.label, num_style)
                .ceil()
                .max(px(12.0));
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
            item_pad_x * 2.0 + num_w + px(5.0) + word_w + comment_w + cw
        })
        .collect();

    let (cands_w, cands_h) = match state.layout {
        CandidateLayout::Horizontal => {
            let sum: f32 = cand_widths.iter().sum::<f32>()
                + item_gap * (cand_widths.len().saturating_sub(1) as f32);
            (
                sum,
                if state.candidates.is_empty() {
                    0.0
                } else {
                    item_h
                },
            )
        }
        CandidateLayout::Vertical => {
            let max_w = cand_widths.iter().copied().fold(0.0f32, f32::max);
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
        CandidateLayout::Horizontal => px(236.0),
        CandidateLayout::Vertical => px(248.0),
    };
    let max_panel_w = match state.layout {
        CandidateLayout::Horizontal => px(640.0),
        CandidateLayout::Vertical => px(380.0),
    };
    let inner_w = head_w
        .max(cands_w)
        .max(hint_w)
        .max(min_panel_w - 2.0 * pad_x)
        .min(max_panel_w - 2.0 * pad_x);
    let panel_w = (inner_w + 2.0 * pad_x).round() as i32;
    let mut panel_h = pad_y * 2.0 + head_h;
    if !state.candidates.is_empty() {
        panel_h += panel_gap + 1.0 + panel_gap + cands_h;
    }
    if hint_h > 0.0 {
        panel_h += panel_gap + hint_h;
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

    // ---- Header row (.ime-head) ----
    let mut preedit_row = Element::row()
        .flex_1()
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
                .h(px(20.0))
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

    let mut badges_row = Element::row()
        .align_items(LayoutAlignItems::CENTER)
        .gap(px(5.0))
        .flex_shrink(0.0)
        .child(
            Element::row()
                .w(engine_w)
                .h(badge_h)
                .radius(5.0)
                .fill(Fill::AccentSoft)
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .name("ime-engine-badge")
                .semantics(Semantics::new("status", state.engine_label.clone()))
                .child(centered_label(
                    &state.engine_label,
                    badge_style,
                    theme.focus,
                )),
        );

    if state.safe_mode {
        badges_row = badges_row.child(
            Element::row()
                .w(safe_w)
                .h(badge_h)
                .radius(5.0)
                .bg(theme.card())
                .border(theme.hairline, 1.0)
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .name("ime-safe-badge")
                .semantics(Semantics::new("status", "SAFE"))
                .child(centered_label("SAFE", badge_style, theme.text_2)),
        );
    }

    if state.engine_network_allowed {
        badges_row = badges_row.child(
            Element::row()
                .w(net_w)
                .h(badge_h)
                .radius(5.0)
                .bg(warn_bg)
                .border(warn_line, 1.0)
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .name("ime-network-badge")
                .semantics(Semantics::new("status", "Engine network enabled"))
                .child(centered_label("NET", badge_style, warn_fg)),
        );
    }

    let mut prev_btn = Element::row()
        .w(pager_sz)
        .h(pager_sz)
        .radius(6.0)
        .bg(theme.card())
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
            "‹",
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
        .bg(theme.card())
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
            "›",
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
        .gap(px(3.0))
        .flex_shrink(0.0)
        .child(prev_btn)
        .child(next_btn);

    let head_row = Element::row()
        .w_full()
        .h(head_h)
        .align_items(LayoutAlignItems::CENTER)
        .gap(px(8.0))
        .name("ime-head")
        .child(preedit_row)
        .child(badges_row)
        .child(pager_row);

    // ---- Panel body (.ime-panel) ----
    let mut panel_el = Element::column()
        .w(panel_w as f32)
        .h(panel_h as f32)
        .px(pad_x)
        .py(pad_y)
        .gap(panel_gap)
        .bg(panel_bg)
        .radius(12.0)
        .border(theme.hairline, 1.0)
        .clip()
        .name("ime-panel")
        .child(head_row);

    if !state.candidates.is_empty() {
        panel_el = panel_el.child(
            Element::box_()
                .w_full()
                .h(1.0)
                .bg(theme.hairline)
                .name("ime-sep"),
        );

        let mut cands_el = match state.layout {
            CandidateLayout::Horizontal => Element::row()
                .w_full()
                .h(cands_h)
                .align_items(LayoutAlignItems::CENTER)
                .gap(item_gap),
            CandidateLayout::Vertical => Element::column().w_full().h(cands_h).gap(px(3.0)),
        }
        .name("ime-cands");

        for (idx, item) in state.candidates.iter().enumerate() {
            let selected = idx == state.selected;
            let hovered = state.hovered == Some(idx);
            let st = if selected { cand_sel_style } else { cand_style };
            let mut row = Element::row()
                .h(item_h)
                .px(item_pad_x)
                .gap(px(5.0))
                .radius(8.0)
                .align_items(LayoutAlignItems::CENTER)
                .name(format!("ime-cand-{idx}"))
                .interactive()
                .cursor(CursorHint::Pointer)
                .state(NodeState {
                    selected,
                    focused: hovered,
                    ..Default::default()
                })
                .semantics(Semantics::new(
                    "option",
                    format!("{} {}", item.label, item.text),
                ));
            row = match state.layout {
                CandidateLayout::Horizontal => row.w(cand_widths[idx]),
                CandidateLayout::Vertical => row.w_full(),
            };
            if selected {
                row = row.fill(Fill::AccentSoft).border(theme.accent, 1.0);
            } else if hovered {
                row = row.bg(theme.card_hover());
            }

            row = row
                .child(
                    Element::text(&item.label, num_style)
                        .text_color(if selected { theme.focus } else { theme.text_3 })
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

        panel_el = panel_el.child(cands_el);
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
    let gap = px(3.0);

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
        + 1.0
        + punct_w
        + trad_w
        + 1.0
        + mode_w
        + if net_w > 0.0 { net_w + gap } else { 0.0 }
        + gap * 5.0)
        .round() as i32;
    let height = cap_h.round() as i32;

    let make_btn = |name: &str, label: &str, w: f32, active: bool| {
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
            .child(centered_label(
                label,
                btn_style,
                if active { theme.focus } else { theme.text_2 },
            ));
        if active {
            el = el.fill(Fill::AccentSoft);
        }
        el
    };

    let divider = || Element::box_().w(1.0).h(px(14.0)).bg(theme.hairline);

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
        ))
        .child(divider())
        .child(make_btn(
            "ime-cap-punct",
            &state.punct_label,
            punct_w,
            false,
        ))
        .child(make_btn("ime-cap-trad", &state.trad_label, trad_w, false))
        .child(divider())
        .child(make_btn("ime-cap-mode", &state.mode_label, mode_w, false));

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
                    assert!(built.width >= 236);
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
                    assert!(find_named(&built.root, "ime-network-badge").is_some());
                    assert!(find_named(&built.root, "ime-menu-pin-1").is_some());
                    assert!(find_named(&built.root, "ime-menu-delete-1").is_some());
                }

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
}
