//! Built-in Apple-inspired widget micro-interactions (UF34 / Motion Spec v2).
//!
//! [`apply_widget_motion`] runs automatically inside `AppRunner::present` after
//! `AuroraApp::build` and before `Animator::end_frame`, so every first-party
//! app built with `aurora_ui::widgets` automatically inherits:
//! - Tactile button press spring (`0.97 -> 1.0`, `SpringConfig::TACTILE`)
//! - Switch thumb spring glide + Oklab track colour transition
//! - Slider thumb drag enlargement (`1.0 -> 1.18`, `SpringConfig::TACTILE`)
//! - Matched-geometry `SpringRect` sliding selection capsules for sidebar nav
//!   rails and segmented tab controls (`SpringConfig::SNAPPY`)
//! - Smooth focus-ring fade (`FADE_FAST`)
//! - Full `reduce_motion` degradation and zero idle redraws once settled.

use aurora_common::theme::Theme;
use aurora_motion::{CubicBezier, FADE_FAST_SECS, RectSample, SpringConfig};
use aurora_scene::{Fill, Node, NodeTransform, Rect as SceneRect, Stroke};

use crate::anim::Animator;

/// Pressed button spring target per Aurora Motion Spec v2 §4.3.
pub const BUTTON_PRESS_SCALE: f32 = 0.97;
/// Active slider thumb enlargement during pointer drag.
pub const SLIDER_THUMB_DRAG_SCALE: f32 = 1.18;

/// Tracks a discrete view key (active page, directory, step, month, route) so
/// first-party apps trigger smooth transitions on navigation without playing a
/// spurious animation on initial launch.
#[derive(Clone, Debug)]
pub struct ViewTransition<K> {
    current: Option<K>,
    generation: u64,
    direction: i8,
}

impl<K> Default for ViewTransition<K> {
    fn default() -> Self {
        Self {
            current: None,
            generation: 0,
            direction: 0,
        }
    }
}

impl<K: PartialEq> ViewTransition<K> {
    /// Update the tracked key with an explicit directional hint (`-1`, `0`, `+1`).
    /// Returns `(generation, direction)`; `generation == 0` on the initial view.
    pub fn observe(&mut self, key: K, direction: i8) -> (u64, i8) {
        match &self.current {
            None => {
                self.current = Some(key);
                (0, 0)
            }
            Some(prev) if prev == &key => (self.generation, self.direction),
            Some(_) => {
                self.current = Some(key);
                self.generation = self.generation.wrapping_add(1).max(1);
                self.direction = direction;
                (self.generation, self.direction)
            }
        }
    }
}

impl<K: Ord> ViewTransition<K> {
    /// Like [`Self::observe`], deriving direction automatically from `Ord`
    /// (`+1` when advancing, `-1` when going backward).
    pub fn observe_ord(&mut self, key: K) -> (u64, i8) {
        let dir = match &self.current {
            Some(prev) if &key > prev => 1,
            Some(prev) if &key < prev => -1,
            _ => 0,
        };
        self.observe(key, dir)
    }
}

/// Locate a descendant `Node` by semantic `name` (depth-first).
pub fn find_node_mut<'a>(root: &'a mut Node, name: &str) -> Option<&'a mut Node> {
    if root.name.as_deref() == Some(name) {
        return Some(root);
    }
    for child in &mut root.children {
        if let Some(found) = find_node_mut(child, name) {
            return Some(found);
        }
    }
    None
}

/// Apply a subtle in-place cross-fade ONLY over `content_rect` using a
/// surface-coloured veil (`0.45 -> 0.0` over `FADE_FAST` 120 ms) with zero
/// spatial displacement (`dx = 0, dy = 0`). Keeps the window background,
/// sidebar, toolbars and tab strips completely stationary and opaque.
pub fn apply_content_crossfade(
    root: &mut Node,
    animator: &mut Animator,
    key_prefix: &str,
    generation: u64,
    content_rect: SceneRect,
    surface_bg: [u8; 4],
) {
    if generation == 0 || content_rect.width() <= 0 || content_rect.height() <= 0 {
        return;
    }
    let veil_k = animator.ease_from(
        format!("{key_prefix}.veil.{generation}"),
        0.45,
        0.0,
        FADE_FAST_SECS,
        CubicBezier::EASE_OUT,
    );
    if veil_k <= 0.004 {
        return;
    }
    let id = max_node_id(root).saturating_add(1);
    let mut veil = Node::new(id, content_rect);
    let a = ((surface_bg[3] as f32) * veil_k.clamp(0.0, 1.0)).round() as u8;
    veil.fill = Some(Fill::Solid([
        surface_bg[0],
        surface_bg[1],
        surface_bg[2],
        a,
    ]));
    root.children.push(veil);
}

/// Apply a `FADE` + spring slide entrance to a non-root sub-node (such as a
/// calendar month grid or sidebar panel) keyed by `generation`.
/// When `generation == 0` (initial launch), this is a no-op with zero wakeups.
pub fn apply_view_transition(
    node: &mut Node,
    animator: &mut Animator,
    key_prefix: &str,
    generation: u64,
    from_dx: f32,
    from_dy: f32,
    config: SpringConfig,
) {
    if generation == 0 {
        return;
    }
    let geo = animator.spring_from(format!("{key_prefix}.geo.{generation}"), 0.0, 1.0, config);
    let op = animator.ease_from(
        format!("{key_prefix}.op.{generation}"),
        0.55,
        1.0,
        FADE_FAST_SECS,
        CubicBezier::EASE_OUT,
    );
    let dx = from_dx * (1.0 - geo);
    let dy = from_dy * (1.0 - geo);
    if dx.abs() > 0.1 || dy.abs() > 0.1 {
        let base = node.transform.unwrap_or_default();
        node.transform = Some(NodeTransform {
            translate_x: base.translate_x + dx,
            translate_y: base.translate_y + dy,
            ..base
        });
    }
    if op < 0.999 {
        node.opacity *= op.clamp(0.0, 1.0);
    }
}

/// Apply an anchor-scaled spring reveal (e.g. find bar, modal dialog, popover)
/// using `SpringConfig::SNAPPY` and `FADE_FAST` opacity.
pub fn apply_panel_reveal(
    node: &mut Node,
    animator: &mut Animator,
    key: &str,
    from_dx: f32,
    from_dy: f32,
    from_scale: f32,
) {
    let geo = animator.spring_from(format!("{key}.geo"), 0.0, 1.0, SpringConfig::SNAPPY);
    let op = animator.ease_from(
        format!("{key}.op"),
        0.0,
        1.0,
        FADE_FAST_SECS,
        CubicBezier::EASE_OUT,
    );
    let dx = from_dx * (1.0 - geo);
    let dy = from_dy * (1.0 - geo);
    let scale = from_scale + (1.0 - from_scale) * geo;
    if dx.abs() > 0.1 || dy.abs() > 0.1 || (scale - 1.0).abs() > 0.001 {
        let base = node.transform.unwrap_or_default();
        node.transform = Some(NodeTransform {
            translate_x: base.translate_x + dx,
            translate_y: base.translate_y + dy,
            scale_x: base.scale_x * scale,
            scale_y: base.scale_y * scale,
            ..base
        });
    }
    if op < 0.999 {
        node.opacity *= op.clamp(0.0, 1.0);
    }
}

/// Apply a subtle `TACTILE` hover micro-lift (`-2.5 px` Y, `1.012×` scale) to a
/// card node (e.g. `aurora-store` app cards).
pub fn apply_card_hover_lift(node: &mut Node, animator: &mut Animator, key: &str, hovered: bool) {
    let k = animator.spring(key, if hovered { 1.0 } else { 0.0 }, SpringConfig::TACTILE);
    if k.abs() > 0.002 {
        let base = node.transform.unwrap_or_default();
        let s = 1.0 + 0.012 * k;
        node.transform = Some(NodeTransform {
            translate_y: base.translate_y - 2.5 * k,
            scale_x: base.scale_x * s,
            scale_y: base.scale_y * s,
            ..base
        });
    }
}

/// Smoothly slide a matched-geometry selection capsule (`SNAPPY` `SpringRect`)
/// toward `target` and return the animated rectangle and whether it is in flight.
pub fn sample_sliding_capsule(
    animator: &mut Animator,
    key: &str,
    target: RectSample,
) -> (RectSample, bool) {
    let sample = animator.rect(key, target, SpringConfig::SNAPPY);
    let moving = (sample.x - target.x).abs() > 0.5
        || (sample.y - target.y).abs() > 0.5
        || (sample.width - target.width).abs() > 0.5
        || (sample.height - target.height).abs() > 0.5;
    (sample, moving)
}

/// Walk a compiled scene tree and attach built-in micro-interactions to shared
/// Studio widgets using `animator`. Safe to call on every frame; first-frame
/// samples snap immediately so static layouts never animate spuriously or
/// request idle frames.
pub fn apply_widget_motion(
    root: &mut Node,
    animator: &mut Animator,
    theme: &Theme,
    pressed_control: Option<&str>,
) {
    let mut next_synthetic_id = max_node_id(root).saturating_add(1);
    walk_node(
        root,
        animator,
        theme,
        pressed_control,
        &mut next_synthetic_id,
    );
}

fn max_node_id(node: &Node) -> u64 {
    let mut max = node.id;
    for child in &node.children {
        max = max.max(max_node_id(child));
    }
    max
}

fn walk_node(
    node: &mut Node,
    animator: &mut Animator,
    theme: &Theme,
    pressed_control: Option<&str>,
    next_id: &mut u64,
) {
    // 1. Sliding selection capsule for sibling `role == "tab"` controls
    //    (covers both `segmented_control` and `sidebar_nav` rails).
    apply_tab_capsule(node, animator, next_id);

    // 2. Per-control micro-interactions keyed by semantic control name.
    if let Some(name) = node.name.clone() {
        let role = node.semantics.as_ref().map(|s| s.role.as_str());
        let disabled = node.semantics.as_ref().is_some_and(|s| s.disabled);
        let is_pressed = !disabled && pressed_control == Some(name.as_str());

        match role {
            Some("button") if node.interactive && !disabled => {
                // Button press elastic scale (0.97 -> 1.0, TACTILE).
                if node.transform.is_none() {
                    let s = animator.spring(
                        format!("__ui.btn.scale.{name}"),
                        if is_pressed { BUTTON_PRESS_SCALE } else { 1.0 },
                        SpringConfig::TACTILE,
                    );
                    if (s - 1.0).abs() > 0.0005 {
                        node.transform = Some(NodeTransform::scale(s));
                    }
                }
                // Oklab colour smoothing on solid button fills.
                if let Some(Fill::Solid(rgba)) = node.fill {
                    let animated =
                        animator.color(format!("__ui.btn.bg.{name}"), rgba, SpringConfig::SNAPPY);
                    node.fill = Some(Fill::Solid(animated));
                }
            }
            Some("switch") if node.interactive && !disabled => {
                if let Some(Fill::Solid(rgba)) = node.fill {
                    let animated =
                        animator.color(format!("__ui.sw.bg.{name}"), rgba, SpringConfig::SNAPPY);
                    node.fill = Some(Fill::Solid(animated));
                }
                if let Some(thumb) = node.children.first_mut() {
                    let target_left = thumb.bounds.left as f32;
                    let animated_left = animator.spring(
                        format!("__ui.sw.thumb.{name}"),
                        target_left,
                        SpringConfig::TACTILE,
                    );
                    let x = animated_left.round() as i32;
                    let w = thumb.bounds.width();
                    let h = thumb.bounds.height();
                    thumb.bounds = SceneRect::xywh(x, thumb.bounds.top, w, h);
                }
            }
            Some("slider") if node.interactive && !disabled => {
                let s = animator.spring(
                    format!("__ui.sld.thumb.{name}"),
                    if is_pressed {
                        SLIDER_THUMB_DRAG_SCALE
                    } else {
                        1.0
                    },
                    SpringConfig::TACTILE,
                );
                if (s - 1.0).abs() > 0.0005 {
                    // `widgets::slider` puts the overlay row as child[1] and
                    // the circular thumb as its last child.
                    if let Some(thumb) = node
                        .children
                        .get_mut(1)
                        .and_then(|overlay| overlay.children.last_mut())
                    {
                        let base = thumb.transform.unwrap_or_default();
                        thumb.transform = Some(NodeTransform {
                            scale_x: base.scale_x * s,
                            scale_y: base.scale_y * s,
                            ..base
                        });
                    }
                }
            }
            _ => {}
        }

        // Smooth focus-ring fade (`FADE_FAST`) for all interactive controls.
        if node.interactive && !disabled {
            let focus_k = animator.ease(
                format!("__ui.focus.{name}"),
                if node.state.focused { 1.0 } else { 0.0 },
                FADE_FAST_SECS,
                CubicBezier::EASE_OUT,
            );
            if node.state.focused && focus_k < 0.999 {
                if let Some(mut stroke) = node.stroke
                    && stroke.color == theme.focus
                {
                    stroke.color[3] = (stroke.color[3] as f32 * focus_k).round() as u8;
                    node.stroke = Some(stroke);
                }
            } else if !node.state.focused && focus_k > 0.005 && node.stroke.is_none() {
                let mut c = theme.focus;
                c[3] = (c[3] as f32 * focus_k).round() as u8;
                node.stroke = Some(Stroke::new(c, 1.5));
            }
        }
    }

    for child in &mut node.children {
        walk_node(child, animator, theme, pressed_control, next_id);
    }
}

fn apply_tab_capsule(node: &mut Node, animator: &mut Animator, next_id: &mut u64) {
    let mut tab_count = 0usize;
    let mut first_tab_name: Option<String> = None;
    let mut selected_idx: Option<usize> = None;

    for (idx, child) in node.children.iter().enumerate() {
        let is_tab = child.semantics.as_ref().is_some_and(|s| s.role == "tab");
        if is_tab && let Some(name) = child.name.as_ref() {
            tab_count += 1;
            if first_tab_name.is_none() {
                first_tab_name = Some(name.clone());
            }
            if child.state.selected {
                selected_idx = Some(idx);
            }
        }
    }

    if tab_count < 2 {
        return;
    }
    let (Some(first_name), Some(sel_idx)) = (first_tab_name, selected_idx) else {
        return;
    };
    let sel_fill = match node.children[sel_idx].fill {
        Some(Fill::Solid(rgba)) if rgba[3] > 0 => rgba,
        _ => return,
    };
    let sel_bounds = node.children[sel_idx].bounds;
    let target = RectSample::new(
        sel_bounds.left as f32,
        sel_bounds.top as f32,
        sel_bounds.width() as f32,
        sel_bounds.height() as f32,
        node.children[sel_idx].radius,
    );
    let sample = animator.rect(
        format!("__ui.capsule.{first_name}"),
        target,
        SpringConfig::SNAPPY,
    );
    let moving = (sample.x - target.x).abs() > 0.5
        || (sample.y - target.y).abs() > 0.5
        || (sample.width - target.width).abs() > 0.5
        || (sample.height - target.height).abs() > 0.5;
    if !moving {
        return;
    }

    // While gliding between tabs, draw one continuous capsule behind the labels
    // and clear the static fill on the destination tab so there is no double box.
    node.children[sel_idx].fill = None;
    let mut capsule = Node::new(
        *next_id,
        SceneRect::xywh(
            sample.x.round() as i32,
            sample.y.round() as i32,
            sample.width.round().max(1.0) as i32,
            sample.height.round().max(1.0) as i32,
        ),
    );
    *next_id = next_id.saturating_add(1);
    capsule.fill = Some(Fill::Solid(sel_fill));
    capsule.radius = sample.radius;
    node.children.insert(0, capsule);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        flex::{Element, layout_to_scene},
        widgets::{
            ButtonVariant, ControlOpts, button, chrome, segmented_control, sidebar_nav,
            sidebar_nav_item, slider, switch,
        },
    };
    use aurora_common::settings::Settings;

    fn find_named<'a>(node: &'a Node, name: &str) -> Option<&'a Node> {
        if node.name.as_deref() == Some(name) {
            return Some(node);
        }
        node.children.iter().find_map(|c| find_named(c, name))
    }

    #[test]
    fn button_press_scales_to_097_and_returns_idle() {
        let theme = Theme::from(&Settings::default());
        let mut anim = Animator::new();
        let build = || {
            layout_to_scene(
                button(
                    &theme,
                    "Save",
                    ButtonVariant::Primary,
                    1.0,
                    ControlOpts::named("btn.save"),
                ),
                200,
                60,
                None,
            )
            .root
        };

        // Frame 1: idle snap, zero redraw demand.
        anim.begin_frame_with_dt(0.0, false);
        let mut r = build();
        apply_widget_motion(&mut r, &mut anim, &theme, None);
        anim.end_frame();
        assert!(!anim.animating());
        assert!(find_named(&r, "btn.save").unwrap().transform.is_none());

        // Press -> scales toward 0.97.
        for _ in 0..10 {
            anim.begin_frame_with_dt(0.016, false);
            r = build();
            apply_widget_motion(&mut r, &mut anim, &theme, Some("btn.save"));
            anim.end_frame();
        }
        let s = find_named(&r, "btn.save")
            .unwrap()
            .transform
            .expect("press scale")
            .scale_x;
        assert!(s < 0.985 && s > 0.96, "scale={s}");

        // Release -> springs back to 1.0 and stops animating.
        for _ in 0..120 {
            anim.begin_frame_with_dt(0.016, false);
            r = build();
            apply_widget_motion(&mut r, &mut anim, &theme, None);
            anim.end_frame();
        }
        assert!(!anim.animating());
        assert!(find_named(&r, "btn.save").unwrap().transform.is_none());
    }

    #[test]
    fn switch_slides_thumb_and_blends_track_in_oklab() {
        let theme = Theme::from(&Settings::default());
        let mut anim = Animator::new();
        let build = |checked| {
            layout_to_scene(
                switch(&theme, checked, "Wi-Fi", 1.0, ControlOpts::named("sw.wifi")),
                60,
                32,
                None,
            )
            .root
        };

        anim.begin_frame_with_dt(0.0, false);
        let mut r = build(false);
        apply_widget_motion(&mut r, &mut anim, &theme, None);
        anim.end_frame();
        let start_x = find_named(&r, "sw.wifi").unwrap().children[0].bounds.left;
        assert!(!anim.animating());

        anim.begin_frame_with_dt(0.03, false);
        r = build(true);
        apply_widget_motion(&mut r, &mut anim, &theme, None);
        anim.end_frame();
        let sw = find_named(&r, "sw.wifi").unwrap();
        let mid_x = sw.children[0].bounds.left;
        assert!(
            mid_x > start_x,
            "thumb must slide right: {start_x} -> {mid_x}"
        );
        assert!(anim.animating());

        for _ in 0..120 {
            anim.begin_frame_with_dt(0.016, false);
            r = build(true);
            apply_widget_motion(&mut r, &mut anim, &theme, None);
            anim.end_frame();
        }
        assert!(!anim.animating());
    }

    #[test]
    fn slider_thumb_enlarges_on_drag_and_returns_idle() {
        let theme = Theme::from(&Settings::default());
        let mut anim = Animator::new();
        let build = || {
            layout_to_scene(
                slider(&theme, 0.5, "Volume", 1.0, ControlOpts::named("sld.vol")),
                220,
                40,
                None,
            )
            .root
        };

        anim.begin_frame_with_dt(0.0, false);
        let mut r = build();
        apply_widget_motion(&mut r, &mut anim, &theme, None);
        anim.end_frame();
        assert!(!anim.animating());

        for _ in 0..8 {
            anim.begin_frame_with_dt(0.016, false);
            r = build();
            apply_widget_motion(&mut r, &mut anim, &theme, Some("sld.vol"));
            anim.end_frame();
        }
        let thumb = find_named(&r, "sld.vol").unwrap().children[1]
            .children
            .last()
            .unwrap();
        assert!(thumb.transform.unwrap().scale_x > 1.08);

        for _ in 0..120 {
            anim.begin_frame_with_dt(0.016, false);
            r = build();
            apply_widget_motion(&mut r, &mut anim, &theme, None);
            anim.end_frame();
        }
        assert!(!anim.animating());
    }

    #[test]
    fn segmented_tabs_and_sidebar_nav_slide_matched_geometry_capsule() {
        let theme = Theme::from(&Settings::default());
        let mut anim = Animator::new();
        let build = |sel| {
            let ui = Element::row()
                .size(480.0, 220.0)
                .child(sidebar_nav(
                    &theme,
                    180.0,
                    None,
                    [
                        sidebar_nav_item(
                            &theme,
                            "Appearance",
                            None,
                            None,
                            1.0,
                            ControlOpts::named("nav.app").selected(sel == 0),
                        ),
                        sidebar_nav_item(
                            &theme,
                            "About",
                            None,
                            None,
                            1.0,
                            ControlOpts::named("nav.about").selected(sel == 1),
                        ),
                    ],
                    None,
                    1.0,
                ))
                .child(segmented_control(
                    &theme,
                    &[("tab.a", "Quick"), ("tab.b", "Notify")],
                    sel,
                    None,
                    1.0,
                ));
            layout_to_scene(ui, 480, 220, None).root
        };

        anim.begin_frame_with_dt(0.0, false);
        let mut r = build(0);
        apply_widget_motion(&mut r, &mut anim, &theme, None);
        anim.end_frame();
        assert!(!anim.animating());

        // Switch selection -> sliding capsules inserted during flight.
        anim.begin_frame_with_dt(0.03, false);
        r = build(1);
        apply_widget_motion(&mut r, &mut anim, &theme, None);
        anim.end_frame();
        assert!(anim.animating());
        let seg = &r.children[1];
        assert_eq!(
            seg.children.len(),
            3,
            "sliding capsule inserted behind 2 tabs"
        );

        for _ in 0..140 {
            anim.begin_frame_with_dt(0.016, false);
            r = build(1);
            apply_widget_motion(&mut r, &mut anim, &theme, None);
            anim.end_frame();
        }
        assert!(!anim.animating());
        assert_eq!(
            r.children[1].children.len(),
            2,
            "settled removes synthetic capsule"
        );
    }

    #[test]
    fn focus_ring_popover_and_dialog_presence_honor_reduce_motion() {
        let theme = Theme::from(&Settings::default());
        let mut anim = Animator::new();
        let build = |focused| {
            layout_to_scene(
                button(
                    &theme,
                    "Go",
                    ButtonVariant::Secondary,
                    1.0,
                    ControlOpts::named("btn.go").focused(focused),
                ),
                140,
                48,
                None,
            )
            .root
        };

        anim.begin_frame_with_dt(0.0, false);
        let mut r = build(false);
        apply_widget_motion(&mut r, &mut anim, &theme, None);
        anim.end_frame();

        anim.begin_frame_with_dt(0.03, false);
        r = build(true);
        apply_widget_motion(&mut r, &mut anim, &theme, None);
        anim.end_frame();
        let a = find_named(&r, "btn.go").unwrap().stroke.unwrap().color[3];
        assert!(
            a > 0 && a < theme.focus[3],
            "focus ring fades in smoothly: {a}"
        );

        // Popover & dialog anchor presence helpers.
        anim.begin_frame_with_dt(0.016, false);
        let p = chrome::popover_presence(&mut anim, "menu.file", true).unwrap();
        let d = chrome::dialog_presence(&mut anim, "dlg.confirm", true).unwrap();
        anim.end_frame();
        assert!(p > 0.0 && p < 1.0 && d > 0.0 && d < 1.0);

        let mut pop_node = Node::new(1, SceneRect::xywh(0, 0, 180, 90));
        chrome::place_animated_popover(
            &mut pop_node,
            SceneRect::xywh(100, 40, 80, 32),
            (800, 600),
            p,
            false,
        );
        assert!(pop_node.opacity > 0.0 && pop_node.opacity < 1.0);
        assert!(pop_node.transform.is_some());

        // Under reduce_motion, popover/dialog snap geometry with zero transform.
        let mut pop_reduced = Node::new(2, SceneRect::xywh(0, 0, 180, 90));
        chrome::place_animated_popover(
            &mut pop_reduced,
            SceneRect::xywh(100, 40, 80, 32),
            (800, 600),
            0.5,
            true,
        );
        assert!(pop_reduced.transform.is_none());
    }
}
