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
