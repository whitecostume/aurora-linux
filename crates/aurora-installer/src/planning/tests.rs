use super::*;
use aurora_common::settings::Settings;
use aurora_ui::flex::layout_to_scene;

#[test]
fn a_small_disk_only_allows_the_full_layout() {
    let disk = |size| Disk {
        name: "vda".into(),
        path: "/dev/vda".into(),
        size,
        model: String::new(),
        removable: false,
        sequence: Some(1),
    };
    assert!(PartitionLayout::Full.available(&disk(1)));
    assert!(!PartitionLayout::Reserved.available(&disk(RESERVED_MINIMUM - 1)));
    assert!(PartitionLayout::Reserved.available(&disk(RESERVED_MINIMUM)));
}

#[test]
fn recovery_layout_at_reference_size_keeps_write_actions_out_of_the_failed_state() {
    let text = TextRenderer::new();
    let recovery_variants = [
        ("options-unavailable", restore::Page::Options(None)),
        ("repair-failed", restore::Page::RepairFailed),
        ("repair-done", restore::Page::Repaired),
    ];
    for appearance in 0..6 {
        let settings = Settings {
            dark: appearance != 4,
            accent: appearance % 4,
            reduce_motion: appearance == 5,
            reduce_transparency: appearance == 5,
            ..Settings::default()
        };
        let theme = Theme::from(&settings);
        for (_name, page) in &recovery_variants {
            let mut actions = Vec::new();
            let content =
                build_recovery_options(page, "/dev/nvme0n1", &theme, theme.accent, &mut actions);
            let root = Element::row()
                .size(1440.0, 900.0)
                .bg(theme.ink)
                .child(Element::box_().w(260.0).h_full().bg(theme.sidebar))
                .child(
                    Element::column()
                        .flex_1()
                        .h_full()
                        .padding(44.0, 40.0, 28.0, 40.0)
                        .child(content),
                );
            let out = layout_to_scene(root, 1440, 900, Some(&text));

            let expected_actions = 1 + usize::from(matches!(page, restore::Page::Repaired));
            assert_eq!(actions.len(), expected_actions);
            assert_eq!(actions[0].1, Action::Back);
            let back = out.rect(&actions[0].0).expect("back rect");
            assert_eq!(
                (back.left, back.top, back.width(), back.height()),
                (300, 832, 96, 40)
            );
            if let Some((next_name, next_action)) = actions.get(1) {
                assert_eq!(*next_action, Action::Reboot);
                let restart = out.rect(next_name).expect("restart rect");
                assert_eq!(
                    (restart.left, restart.top, restart.width(), restart.height()),
                    (1304, 832, 96, 40)
                );
            }
            let target = out.rect("recovery.target").expect("target rect");
            assert_eq!(target.top, 124);
            assert_eq!(target.height(), 72);
            let result = out.rect("recovery.result").expect("result rect");
            assert_eq!(result.top, 212);
            assert!(result.height() >= 85);
        }
    }
}
