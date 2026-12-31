use super::*;

#[test]
fn dock_release_reverses_from_the_current_scale_and_settles() {
    // Mid-flight reversal preserves position & velocity without jumping.
    let mut tr = DockSpring::default();
    tr.set_target(true, false);
    let halfway = tr.step(0.035, false);
    assert!((0.0..1.0).contains(&halfway), "halfway={halfway}");
    tr.set_target(false, false);
    assert_eq!(tr.spring.position(), halfway);
    for _ in 0..80 {
        tr.step(0.016, false);
    }
    assert!(tr.is_settled());
    assert_eq!(tr.spring.position(), 0.0);

    // Full press -> release exhibits TACTILE (bounce=0.12) gentle overshoot.
    tr.spring.snap_to(1.0);
    tr.target = true;
    tr.set_target(false, false);
    let mut min_val = 1.0_f32;
    for _ in 0..100 {
        min_val = min_val.min(tr.step(0.008, false));
    }
    assert!(
        min_val < 0.0,
        "expected gentle TACTILE release overshoot, min={min_val}"
    );
    assert!(tr.is_settled());
    assert_eq!(tr.spring.position(), 0.0);

    // reduce_motion snaps immediately without animating.
    tr.set_target(true, true);
    assert!(tr.is_settled());
    assert_eq!(tr.spring.position(), 1.0);
    tr.set_target(false, true);
    assert!(tr.is_settled());
    assert_eq!(tr.spring.position(), 0.0);
}

#[test]
fn dock_scene_matches_prototype_pill_width_and_semantics() {
    let settings = aurora_common::settings::Settings::default();
    let theme = aurora_common::theme::Theme::from(&settings);
    let layout = chrome::dock_layout(5, true);
    let mut ids = IdGen(2);
    let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, METRICS.dock_w, layout.height));
    let mut orb = SceneNode::new(ids.next(), region_rect(layout.orb));
    orb.radius = 13.0;
    orb.fill = Some(orb_gradient());
    orb.semantics = Some(Semantics {
        role: "button".into(),
        label: "dock.launcher".into(),
        disabled: false,
    });
    root.children.push(orb);

    let snap = root.snapshot(&theme);
    let json: serde_json::Value = serde_json::from_str(&snap.layout_json().unwrap()).unwrap();
    let orb_json = json
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["semantics"]["label"] == "dock.launcher")
        .expect("dock.launcher in layout JSON");
    assert_eq!(
        orb_json["bounds"]["right"].as_i64().unwrap()
            - orb_json["bounds"]["left"].as_i64().unwrap(),
        44
    );
    assert_eq!(
        orb_json["bounds"]["bottom"].as_i64().unwrap()
            - orb_json["bounds"]["top"].as_i64().unwrap(),
        44
    );
}
