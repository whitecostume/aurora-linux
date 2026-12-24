//! appimage-installer.html .appimage-content[data-state=blocked].
use super::*;
use aurora_apps::compatibility::{HOST, Issue};
use aurora_ui::flex::{Element, LayoutAlignItems, LayoutJustify, layout_to_scene};

impl App {
    pub(super) fn draw_blocked(&mut self) -> SceneNode {
        use strings::Key;
        let t = self.theme;
        let view = view::Presentation::for_app(self);
        let label = |s: String, size, line, weight, color| {
            Element::text(s, TextStyle::new(size, line, "Inter").weight(weight))
                .h(line)
                .single_line()
                .text_color(color)
        };
        let center = || {
            Element::row()
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
        };
        let filename = self.path.file_name().unwrap_or_default().to_string_lossy();
        let filename = ellipsize(
            &mut self.text,
            &filename,
            TextStyle::new(12., 18., "Inter").weight(WEIGHT_LABEL),
            430.,
        );
        let file = Element::row()
            .name("file")
            .h(84.)
            .bg(t.sidebar)
            .border(t.hairline, 1.)
            .radius(10.)
            .padding(18., 15., 0., 14.)
            .gap(12.)
            .child(
                center()
                    .w(40.)
                    .h(40.)
                    .margin(3., 0., 0., 0.)
                    .bg(t.accent_soft)
                    .radius(11.)
                    .child(label(view.glyph.into(), 20., 28., WEIGHT_TITLE, t.accent)),
            )
            .child(
                Element::column()
                    .w(430.)
                    .gap(6.)
                    .child(label(filename, 12., 18., WEIGHT_LABEL, t.text))
                    .child(label(view.metadata, 11., 16., WEIGHT_BODY, t.text_2)),
            );
        let mut list = Element::column()
            .name("issues")
            .h(72.)
            .margin(8., 0., 0., 0.);
        for issue in &self.issues {
            let msg = match issue {
                Issue::Architecture(arch) => strings::installer_blocked_architecture(arch, HOST),
                Issue::Damaged => strings::t(Key::InstallerBlockedDamaged),
                Issue::Space => strings::t(Key::InstallerBlockedSpace),
            };
            list = list.child(label(format!("• {msg}"), 11., 18., WEIGHT_BODY, t.danger));
        }
        let button = |i: usize| {
            center()
                .w(128.)
                .h(32.)
                .radius(8.)
                .bg(if i == 0 && self.hover == Some(0) {
                    t.surface_2
                } else {
                    t.sidebar
                })
                .opacity(if i == 1 { 0.65 } else { 1. })
                .child(label(
                    view.rows[4 + i].clone(),
                    11.,
                    16.,
                    WEIGHT_LABEL,
                    if i == 1 { t.text_2 } else { t.text },
                ))
        };
        let mut cancel = center().w(136.).h(40.).radius(12.);
        if self.focus == Some(0) {
            cancel = cancel.border(t.accent, 2.);
        }
        let root = Element::column()
            .w(WIDTH as f32)
            .h(HEIGHT as f32)
            .bg(t.surface)
            .padding(20., 24., 20., 24.)
            .child(label(view.eyebrow, 9.5, 14., WEIGHT_BODY, t.text_2))
            .child(
                label(
                    strings::t(Key::InstallerBlockedTitle),
                    18.,
                    26.,
                    WEIGHT_TITLE,
                    t.text,
                )
                .margin(8., 0., 0., 0.),
            )
            .child(
                Element::text(
                    strings::t(Key::InstallerBlockedDescription),
                    TextStyle::new(12., 18., "Inter"),
                )
                .text_color(t.text_2)
                .max_lines(2)
                .h(36.)
                .margin(10., 0., 16., 0.),
            )
            .child(file)
            .child(
                label(
                    strings::t(Key::InstallerBlockedStatus),
                    11.5,
                    16.,
                    WEIGHT_LABEL,
                    t.danger,
                )
                .margin(20., 0., 0., 0.),
            )
            .child(list)
            .child(
                Element::row()
                    .justify_content(LayoutJustify::END)
                    .align_items(LayoutAlignItems::CENTER)
                    .gap(4.)
                    .margin(16., 0., 0., 0.)
                    .child(cancel.child(button(0).name("cancel")))
                    .child(button(1).name("install")),
            );
        let output = layout_to_scene(root, WIDTH, HEIGHT, Some(&self.text));
        for (name, r) in &output.rects {
            println!(
                "blocked {name}={},{},{},{}",
                r.left,
                r.top,
                r.width(),
                r.height()
            );
        }
        self.dirty = false;
        output.root
    }
}
