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
        match self.popup.as_ref().map(|p| &p.kind) {
            Some(TrayPopupKind::ItemMenu { key, .. }) => Some(key.as_str()),
            _ => None,
        }
    }

    pub fn overflow_open(&self) -> bool {
        matches!(
            self.popup.as_ref().map(|p| &p.kind),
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
        surface.commit();
        self.tray.popup = Some(TrayPopup {
            surface,
            pool,
            acrylic,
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
        if let Some(popup) = self.tray.popup.take() {
            Self::destroy_overlay_acrylic(popup.acrylic);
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
        let focus_color = TextColor::rgba(
            theme.focus[0],
            theme.focus[1],
            theme.focus[2],
            theme.focus[3],
        );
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

        let mut canvas = Canvas::new_transparent(size.0 as i32, size.1 as i32);
        // prototype.html `.tray-menu` / `.tray-overflow-menu` inherit `.app-menu`.
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            w as f32,
            h as f32,
            10.0,
            palette.launcher_bg,
        );
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            w as f32,
            h as f32,
            10.0,
            palette.glass_border,
        );

        let style = TextStyle::new(11.0 * scale, 16.0 * scale, "Inter");
        let popup = self.tray.popup.as_mut().expect("tray popup exists");

        match &popup.kind {
            TrayPopupKind::ItemMenu { entries, .. } => {
                for (index, top, height, is_sep) in ranges {
                    let Some(entry) = entries.get(index) else {
                        continue;
                    };
                    if is_sep {
                        canvas.fill_rect(
                            x + inset + 4,
                            top + height / 2,
                            (w - 2 * (inset + 4)).max(1),
                            1,
                            palette.hairline,
                        );
                        continue;
                    }
                    let selected = entry.enabled && selected_idx == Some(index);
                    let color = if !entry.enabled {
                        let [r, g, b, a] = palette.text.as_rgba();
                        TextColor::rgba(r, g, b, ((u32::from(a) * 42) / 100) as u8)
                    } else if selected {
                        let accent = palette.accent;
                        canvas.fill_rounded_rect(
                            (x + inset) as f32,
                            top as f32,
                            (w - 2 * inset) as f32,
                            height as f32,
                            6.0,
                            TextColor::rgba(accent.r(), accent.g(), accent.b(), 36),
                        );
                        if keyboard_focus {
                            for ring in [0.0, 1.0] {
                                canvas.stroke_rounded_rect(
                                    (x + inset) as f32 + ring,
                                    top as f32 + ring,
                                    (w - 2 * inset) as f32 - 2.0 * ring,
                                    height as f32 - 2.0 * ring,
                                    6.0 - ring,
                                    focus_color,
                                );
                            }
                        }
                        accent
                    } else {
                        palette.text
                    };
                    let max_w = (w - 2 * (inset + 8)).max(1) as f32;
                    let bitmap =
                        self.text
                            .rasterize_styled(&entry.label, style, color.as_rgba(), max_w);
                    canvas.blend_bitmap(
                        &bitmap,
                        x + inset + 8,
                        top + (height - style.line_height.ceil() as i32) / 2,
                    );
                }
            }
            TrayPopupKind::Overflow { items } => {
                for (index, top, height, _) in ranges {
                    let Some(item) = items.get(index) else {
                        continue;
                    };
                    let selected = selected_idx == Some(index);
                    let color = if selected {
                        let accent = palette.accent;
                        canvas.fill_rounded_rect(
                            (x + inset) as f32,
                            top as f32,
                            (w - 2 * inset) as f32,
                            height as f32,
                            6.0,
                            TextColor::rgba(accent.r(), accent.g(), accent.b(), 36),
                        );
                        if keyboard_focus {
                            for ring in [0.0, 1.0] {
                                canvas.stroke_rounded_rect(
                                    (x + inset) as f32 + ring,
                                    top as f32 + ring,
                                    (w - 2 * inset) as f32 - 2.0 * ring,
                                    height as f32 - 2.0 * ring,
                                    6.0 - ring,
                                    focus_color,
                                );
                            }
                        }
                        accent
                    } else {
                        palette.text
                    };
                    let icon_x = x + inset + 8;
                    let icon_y = top + (height - 16) / 2;
                    if let Some(Some(image)) = overflow_icons.get(index) {
                        let resized = if image.width == 16 && image.height == 16 {
                            image.clone()
                        } else {
                            resize_icon(image, 16, 16)
                        };
                        blit_rgba(&mut canvas, &resized, icon_x, icon_y, 16, 16);
                    } else {
                        let tint = TILE_TINTS[icon_tint(&item.title)];
                        canvas.fill_rounded_rect(
                            icon_x as f32,
                            icon_y as f32,
                            16.0,
                            16.0,
                            4.0,
                            TextColor::rgba(tint.0, tint.1, tint.2, 255),
                        );
                    }
                    let text_x = icon_x + 16 + 7;
                    let max_w = (x + w - inset - 8 - text_x).max(1) as f32;
                    let bitmap =
                        self.text
                            .rasterize_styled(&item.title, style, color.as_rgba(), max_w);
                    canvas.blend_bitmap(
                        &bitmap,
                        text_x,
                        top + (height - style.line_height.ceil() as i32) / 2,
                    );
                }
            }
        }

        if let Some(acrylic) = &popup.acrylic {
            acrylic.set_enabled(i32::from(!self.settings.opaque_panels()));
        }
        Self::submit_pixels(
            &popup.surface,
            &mut popup.pool,
            size.0 as i32,
            size.1 as i32,
            canvas,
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
