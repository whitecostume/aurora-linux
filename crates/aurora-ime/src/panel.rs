//! IM3 native scene-tree candidate panel (`aurora-scene` + `aurora-text`).
//!
//! Renders horizontal or vertical candidate lists, preedit + cursor caret,
//! pagination controls (`‹` / `›`), active engine indicator, and a visible
//! network-access badge whenever the active third-party engine has network
//! permission granted. Strictly clamps panel placement inside the active
//! output work area around the text cursor rectangle.

use aurora_common::{settings::Settings, theme::Theme};
use aurora_scene::{CursorHint, Fill, Label, Node, NodeState, Rect, Semantics, Stroke, TextAlign};
use aurora_text::{TextRenderer, TextStyle, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_TITLE};
use serde::{Deserialize, Serialize};

/// Orientation of the candidate list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CandidateLayout {
    #[default]
    Horizontal,
    Vertical,
}

/// One candidate entry in the panel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateItem {
    pub label: String,
    pub text: String,
}

/// Complete immutable state snapshot rendered by the trusted candidate panel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CandidateState {
    pub preedit: String,
    pub preedit_cursor: usize,
    pub aux_up: String,
    pub candidates: Vec<CandidateItem>,
    pub selected: usize,
    pub hovered: Option<usize>,
    pub layout: CandidateLayout,
    pub has_prev: bool,
    pub has_next: bool,
    pub engine_label: String,
    /// True when the active third-party engine has explicit network permission;
    /// displays a clear network indicator badge in the panel header.
    pub engine_network_allowed: bool,
    pub safe_mode: bool,
}

impl Default for CandidateState {
    fn default() -> Self {
        Self {
            preedit: String::new(),
            preedit_cursor: 0,
            aux_up: String::new(),
            candidates: Vec::new(),
            selected: 0,
            hovered: None,
            layout: CandidateLayout::Horizontal,
            has_prev: false,
            has_next: false,
            engine_label: "Pinyin".to_string(),
            engine_network_allowed: false,
            safe_mode: false,
        }
    }
}

/// Semantic hit target returned by `CandidatePanelLayout::hit_test`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitTarget {
    Candidate(usize),
    PrevPage,
    NextPage,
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
/// bottom) and stays strictly inside `output`.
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

/// Measured scene tree + dimensions for one [`CandidateState`].
pub struct BuiltPanel {
    pub root: Node,
    pub width: i32,
    pub height: i32,
}

/// Build an `aurora-scene` tree for `state` respecting `settings` (theme,
/// accent, text size 100%/125%/150%, reduce_transparency).
pub fn build_candidate_scene(
    state: &CandidateState,
    settings: &Settings,
    text: &mut TextRenderer,
) -> BuiltPanel {
    let theme = Theme::from(settings);
    let scale = settings.text_size.factor();
    let px = |v: i32| (v as f32 * scale).round() as i32;

    let pad_x = px(12);
    let pad_y = px(10);
    let header_h = px(22);
    let row_gap = px(6);
    let item_h = px(28);
    let item_pad_x = px(8);
    let item_gap = px(6);
    let pager_btn = px(22);

    let preedit_style = TextStyle::new(11.0 * scale, 15.0 * scale, "Inter").weight(WEIGHT_LABEL);
    let badge_style = TextStyle::new(8.5 * scale, 12.0 * scale, "Inter").weight(WEIGHT_TITLE);
    let label_style = TextStyle::new(9.5 * scale, 13.0 * scale, "Inter").weight(WEIGHT_BODY);
    let cand_style = TextStyle::new(11.0 * scale, 15.0 * scale, "Inter").weight(WEIGHT_LABEL);

    let engine_text = if state.safe_mode {
        format!("{} · SAFE", state.engine_label)
    } else {
        state.engine_label.clone()
    };
    let engine_w = text.measure_styled(&engine_text, badge_style).ceil() as i32 + px(12);
    let net_label = "NET";
    let net_w = if state.engine_network_allowed {
        text.measure_styled(net_label, badge_style).ceil() as i32 + px(12)
    } else {
        0
    };
    let preedit_display = if !state.preedit.is_empty() {
        state.preedit.as_str()
    } else if !state.aux_up.is_empty() {
        state.aux_up.as_str()
    } else {
        " "
    };
    let preedit_w = text.measure_styled(preedit_display, preedit_style).ceil() as i32 + px(8);
    let header_content_w = preedit_w
        + px(10)
        + engine_w
        + if net_w > 0 { net_w + px(6) } else { 0 }
        + 2 * pager_btn
        + px(10);

    // Measure each candidate item.
    let item_widths: Vec<i32> = state
        .candidates
        .iter()
        .map(|item| {
            let num_w = text.measure_styled(&item.label, label_style).ceil() as i32;
            let word_w = text.measure_styled(&item.text, cand_style).ceil() as i32;
            item_pad_x * 2 + num_w + px(5) + word_w
        })
        .collect();

    let (body_w, body_h) = match state.layout {
        CandidateLayout::Horizontal => {
            let total: i32 = item_widths.iter().sum::<i32>()
                + item_gap * (item_widths.len().saturating_sub(1) as i32);
            (
                total,
                if state.candidates.is_empty() {
                    0
                } else {
                    item_h
                },
            )
        }
        CandidateLayout::Vertical => {
            let widest = item_widths.iter().copied().max().unwrap_or(0);
            let total_h = item_h * state.candidates.len() as i32
                + px(3) * (state.candidates.len().saturating_sub(1) as i32);
            (widest, total_h)
        }
    };

    let inner_w = header_content_w.max(body_w).max(px(200));
    let width = inner_w + 2 * pad_x;
    let height = pad_y + header_h + if body_h > 0 { row_gap + body_h } else { 0 } + pad_y;

    let mut panel_bg = theme.surface;
    if !settings.reduce_transparency {
        panel_bg[3] = 242;
    } else {
        panel_bg[3] = 255;
    }

    let mut root = Node::new(1, Rect::xywh(0, 0, width, height)).with_name("ime-panel");
    root.fill = Some(Fill::Solid(panel_bg));
    root.radius = 11.0;
    root.stroke = Some(Stroke::new(theme.hairline, 1.0));
    root.clip_children = true;

    // Header: preedit text + caret on the left; engine pill, optional NET badge,
    // and pagination buttons on the right.
    let mut preedit_node = Node::new(2, Rect::xywh(pad_x, pad_y, preedit_w, header_h))
        .with_name("ime-preedit")
        .with_semantics(Semantics::new("text", preedit_display));
    preedit_node.label = Some(
        Label::new(preedit_display, preedit_style)
            .color(theme.text)
            .single_line()
            .vertical_center(),
    );
    root.children.push(preedit_node);

    // Preedit caret bar positioned at `preedit_cursor` char boundary.
    if !state.preedit.is_empty() {
        let prefix: String = state.preedit.chars().take(state.preedit_cursor).collect();
        let caret_offset = text.measure_styled(&prefix, preedit_style).round() as i32;
        let mut caret = Node::new(
            3,
            Rect::xywh(
                pad_x + caret_offset.min(preedit_w),
                pad_y + px(3),
                2,
                header_h - px(6),
            ),
        )
        .with_name("ime-caret");
        caret.fill = Some(Fill::Accent);
        caret.radius = 1.0;
        root.children.push(caret);
    }

    let mut right_x = width - pad_x;
    // Next page button
    right_x -= pager_btn;
    let mut next_btn = Node::new(4, Rect::xywh(right_x, pad_y, pager_btn, header_h))
        .with_name("ime-page-next")
        .with_interactive(state.has_next)
        .with_cursor(if state.has_next {
            CursorHint::Pointer
        } else {
            CursorHint::Default
        })
        .with_semantics(Semantics::new("button", "Next page").disabled(!state.has_next));
    next_btn.fill = Some(Fill::Solid(theme.card()));
    next_btn.radius = 6.0;
    next_btn.label = Some(
        Label::new("›", cand_style)
            .color(if state.has_next {
                theme.text
            } else {
                theme.text_3
            })
            .align(TextAlign::Center)
            .single_line()
            .vertical_center(),
    );
    root.children.push(next_btn);

    // Prev page button
    right_x -= px(4) + pager_btn;
    let mut prev_btn = Node::new(5, Rect::xywh(right_x, pad_y, pager_btn, header_h))
        .with_name("ime-page-prev")
        .with_interactive(state.has_prev)
        .with_cursor(if state.has_prev {
            CursorHint::Pointer
        } else {
            CursorHint::Default
        })
        .with_semantics(Semantics::new("button", "Previous page").disabled(!state.has_prev));
    prev_btn.fill = Some(Fill::Solid(theme.card()));
    prev_btn.radius = 6.0;
    prev_btn.label = Some(
        Label::new("‹", cand_style)
            .color(if state.has_prev {
                theme.text
            } else {
                theme.text_3
            })
            .align(TextAlign::Center)
            .single_line()
            .vertical_center(),
    );
    root.children.push(prev_btn);

    // Optional network-access badge when the active third-party engine has network enabled.
    if state.engine_network_allowed {
        right_x -= px(6) + net_w;
        let mut net_badge = Node::new(
            6,
            Rect::xywh(right_x, pad_y + px(2), net_w, header_h - px(4)),
        )
        .with_name("ime-network-badge")
        .with_semantics(Semantics::new("status", "Engine network enabled"));
        net_badge.fill = Some(Fill::Solid([0xF5, 0xB9, 0x4C, 54]));
        net_badge.stroke = Some(Stroke::new([0xF5, 0xB9, 0x4C, 210], 1.0));
        net_badge.radius = 5.0;
        net_badge.label = Some(
            Label::new(net_label, badge_style)
                .color([0xF5, 0xB9, 0x4C, 255])
                .align(TextAlign::Center)
                .single_line()
                .vertical_center(),
        );
        root.children.push(net_badge);
    }

    // Active engine indicator pill.
    right_x -= px(6) + engine_w;
    let mut engine_pill = Node::new(
        7,
        Rect::xywh(right_x, pad_y + px(2), engine_w, header_h - px(4)),
    )
    .with_name("ime-engine-badge")
    .with_semantics(Semantics::new("status", engine_text.clone()));
    engine_pill.fill = Some(Fill::AccentSoft);
    engine_pill.radius = 5.0;
    engine_pill.label = Some(
        Label::new(engine_text, badge_style)
            .color(theme.focus)
            .align(TextAlign::Center)
            .single_line()
            .vertical_center(),
    );
    root.children.push(engine_pill);

    // Separator hairline between preedit header and candidates.
    if !state.candidates.is_empty() {
        let sep_y = pad_y + header_h + row_gap / 2;
        let mut sep = Node::new(8, Rect::xywh(pad_x, sep_y, inner_w, 1)).with_name("ime-sep");
        sep.fill = Some(Fill::Solid(theme.hairline));
        root.children.push(sep);
    }

    // Candidate items (horizontal strip or vertical list).
    let body_top = pad_y + header_h + row_gap;
    let mut cursor_x = pad_x;
    let mut cursor_y = body_top;
    for (idx, item) in state.candidates.iter().enumerate() {
        let item_w = match state.layout {
            CandidateLayout::Horizontal => item_widths[idx],
            CandidateLayout::Vertical => inner_w,
        };
        let bounds = Rect::xywh(cursor_x, cursor_y, item_w, item_h);
        let selected = idx == state.selected;
        let hovered = state.hovered == Some(idx);

        let mut node = Node::new(100 + idx as u64, bounds)
            .with_name(format!("ime-cand-{idx}"))
            .with_interactive(true)
            .with_cursor(CursorHint::Pointer)
            .with_state(NodeState {
                selected,
                focused: hovered,
                ..Default::default()
            })
            .with_semantics(Semantics::new(
                "option",
                format!("{} {}", item.label, item.text),
            ));
        node.radius = 7.0;
        if selected {
            node.fill = Some(Fill::AccentSoft);
            node.stroke = Some(Stroke::new(theme.accent, 1.0));
        } else if hovered {
            node.fill = Some(Fill::Solid(theme.card_hover()));
        }

        let num_w = text.measure_styled(&item.label, label_style).ceil() as i32 + 2;
        let mut num_node = Node::new(200 + idx as u64, Rect::xywh(item_pad_x, 0, num_w, item_h));
        num_node.label = Some(
            Label::new(&item.label, label_style)
                .color(if selected { theme.focus } else { theme.text_3 })
                .single_line()
                .vertical_center(),
        );
        let text_x = item_pad_x + num_w + px(4);
        let mut word_node = Node::new(
            300 + idx as u64,
            Rect::xywh(text_x, 0, (item_w - text_x - item_pad_x).max(1), item_h),
        );
        word_node.label = Some(
            Label::new(&item.text, cand_style)
                .color(if selected { theme.text } else { theme.text_2 })
                .single_line()
                .vertical_center(),
        );
        node.children.push(num_node);
        node.children.push(word_node);
        root.children.push(node);

        match state.layout {
            CandidateLayout::Horizontal => cursor_x += item_w + item_gap,
            CandidateLayout::Vertical => cursor_y += item_h + px(3),
        }
    }

    BuiltPanel {
        root,
        width,
        height,
    }
}

/// Map a hit-tested scene node name back to a semantic [`HitTarget`].
pub fn hit_target_from_name(name: &str) -> Option<HitTarget> {
    if name == "ime-page-prev" {
        return Some(HitTarget::PrevPage);
    }
    if name == "ime-page-next" {
        return Some(HitTarget::NextPage);
    }
    name.strip_prefix("ime-cand-")
        .and_then(|s| s.parse::<usize>().ok())
        .map(HitTarget::Candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::settings::TextSize;

    fn sample_state(layout: CandidateLayout) -> CandidateState {
        CandidateState {
            preedit: "nihao".into(),
            preedit_cursor: 5,
            aux_up: String::new(),
            candidates: vec![
                CandidateItem {
                    label: "1.".into(),
                    text: "你好".into(),
                },
                CandidateItem {
                    label: "2.".into(),
                    text: "拟好".into(),
                },
                CandidateItem {
                    label: "3.".into(),
                    text: "逆号".into(),
                },
            ],
            selected: 0,
            hovered: Some(1),
            layout,
            has_prev: false,
            has_next: true,
            engine_label: "拼音".into(),
            engine_network_allowed: true,
            safe_mode: false,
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
        // Normal middle cursor -> directly below cursor.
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

        // Near bottom-right corner -> flips above cursor and clamps inside right edge.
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

        // Near left edge -> clamped past Dock work area.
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
    fn horizontal_and_vertical_scene_trees_build_and_hit_test() {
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
                    let state = sample_state(layout);
                    let built = build_candidate_scene(&state, &settings, &mut renderer);
                    assert!(built.width >= 200);
                    assert!(built.height >= 60);
                    let snap = built.root.snapshot(&theme);
                    // Candidate 0 is hit-testable inside the built panel.
                    let cand0 = built
                        .root
                        .children
                        .iter()
                        .find(|n| n.name.as_deref() == Some("ime-cand-0"))
                        .expect("candidate 0 node");
                    let hit = snap
                        .hit_info(cand0.bounds.left + 4, cand0.bounds.top + 4)
                        .expect("hit candidate 0");
                    assert_eq!(
                        hit.name.as_deref().and_then(hit_target_from_name),
                        Some(HitTarget::Candidate(0))
                    );
                    // Network badge is present when engine_network_allowed is true.
                    assert!(
                        built
                            .root
                            .children
                            .iter()
                            .any(|n| n.name.as_deref() == Some("ime-network-badge"))
                    );
                }
            }
        }
    }
}
