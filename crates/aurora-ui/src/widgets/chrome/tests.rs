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
            crate::flex::layout_to_scene(button(&theme, opts.clone()).w(60.), 60, 34, None).root;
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
