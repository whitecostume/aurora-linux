use super::*;

#[test]
fn context_menu_scales_uniformly_with_text_size_for_files_and_trash() {
    let theme = Theme::from(&Settings::default());
    let text = TextRenderer::new();
    for (text_size, expected_w, expected_row_h) in [
        (TextSize::Normal, 226, 30),
        (TextSize::Large, 283, 38),
        (TextSize::Larger, 339, 45),
    ] {
        for menu in [
            ContextMenu::new(100.0, 100.0, Some(0), false),
            ContextMenu::trash(100.0, 100.0, Some(0)),
        ] {
            let mut ids = IdGen::new(100);
            let (node, regions) =
                build_context_menu(&menu, theme, text_size, None, 1200, 800, &text, &mut ids);
            assert_eq!(node.bounds.width(), expected_w, "size={text_size:?}");
            assert_eq!(regions.len(), menu.items.len());
            for (region, _) in &regions {
                assert_eq!(region.height as i32, expected_row_h, "size={text_size:?}");
            }
        }
    }
}
