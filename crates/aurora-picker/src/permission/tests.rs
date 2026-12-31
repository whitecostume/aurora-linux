use super::*;
#[test]
fn permission_geometry_matches_studio_at_all_scales() {
    let text = TextRenderer::new();
    for scale in [1., 1.25, 1.5, 2.] {
        for mode in [
            ConfirmMode::Screenshot,
            ConfirmMode::Network,
            ConfirmMode::Camera,
        ] {
            let output = layout(
                &text,
                Theme::from(&Settings::default()),
                &Buttons::default(),
                &"a".repeat(200),
                mode,
                scale,
            );
            let actions = mode.permission_actions().unwrap();
            for i in 0..actions.len() {
                let r = output.rect(name(mode, i)).unwrap();
                assert_eq!(
                    (r.left, r.top, r.width(), r.height()),
                    (328 - 104 * (actions.len() - 1 - i) as i32, 142, 96, 32)
                );
            }
            if mode == ConfirmMode::Screenshot {
                assert_eq!(actions, [11, 0, 10]);
                assert!(output.rect("always").is_some());
            }
        }
    }
}
