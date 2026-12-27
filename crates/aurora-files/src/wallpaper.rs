use super::*;
use aurora_ui::{
    flex::{Element as E, LayoutAlignItems, layout_with_ids},
    scene::IdGen,
};

/// Shortcut hint shown on the trailing edge of `.desk-menu` rows.
fn menu_shortcut(action: MenuAction) -> &'static str {
    match action {
        MenuAction::Open => "Enter",
        MenuAction::Copy => "Ctrl C",
        MenuAction::Cut => "Ctrl X",
        MenuAction::Paste => "Ctrl V",
        MenuAction::Rename => "F2",
        MenuAction::Trash => "Delete",
        MenuAction::DeleteForever => "Shift Del",
        _ => "",
    }
}

#[allow(clippy::too_many_arguments)]
fn build_context_menu(
    menu: &ContextMenu,
    theme: Theme,
    text_size: TextSize,
    hover: Option<Hover>,
    width: i32,
    height: i32,
    text: &TextRenderer,
    ids: &mut IdGen,
) -> (SceneNode, Vec<(Region, Action)>) {
    let z = text_size.factor();
    let w = ((226.0 * z).round() as i32).min((width - 16).max(1));
    let is_wallpaper = menu.items.contains(&MenuAction::SetWallpaper);
    let mut panel = E::column()
        .w(w as f32)
        .h_auto()
        .p(7.0)
        .gap(2.0)
        .radius(13.0)
        .bg(theme.glass_strong)
        .border(theme.glass_border, 1.0);
    for (i, &action) in menu.items.iter().enumerate() {
        if is_wallpaper && action == MenuAction::Rename {
            panel = panel.child(
                E::box_()
                    .h(1.0)
                    .margin(3.0, 8.0, 3.0, 8.0)
                    .bg(theme.hairline),
            );
        }
        let destructive = menu_destructive(action);
        let hovered = hover == Some(Hover::Menu(action));
        let text_color = if destructive {
            theme.danger
        } else {
            theme.text
        };
        let mut row = E::row()
            .h((30.0 * z).round())
            .align_items(LayoutAlignItems::CENTER)
            .gap(12.0)
            .px(10.0)
            .radius(7.0)
            .interactive()
            .name(i.to_string())
            .child(
                E::text(
                    menu_label(action),
                    TextStyle::new(12.0 * z, 18.0 * z, "Inter"),
                )
                .text_color(text_color)
                .single_line()
                .flex_1()
                .min_w(0.0),
            );
        if hovered {
            let bg = if destructive {
                [theme.danger[0], theme.danger[1], theme.danger[2], 26]
            } else {
                theme.accent_soft
            };
            row = row.bg(bg);
        }
        let key = menu_shortcut(action);
        if !key.is_empty() {
            row = row.child(
                E::text(key, TextStyle::new(10.0 * z, 15.0 * z, "JetBrains Mono"))
                    .text_color(theme.text_2)
                    .single_line()
                    .flex_shrink(0.0),
            );
        }
        panel = panel.child(row);
    }
    let mut layout = layout_with_ids(panel, w, height, Some(text), ids);
    let h = layout.root.bounds.height();
    let x = (menu.x as i32).min(width - w - 14).max(0);
    let y = (menu.y as i32).min(height - h - 14).max(0);
    let mut regions = Vec::with_capacity(menu.items.len());
    for (i, &action) in menu.items.iter().enumerate() {
        if let Some(r) = layout.rect(&i.to_string()) {
            regions.push((
                Region::new(x + r.left, y + r.top, r.width(), r.height()),
                Action::Menu(action),
            ));
        }
    }
    layout.root.bounds = aurora_ui::scene::SceneRect::xywh(x, y, w, h);
    (layout.root, regions)
}

impl App {
    /// Unified right-click context menu for ordinary files/folders, empty
    /// space, collections, trash, and single-image wallpaper actions.
    ///
    /// Matches `desktop-v2.css` `.desk-menu` (226 px wide, 30 px rows, 12 px
    /// body / 10 px mono shortcut, 7 px padding, 2 px gap, 13 px radius)
    /// scaled by `self.text_size.factor()` (125% by default).
    pub(super) fn context_menu(
        &mut self,
        width: i32,
        height: i32,
        ids: &mut IdGen,
    ) -> Option<SceneNode> {
        let menu = self.context.as_ref()?;
        let (node, regions) = build_context_menu(
            menu,
            self.theme,
            self.text_size,
            self.hover,
            width,
            height,
            &self.text,
            ids,
        );
        self.regions.extend(regions);
        Some(node)
    }
}

#[cfg(test)]
mod tests {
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
}
