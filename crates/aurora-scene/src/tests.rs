use super::*;
use aurora_common::settings::Settings;

#[test]
fn clipped_parent_preserves_child_origin_and_frontmost_hit() {
    let theme = Theme::from(&Settings::default());
    let mut root = Node::new(1, Rect::new(10, 20, 100, 100));
    root.interactive = true;
    let mut parent = Node::new(2, Rect::new(-10, 0, 30, 30));
    let mut child = Node::new(3, Rect::new(5, 5, 20, 50));
    child.interactive = true;
    parent.children.push(child);
    root.children.push(parent);
    let snapshot = root.snapshot(&theme);
    let layout: serde_json::Value = serde_json::from_str(&snapshot.layout_json().unwrap()).unwrap();
    assert_eq!(layout[2]["bounds"]["left"], 5);
    assert_eq!(layout[2]["visible"]["left"], 10);
    assert_eq!(snapshot.hit_test(9, 25), None);
    assert_eq!(snapshot.hit_test(10, 25), Some(3));
    assert_eq!(snapshot.hit_test(20, 25), Some(1));
    assert_eq!(snapshot.hit_test(10, 50), Some(1));
    root.children[0].children[0].semantics = Some(Semantics {
        role: "button".into(),
        label: "Test".into(),
        disabled: true,
    });
    let disabled = root.snapshot(&theme);
    assert_eq!(disabled.hit_test(10, 25), Some(1));
    assert!(disabled.damage_since(&snapshot).is_empty());
}

#[test]
fn edit_shares_clean_siblings_and_preserves_old_buffers() {
    let theme = Theme::from(&Settings::default());
    let mut root = Node::new(0, Rect::new(10, 10, 100, 100));
    root.children.push(Node::new(1, Rect::new(0, 0, 19, 19)));
    root.children.push(Node::new(2, Rect::new(20, 20, 40, 40)));
    let mut scene = Scene::new(root, theme);
    let old = scene.snapshot();
    scene.edit(&[1], |n| n.fill = Some(Fill::Accent)).unwrap();
    let new = scene.snapshot();
    assert!(Arc::ptr_eq(
        old.0.as_ref().unwrap().children[0].as_ref().unwrap(),
        new.0.as_ref().unwrap().children[0].as_ref().unwrap()
    ));
    assert_eq!(new.damage_since(&old), [Rect::new(30, 30, 50, 50)]);
    assert!(scene.edit(&[9], |_| panic!()).is_err());
    scene
        .edit(&[1], |n| n.bounds = Rect::new(120, 120, 150, 150))
        .unwrap();
    assert_eq!(
        scene.snapshot().damage_since(&new),
        [Rect::new(30, 30, 50, 50)]
    );
}

#[test]
fn moved_and_removed_nodes_damage_both_extents() {
    let theme = Theme::from(&Settings::default());
    let mut root = Node::new(1, Rect::new(0, 0, 10, 10));
    root.fill = Some(Fill::Surface);
    let a = root.snapshot(&theme);
    root.bounds = Rect::new(5, 5, 15, 15);
    let b = root.snapshot(&theme);
    assert_eq!(b.damage_since(&a), [Rect::new(0, 0, 15, 15)]);
    root.bounds = Rect::new(20, 5, 30, 15);
    assert_eq!(root.snapshot(&theme).damage_since(&b).len(), 2);
    root.fill = None;
    assert_eq!(
        root.snapshot(&theme).damage_since(&b),
        [Rect::new(5, 5, 15, 15)]
    );
}

#[test]
fn gradient_stroke_image_and_opacity_edits_emit_exact_damage() {
    let theme = Theme::from(&Settings::default());
    let icon: Arc<[u8]> = Arc::from(vec![255u8; 16]);
    let mut root = Node::new(0, Rect::xywh(0, 0, 200, 200));
    let mut card = Node::new(1, Rect::xywh(10, 20, 80, 40));
    card.radius = 12.0;
    card.fill = Some(Fill::LinearGradient {
        angle_deg: 135.0,
        stops: vec![
            GradientStop::new(0.0, [0x40, 0x6E, 0xFF, 255]),
            GradientStop::new(1.0, [0x8B, 0x5C, 0xF6, 255]),
        ],
    });
    card.stroke = Some(Stroke::new([255, 255, 255, 32], 1.0));
    card.image = Some(Image::AlphaMask {
        width: 4,
        height: 4,
        alpha: Arc::clone(&icon),
        tint: [255, 255, 255, 255],
    });
    root.children.push(card);
    let mut scene = Scene::new(root, theme);
    let s0 = scene.snapshot();
    // Sharing the exact same Arc mask produces zero damage.
    scene
        .edit(&[0], |n| {
            n.image = Some(Image::AlphaMask {
                width: 4,
                height: 4,
                alpha: Arc::clone(&icon),
                tint: [255, 255, 255, 255],
            });
        })
        .unwrap();
    assert!(scene.snapshot().damage_since(&s0).is_empty());

    // Changing stroke color damages only the card.
    scene
        .edit(&[0], |n| {
            n.stroke = Some(Stroke::new([34, 197, 138, 255], 2.0))
        })
        .unwrap();
    let s1 = scene.snapshot();
    assert_eq!(s1.damage_since(&s0), [Rect::xywh(10, 20, 80, 40)]);

    // Changing opacity damages the subtree bounds.
    scene.edit(&[0], |n| n.opacity = 0.5).unwrap();
    assert_eq!(
        scene.snapshot().damage_since(&s1),
        [Rect::xywh(10, 20, 80, 40)]
    );
}

#[test]
fn occluded_damage_is_culled_by_unchanged_opaque_frontmost_nodes() {
    let theme = Theme::from(&Settings::default());
    let mut root = Node::new(0, Rect::xywh(0, 0, 200, 200));
    root.fill = Some(Fill::Surface);
    let mut back = Node::new(1, Rect::xywh(20, 20, 60, 60));
    back.fill = Some(Fill::Solid([10, 20, 30, 255]));
    let mut cover = Node::new(2, Rect::xywh(10, 10, 100, 100));
    cover.fill = Some(Fill::Solid([40, 50, 60, 255]));
    root.children = vec![back, cover];
    let mut scene = Scene::new(root, theme);
    let s0 = scene.snapshot();

    // Editing the completely covered back node produces zero visible damage.
    scene
        .edit(&[0], |n| n.fill = Some(Fill::Solid([200, 10, 10, 255])))
        .unwrap();
    let s1 = scene.snapshot();
    assert!(s1.damage_since(&s0).is_empty());

    // Extending the back node outside the cover damages only the exposed strip.
    scene
        .edit(&[0], |n| n.bounds = Rect::xywh(20, 20, 120, 60))
        .unwrap();
    let s2 = scene.snapshot();
    assert_eq!(s2.damage_since(&s1), [Rect::new(110, 20, 140, 80)]);
}

#[test]
fn hit_info_exports_name_cursor_and_state_and_disables_pointer_when_disabled() {
    let theme = Theme::from(&Settings::default());
    let mut root = Node::new(0, Rect::xywh(0, 0, 200, 100));
    let btn = Node::new(1, Rect::xywh(10, 10, 80, 30))
        .with_name("action.open")
        .with_interactive(true)
        .with_semantics(Semantics::new("button", "Open"))
        .with_state(NodeState {
            focused: true,
            ..NodeState::default()
        });
    let input = Node::new(2, Rect::xywh(100, 10, 80, 30))
        .with_name("input.path")
        .with_interactive(true)
        .with_cursor(CursorHint::Text);
    let disabled_btn = Node::new(3, Rect::xywh(10, 50, 80, 30))
        .with_interactive(true)
        .with_cursor(CursorHint::Pointer)
        .with_semantics(Semantics::new("button", "Disabled").disabled(true));
    root.children = vec![btn, input, disabled_btn];
    let snap = root.snapshot(&theme);

    let info = snap.hit_info(20, 20).unwrap();
    assert_eq!(info.id, 1);
    assert_eq!(info.name.as_deref(), Some("action.open"));
    assert_eq!(info.cursor, CursorHint::Pointer);
    assert!(info.state.focused);
    assert_eq!(snap.cursor_at(110, 20), CursorHint::Text);
    assert_eq!(snap.cursor_at(20, 60), CursorHint::Default);
    assert_eq!(
        snap.find_by_name("input.path"),
        Some(Rect::xywh(100, 10, 80, 30))
    );
    let json: serde_json::Value = serde_json::from_str(&snap.layout_json().unwrap()).unwrap();
    assert_eq!(json[1]["name"], "action.open");
    assert_eq!(json[1]["cursor"], "pointer");
    assert_eq!(json[1]["state"]["focused"], true);
}

#[test]
fn transformed_nodes_emit_screen_space_damage_and_inverse_hit_test() {
    let theme = Theme::from(&Settings::default());
    let mut root = Node::new(0, Rect::xywh(0, 0, 200, 100));
    let mut btn = Node::new(1, Rect::xywh(10, 10, 40, 20))
        .with_name("slide.btn")
        .with_interactive(true)
        .with_transform(NodeTransform::translate(50.0, 20.0));
    btn.fill = Some(Fill::Solid([255, 0, 0, 255]));
    root.children = vec![btn];
    let snap1 = root.snapshot(&theme);

    // Button visually sits at (60..100, 30..50); old position (15, 15) must miss.
    assert_eq!(snap1.hit_test(15, 15), None);
    assert_eq!(snap1.hit_test(75, 40), Some(1));

    // Moving transform from +50 to +80 must damage both old and new screen AABBs.
    root.children[0].transform = Some(NodeTransform::translate(80.0, 20.0));
    let snap2 = root.snapshot(&theme);
    let damage = snap2.damage_since(&snap1);
    assert!(!damage.is_empty());
    assert!(damage.iter().any(|r| r.contains(75, 40)));
    assert!(damage.iter().any(|r| r.contains(105, 40)));
    assert_eq!(snap2.hit_test(75, 40), None);
    assert_eq!(snap2.hit_test(105, 40), Some(1));

    // Scaled around center (30, 20): 2x scale covers (10-20..50+20) = (-10..70),
    // so (55, 20) hits when scaled 2x but misses at 1x.
    root.children[0].transform = Some(NodeTransform::scale(2.0));
    let snap3 = root.snapshot(&theme);
    assert_eq!(snap3.hit_test(55, 20), Some(1));
}
