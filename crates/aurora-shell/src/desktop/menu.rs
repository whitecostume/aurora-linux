//! Transient controls sit above windows. The desktop itself never takes
//! exclusive keyboard focus or draws on top of an application.
use super::*;
use aurora_common::settings::data::DesktopSort as OrderingKey;
use aurora_files_core::ops;
use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};
use l10n::{Key::*, t};
#[cfg(test)]
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Action {
    New,
    Terminal,
    Tidy,
    Sort,
    Snap,
    Align,
    Wallpaper,
    SetWallpaper,
    Order(OrderingKey),
    Open,
    With,
    Rename,
    Copy,
    Reveal,
    Trash,
    Cancel,
    Delete,
    Apply,
}

pub(super) enum Mode {
    Menu {
        at: (i32, i32),
        file: bool,
        sort: bool,
    },
    Edit {
        input: TextInput,
        index: usize,
    },
    Confirm,
}

pub(crate) struct Popup {
    pub(crate) scene: SceneSurface,
    pub layer: LayerSurface,
    pub ready: bool,
    pub dirty: bool,
    acrylic: Option<OrgAuroraAcrylicV1>,
    anim: Option<OrgAuroraSurfaceAnimV1>,
    mode: Mode,
    actions: Vec<(Action, Rect)>,
    current: Option<Action>,
    ime_rect: Option<[i32; 4]>,
}

impl Drop for Popup {
    fn drop(&mut self) {
        Shell::destroy_surface_anim(self.anim.take());
        Shell::destroy_overlay_acrylic(self.acrylic.take());
    }
}

impl Desktop {
    pub(super) fn paths(&self) -> Vec<PathBuf> {
        self.selected
            .iter()
            .map(|&i| self.files[i].item.path.clone())
            .collect()
    }
    pub(super) fn unchanged(&self) -> bool {
        self.selected.iter().all(|&i| {
            let file = &self.files[i];
            file.item
                .path
                .symlink_metadata()
                .is_ok_and(|m| (m.dev(), m.ino()) == file.identity)
        })
    }
    pub(super) fn rect(&self, i: usize) -> Rect {
        let r = self.grid.slots[&self.cells[&i]];
        if self.layout.free
            && let Some(&[dx, dy]) = self.layout.offsets.get(&self.files[i].key)
        {
            let x = (r.left + dx.clamp(-self.size.0, self.size.0))
                .clamp(self.grid.bounds[0], self.grid.bounds[2] - r.width());
            let y = (r.top + dy.clamp(-self.size.1, self.size.1))
                .clamp(self.grid.bounds[1], self.grid.bounds[3] - r.height());
            return Rect::xywh(x, y, r.width(), r.height());
        }
        r
    }
}

use ops::drop::uris;

#[test]
fn desktop_file_uris_escape_bytes_and_line_breaks() {
    use std::ffi::OsStr;
    let paths = [
        PathBuf::from(OsStr::from_bytes(b"/a #\xff")),
        PathBuf::from("/b\nc"),
    ];
    assert_eq!(uris(&paths), "file:///a%20%23%FF\r\nfile:///b%0Ac\r\n");
}

impl Shell {
    fn desktop_popup(&mut self, mode: Mode, qh: &QueueHandle<Self>) -> Result<()> {
        let current = matches!(mode, Mode::Confirm).then_some(Action::Cancel);
        let surface = self.compositor_state.create_surface(qh);
        let scene = SceneSurface::from_scale_globals(
            &self.desktop.as_ref().unwrap().scales,
            qh,
            &self.shm,
            &surface,
            4096,
        )?
        .with_backend(self.wayland.clone(), PresentBackend::Auto);
        let acrylic = (!matches!(mode, Mode::Edit { .. }) && !self.settings.opaque_panels())
            .then(|| self.create_acrylic(&surface, qh, 0., 0., 1., 1., 13.))
            .flatten();
        let anim = (!self.settings.reduce_motion && matches!(mode, Mode::Menu { .. }))
            .then(|| self.create_surface_anim(&surface, AnimTarget::DesktopMenu, qh))
            .flatten();
        let d = self.desktop.as_mut().unwrap();
        d.cancel();

        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("aurora-desktop-menu"),
            Some(&d.output),
        );
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_size(0, 0);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.commit();
        d.popup = Some(Popup {
            layer,
            acrylic,
            anim,
            ready: false,
            dirty: true,
            scene,
            mode,
            actions: Vec::new(),
            current,
            ime_rect: None,
        });
        Ok(())
    }
    pub(crate) fn desktop_context(&mut self, at: Option<(i32, i32)>, qh: &QueueHandle<Self>) {
        let Some(d) = &mut self.desktop else {
            return;
        };
        d.cancel();
        let at = if let Some(point) = at {
            match d.hit(point) {
                None => d.selected.clear(),
                Some(i) if !d.selected.contains(&i) => d.selected = BTreeSet::from([i]),
                _ => (),
            }
            point
        } else {
            d.selected
                .first()
                .filter(|i| d.cells.contains_key(i))
                .map(|&i| d.rect(i))
                .map_or((d.size.0 / 2, d.size.1 / 2), |r| (r.left, r.top))
        };
        let file = !d.selected.is_empty();
        if let Err(err) = self.desktop_popup(
            Mode::Menu {
                at,
                file,
                sort: false,
            },
            qh,
        ) {
            eprintln!("desktop menu: {err}");
        } else {
            self.play_sound(aurora_common::ipc::SoundEvent::MenuOpen, None);
        }
    }

    pub(crate) fn desktop_action(&mut self, action: Action, qh: &QueueHandle<Self>) {
        if let Err(err) = self.run_desktop_action(action, qh) {
            eprintln!("desktop action: {err}");
            self.show_notification(t(AiDesktop), t(DesktopFailed), qh);
        }
    }
    fn run_desktop_action(&mut self, action: Action, qh: &QueueHandle<Self>) -> Result<()> {
        use Action::*;
        let Some(d) = &mut self.desktop else {
            return Ok(());
        };
        let popup = d.popup.take();
        if let Some(p) = popup.as_ref() {
            self.search_ime.disable_for(p.layer.wl_surface());
        }
        let paths = d.paths();
        let dir = d.dir.clone();
        d.clicked = None;
        d.dirty = true;
        if !matches!(
            action,
            Cancel | New | Terminal | Tidy | Sort | Snap | Align | Wallpaper | Order(_)
        ) {
            anyhow::ensure!(d.unchanged(), "selection changed");
        }
        match action {
            Cancel => self.play_sound(aurora_common::ipc::SoundEvent::MenuClose, None),
            Open => {
                self.play_sound(aurora_common::ipc::SoundEvent::ButtonClick, None);
                for path in paths {
                    self.open_path(&path);
                }
            }
            With | Reveal => {
                self.play_sound(aurora_common::ipc::SoundEvent::ButtonClick, None);
                Self::spawn_session_app("org.aurora.Files", "aurora-files", |cmd| {
                    if action == With {
                        cmd.arg("--open-with");
                    }
                    cmd.arg(&dir)
                        .args(paths.iter().filter_map(|p| p.file_name()));
                })
            }
            Wallpaper => {
                self.play_sound(aurora_common::ipc::SoundEvent::ButtonClick, None);
                self.open_settings(Some("wallpaper"))
            }
            SetWallpaper if paths.len() == 1 => {
                self.play_sound(aurora_common::ipc::SoundEvent::ButtonClick, None);
                self.desktop_wallpaper.try_send(paths[0].clone())?
            }
            Terminal => {
                self.play_sound(aurora_common::ipc::SoundEvent::ButtonClick, None);
                fs::create_dir_all(&dir)?;
                Self::spawn_session_app("org.aurora.Terminal", "aurora-term", |cmd| {
                    cmd.arg("--working-directory").arg(&dir);
                });
            }
            Copy if !paths.is_empty() => {
                self.play_sound(aurora_common::ipc::SoundEvent::ButtonClick, None);
                self.clip_restore
                    .as_ref()
                    .context("clipboard unavailable")?
                    .send(clipboard_watch::Command::Files(uris(&paths)))
                    .map_err(|_| anyhow::anyhow!("clipboard closed"))?;
            }
            Trash if !paths.is_empty() => {
                let report = ops::trash_all(&paths);
                anyhow::ensure!(report.ok(), "{}", report.message);
                self.play_sound(aurora_common::ipc::SoundEvent::TrashMove, None);
            }
            Delete if !paths.is_empty() => {
                if popup.is_some_and(|p| matches!(p.mode, Mode::Confirm)) {
                    for path in paths {
                        ops::remove_tree(&path)?;
                    }
                } else {
                    self.desktop_popup(Mode::Confirm, qh)?;
                }
            }
            New => {
                fs::create_dir_all(&dir)?;
                let name = ops::unique_name(&dir, &t(DesktopNew));
                let path = dir.join(name);
                fs::create_dir(&path)?;
                d.refresh(&self.pacing.peers);
                if let Some(i) = d.files.iter().position(|e| e.item.path == path) {
                    d.cells = d.grid.assign(&d.files, &d.layout);
                    if d.cells.contains_key(&i) {
                        d.selected = BTreeSet::from([i]);
                        self.run_desktop_action(Rename, qh)?;
                    }
                }
            }
            Rename if paths.len() == 1 => {
                let index = *d.selected.first().unwrap();
                if !d.cells.contains_key(&index) {
                    return Ok(());
                }
                anyhow::ensure!(
                    paths[0].file_name().and_then(|n| n.to_str()).is_some(),
                    "non-UTF8 basename"
                );
                let mut input = TextInput::new().reject_char('/').with_max_chars(255);
                input.set_text(&d.files[index].item.name);
                input.select_all();
                self.desktop_popup(Mode::Edit { input, index }, qh)?;
            }
            Apply => {
                if let Some(Popup {
                    mode: Mode::Edit { input, index },
                    ..
                }) = popup.as_ref()
                {
                    let report = ops::rename(&d.files[*index].item.path, input.text());
                    anyhow::ensure!(!report.done.is_empty(), "{}", report.message);
                }
            }
            Sort => {
                if let Some(mut p) = popup
                    && let Mode::Menu { sort, .. } = &mut p.mode
                {
                    *sort = true;
                    p.dirty = true;
                    p.current = Some(Order(d.layout.sort));
                    d.popup = Some(p);
                }
            }
            Tidy | Align | Snap | Order(_) => {
                if action == Align {
                    d.layout.align_left = !d.layout.align_left;
                }
                if action == Snap {
                    d.layout.free = !d.layout.free;
                }
                if let Order(order) = action {
                    d.layout.sort = order;
                }
                if action != Snap || !d.layout.free {
                    d.layout.cells.clear();
                }
                d.layout.offsets.clear();
                d.refresh(&self.pacing.peers);
                d.reflow = true;
                d.persist();
            }
            _ => (),
        }
        Ok(())
    }

    pub(crate) fn desktop_popup_pointer(
        &mut self,
        event: &PointerEvent,
        qh: &QueueHandle<Self>,
    ) -> bool {
        let Some(p) = self
            .desktop
            .as_mut()
            .and_then(|d| d.popup.as_mut())
            .filter(|p| p.layer.wl_surface() == &event.surface)
        else {
            return false;
        };
        let (x, y) = event.position;
        let hit = p
            .actions
            .iter()
            .find(|(_, r)| {
                x >= r.left as f64
                    && x < (r.right as f64)
                    && y >= r.top as f64
                    && y < (r.bottom as f64)
            })
            .map(|(a, _)| *a);
        match event.kind {
            PointerEventKind::Motion { .. } | PointerEventKind::Enter { .. } => {
                if matches!(p.mode, Mode::Menu { .. }) && p.current != hit {
                    p.current = hit;
                    p.dirty = true;
                }
            }
            PointerEventKind::Press { button, .. } => {
                if matches!(p.mode, Mode::Edit { .. }) && hit.is_some() {
                    return true;
                }
                self.desktop_action(
                    if button == 0x110 {
                        hit.unwrap_or(Action::Cancel)
                    } else {
                        Action::Cancel
                    },
                    qh,
                );
            }
            _ => (),
        }
        true
    }

    pub(crate) fn desktop_key(&mut self, event: &KeyEvent, qh: &QueueHandle<Self>) -> bool {
        use Action::*;
        let Some(d) = self.desktop.as_mut() else {
            return false;
        };
        let k = event.keysym;
        if let Some(p) = d.popup.as_mut() {
            if !p.ready {
                return true;
            }
            let action = if k == Keysym::Escape {
                if let Mode::Menu {
                    sort: true,
                    at,
                    file,
                } = p.mode
                {
                    p.mode = Mode::Menu {
                        at,
                        file,
                        sort: false,
                    };
                    p.current = Some(Sort);
                    p.dirty = true;
                    return true;
                }
                Cancel
            } else if let Mode::Edit { input, .. } = &mut p.mode {
                use aurora_text::Movement;
                p.dirty = true;
                match k {
                    Keysym::Return | Keysym::KP_Enter => {
                        self.desktop_action(Apply, qh);
                        return true;
                    }
                    Keysym::BackSpace => {
                        input.backspace();
                    }
                    Keysym::Delete => {
                        input.delete_forward();
                    }
                    Keysym::a | Keysym::A if self.modifiers.ctrl => input.select_all(),
                    Keysym::Left | Keysym::Right | Keysym::Home | Keysym::End => {
                        let m = match k {
                            Keysym::Left => Movement::Left,
                            Keysym::Right => Movement::Right,
                            Keysym::Home => Movement::Home,
                            _ => Movement::End,
                        };
                        input.move_caret(m, self.modifiers.shift);
                    }
                    _ if !self.modifiers.ctrl && !self.modifiers.alt && !self.modifiers.logo => {
                        if let Some(s) = event.utf8.as_deref()
                            && s.chars().all(|c| !c.is_control())
                        {
                            input.insert_str(s);
                        }
                    }
                    _ => (),
                }
                return true;
            } else if matches!(k, Keysym::Return | Keysym::KP_Enter | Keysym::space) {
                p.current.unwrap_or(Cancel)
            } else {
                if matches!(
                    k,
                    Keysym::Tab
                        | Keysym::ISO_Left_Tab
                        | Keysym::Up
                        | Keysym::Down
                        | Keysym::Right
                        | Keysym::Left
                ) {
                    let list: Vec<_> = p
                        .actions
                        .iter()
                        .map(|(a, _)| *a)
                        .filter(|a| {
                            !matches!(p.mode, Mode::Menu { sort: true, .. })
                                || matches!(a, Order(_))
                        })
                        .collect();
                    let back = self.modifiers.shift
                        || matches!(k, Keysym::Up | Keysym::Left | Keysym::ISO_Left_Tab);
                    if !list.is_empty() {
                        let n = list.len();
                        let index = list
                            .iter()
                            .position(|a| Some(*a) == p.current)
                            .map_or(if back { n - 1 } else { 0 }, |i| {
                                (i + if back { n - 1 } else { 1 }) % n
                            });
                        p.current = Some(list[index]);
                        p.dirty = true;
                    }
                }
                return true;
            };
            self.desktop_action(action, qh);
            return true;
        }
        if !d.focused || d.press.is_some() {
            return false;
        }
        let action = match k {
            Keysym::Menu | Keysym::F10 if k == Keysym::Menu || self.modifiers.shift => {
                self.desktop_context(None, qh);
                return true;
            }
            Keysym::F2 => Rename,
            Keysym::c | Keysym::C if self.modifiers.ctrl => Copy,
            Keysym::n | Keysym::N if self.modifiers.ctrl && self.modifiers.shift => New,
            Keysym::Delete if self.modifiers.shift => Delete,
            Keysym::Delete => Trash,
            _ => return false,
        };
        self.desktop_action(action, qh);
        true
    }
}

// desktop-v2.css .desk-menu, .desk-confirm and .desk-edit.
impl Popup {
    pub(super) fn editing(&self, i: usize) -> bool {
        matches!(self.mode,Mode::Edit{index,..} if index==i)
    }

    pub(crate) fn is_editing(&self) -> bool {
        matches!(self.mode, Mode::Edit { .. })
    }

    pub(crate) fn edit_input_mut(&mut self) -> Option<&mut TextInput> {
        match &mut self.mode {
            Mode::Edit { input, .. } => Some(input),
            _ => None,
        }
    }

    pub(crate) fn ime_target(&self) -> Option<(&TextInput, [i32; 4])> {
        match (&self.mode, self.ime_rect) {
            (Mode::Edit { input, .. }, Some(rect)) => Some((input, rect)),
            _ => None,
        }
    }

    pub(super) fn draw(
        &mut self,
        d: &Desktop,
        settings: &Settings,
        fonts: &aurora_text::TextRenderer,
        ime: &crate::search_ime::SearchIme,
    ) -> Result<()> {
        use Action::*;
        use OrderingKey::*;
        let theme = Theme::from(settings);
        let (w, h) = d.size;
        let s = settings.text_size.factor();
        let mut targets = Vec::new();
        let mut root = E::column().size(w as f32, h as f32);
        let mut button = |a: Action, node: E| {
            targets.push(a);
            let mut b = node.name(format!("action.{}", targets.len())).interactive();
            if self.current == Some(a) {
                b = b.bg(theme.accent_soft);
                if matches!(a, Cancel | Delete) {
                    b = b.border(theme.focus, 2.);
                }
            }
            b
        };
        let edit_metrics = std::rc::Rc::new(std::cell::Cell::new(None::<(i32, f32)>));
        self.ime_rect = None;
        let style = TextStyle::new(12. * s, 18. * s, "Inter");
        match &mut self.mode {
            Mode::Menu { at, file, sort } => {
                let single = d.selected.len() == 1;
                let mut rows = if *file {
                    vec![
                        (Open, DesktopOpen, "Enter", true),
                        (With, DesktopWith, "", single),
                        (Rename, DesktopRename, "F2", single),
                        (Copy, DesktopCopy, "Ctrl C", true),
                        (Reveal, DesktopReveal, "", true),
                        (Trash, DesktopTrash, "Delete", true),
                    ]
                } else {
                    vec![
                        (New, DesktopNew, "Ctrl Shift N", true),
                        (Terminal, DesktopTerminal, "", true),
                        (Tidy, DesktopTidy, "", !d.cells.is_empty()),
                        (Sort, DesktopSort, "›", true),
                        (
                            Snap,
                            DesktopSnap,
                            if d.layout.free { "" } else { "✓" },
                            true,
                        ),
                        (
                            Align,
                            if d.layout.align_left {
                                DesktopRight
                            } else {
                                DesktopLeft
                            },
                            "",
                            true,
                        ),
                        (Wallpaper, DesktopWallpaper, "", true),
                    ]
                };
                if *file
                    && single
                    && let Some(i) = d.selected.first()
                    && d.files[*i].regular
                    && aurora_common::wallpaper::supported(&d.files[*i].item.path)
                {
                    rows.insert(2, (SetWallpaper, DesktopSetWallpaper, "", true));
                }
                let width = (226. * s).round() as i32;
                // Chromium snaps a CSS border down to whole device pixels.
                let density = self.scene.scale_factor();
                let rule = density.floor().max(1.) / density;
                let mut menu = |rows: Vec<(Action, l10n::Key, &str, bool)>| {
                    let mut panel = E::column()
                        .w(width as f32)
                        .p(6. + rule)
                        .gap(2.)
                        .radius(13.)
                        .bg(theme.glass_strong)
                        .border(theme.glass_border, rule);
                    for (a, label, key, enabled) in rows {
                        if matches!(a, Tidy | Wallpaper | Rename | Reveal) {
                            panel = panel
                                .child(E::box_().h(rule).margin(3., 8., 3., 8.).bg(theme.hairline));
                        }
                        let mut row = E::row()
                            .align_items(LayoutAlignItems::CENTER)
                            .h(30. * s)
                            .gap(12.)
                            .px(10.)
                            .radius(7.)
                            .child(
                                E::text(t(label), style)
                                    .text_color(if enabled { theme.text } else { theme.text_3 })
                                    .flex_1()
                                    .min_w(0.)
                                    .single_line(),
                            );
                        if !key.is_empty() {
                            // Hinting changes mono advances at fractional scales.
                            // Reserve the actual shaped width so the final key is never elided.
                            let mono = TextStyle::new(10. * s, 15. * s, "JetBrains Mono");
                            let advance = fonts.measure_styled_at_scale(key, mono, density).ceil();
                            row = row.child(
                                E::text(key, mono)
                                    .min_w(advance)
                                    .text_color(theme.text_2)
                                    .single_line()
                                    .flex_shrink(0.),
                            );
                        }
                        if enabled {
                            row = button(a, row);
                        }
                        panel = panel.child(row);
                    }
                    panel
                };
                let height = |n: i32, lines: i32| {
                    (12. + 2. * rule
                        + n as f32 * (30. * s)
                        + 2. * (n - 1) as f32
                        + (8. + rule) * lines as f32)
                        .ceil() as i32
                };
                let mut x = if at.0 + width > w - 14 {
                    at.0 - width
                } else {
                    at.0
                };
                x = x.clamp(14, (w - 14 - width).max(14));
                let y =
                    at.1.clamp(46, (h - 14 - height(rows.len() as i32, 2)).max(46));
                if *sort && x + 2 * width + 4 > w - 14 && x < width + 18 {
                    x = (w - 18 - 2 * width).max(14);
                }
                root = root.child(menu(rows).name("desktop.panel").absolute().inset(
                    Some(y as f32),
                    None,
                    None,
                    Some(x as f32),
                ));
                if *sort {
                    let sx = if x + 2 * width + 4 > w - 14 {
                        x - width - 4
                    } else {
                        x + width + 4
                    };
                    let sy = (y + (14. + rule + 3. * (30. * s + 2.)).round() as i32)
                        .min(h - 14 - height(4, 0));
                    let orders = [
                        (Name, DesktopName),
                        (Type, DesktopType),
                        (Modified, DesktopModified),
                        (Size, DesktopSize),
                    ]
                    .into_iter()
                    .map(|(o, label)| {
                        (
                            Order(o),
                            label,
                            if d.layout.sort == o { "✓" } else { "" },
                            true,
                        )
                    })
                    .collect();
                    root = root.child(menu(orders).absolute().inset(
                        Some(sy as f32),
                        None,
                        None,
                        Some(sx as f32),
                    ));
                }
            }
            Mode::Confirm => {
                let mut row = E::row()
                    .gap(10.)
                    .wrap()
                    .justify_content(LayoutJustify::END)
                    .margin(14., 0., 0., 0.);
                for (a, label) in [(Cancel, LaunchCancel), (Delete, DesktopDelete)] {
                    let mut b = button(
                        a,
                        E::row().px(14.).py(7.).radius(8.).child(
                            E::text(t(label), style.weight(WEIGHT_LABEL))
                                .text_color(if a == Delete { [255; 4] } else { theme.text }),
                        ),
                    );
                    if a == Delete {
                        b = b.bg([197, 46, 68, 255]);
                    }
                    row = row.child(b);
                }
                root = root
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(LayoutJustify::CENTER)
                    .bg([2, 5, 6, 115])
                    .child(
                        E::column()
                            .name("desktop.panel")
                            .w(372.)
                            .max_w(w as f32 * 0.9)
                            .gap(8.)
                            .p(23.)
                            .radius(13.)
                            .bg(theme.glass_strong)
                            .border(theme.glass_border, 1.)
                            .child(E::text(
                                t(DesktopPermanent),
                                TextStyle::new(15. * s, 22.5 * s, "Inter").weight(WEIGHT_TITLE),
                            ))
                            .child(E::text(t(DesktopWarning), style).text_color(theme.text_2))
                            .child(row),
                    );
            }
            Mode::Edit { input, index } => {
                let r = d.rect(*index);
                let color = |[r, g, b, a]: [u8; 4]| TextColor::rgba(r, g, b, a);
                let field = InputStyle {
                    font_size: 12. * s,
                    line_height: 16.8 * s,
                    family: "Inter",
                    text: color(theme.text),
                    placeholder: color(theme.text_2),
                    background: color(theme.surface),
                    border: color(theme.accent),
                    accent: color(theme.accent),
                    radius: 5.,
                    padding: 4.,
                };
                let active_ime = ime.is_entered(self.layer.wl_surface());
                let (mut edit, preedit_range) =
                    if active_ime && let Some(preview) = ime.preview(input) {
                        (preview.field, Some(preview.preedit_range))
                    } else {
                        (input.clone(), None)
                    };
                let density = self.scene.scale_factor();
                let metrics_cell = edit_metrics.clone();
                root = root.child(
                    super::view::anchored(r)
                        .padding(72., 0., 0., 0.)
                        .child(button(
                            Apply,
                            E::custom(move |ids, bounds, fonts| {
                                let (node, caret_x) = aurora_ui::scene::text_input_node_at_scale(
                                    ids,
                                    bounds,
                                    fonts.unwrap(),
                                    &mut edit,
                                    &field,
                                    true,
                                    "",
                                    preedit_range.clone(),
                                    Some("desktop.rename"),
                                    density,
                                );
                                metrics_cell.set(Some((caret_x, edit.scroll())));
                                node
                            })
                            .h(16.8 * s + 6.),
                        )),
                );
            }
        }
        let layout = layout_to_scene(root, w, h, Some(fonts));
        if let Some((caret_x, scroll)) = edit_metrics.get() {
            if let Mode::Edit { input, .. } = &mut self.mode {
                input.set_scroll(scroll);
            }
            if let Some(box_r) = layout.rect("desktop.rename") {
                let cx = (box_r.left + caret_x).clamp(box_r.left, box_r.right.max(box_r.left));
                self.ime_rect = Some([cx, box_r.top, 1, box_r.height().max(1)]);
            }
        }
        if let Some(r) = layout.rect("desktop.panel") {
            if let Some(a) = &self.acrylic {
                a.set_region(
                    r.left as f64,
                    r.top as f64,
                    r.width() as f64,
                    r.height() as f64,
                );
            }
            if self.actions.is_empty()
                && let Some(a) = &self.anim
            {
                let (ax, ay) = match &self.mode {
                    Mode::Menu { at, .. } => (
                        (f64::from(at.0) / f64::from(w.max(1))).clamp(0.0, 1.0),
                        (f64::from(at.1) / f64::from(h.max(1))).clamp(0.0, 1.0),
                    ),
                    _ => (
                        (r.left + r.right) as f64 / (2. * w as f64),
                        (r.top + r.bottom) as f64 / (2. * h as f64),
                    ),
                };
                a.set_from_transform(0., 0., 0.94, 0.94, ax, ay);
                a.set_from_opacity(0.);
                a.animate_transform(0., 0., 1., 1., ax, ay, AnimCurve::SpringSnappy, 0);
                a.animate_opacity(1., AnimCurve::EaseStandard, 120);
            }
        }
        self.actions = targets
            .into_iter()
            .enumerate()
            .filter_map(|(i, a)| Some((a, layout.rect(&format!("action.{}", i + 1))?)))
            .collect();
        self.scene.present_node(
            self.layer.wl_surface(),
            &layout.root,
            &theme,
            Some(fonts),
            w,
            h,
        )?;
        if cfg!(debug_assertions) && env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!(
                "desktop-popup lang={} scale={} {:?}",
                settings.language.code(),
                self.scene.scale_120(),
                self.actions
            );
        }
        self.dirty = false;
        Ok(())
    }
}
