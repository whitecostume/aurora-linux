//! Studio application chrome. Supply content and semantic actions, never
//! pre-measured caption widths or a second, independently positioned hit map.
use super::{
    ButtonVariant, ControlOpts, CursorHint, Element, LayoutAlignItems as Align,
    LayoutJustify as Justify, NodeState, SceneRect, Semantics, Theme,
};
use std::ops::Range;

mod digits;

/// .ev-bar, .ev-status, .ev-row, .ev-actions
pub fn strip(padding: f32, gap: f32) -> Element {
    Element::row()
        .align_items(Align::CENTER)
        .px(padding)
        .gap(gap)
        .min_w(0.)
}

/// .ev button. The content may include an icon, a caption and a trailing hint.
pub fn control(
    theme: &Theme,
    opts: ControlOpts,
    variant: ButtonVariant,
    label: impl Into<String>,
    height: f32,
    padding: f32,
) -> Element {
    let card = theme.studio_card(false);
    let fill = if opts.disabled {
        [0; 4]
    } else if variant == ButtonVariant::Primary {
        theme.accent
    } else if opts.selected {
        theme.accent_soft
    } else if opts.pressed {
        card
    } else if opts.hovered {
        theme.studio_card(true)
    } else if matches!(variant, ButtonVariant::Secondary | ButtonVariant::Danger) {
        card
    } else {
        [0; 4]
    };
    let mut e = strip(padding, 7.)
        .h(height)
        .flex_shrink(0.)
        .radius(7.)
        .justify_content(Justify::CENTER)
        .bg(fill)
        .semantics(Semantics::new("button", label).disabled(opts.disabled))
        .state(NodeState {
            selected: opts.selected,
            focused: opts.focused,
            ..Default::default()
        });
    if let Some(name) = opts.name {
        e = e.name(name);
    }
    if opts.disabled {
        return e.opacity(0.65);
    }
    if opts.focused {
        e = e.border(theme.focus, 2.);
    }
    if opts.pressed && !theme.reduce_motion {
        e = e.scale(0.97);
    }
    e.interactive().cursor(CursorHint::Pointer)
}

/// Resolve a tabular run against a Studio font profile. Chromium and
/// SkParagraph can disagree on the hinted advances of tabular figures.
/// Use actual shaping for the run (including kerning and fallback), then
/// distribute the difference in tracking for both measurement and paint.
pub fn tabular_label(
    fonts: &aurora_text::TextRenderer,
    text: String,
    mut style: aurora_text::TextStyle,
    scale: f32,
    color: [u8; 4],
) -> Element {
    let scale = scale.max(0.1);
    let advances = digits::DIGITS.iter().find(|(font, output, _)| {
        *font == (style.font_size * 100.).round() as u16 && *output == (scale * 120.).round() as u32
    });
    style = style.tabular(true);
    let metrics = fonts.measure_input_at_scale(&text, style, scale);
    let width = metrics.width * scale;
    // Snap kerned advances in physical pixels before combining the run.
    let mut target = metrics
        .caret_x
        .windows(2)
        .map(|pair| ((pair[1] - pair[0]) * scale).round())
        .sum::<f32>();
    if let Some((_, _, table)) = advances
        && fonts.has_studio_faces()
        && style.family == "Inter"
        && style.weight == aurora_text::WEIGHT_BODY
        && text.bytes().any(|b| b.is_ascii_digit())
    {
        let native = fonts.measure_styled_at_scale("0", style, scale) * scale;
        for c in text.bytes() {
            match c {
                b'0'..=b'9' => target += table[(c - b'0') as usize] as f32 - native,
                b'-' => {
                    target +=
                        table[10] as f32 - fonts.measure_styled_at_scale("-", style, scale) * scale
                }
                _ => {}
            }
        }
    }
    if !text.is_empty() && width != target {
        style = style.tracking(
            style.letter_spacing
                + (target - width) / (text.chars().count() as f32 * style.font_size * scale),
        );
    }
    Element::text(text, style)
        .w(target.max(0.) / scale)
        .min_w(0.)
        .single_line()
        .vertical_center()
        .text_color(color)
}

/// CSS hairlines snap down to complete physical pixels, with a one-pixel floor.
pub fn hairline(scale: f32) -> f32 {
    scale.floor().max(1.) / scale.max(0.1)
}

/// .ev-tab, with an independent close action and a shrinkable caption.
pub fn tab(
    theme: &Theme,
    selected: bool,
    hovered: bool,
    max: f32,
    content: Element,
    close: Element,
) -> Element {
    let mut e = strip(0., 0.)
        .max_w(max)
        .padding(0., 4., 0., 0.)
        .radius(8.)
        .child(content.flex_grow(1.).flex_shrink(1.).min_w(0.))
        .child(close.size(24., 24.).radius(6.));
    if selected {
        e = e.bg(theme.accent_soft).border(theme.accent_soft, 1.)
    } else if hovered {
        e = e.bg(theme.studio_card(false))
    }
    e
}

/// Match fitTabs(): reserve the overflow trigger only when needed.
pub fn visible_tabs(
    room: f32,
    count: usize,
    active: usize,
    minimum: f32,
    trigger: f32,
) -> Range<usize> {
    let room = if room < minimum * count as f32 {
        room - trigger
    } else {
        room
    };
    let n = ((room / minimum.max(1.)).floor() as usize)
        .max(1)
        .min(count);
    let first = active.saturating_sub(n / 2).min(count - n);
    first..first + n
}

/// .ev-pop, .ev-card. Includes the one-pixel inside border.
pub fn panel(theme: &Theme, padding: f32, scale: f32) -> Element {
    let mut glass = theme.glass_strong;
    // Until the backend gains backdrop blur, keep underlying text subdued.
    glass[3] = glass[3].max(249);
    Element::column()
        .p(padding + hairline(scale))
        .bg(glass)
        .radius(13.)
        .border(theme.glass_border, hairline(scale))
        .clip()
}

/// Place against the actual trigger after intrinsic layout. Prefer the nearer
/// edge and flip if only the other side can fit the complete panel.
pub fn popover_origin(anchor: SceneRect, size: (i32, i32), viewport: (i32, i32)) -> (i32, i32) {
    let (w, h) = size;
    let (vw, vh) = viewport;
    let below = anchor.bottom + 5;
    let above = anchor.top - 6 - h;
    let down = if below + h > vh - 8 {
        above < 8
    } else {
        above < 8 || anchor.top < vh / 2
    };
    (
        (anchor.right - w).clamp(8, (vw - 8 - w).max(8)),
        (if down { below } else { above }).clamp(8, (vh - 8 - h).max(8)),
    )
}

pub fn place_popover(node: &mut aurora_scene::Node, anchor: SceneRect, viewport: (i32, i32)) {
    let size = (node.bounds.width(), node.bounds.height());
    let (x, y) = popover_origin(anchor, size, viewport);
    node.bounds = SceneRect::xywh(x, y, size.0, size.1);
}

/// Standard `SNAPPY` mount/unmount `presence` driver for menus and popovers.
pub fn popover_presence(
    animator: &mut crate::anim::Animator,
    key: impl AsRef<str>,
    open: bool,
) -> Option<f32> {
    animator.presence(key, open, crate::anim::SpringConfig::SNAPPY)
}

/// Place a popover against `anchor` and apply Motion Spec v2 anchor-origin
/// expand/collapse motion (`scale 0.94 -> 1.0`, small travel from trigger edge,
/// critically-damped opacity). Under `reduce_motion`, keeps geometry fixed and
/// only modulates opacity.
pub fn place_animated_popover(
    node: &mut aurora_scene::Node,
    anchor: SceneRect,
    viewport: (i32, i32),
    progress: f32,
    reduce_motion: bool,
) {
    place_popover(node, anchor, viewport);
    let p = progress.clamp(0.0, 1.0);
    node.opacity *= p;
    if !reduce_motion && p < 0.999 {
        let hidden = 1.0 - p;
        let opens_down = node.bounds.top >= anchor.top;
        let dy = if opens_down { -6.0 } else { 6.0 } * hidden;
        let s = 0.94 + 0.06 * p;
        node.transform = Some(aurora_scene::NodeTransform {
            translate_x: 0.0,
            translate_y: dy,
            scale_x: s,
            scale_y: s,
            origin_x: 0.5,
            origin_y: if opens_down { 0.0 } else { 1.0 },
            ..Default::default()
        });
    }
}

/// Standard `SMOOTH` mount/unmount `presence` driver for modal dialogs.
pub fn dialog_presence(
    animator: &mut crate::anim::Animator,
    key: impl AsRef<str>,
    open: bool,
) -> Option<f32> {
    animator.presence(key, open, crate::anim::SpringConfig::SMOOTH)
}

/// Apply Motion Spec v2 enter/exit transform & opacity to a dialog container.
pub fn apply_dialog_motion(node: &mut aurora_scene::Node, progress: f32, reduce_motion: bool) {
    let p = progress.clamp(0.0, 1.0);
    node.opacity *= p;
    if !reduce_motion && p < 0.999 {
        let hidden = 1.0 - p;
        let s = 0.95 + 0.05 * p;
        node.transform = Some(aurora_scene::NodeTransform {
            translate_x: 0.0,
            translate_y: 10.0 * hidden,
            scale_x: s,
            scale_y: s,
            ..Default::default()
        });
    }
}

/// Shared keyboard dismissal and focus return, including submenu roots.
pub fn dismiss_menu<M: Copy>(
    current: &mut Option<M>,
    focus: &mut Option<M>,
    anchor: impl Fn(M) -> M,
) -> bool {
    if let Some(menu) = current.take() {
        *focus = Some(anchor(menu));
        true
    } else {
        false
    }
}

/// Walk named controls in paint order after layout, clipping scroll content
/// to every enclosing viewport. The callback can populate stateful leaves.
pub fn visit_controls(
    root: &mut aurora_scene::Node,
    viewport: (i32, i32),
    mut visit: impl FnMut(&mut aurora_scene::Node, SceneRect, SceneRect),
) {
    fn walk(
        node: &mut aurora_scene::Node,
        origin: (i32, i32),
        clip: SceneRect,
        visit: &mut impl FnMut(&mut aurora_scene::Node, SceneRect, SceneRect),
    ) {
        let local = node.bounds;
        let b = SceneRect::xywh(
            origin.0 + local.left,
            origin.1 + local.top,
            local.width(),
            local.height(),
        );
        let visible = SceneRect::new(
            clip.left.max(b.left),
            clip.top.max(b.top),
            clip.right.min(b.right),
            clip.bottom.min(b.bottom),
        );
        if visible.width() <= 0 || visible.height() <= 0 {
            return;
        }
        if node.name.is_some() {
            visit(node, b, visible);
        }
        let clip = if node.clip_children { visible } else { clip };
        for child in &mut node.children {
            walk(child, (b.left, b.top), clip, visit);
        }
    }
    walk(
        root,
        (0, 0),
        SceneRect::xywh(0, 0, viewport.0, viewport.1),
        &mut visit,
    );
}

/// .ev button:hover. Retarget the same track on early pointer reversal.
pub fn hover_fill(
    node: &mut aurora_scene::Node,
    animator: &mut crate::anim::Animator,
    theme: &Theme,
    hovered: bool,
) {
    let Some(name) = node.name.as_ref() else {
        return;
    };
    if !node.interactive || node.state.selected || node.transform.is_some() {
        return;
    }
    let Some(aurora_scene::Fill::Solid(base)) = node.fill else {
        return;
    };
    if base == theme.accent {
        return;
    }
    let k = animator.ease(
        name,
        if hovered { 1. } else { 0. },
        aurora_motion::FADE_FAST_SECS,
        crate::anim::CubicBezier::EASE_STANDARD,
    );
    if k <= 0. {
        return;
    }
    let hover = theme.studio_card(true);
    node.fill = Some(aurora_scene::Fill::Solid(aurora_motion::lerp_oklab(
        base, hover, k,
    )));
}

/// .ev-file and .ev-outline rows share margins, alignment and indentation.
pub fn navigation_row(control: Element, height: f32, indent: f32) -> Element {
    control
        .justify_content(Justify::FLEX_START)
        .gap(8.)
        .h(height)
        .margin(1., 0., 1., 0.)
        .padding(0., 10., 0., 8. + indent)
}

/// .ev-status button
pub fn pill(control: Element, height: f32, pad: f32, radius: f32) -> Element {
    control
        .independent_width()
        .radius(radius)
        .gap(5.)
        .h(height)
        .px(pad)
}

/// The trigger and all its nested pages share one dismissal target.
pub fn toggle_menu<M: Copy + Eq>(
    current: Option<M>,
    requested: M,
    anchor: impl Fn(M) -> M,
) -> Option<M> {
    (current.map(anchor) != Some(requested)).then_some(requested)
}

pub fn cycle_focus(index: usize, count: usize, backwards: bool) -> usize {
    if count == 0 {
        return 0;
    }
    (index % count + if backwards { count - 1 } else { 1 }) % count
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feedback_respects_disable_focus_motion_and_hover_reversal() {
        let mut theme = Theme::from(&aurora_common::settings::Settings::default());
        theme.reduce_motion = false;
        let button = |theme: &Theme, opts: ControlOpts| {
            control(theme, opts, ButtonVariant::Ghost, "Go", 34., 10.)
        };
        let opts = ControlOpts::named("test");
        let disabled = button(&theme, opts.clone().disabled(true).pressed(true));
        assert!(!disabled.interactive && disabled.transform.is_none());
        assert!(disabled.semantics.unwrap().disabled);
        let active = button(&theme, opts.clone().pressed(true).focused(true));
        assert!(active.state.focused && active.stroke.is_some());
        assert_eq!(active.transform.unwrap().scale_x, 0.97);
        let mut animator = crate::anim::Animator::new();
        let mut sample = |dt, hovered, reduced| {
            animator.begin_frame_with_dt(dt, reduced);
            let mut node =
                crate::flex::layout_to_scene(button(&theme, opts.clone()).w(60.), 60, 34, None)
                    .root;
            hover_fill(&mut node, &mut animator, &theme, hovered);
            animator.end_frame();
            let Some(aurora_scene::Fill::Solid(c)) = node.fill else {
                panic!()
            };
            c
        };
        assert_eq!(sample(0., false, false), [0; 4]);
        let mid = sample(0.04, true, false);
        assert!(mid[3] > 0 && mid[3] < theme.studio_card(true)[3]);
        assert!(sample(0.04, false, false)[3] < mid[3]);
        assert_eq!(sample(0., true, true), theme.studio_card(true));
        theme.reduce_motion = true;
        assert!(button(&theme, opts.pressed(true)).transform.is_none());
    }

    #[test]
    fn scroll_clips_action_bounds_and_omits_offscreen_rows() {
        let root = Element::column()
            .size(60., 30.)
            .clip()
            .scroll_offset(0, 10)
            .children((0..3).map(|i| Element::box_().name(i.to_string()).h(20.).flex_shrink(0.)));
        let mut root = crate::flex::layout_to_scene(root, 60, 30, None).root;
        let mut rows = Vec::new();
        visit_controls(&mut root, (60, 30), |_, b, visible| {
            rows.push((b.top, visible.height()))
        });
        assert_eq!(rows, vec![(-10, 10), (10, 20)]);
    }

    #[test]
    fn overflow_keeps_active_and_reserves_trigger_only_when_needed() {
        assert_eq!(visible_tabs(360., 3, 0, 120., 34.), 0..3);
        assert_eq!(visible_tabs(359., 3, 2, 120., 34.), 1..3);
        assert_eq!(visible_tabs(50., 8, 4, 120., 34.), 4..5);
        assert_eq!(visible_tabs(10., 0, 0, 120., 34.), 0..0);
    }
    #[test]
    fn menu_reanchors_flips_and_clamps() {
        assert_eq!(
            popover_origin(SceneRect::xywh(907, 686, 73, 24), (212, 110), (1182, 716)),
            (768, 570)
        );
        assert_eq!(
            popover_origin(SceneRect::xywh(0, 5, 34, 34), (212, 110), (560, 360)),
            (8, 44)
        );
        assert_eq!(
            popover_origin(SceneRect::xywh(540, 140, 20, 20), (212, 180), (560, 360)),
            (340, 165)
        );
    }
    #[test]
    fn nested_toggle_switch_and_focus_wrap() {
        let anchor = |page: u8| if page == 2 { 1 } else { page };
        assert_eq!(toggle_menu(Some(1), 2, anchor), Some(2));
        assert_eq!(toggle_menu(Some(2), 1, anchor), None);
        assert_eq!(toggle_menu(Some(2), 3, anchor), Some(3));
        assert_eq!(cycle_focus(0, 4, true), 3);
        assert_eq!(cycle_focus(3, 4, false), 0);
        assert_eq!(cycle_focus(0, 0, false), 0);
    }
}
