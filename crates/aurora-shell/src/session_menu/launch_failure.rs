//! app-crash.html .crash-dialog.launch, .launch-reason and action buttons.
use super::*;
use aurora_common::ipc::LaunchFailure;
use aurora_ui::flex::{Element, LayoutAlignItems, LayoutJustify, layout_to_scene};

impl Shell {
    pub(super) fn launch_removal_ref(&self, id: &str) -> Option<String> {
        // A window alias is good enough for an icon, never for removal.
        let entry = &self.apps.entries()[self.app_index(id)?];
        if entry.id != id {
            return None;
        }
        self.removable_launcher_ref(id)
    }

    pub(super) fn paint_launch_failure(
        &self,
        scene: &mut MenuScene,
        menu: &mut SessionMenu,
        t: &Theme,
        id: &str,
        failure: &LaunchFailure,
    ) {
        use l10n::Key;
        let lang = self.settings.language;
        let copy = |key| l10n::text(lang, key);
        let confirming = menu.confirm == Some(Action::RemoveApp);
        let reason = if confirming {
            copy(Key::LaunchDescription)
        } else {
            match failure {
                LaunchFailure::Architecture(pkg) => {
                    l10n::launch_architecture_for(lang, pkg, aurora_apps::compatibility::HOST)
                }
                LaunchFailure::Damaged => copy(Key::LaunchDamaged),
                LaunchFailure::Space => copy(Key::LaunchSpace),
                LaunchFailure::Execution => copy(Key::LaunchExecution),
            }
        };
        let title = copy(if confirming {
            Key::LaunchConfirm
        } else {
            Key::LaunchTitle
        });
        let name = self
            .app_index(id)
            .map_or(id, |i| self.apps.entries()[i].name.as_str());
        let (width, height) = (menu.size.0 as i32, menu.size.1 as i32);
        let mut shade = t.ink;
        shade[3] = if t.dark { 128 } else { 46 };
        let center = || {
            Element::row()
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
        };
        let text = |s: String, w, c| {
            Element::text(s, TextStyle::new(13., 20., "Inter").weight(w))
                .text_color(c)
                .single_line()
                .h(20.)
        };
        let button = |key, remove: bool| {
            let mut b = center()
                .min_w(96.)
                .h(34.)
                .radius(8.)
                .padding(0., 13., 0., 13.);
            b = if remove {
                b.name("remove").bg(t.surface).border(t.glass_border, 1.)
            } else {
                b.name("close").bg(t.accent)
            };
            let mut ring = center().padding(4., 4., 4., 4.).radius(12.);
            if menu.selection == Some(usize::from(remove)) {
                ring = ring.border(t.accent, 2.);
            }
            ring.child(b.child(text(
                copy(key),
                WEIGHT_LABEL,
                if remove { t.danger } else { t.on_accent },
            )))
        };
        let mut actions = Element::row().margin(0., -4., -4., -4.);
        if menu.removal.is_some() {
            actions = actions.child(button(Key::LaunchRemove, true));
        }
        actions = actions.child(Element::row().flex_grow(1.)).child(button(
            if confirming {
                Key::LaunchCancel
            } else {
                Key::LaunchClose
            },
            false,
        ));
        let dialog = Element::column()
            .name("launch")
            .w((width - 32).clamp(1, 460) as f32)
            .h(196.)
            .padding(24., 24., 24., 24.)
            .radius(METRICS.window_radius)
            .bg(t.surface)
            .border(t.glass_border, 1.)
            .child(
                Element::row()
                    .h(24.)
                    .align_items(LayoutAlignItems::CENTER)
                    .gap(10.)
                    .child(center().w(20.).h(20.).radius(10.).bg(t.danger).child(text(
                        "!".into(),
                        WEIGHT_STRONG,
                        t.surface,
                    )))
                    .child(
                        Element::text(
                            title,
                            TextStyle::new(18., 24., "Inter").weight(WEIGHT_TITLE),
                        )
                        .single_line()
                        .text_color(t.text),
                    ),
            )
            .child(text(name.into(), aurora_text::WEIGHT_BODY, t.text_2).margin(6., 0., 0., 30.))
            .child(
                Element::text(reason, TextStyle::new(13., 20., "Inter"))
                    .max_lines(2)
                    .text_color(t.text)
                    .margin(8., 0., 0., 30.),
            )
            .child(Element::column().flex_grow(1.))
            .child(actions);
        let root = center()
            .w(width as f32)
            .h(height as f32)
            .bg(shade)
            .child(dialog);
        let layout = layout_to_scene(root, width, height, Some(self.ribbon_text.engine()));
        menu.regions.clear();
        for (key, action) in [
            ("launch", None),
            ("close", Some(Action::Cancel)),
            ("remove", Some(Action::RemoveApp)),
        ] {
            if let Some(r) = layout.rect(key) {
                let region = Region::new(r.left, r.top, r.width(), r.height());
                aurora_text::LayoutDump::from_env().rect(&format!("session.{key}"), region.rect());
                if let Some(action) = action {
                    menu.regions.push((region, action));
                }
            }
        }
        scene.root = layout.root;
    }
}

pub(super) fn remove(reference: String) {
    std::thread::spawn(move || {
        let status = if let Some(stem) = aurora_apps::store::appimage_stem(&reference) {
            std::env::current_exe().and_then(|exe| {
                Command::new(exe.with_file_name("aurora-appimage"))
                    .args(["remove", stem])
                    .status()
            })
        } else if let Some(app) = aurora_apps::store::app_ref(&reference) {
            Command::new("flatpak")
                .args(["--user", "uninstall", "-y", "--noninteractive", &app])
                .status()
        } else {
            return;
        };
        if !status.as_ref().is_ok_and(|s| s.success()) {
            eprintln!("removing {reference} failed: {status:?}");
        }
    });
}
