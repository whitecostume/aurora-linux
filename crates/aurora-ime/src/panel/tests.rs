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
