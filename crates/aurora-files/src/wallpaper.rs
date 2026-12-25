use super::*;
use aurora_ui::{
    flex::{Element as E, LayoutAlignItems, layout_with_ids},
    scene::IdGen,
};

impl App {
    // desktop-v2.css .desk-menu and desktop-v2.js fromFiles.
    pub(super) fn wallpaper_menu(&mut self, width: i32, height: i32) -> Option<SceneNode> {
        let menu = self
            .context
            .as_ref()
            .filter(|m| m.items.contains(&MenuAction::SetWallpaper))?;
        let theme = self.theme;
        let z = self.text_size.factor();
        let w = (226. * z).round() as i32;
        let mut panel = E::column()
            .w(w as f32)
            .h_auto()
            .p(7.)
            .gap(2.)
            .radius(13.)
            .bg(theme.glass_strong)
            .border(theme.glass_border, 1.);
        for (i, &action) in menu.items.iter().enumerate() {
            if action == MenuAction::Rename {
                panel = panel.child(E::box_().h(1.).margin(3., 8., 3., 8.).bg(theme.hairline));
            }
            let mut row = E::row()
                .h(30. * z)
                .align_items(LayoutAlignItems::CENTER)
                .gap(12.)
                .px(10.)
                .radius(7.)
                .interactive()
                .name(i.to_string())
                .child(
                    E::text(
                        menu_label(action),
                        TextStyle::new(12. * z, 18. * z, "Inter"),
                    )
                    .text_color(theme.text)
                    .single_line()
                    .flex_1()
                    .min_w(0.),
                );
            if self.hover == Some(Hover::Menu(action)) {
                row = row.bg(theme.accent_soft);
            }
            let key = match action {
                MenuAction::Open => "Enter",
                MenuAction::Rename => "F2",
                MenuAction::Copy => "Ctrl C",
                MenuAction::Trash => "Delete",
                _ => "",
            };
            if !key.is_empty() {
                row = row.child(
                    E::text(key, TextStyle::new(10. * z, 15. * z, "JetBrains Mono"))
                        .text_color(theme.text_2)
                        .single_line()
                        .flex_shrink(0.),
                );
            }
            panel = panel.child(row);
        }
        let mut layout = layout_with_ids(panel, w, height, Some(&self.text), &mut IdGen::new(10));
        let h = layout.root.bounds.height();
        let x = (menu.x as i32).min(width - w - 14).max(0);
        let y = (menu.y as i32).min(height - h - 14).max(0);
        for (i, &action) in menu.items.iter().enumerate() {
            let r = layout.rect(&i.to_string())?;
            self.regions.push((
                Region::new(x + r.left, y + r.top, r.width(), r.height()),
                Action::Menu(action),
            ));
        }
        layout.root.bounds = aurora_ui::scene::SceneRect::xywh(x, y, w, h);
        Some(layout.root)
    }
}
