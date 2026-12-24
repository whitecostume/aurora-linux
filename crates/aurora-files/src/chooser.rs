//! Standalone portal chooser. Only the portal may persist its stdout selection.
use super::*;
use aurora_ui::flex::{Element, LayoutAlignItems, LayoutJustify, layout_to_scene};

impl App {
    pub(super) fn draw_chooser(&mut self, width: i32, height: i32) -> SceneNode {
        let picker = self.picker.as_ref().expect("standalone picker");
        let theme = self.theme;
        let enabled = !picker.candidates.is_empty();
        let normal = self.text_size == TextSize::Normal;
        let scale = self.text_size.factor();
        let label = |s: String, size, line, color| {
            Element::text(s, self.style(size, line, "Inter"))
                .single_line()
                .vertical_center()
                .text_color(color)
        };
        // prototype.html .app-size-card / .app-size-picker, short Files prompt for no handler.
        let card_name = if enabled {
            "files.chooser"
        } else {
            "files.no-handler"
        };
        let card_h = ((if enabled { 260.0 } else { 130.0 }) * scale).min((height - 40) as f32);
        let mut card = Element::column()
            .name(card_name)
            .w_full()
            .max_w(540.)
            .h(card_h)
            .padding(16., 20., 16., 20.)
            .radius(14.)
            .bg(theme.glass_strong)
            .border(theme.hairline, 1.)
            .child(
                Element::text(
                    files::t(files::Key::OpenWithTitle),
                    self.style(13., 18., "Inter").weight(WEIGHT_TITLE),
                )
                .text_color(theme.text)
                .single_line(),
            )
            .child(
                Element::text(
                    files::two(
                        if enabled {
                            files::Key::FileAndType
                        } else {
                            files::Key::NoApplication
                        },
                        &picker.name,
                        &picker.mime,
                    ),
                    self.style(10., 14., "Inter"),
                )
                .text_color(theme.text_2)
                .margin(12., 0., 0., 0.)
                .max_lines(if enabled { 1 } else { 2 }),
            );
        let mut actions = vec![];
        if enabled {
            let row_h = 38. * scale;
            let available =
                card_h - 34. - (18. + 14. + 32.) * scale - 36. - if normal { 20. } else { 0. };
            let count = (((available + 4.) / (row_h + 4.)).floor() as usize).max(1);
            let start = (picker.selected + 1).saturating_sub(count);
            let mut choices = Element::column().gap(4.).margin(12., 0., 0., 0.);
            for (i, (_, name)) in picker.candidates.iter().enumerate().skip(start).take(count) {
                let key = format!("files.chooser.row.{i}");
                choices = choices.child(
                    Element::row()
                        .align_items(LayoutAlignItems::CENTER)
                        .child(label(name.clone(), 10.5, 14., theme.text))
                        .name(&key)
                        .interactive()
                        .h(row_h)
                        .px(14.)
                        .radius(8.)
                        .bg(if i == picker.selected {
                            theme.accent_soft
                        } else {
                            theme.card()
                        }),
                );
                actions.push((key, PickerAction::Choose(i)));
            }
            card = card.child(choices);
            if normal {
                // states.html .checkline.on. An ordinary Open never opts in implicitly.
                let check = Element::row()
                    .size(9., 9.)
                    .radius(2.)
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(LayoutJustify::CENTER);
                let check = if self.remember_choice {
                    check
                        .bg(theme.accent)
                        .child(label("✓".into(), 9., 9., theme.on_accent))
                } else {
                    check.border(theme.text_2, 1.)
                };
                card = card.child(
                    Element::row()
                        .name("files.chooser.check")
                        .interactive()
                        .align_items(LayoutAlignItems::CENTER)
                        .gap(5.)
                        .margin(6., 0., 0., 0.)
                        .child(check)
                        .child(label(files::t(files::Key::AlwaysUse), 10., 14., theme.text)),
                );
                actions.push(("files.chooser.check".into(), PickerAction::ToggleRemember));
            }
        }
        let mut footer = Element::row()
            .gap(8.)
            .justify_content(LayoutJustify::END)
            .margin(12., 0., 0., 0.);
        for (key, s, action, show) in [
            (
                "cancel",
                aurora_i18n::common::files_cancel(),
                PickerAction::Cancel,
                true,
            ),
            (
                "remember",
                files::t(files::Key::AlwaysUse),
                PickerAction::Remember,
                enabled && !normal,
            ),
            (
                "open",
                aurora_i18n::common::files_open(),
                PickerAction::Choose(usize::MAX),
                enabled,
            ),
        ] {
            if !show {
                continue;
            }
            let primary = key == "open";
            let key = format!("files.chooser.{key}");
            footer = footer.child(
                Element::row()
                    .name(&key)
                    .interactive()
                    .px(14.)
                    .h(32. * scale)
                    .align_items(LayoutAlignItems::CENTER)
                    .radius(8.)
                    .bg(if primary { theme.accent } else { theme.card() })
                    .child(label(
                        s,
                        10.5,
                        14.,
                        if primary { theme.on_accent } else { theme.text },
                    )),
            );
            actions.push((key, action));
        }
        let root = Element::column()
            .size(width as f32, height as f32)
            .p(20.)
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .bg(theme.surface)
            .child(card.child(Element::spacer()).child(footer));
        let output = layout_to_scene(root, width, height, Some(&self.text));
        let dump = LayoutDump::from_env();
        for (name, r) in &output.rects {
            dump.rect(
                name,
                Region::new(r.left, r.top, r.width(), r.height()).rect(),
            );
        }
        for (key, action) in actions {
            if let Some(r) = output.rect(&key) {
                self.regions.push((
                    Region::new(r.left, r.top, r.width(), r.height()),
                    Action::Picker(action),
                ));
            }
        }
        output.root
    }
}
