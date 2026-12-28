//! Third-party SNI system tray state and dropdown menus (`.app-tray`,
//! `.tray-menu`, `.tray-overflow-menu` from `docs/system-tray.md`).

use super::*;

/// Kind of open ribbon tray dropdown.
enum TrayPopupKind {
    ItemMenu {
        key: String,
        entries: Vec<aurora_sni::MenuEntry>,
    },
    Overflow {
        items: Vec<aurora_sni::TrayItem>,
    },
}

pub(super) struct TrayPopup {
    surface: LayerSurface,
    pool: SlotPool,
    acrylic: Option<OrgAuroraAcrylicV1>,
    anim: Option<OrgAuroraSurfaceAnimV1>,
    anchor_norm: (f64, f64),
    pub(super) closing: bool,
    output: wl_output::WlOutput,
    anchor_right_x: i32,
    region: Region,
    size: (u32, u32),
    scale: f32,
    kind: TrayPopupKind,
    selected: Option<usize>,
    keyboard_focus: bool,
    configured: bool,
}

impl TrayPopup {
    fn selectable_indices(&self) -> Vec<usize> {
        match &self.kind {
            TrayPopupKind::ItemMenu { entries, .. } => entries
                .iter()
                .enumerate()
                .filter(|(_, e)| !e.is_separator && e.enabled)
                .map(|(i, _)| i)
                .collect(),
            TrayPopupKind::Overflow { items } => (0..items.len()).collect(),
        }
    }

    fn row_y_ranges(&self) -> Vec<(usize, i32, i32, bool)> {
        let inset = chrome::APP_MENU_INSET;
        let row_h = chrome::app_menu_row_height(self.scale);
        let mut y = self.region.y as i32 + inset;
        let mut ranges = Vec::new();
        match &self.kind {
            TrayPopupKind::ItemMenu { entries, .. } => {
                for (index, entry) in entries.iter().enumerate() {
                    if entry.is_separator {
                        ranges.push((index, y, chrome::MENU_SEPARATOR_HEIGHT, true));
                        y += chrome::MENU_SEPARATOR_HEIGHT;
                    } else {
                        ranges.push((index, y, row_h, false));
                        y += row_h;
                    }
                }
            }
            TrayPopupKind::Overflow { items } => {
                for index in 0..items.len() {
                    ranges.push((index, y, row_h, false));
                    y += row_h;
                }
            }
        }
        ranges
    }

    fn hit_row(&self, x: f64, y: f64) -> Option<usize> {
        let inset = f64::from(chrome::APP_MENU_INSET);
        if x < self.region.x + inset || x >= self.region.x + self.region.width - inset {
            return None;
        }
        let yi = y as i32;
        for (index, top, height, is_sep) in self.row_y_ranges() {
            if !is_sep && (top..top + height).contains(&yi) {
                return Some(index);
            }
        }
        None
    }
}

#[derive(Default)]
pub(super) struct TrayState {
    pub items: Vec<aurora_sni::TrayItem>,
    pub handle: Option<aurora_sni::WatchHandle>,
    pub popup: Option<TrayPopup>,
}

impl TrayState {
    pub fn active_item_key(&self) -> Option<&str> {
        match self.popup.as_ref().filter(|p| !p.closing).map(|p| &p.kind) {
            Some(TrayPopupKind::ItemMenu { key, .. }) => Some(key.as_str()),
            _ => None,
        }
    }

    pub fn overflow_open(&self) -> bool {
        matches!(
            self.popup.as_ref().filter(|p| !p.closing).map(|p| &p.kind),
            Some(TrayPopupKind::Overflow { .. })
        )
    }
}

impl Shell {
    pub(super) fn handle_sni_items(&mut self, items: Vec<aurora_sni::TrayItem>) {
        let titles: Vec<&str> = items.iter().map(|i| i.title.as_str()).collect();
        eprintln!("SNI tray updated count={} items={:?}", items.len(), titles);
        if let Some(active_key) = self.tray.active_item_key().map(str::to_owned)
            && !items.iter().any(|item| item.key == active_key)
        {
            self.close_tray_menu();
        }
        self.tray.items = items;
        if let Err(err) = self.refresh_dock() {
            eprintln!("dock refresh after SNI update failed: {err:?}");
        }
        self.dirty = true;
    }

    /// Resolve an icon for one SNI item: explicit `IconPixmap`, then `IconName`,
    /// then any matching installed desktop app icon.
    pub(super) fn tray_icon_for_item(&mut self, item: &aurora_sni::TrayItem) -> Option<IconImage> {
        if let Some(pixmap) = &item.pixmap {
            return Some(IconImage {
                width: pixmap.width,
                height: pixmap.height,
                pixels: pixmap.pixels.clone(),
            });
        }
        if let Some(name) = &item.icon_name
            && let Some(path) = aurora_apps::icon_for_size(name, &self.data_dirs, 16)
            && let Some(icon) = load_icon(&path, 16)
        {
            return Some(icon);
        }
        if !item.id.is_empty()
            && let Some(index) = self.app_index(&item.id)
            && let Some(icon) = self.app_icon_at(index, 16)
        {
            return Some(icon);
        }
        None
    }

    /// Find an active SNI tray item belonging to `app_id`, matching either a
    /// tracked launched process tree or the app's identifier / display name.
    pub(super) fn matching_sni_item_for_app(&self, app_id: &str) -> Option<&aurora_sni::TrayItem> {
        let canonical = chrome::canonical_app_id(app_id).to_ascii_lowercase();
        let display = self.dock_app_name(app_id).to_ascii_lowercase();
        let tracked_pids = self.tracked_pids_for_app(app_id);

        if let Some(item) = self.tray.items.iter().find(|item| {
            item.pid
                .is_some_and(|pid| tracked_pids.iter().any(|&p| pid_belongs_to(pid, p)))
        }) {
            return Some(item);
        }

        // Fallback name matching (handles apps launched externally or across
        // Flatpak / bwrap PID namespaces where GetConnectionUnixProcessID
        // reports xdg-dbus-proxy's PID rather than the launcher PID).
        let short_id = canonical.rsplit('.').next().unwrap_or(&canonical);
        self.tray.items.iter().find(|item| {
            let item_id = item.id.to_ascii_lowercase();
            let item_title = item.title.to_ascii_lowercase();
            (!short_id.is_empty()
                && short_id.len() >= 3
                && (item_id.contains(short_id) || item_title.contains(short_id)))
                || (!display.is_empty()
                    && (item_title == display
                        || item_title.contains(&display)
                        || display.contains(&item_title)))
        })
    }

    pub(super) fn activate_tray_item(
        &mut self,
        key: &str,
        x: i32,
        y: i32,
        output: &wl_output::WlOutput,
        anchor_right_x: i32,
        qh: &QueueHandle<Self>,
    ) {
        let item_is_menu = self
            .tray
            .items
            .iter()
            .find(|item| item.key == key)
            .is_some_and(|item| item.item_is_menu);
        if item_is_menu {
            if let Err(err) = self.open_tray_menu(key, output, anchor_right_x, qh) {
                eprintln!("could not open tray menu: {err:#}");
            }
            return;
        }
        self.close_tray_menu();
        if let Some(handle) = &self.tray.handle
            && let Err(err) = handle.activate(key, x, y)
        {
            eprintln!("SNI activate failed: {err:#}");
        }
    }

    pub(super) fn open_tray_menu(
        &mut self,
        key: &str,
        output: &wl_output::WlOutput,
        anchor_right_x: i32,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        let already_same = self.tray.active_item_key() == Some(key);
        self.close_tray_menu();
        self.close_ime_menu();
        self.close_app_menu();
        self.close_dock_windows();
        self.close_calendar();
        if already_same {
            return Ok(());
        }
        let Some(handle) = self.tray.handle.as_ref() else {
            return Ok(());
        };
        let entries = handle.fetch_menu(key)?;
        if entries.is_empty() {
            return Ok(());
        }
        let rows = entries.iter().filter(|e| !e.is_separator).count();
        let seps = entries.iter().filter(|e| e.is_separator).count();
        self.spawn_tray_popup(
            output,
            anchor_right_x,
            rows,
            seps,
            "aurora-tray-menu",
            TrayPopupKind::ItemMenu {
                key: key.to_string(),
                entries,
            },
            qh,
        )
    }

    pub(super) fn open_tray_overflow(
        &mut self,
        output: &wl_output::WlOutput,
        anchor_right_x: i32,
        cap: usize,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        let already_open = self.tray.overflow_open();
        self.close_tray_menu();
        self.close_ime_menu();
        self.close_app_menu();
        self.close_dock_windows();
        self.close_calendar();
        if already_open || self.tray.items.len() <= cap {
            return Ok(());
        }
        let items = self.tray.items[cap..].to_vec();
        let rows = items.len();
        self.spawn_tray_popup(
            output,
            anchor_right_x,
            rows,
            0,
            "aurora-tray-overflow",
            TrayPopupKind::Overflow { items },
            qh,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_tray_popup(
        &mut self,
        output: &wl_output::WlOutput,
        anchor_right_x: i32,
        rows: usize,
        separators: usize,
        namespace: &str,
        kind: TrayPopupKind,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        self.drop_tray_popup_immediate();
        let size = self
            .docks
            .iter()
            .find(|dock| &dock.output == output)
            .map(|dock| dock.size)
            .unwrap_or(self.screen_size);
        let scale = self.settings.text_size.factor();
        let region = chrome::tray_menu_region(
            anchor_right_x,
            size.0 as i32,
            size.1 as i32,
            rows,
            separators,
            scale,
        );
        let pool = SlotPool::new(size.0 as usize * size.1 as usize * 4, &self.shm)?;
        let surface = self.layer_shell.create_layer_surface(
            qh,
            self.compositor_state.create_surface(qh),
            Layer::Overlay,
            Some(namespace),
            Some(output),
        );
        surface.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT | Anchor::BOTTOM);
        surface.set_size(0, 0);
        surface.set_exclusive_zone(0);
        surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        let acrylic = self.create_acrylic(
            surface.wl_surface(),
            qh,
            region.x,
            region.y,
            region.width,
            region.height,
            10.0,
        );
        let anchor_norm = (
            (f64::from(anchor_right_x) / f64::from(size.0.max(1))).clamp(0.0, 1.0),
            (region.y / f64::from(size.1.max(1))).clamp(0.0, 1.0),
        );
        let anim = (!self.settings.reduce_motion)
            .then(|| self.create_surface_anim(surface.wl_surface(), AnimTarget::TrayPopup, qh))
            .flatten();
        if let Some(a) = anim.as_ref() {
            a.set_from_transform(0.0, -4.0, 0.94, 0.94, anchor_norm.0, anchor_norm.1);
            a.set_from_opacity(0.0);
            a.animate_transform(
                0.0,
                0.0,
                1.0,
                1.0,
                anchor_norm.0,
                anchor_norm.1,
                AnimCurve::SpringSnappy,
                0,
            );
            a.animate_opacity(1.0, AnimCurve::EaseStandard, 120);
        }
        surface.commit();
        self.tray.popup = Some(TrayPopup {
            surface,
            pool,
            acrylic,
            anim,
            anchor_norm,
            closing: false,
            output: output.clone(),
            anchor_right_x,
            region,
            size,
            scale,
            kind,
            selected: None,
            keyboard_focus: false,
            configured: false,
        });
        self.dirty = true;
        Ok(())
    }

    pub(super) fn close_tray_menu(&mut self) {
        let reduce = self.settings.reduce_motion;
        if let Some(popup) = self.tray.popup.as_mut()
            && !reduce
            && !popup.closing
            && let Some(a) = popup.anim.as_ref()
        {
            popup.closing = true;
            popup
                .surface
                .set_keyboard_interactivity(KeyboardInteractivity::None);
            a.animate_transform(
                0.0,
                -4.0,
                0.94,
                0.94,
                popup.anchor_norm.0,
                popup.anchor_norm.1,
                AnimCurve::SpringSnappy,
                0,
            );
            a.animate_opacity(0.0, AnimCurve::EaseStandard, 120);
            popup.surface.commit();
            self.dirty = true;
            return;
        }
        if let Some(popup) = self.tray.popup.take() {
            Self::destroy_overlay_acrylic(popup.acrylic);
            Self::destroy_surface_anim(popup.anim);
            self.dirty = true;
        }
    }

    pub(super) fn drop_tray_popup_immediate(&mut self) {
        if let Some(popup) = self.tray.popup.take() {
            Self::destroy_overlay_acrylic(popup.acrylic);
            Self::destroy_surface_anim(popup.anim);
            self.dirty = true;
        }
    }

    pub(super) fn tray_menu_matches(&self, surface: &wl_surface::WlSurface) -> bool {
        self.tray
            .popup
            .as_ref()
            .is_some_and(|popup| popup.surface.wl_surface() == surface)
    }

    pub(super) fn configure_tray_menu(
        &mut self,
        surface: &wl_surface::WlSurface,
        new_size: (u32, u32),
    ) -> bool {
        let Some(popup) = self.tray.popup.as_mut() else {
            return false;
        };
        if popup.surface.wl_surface() != surface {
            return false;
        }
        if new_size.0 > 0 && new_size.1 > 0 {
            popup.size = new_size;
        }
        popup.configured = true;
        if let Err(err) = self.draw_tray_menu() {
            eprintln!("tray menu draw failed: {err:?}");
        }
        true
    }

    pub(super) fn draw_tray_menu(&mut self) -> Result<()> {
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let Some(popup) = self.tray.popup.as_ref().filter(|p| p.configured) else {
            return Ok(());
        };
        let (x, y) = (popup.region.x as i32, popup.region.y as i32);
        let w = popup.region.width as i32;
        let h = popup.region.height as i32;
        let inset = chrome::APP_MENU_INSET;
        let scale = popup.scale;
        let size = popup.size;
        let selected_idx = popup.selected;
        let keyboard_focus = popup.keyboard_focus;
        let ranges = popup.row_y_ranges();
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            let kind_name = match &popup.kind {
                TrayPopupKind::ItemMenu { .. } => "tray.menu",
                TrayPopupKind::Overflow { .. } => "tray.overflow",
            };
            eprintln!("layout name={kind_name} x={x} y={y} w={w} h={h}");
            for &(index, top, height, is_sep) in &ranges {
                let tag = if is_sep { "sep" } else { "row" };
                eprintln!(
                    "layout name={kind_name}.{tag}.{index} x={} y={top} w={} h={height}",
                    x + inset,
                    w - 2 * inset,
                );
            }
        }

        // Pre-resolve overflow icons before mutably borrowing `self.tray.popup`.
        let overflow_icons: Vec<Option<IconImage>> = match &popup.kind {
            TrayPopupKind::Overflow { items } => {
                let cloned = items.clone();
                cloned
                    .iter()
                    .map(|item| self.tray_icon_for_item(item))
                    .collect()
            }
            TrayPopupKind::ItemMenu { .. } => Vec::new(),
        };

        let size = (size.0 as i32, size.1 as i32);
        let style = TextStyle::new(11.0 * scale, 16.0 * scale, "Inter");
        let row_h = chrome::app_menu_row_height(scale);
        let popup = self.tray.popup.as_mut().expect("tray popup exists");

        // prototype.html .tray-menu / .tray-overflow-menu inherit .app-menu:
        // laid out with `taffy` Flex directly outputting `aurora_scene::Node`.
        use aurora_ui::flex::{Element as E, LayoutAlignItems, layout_to_scene};
        let mut menu_col = E::column()
            .name("tray.card")
            .size(w as f32, h as f32)
            .p(inset as f32)
            .radius(10.0)
            .bg(palette.launcher_bg.as_rgba())
            .border(palette.glass_border.as_rgba(), 1.0)
            .absolute()
            .inset(Some(y as f32), None, None, Some(x as f32));

        let row_count = match &popup.kind {
            TrayPopupKind::ItemMenu { entries, .. } => entries.len(),
            TrayPopupKind::Overflow { items } => items.len(),
        };
        for index in 0..row_count {
            let is_sep = matches!(
                &popup.kind,
                TrayPopupKind::ItemMenu { entries, .. } if entries[index].is_separator
            );
            if is_sep {
                menu_col = menu_col.child(
                    E::column()
                        .name(format!("row.{index}"))
                        .w_full()
                        .h(chrome::MENU_SEPARATOR_HEIGHT as f32)
                        .px(4.0)
                        .justify_content(aurora_ui::flex::LayoutJustify::CENTER)
                        .child(E::box_().w_full().h(1.0).bg(palette.hairline.as_rgba())),
                );
                continue;
            }
            let (label, enabled, overflow) = match &popup.kind {
                TrayPopupKind::ItemMenu { entries, .. } => {
                    let entry = &entries[index];
                    (entry.label.clone(), entry.enabled, false)
                }
                TrayPopupKind::Overflow { items } => (items[index].title.clone(), true, true),
            };
            let is_selected = enabled && selected_idx == Some(index);
            let accent = palette.accent.as_rgba();
            let ink = if !enabled {
                dock::scale_alpha(palette.text.as_rgba(), 0.42)
            } else if is_selected {
                accent
            } else {
                palette.text.as_rgba()
            };
            let mut row_el = E::row()
                .name(format!("row.{index}"))
                .w_full()
                .h(row_h as f32)
                .px(8.0)
                .gap(7.0)
                .radius(6.0)
                .align_items(LayoutAlignItems::CENTER);
            row_el.interactive = enabled;
            if is_selected {
                row_el = row_el.bg([accent[0], accent[1], accent[2], 36]);
                if keyboard_focus {
                    row_el = row_el.border(theme.focus, 2.0);
                }
            }
            if overflow {
                let mut icon_box = E::row()
                    .size(16.0, 16.0)
                    .flex_shrink(0.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(aurora_ui::flex::LayoutJustify::CENTER);
                if let Some(Some(image)) = overflow_icons.get(index) {
                    let img_scale = 16.0 / image.width.max(image.height).max(1) as f32;
                    let iw = (image.width as f32 * img_scale).round().max(1.0);
                    let ih = (image.height as f32 * img_scale).round().max(1.0);
                    icon_box = icon_box.child(E::image(dock::rgba_icon(image)).size(iw, ih));
                } else {
                    let tint = TILE_TINTS[icon_tint(&label)];
                    icon_box = icon_box.radius(4.0).bg([tint.0, tint.1, tint.2, 255]);
                }
                row_el = row_el.child(icon_box);
            }
            row_el = row_el.child(
                E::label(
                    aurora_scene::Label::new(label, style)
                        .color(ink)
                        .align(aurora_scene::TextAlign::Left)
                        .single_line()
                        .vertical_center(),
                )
                .flex_1()
                .min_w(1.0)
                .h_full(),
            );
            menu_col = menu_col.child(row_el);
        }

        let root_el = E::box_()
            .size(size.0 as f32, size.1 as f32)
            .relative()
            .semantics(aurora_scene::Semantics::new("menu", "tray-menu"))
            .child(menu_col);
        let out = layout_to_scene(root_el, size.0, size.1, Some(self.ribbon_text.engine()));

        if let Some(acrylic) = &popup.acrylic {
            acrylic.set_enabled(i32::from(!self.settings.opaque_panels()));
        }
        dock::submit_scene(
            &popup.surface,
            &mut popup.pool,
            self.ribbon_text.engine(),
            &theme,
            &out.root,
            size,
            1.0,
        )
    }

    pub(super) fn tray_menu_pointer(&mut self, event: &PointerEvent, qh: &QueueHandle<Self>) {
        let Some(popup) = self.tray.popup.as_mut() else {
            return;
        };
        let (x, y) = event.position;
        let row = popup.hit_row(x, y);
        let row = row.filter(|idx| popup.selectable_indices().contains(idx));
        match event.kind {
            PointerEventKind::Motion { .. } | PointerEventKind::Enter { .. }
                if popup.selected != row =>
            {
                popup.selected = row;
                popup.keyboard_focus = false;
                if let Err(err) = self.draw_tray_menu() {
                    eprintln!("tray menu redraw failed: {err:?}");
                }
            }
            PointerEventKind::Press { button: 0x110, .. } => {
                if let Some(idx) = row {
                    self.activate_tray_popup_row(idx, qh);
                } else {
                    self.close_tray_menu();
                }
            }
            PointerEventKind::Press { button: 0x111, .. } => {
                if let Some(idx) = row {
                    // Right-clicking an item in the overflow menu opens its DBusMenu.
                    let overflow_target = match &popup.kind {
                        TrayPopupKind::Overflow { items } => items.get(idx).map(|item| {
                            (item.key.clone(), popup.output.clone(), popup.anchor_right_x)
                        }),
                        TrayPopupKind::ItemMenu { .. } => None,
                    };
                    if let Some((key, output, anchor_right_x)) = overflow_target {
                        if let Err(err) = self.open_tray_menu(&key, &output, anchor_right_x, qh) {
                            eprintln!("could not open overflow item menu: {err:#}");
                        }
                    } else {
                        self.close_tray_menu();
                    }
                } else {
                    self.close_tray_menu();
                }
            }
            PointerEventKind::Press { .. } => self.close_tray_menu(),
            _ => {}
        }
    }

    pub(super) fn tray_menu_key(&mut self, keysym: Keysym, qh: &QueueHandle<Self>) -> bool {
        let Some(popup) = self.tray.popup.as_mut() else {
            return false;
        };
        match keysym {
            Keysym::Escape => self.close_tray_menu(),
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                let selectable = popup.selectable_indices();
                let target = popup.selected.or_else(|| selectable.first().copied());
                if let Some(idx) = target {
                    self.activate_tray_popup_row(idx, qh);
                } else {
                    self.close_tray_menu();
                }
            }
            Keysym::Up | Keysym::Down | Keysym::Tab | Keysym::ISO_Left_Tab => {
                let selectable = popup.selectable_indices();
                if selectable.is_empty() {
                    return true;
                }
                let backward = matches!(keysym, Keysym::Up | Keysym::ISO_Left_Tab)
                    || keysym == Keysym::Tab && self.modifiers.shift;
                let next = match popup
                    .selected
                    .and_then(|sel| selectable.iter().position(|&i| i == sel))
                {
                    Some(pos) => {
                        let len = selectable.len();
                        selectable[if backward {
                            (pos + len - 1) % len
                        } else {
                            (pos + 1) % len
                        }]
                    }
                    None => {
                        if backward {
                            *selectable.last().unwrap()
                        } else {
                            selectable[0]
                        }
                    }
                };
                popup.selected = Some(next);
                popup.keyboard_focus = true;
                if let Err(err) = self.draw_tray_menu() {
                    eprintln!("tray menu redraw failed: {err:?}");
                }
            }
            _ => {}
        }
        true
    }

    fn activate_tray_popup_row(&mut self, row: usize, qh: &QueueHandle<Self>) {
        let Some(popup) = self.tray.popup.as_ref() else {
            return;
        };
        enum Action {
            TriggerMenu {
                key: String,
                menu_id: i32,
            },
            ActivateItem {
                key: String,
                output: wl_output::WlOutput,
                anchor_right_x: i32,
            },
        }
        let action = match &popup.kind {
            TrayPopupKind::ItemMenu { key, entries } => entries.get(row).and_then(|e| {
                (!e.is_separator && e.enabled).then(|| Action::TriggerMenu {
                    key: key.clone(),
                    menu_id: e.id,
                })
            }),
            TrayPopupKind::Overflow { items } => items.get(row).map(|item| Action::ActivateItem {
                key: item.key.clone(),
                output: popup.output.clone(),
                anchor_right_x: popup.anchor_right_x,
            }),
        };
        self.close_tray_menu();
        match action {
            Some(Action::TriggerMenu { key, menu_id }) => {
                if let Some(handle) = &self.tray.handle
                    && let Err(err) = handle.trigger_menu_item(&key, menu_id)
                {
                    eprintln!("SNI menu trigger failed: {err:#}");
                }
            }
            Some(Action::ActivateItem {
                key,
                output,
                anchor_right_x,
            }) => {
                self.activate_tray_item(&key, 0, 0, &output, anchor_right_x, qh);
            }
            None => {}
        }
    }
}

/// Walk `/proc/<pid>/stat` parent links (bounded to 16 hops) to test whether
/// `pid` is `ancestor` or one of its descendants.
fn pid_belongs_to(mut pid: u32, ancestor: u32) -> bool {
    for _ in 0..16 {
        if pid == ancestor {
            return true;
        }
        if pid <= 1 {
            return false;
        }
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            return false;
        };
        let Some(after_comm) = stat.rsplit_once(')') else {
            return false;
        };
        let mut fields = after_comm.1.split_whitespace();
        let _state = fields.next();
        let Some(ppid) = fields.next().and_then(|s| s.parse::<u32>().ok()) else {
            return false;
        };
        if ppid == pid {
            return false;
        }
        pid = ppid;
    }
    false
}
