use super::*;
use crate::reflow::Paint;
use aurora_common::theme::Theme;
use aurora_text::{TextStyle, TextWeight, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_MEDIUM, WEIGHT_TITLE};
use aurora_ui::{
    flex::{
        Element as E, LayoutAlignItems as Align, LayoutJustify as Justify, LayoutOutput,
        layout_with_ids,
    },
    scene::IdGen,
};

type Controls = Vec<(String, Action)>;
struct View<'a> {
    gallery: &'a Gallery,
    theme: &'a Theme,
    z: f32,
    focus: Option<&'a Action>,
    controls: Controls,
}

fn row() -> E {
    E::row().align_items(Align::CENTER)
}
fn center() -> E {
    row().justify_content(Justify::CENTER)
}
fn pair() -> E {
    row()
        .justify_content(Justify::SPACE_BETWEEN)
        .gap(12.)
        .wrap()
}

impl View<'_> {
    fn text(
        &self,
        value: impl Into<String>,
        size: f32,
        line: f32,
        weight: TextWeight,
        ink: [u8; 4],
    ) -> E {
        E::text(
            value,
            TextStyle::new(size * self.z, line * self.z, "Inter").weight(weight),
        )
        .text_color(ink)
        .single_line()
        .vertical_center()
        .h(line * self.z)
    }

    fn bind(&mut self, name: impl Into<String>, control: Control, node: E) -> E {
        let name = name.into();
        let action = Action::Paper(control);
        self.controls.push((name.clone(), action));
        node.relative().interactive().name(name)
    }

    fn finish(
        self,
        mut layout: LayoutOutput,
        settings: &Settings,
        ids: &mut IdGen,
    ) -> (LayoutOutput, Controls) {
        // A child is clipped to its parent in the retained scene. CSS
        // outlines extend outside the tile, so paint them at page level.
        for (name, action) in &self.controls {
            let selected = match action {
                Action::Paper(Control::Builtin(w)) => {
                    settings.custom_wallpaper.is_none() && settings.wallpaper == *w
                }
                Action::Paper(Control::Pick(path)) => {
                    settings.custom_wallpaper.as_ref() == Some(path)
                }
                _ => false,
            };
            let focused = self.focus == Some(action);
            if !selected && !focused {
                continue;
            }
            let r = layout.rect(name).unwrap();
            let height = if selected && !focused { 96 } else { r.height() };
            let mut ring = aurora_scene::Node::new(
                ids.next_id(),
                aurora_scene::Rect::xywh(r.left - 4, r.top - 4, r.width() + 8, height + 8),
            );
            ring.radius = 11.;
            ring.stroke = Some(aurora_scene::Stroke::new(
                if focused {
                    self.theme.focus
                } else {
                    self.theme.accent
                },
                2.,
            ));
            layout.root.children.push(ring);
        }
        (layout, self.controls)
    }

    // desktop-v2.css .paper-page .card plus settings-accessibility.css .card.
    fn card(&self) -> E {
        E::column()
            .w_full()
            .px(16. * self.z + 1.)
            .py(12. * self.z + 1.)
            .radius(14.)
            .border(self.theme.hairline, 1.)
            .bg(self.theme.card())
            .flex_shrink(0.)
    }

    fn header(&mut self) -> E {
        let t0 = self.theme;
        let title = E::column()
            .gap(4. * self.z)
            .child(self.text(t(Key::PageWallpaperTitle), 23., 34., WEIGHT_TITLE, t0.text))
            .child(
                E::text(
                    t(Key::PageWallpaperSubtitle),
                    TextStyle::new(10. * self.z, 15. * self.z, "Inter"),
                )
                .text_color(t0.text_2),
            );
        let busy = self.gallery.importing.is_some();
        let ink = if busy { t0.text_2 } else { t0.on_accent };
        let add = center()
            .min_h(28.6 * self.z)
            .px(14.)
            .gap(6.)
            .radius(8.)
            .bg(if busy { t0.card() } else { t0.accent })
            .child(self.text("+", 17., 20., WEIGHT_BODY, ink))
            .child(self.text(t(Key::PaperAdd), 11., 16., WEIGHT_LABEL, ink));
        pair().gap(10.).child(title).child(if busy {
            add
        } else {
            self.bind("add", Control::Add, add)
        })
    }

    fn current(&mut self, s: &Settings, compact: bool, progress: f32) -> E {
        let z = self.z;
        let theme = self.theme;
        let w = if compact { 184. } else { 256. };
        let preview = self
            .gallery
            .current
            .clone()
            .map_or_else(E::box_, E::image)
            .size(w, w / 1.6)
            .flex_shrink(0.)
            .radius(9.)
            .border(theme.hairline, 1.)
            .name("preview");
        let name = s
            .custom_wallpaper
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| builtin_name(s.wallpaper));
        let mut modes = row()
            .p(3.)
            .gap(2.)
            .radius(8.)
            .bg(theme.sidebar)
            .wrap()
            .min_w(0.);
        for (mode, label) in [
            (WallpaperFit::Fill, Key::PaperFill),
            (WallpaperFit::Fit, Key::PaperFit),
            (WallpaperFit::Stretch, Key::PaperStretch),
            (WallpaperFit::Center, Key::PaperCenter),
        ] {
            let on = mode == s.wallpaper_fit;
            let mut button = center()
                .px(if compact { 7. } else { 12. })
                .h(26.4 * z)
                .radius(6.)
                .child(self.text(
                    t(label),
                    11.,
                    16.,
                    if on { WEIGHT_LABEL } else { WEIGHT_BODY },
                    if on { theme.focus } else { theme.text_2 },
                ));
            if on {
                button = button.bg(theme.accent_soft);
            } else if self.gallery.hover == Some(Control::Fit(mode)) {
                button = button.bg(theme.card_hover());
            }
            modes = modes.child(self.bind(format!("mode-{mode:?}"), Control::Fit(mode), button));
        }
        let mode_row = pair()
            .min_h(44. * z)
            .py(6. * z)
            .child(self.text(t(Key::PaperMode), 10.5, 14., WEIGHT_LABEL, theme.text))
            .child(modes);
        let on = s.lock_wallpaper_sync;
        let desc = E::column()
            .gap(1.)
            .child(self.text(t(Key::PaperSync), 10.5, 14., WEIGHT_LABEL, theme.text))
            .child(
                E::text(
                    t(if on {
                        Key::PaperLinked
                    } else {
                        Key::PaperSeparate
                    }),
                    TextStyle::new(8.5 * z, 12. * z, "Inter"),
                )
                .text_color(theme.text_2),
            );
        // settings-accessibility.css .appearance-toggle
        let toggle = row()
            .size(36. * z, (26. * z).max(34.))
            .px(4. * z + 1.)
            .radius(18.)
            .border(if on { theme.focus } else { theme.hairline }, 1.)
            .bg(if on { theme.accent } else { theme.card_hover() })
            .child(
                E::box_()
                    .size(12. * z, 12. * z)
                    .radius(6. * z)
                    .translate((16. * z - 2.) * progress, 0.)
                    .bg(if on { theme.on_accent } else { theme.text_2 }),
            );
        let sync = pair()
            .min_h(44. * z)
            .py(6. * z)
            .child(desc)
            .child(self.bind("sync", Control::Sync, toggle));
        let controls = E::column()
            .w(244.)
            .flex_grow(1.)
            .min_w(0.)
            .child(
                self.text(name, 14.96, 21.7, WEIGHT_TITLE, theme.text)
                    .margin(0., 0., 8., 0.)
                    .clip(),
            )
            .child(mode_row)
            .child(E::box_().h(1.).bg(theme.hairline))
            .child(sync);
        let gap = if compact { 14. } else { 20. };
        self.card()
            .name("current")
            .child(row().wrap().gap(gap).child(preview).child(controls))
    }

    fn tile(&mut self, control: Control, active: bool, index: usize, title: String) -> E {
        let theme = self.theme;
        let photo = self
            .gallery
            .thumbnails
            .iter()
            .find(|(c, _)| c == &control)
            .map(|(_, img)| img.clone());
        let mut thumb = photo
            .map_or_else(E::box_, E::image)
            .w_full()
            .h(96.)
            .radius(8.)
            .border(theme.hairline, 1.)
            .relative();
        if active {
            thumb = thumb.child(
                center()
                    .absolute()
                    .inset(Some(6.), None, None, Some(6.))
                    .size(20., 20.)
                    .radius(10.)
                    .bg(theme.accent)
                    .child(self.text("✓", 11., 16., WEIGHT_LABEL, theme.on_accent)),
            );
        } else if self.gallery.hover.as_ref() == Some(&control) {
            thumb = thumb.border(theme.text_2, 2.);
        }
        let caption = self
            .text(title, 11., 16., WEIGHT_MEDIUM, theme.text)
            .min_w(0.)
            .clip();
        let mut tile = E::column().min_w(0.).relative();
        if let Control::Pick(name) = &control {
            let remove = Control::Remove(name.clone());
            let close = center()
                .absolute()
                .inset(Some(5.), Some(5.), None, None)
                .size(22., 22.)
                .radius(11.)
                .bg(if self.gallery.hover.as_ref() == Some(&remove) {
                    theme.danger
                } else {
                    [4, 7, 10, 191]
                })
                .child(
                    E::text("×", TextStyle::new(16., 16., "Inter"))
                        .text_color([255; 4])
                        .single_line(),
                );
            // The close button overlaps the tile. Hit it before the pick.
            let pick = self.bind(
                format!("pick-{index}"),
                control,
                E::column().gap(7.).child(thumb).child(caption),
            );
            let close = self
                .bind(format!("remove-{index}"), remove, close)
                .absolute();
            tile = tile.child(pick).child(close);
        } else {
            tile = tile.child(self.bind(
                format!("pick-{index}"),
                control,
                E::column().gap(7.).child(thumb).child(caption),
            ));
        }
        tile
    }
}

fn builtin_name(w: Wallpaper) -> String {
    if w == Wallpaper::Auto {
        t(Key::FollowTheme)
    } else {
        w.label().to_owned()
    }
}

pub(crate) fn page(
    g: &Gallery,
    s: &Settings,
    focus: Option<&Action>,
    paint: &mut Paint<'_>,
    width: i32,
    compact: bool,
) -> (LayoutOutput, Controls) {
    let z = paint.scale;
    let mut v = View {
        gallery: g,
        theme: paint.theme,
        z,
        focus,
        controls: vec![],
    };
    let progress = paint
        .switches
        .position(Action::Paper(Control::Sync), s.lock_wallpaper_sync);
    let mut root = E::column().w_full().h_auto().gap(12. * z).child(v.header());
    if let Some(note) = if g.importing.is_some() {
        Some(Key::PaperBusy)
    } else {
        g.note
    } {
        root = root.child(v.text(
            t(note),
            11.,
            16.,
            WEIGHT_MEDIUM,
            if g.importing.is_some() {
                paint.theme.focus
            } else {
                paint.theme.danger
            },
        ));
    }
    root = root.child(v.current(s, compact, progress));
    let builtins = Wallpaper::CHOICES
        .map(|w| {
            (
                Control::Builtin(w),
                s.custom_wallpaper.is_none() && s.wallpaper == w,
                builtin_name(w),
            )
        })
        .to_vec();
    let mine = g
        .thumbnails
        .iter()
        .filter_map(|(c, _)| {
            if let Control::Pick(p) = c {
                Some((
                    c.clone(),
                    s.custom_wallpaper.as_ref() == Some(p),
                    p.to_string_lossy().into_owned(),
                ))
            } else {
                None
            }
        })
        .collect();
    for (title, items, offset) in [(Key::PaperBuiltins, builtins, 0), (Key::PaperMine, mine, 3)] {
        let mut card =
            v.card()
                .gap(8. * z)
                .child(v.text(t(title), 11.5, 16., WEIGHT_TITLE, paint.theme.text));
        if items.is_empty() {
            card = card.child(
                center()
                    .py(26.)
                    .px(10.)
                    .dashed_border(paint.theme.hairline, 1.)
                    .radius(8.)
                    .child(
                        E::text(
                            t(Key::PaperEmpty),
                            TextStyle::new(11. * z, 16. * z, "Inter"),
                        )
                        .text_color(paint.theme.text_2),
                    ),
            );
        } else {
            let count = if compact {
                (((width as f32 - 32. * z - 2. + 12.) / (138. * z + 12.)).floor() as usize)
                    .clamp(1, items.len())
            } else {
                3
            };
            let mut grid = E::grid_fr(count, items.len().div_ceil(count)).gap(12.);
            for (i, (c, on, label)) in items.into_iter().enumerate() {
                grid = grid.child(v.tile(c, on, i + offset, label));
            }
            card = card.child(grid);
        }
        root = root.child(card);
    }
    let mut ids = IdGen::new(10);
    v.finish(
        layout_with_ids(root, width, 10000, Some(paint.text), &mut ids),
        s,
        &mut ids,
    )
}

pub(crate) fn dialog(
    g: &Gallery,
    s: &Settings,
    focus: Option<&Action>,
    paint: &mut Paint<'_>,
    w: i32,
    h: i32,
) -> (LayoutOutput, Controls) {
    let z = paint.scale;
    let theme = paint.theme;
    let mut v = View {
        gallery: g,
        theme,
        z,
        focus,
        controls: vec![],
    };
    let detail = if g.confirm == s.custom_wallpaper {
        Key::PaperActive
    } else {
        Key::PaperCopy
    };
    let mut actions = row().justify_content(Justify::END).gap(10.);
    for (name, action, key, ink, bg) in [
        (
            "cancel",
            Control::Cancel,
            Key::AccountCancel,
            theme.text,
            theme.card_hover(),
        ),
        (
            "confirm",
            Control::Confirm,
            Key::HwRemove,
            [255; 4],
            [197, 46, 68, 255],
        ),
    ] {
        let button = center()
            .px(14.)
            .min_h(31.2 * z)
            .radius(8.)
            .bg(bg)
            .child(v.text(t(key), 12., 18., WEIGHT_LABEL, ink));
        actions = actions.child(v.bind(name, action, button));
    }
    let modal = E::column()
        // .desk-shade centers in the entire window, including the SSD.
        .margin(0., 0., aurora_common::theme::METRICS.titlebar_h as f32, 0.)
        .w(372f32.min(w as f32 * 0.9))
        .p(23.)
        .bg(if s.opaque_panels() {
            theme.surface
        } else {
            theme.glass_strong
        })
        .border(theme.glass_border, 1.)
        .radius(13.)
        .name("confirm-panel")
        .child(v.text(t(Key::PaperConfirm), 15., 22.5, WEIGHT_TITLE, theme.text))
        .child(
            E::text(t(detail), TextStyle::new(12. * z, 18. * z, "Inter"))
                .text_color(theme.text_2)
                .margin(8., 0., 22., 0.),
        )
        .child(actions);
    let root = center()
        .size(w as f32, h as f32)
        .bg([2, 5, 6, 115])
        .child(modal);
    let mut ids = IdGen::new(1000000);
    v.finish(
        layout_with_ids(root, w, h, Some(paint.text), &mut ids),
        s,
        &mut ids,
    )
}
