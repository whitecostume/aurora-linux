use super::*;

#[test]
fn launcher_scene_exports_semantics_and_isolates_tile_damage() {
    let settings = aurora_common::settings::Settings::default();
    let theme = aurora_common::theme::Theme::from(&settings);
    let layout =
        chrome::launch_layout_paged_widths(1440, 900, &[46, 46, 46, 46, 46], 4, 12, 12, 1.0);

    let build = |selected_tile: usize| {
        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, 1440, 900));
        let mut search = SceneNode::new(2, region_rect(layout.search));
        search.radius = 16.0;
        search.fill = Some(Fill::Solid(theme.glass_strong));
        search.semantics = Some(Semantics {
            role: "searchbox".into(),
            label: "launcher.search".into(),
            disabled: false,
        });
        root.children.push(search);
        for (i, &tile) in layout.tiles.iter().enumerate() {
            let mut n = SceneNode::new(10 + i as u64, region_rect(tile));
            n.radius = 16.0;
            if i == selected_tile {
                n.fill = Some(Fill::AccentSoft);
            }
            n.semantics = Some(Semantics {
                role: "button".into(),
                label: format!("launcher.tile.{i}"),
                disabled: false,
            });
            root.children.push(n);
        }
        root.snapshot(&theme)
    };

    let s0 = build(0);
    let s0_again = build(0);
    // Identical animation frames must emit zero damage so cached SkImage is reused.
    assert!(s0_again.damage_since(&s0).is_empty());

    let s1 = build(1);
    let dmg = s1.damage_since(&s0);
    assert_eq!(
        dmg.len(),
        2,
        "expected damage only for old and new selected tiles: {dmg:?}"
    );
    assert!(dmg.iter().all(|r| r.width() < 200 && r.height() == 100));

    let json: serde_json::Value = serde_json::from_str(&s0.layout_json().unwrap()).unwrap();
    let search = json
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["semantics"]["label"] == "launcher.search")
        .expect("launcher.search in exported JSON");
    assert_eq!(search["bounds"]["left"], 200);
    assert_eq!(search["bounds"]["top"], 140);
    assert_eq!(search["bounds"]["right"], 780);
    assert_eq!(search["bounds"]["bottom"], 194);
}
