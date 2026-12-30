//! Third-party SNI system tray state and dropdown menus (`.app-tray`,
//! `.tray-menu`, `.tray-overflow-menu` from `docs/system-tray.md`).

use super::*;
#[path = "tray_menu.rs"]
mod menu;
use aurora_sni::MenuEntry;
use menu::Panel;
struct PendingMenu {
    parent: usize,
    row: usize,
    focus: bool,
    reply: std::sync::mpsc::Receiver<Result<Vec<MenuEntry>>>,
    deadline: Instant,
}

/// Kind of open ribbon tray dropdown.
enum TrayPopupKind {
    ItemMenu { key: String },
    Overflow { items: Vec<aurora_sni::TrayItem> },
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
    panels: Vec<Panel>,
    pending: Option<PendingMenu>,
    size: (u32, u32),
    scale: f32,
    kind: TrayPopupKind,
    keyboard_focus: bool,
    configured: bool,
}

impl TrayPopup {
    fn hit(&self, x: f64, y: f64) -> Option<(usize, usize)> {
        let depth = self.panels.iter().rposition(|p| p.region.contains(x, y))?;
        let panel = &self.panels[depth];
        let row = panel.rows.iter().position(|r| r.contains(x, y))?;
        Some((depth, row))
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
        self.spawn_tray_popup(
            output,
            anchor_right_x,
            entries,
            "aurora-tray-menu",
            TrayPopupKind::ItemMenu {
                key: key.to_string(),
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
        let entries = items
            .iter()
            .map(|item| MenuEntry {
                id: 0,
                label: item.title.clone(),
                enabled: true,
                is_separator: false,
                toggle_state: -1,
                submenu: false,
                children: Vec::new(),
            })
            .collect();
        self.spawn_tray_popup(
            output,
            anchor_right_x,
            entries,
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
        entries: Vec<MenuEntry>,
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
        let panel = Panel::new(entries);
        let region = panel.bounds(anchor_right_x, size, scale);
        let pool = SlotPool::new(size.0 as usize * size.1 as usize * 4, &self.shm)?;
        let surface = self.create_layer_surface(qh, Layer::Overlay, Some(namespace), Some(output));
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
            panels: vec![panel],
            pending: None,
            size,
            scale,
            kind,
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

        let popup = self.tray.popup.as_mut().unwrap();
        let size = (popup.size.0 as i32, popup.size.1 as i32);
        let root = menu::scene(
            popup,
            &palette,
            &theme,
            &overflow_icons,
            self.ribbon_text.engine(),
        );
        if let Some(acrylic) = &popup.acrylic {
            acrylic.set_enabled(i32::from(!self.settings.opaque_panels()));
        }
        dock::submit_scene(
            &popup.surface,
            &mut popup.pool,
            self.ribbon_text.engine(),
            &theme,
            &root,
            size,
            1.0,
        )
    }

    pub(super) fn tray_pending_delay(&self) -> Option<Duration> {
        self.tray
            .popup
            .as_ref()
            .filter(|p| !p.closing)?
            .pending
            .as_ref()
            .map(|_| Duration::from_millis(16))
    }

    pub(super) fn poll_tray_menu(&mut self) {
        let Some(popup) = self.tray.popup.as_mut().filter(|p| !p.closing) else {
            return;
        };
        let Some(pending) = popup.pending.take() else {
            return;
        };
        let entries = match pending.reply.try_recv() {
            Ok(Ok(entries)) => entries,
            Err(std::sync::mpsc::TryRecvError::Empty) if Instant::now() < pending.deadline => {
                popup.pending = Some(pending);
                return;
            }
            _ => popup.panels[pending.parent].entries[pending.row]
                .children
                .clone(),
        };
        if !entries.is_empty() {
            let mut panel = Panel::new(entries);
            if pending.focus {
                panel.step(false);
            }
            popup.panels.push(panel);
            self.redraw_tray_popup();
        }
    }

    fn redraw_tray_popup(&mut self) {
        if let Err(err) = self.draw_tray_menu() {
            eprintln!("tray menu redraw failed: {err:?}");
        }
    }

    fn select_tray_row(&mut self, depth: usize, row: usize, expand: bool, keyboard: bool) {
        let Some(popup) = self.tray.popup.as_mut() else {
            return;
        };
        let panel = &popup.panels[depth];
        let selected = panel.selectable(row).then_some(row);
        if selected == panel.selected
            && !keyboard
            && !popup.keyboard_focus
            && (!expand
                || popup.panels.len() > depth + 1
                || popup.pending.is_some()
                || !panel.entries[row].submenu)
        {
            return;
        }
        popup.pending = None;
        popup.panels.truncate(depth + 1);
        popup.keyboard_focus = keyboard;
        let panel = &mut popup.panels[depth];
        panel.selected = selected;
        let entry = &panel.entries[row];
        if expand
            && selected.is_some()
            && entry.submenu
            && depth < 7
            && let TrayPopupKind::ItemMenu { key } = &popup.kind
            && let Some(handle) = &self.tray.handle
            && let Ok(reply) = handle.request_menu(key, entry.id)
        {
            popup.pending = Some(PendingMenu {
                parent: depth,
                row,
                focus: keyboard,
                reply,
                deadline: Instant::now() + Duration::from_millis(1500),
            });
        }
        self.redraw_tray_popup();
    }

    pub(super) fn tray_menu_pointer(&mut self, event: &PointerEvent, qh: &QueueHandle<Self>) {
        let Some(popup) = self.tray.popup.as_mut().filter(|p| !p.closing) else {
            return;
        };
        let (x, y) = event.position;
        let target = popup.hit(x, y);
        match event.kind {
            PointerEventKind::Motion { .. } | PointerEventKind::Enter { .. } => {
                if let Some((depth, row)) = target {
                    self.select_tray_row(depth, row, true, false);
                } else if !popup.panels.iter().any(|p| p.region.contains(x, y)) {
                    popup.panels.truncate(1);
                    popup.pending = None;
                    popup.panels[0].selected = None;
                    popup.keyboard_focus = false;
                    self.redraw_tray_popup();
                }
            }
            PointerEventKind::Axis { vertical, .. } => {
                if let Some(depth) = popup
                    .panels
                    .iter()
                    .rposition(|p| p.region.contains(x, y) && p.max_offset > 0)
                {
                    let panel = &mut popup.panels[depth];
                    let delta = if vertical.absolute == 0. {
                        vertical.discrete * chrome::app_menu_row_height(popup.scale)
                    } else {
                        vertical.absolute.round() as i32
                    };
                    panel.offset = panel
                        .offset
                        .saturating_add(delta)
                        .clamp(0, panel.max_offset);
                    panel.selected = None;
                    popup.panels.truncate(depth + 1);
                    popup.pending = None;
                    self.redraw_tray_popup();
                }
            }
            PointerEventKind::Press { button: 0x110, .. } => {
                if let Some((depth, row)) = target {
                    self.activate_tray_popup_row(depth, row, false, qh);
                } else if !popup.panels.iter().any(|p| p.region.contains(x, y)) {
                    self.close_tray_menu();
                }
            }
            PointerEventKind::Press { button: 0x111, .. } => {
                if let Some((_, row)) = target
                    && let TrayPopupKind::Overflow { items } = &popup.kind
                {
                    let (key, output, right) = (
                        items[row].key.clone(),
                        popup.output.clone(),
                        popup.anchor_right_x,
                    );
                    if let Err(err) = self.open_tray_menu(&key, &output, right, qh) {
                        eprintln!("could not open overflow item menu: {err:#}");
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
        let Some(popup) = self.tray.popup.as_mut().filter(|p| !p.closing) else {
            return false;
        };
        let depth = popup.panels.len() - 1;
        match keysym {
            Keysym::Escape | Keysym::Left => {
                if popup.pending.take().is_none() {
                    if depth > 0 {
                        popup.panels.pop();
                    } else if keysym == Keysym::Escape {
                        self.close_tray_menu();
                        return true;
                    }
                }
                popup.keyboard_focus = true;
                self.redraw_tray_popup();
            }
            Keysym::Up | Keysym::Down | Keysym::Tab | Keysym::ISO_Left_Tab => {
                let backward = matches!(keysym, Keysym::Up | Keysym::ISO_Left_Tab)
                    || keysym == Keysym::Tab && self.modifiers.shift;
                popup.pending = None;
                popup.panels[depth].step(backward);
                popup.keyboard_focus = true;
                self.redraw_tray_popup();
            }
            Keysym::Right | Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                let panel = &mut popup.panels[depth];
                if panel.selected.is_none() {
                    panel.step(false);
                }
                if let Some(row) = panel.selected
                    && (keysym != Keysym::Right || panel.entries[row].submenu)
                {
                    self.activate_tray_popup_row(depth, row, true, qh);
                }
            }
            _ => {}
        }
        true
    }

    fn activate_tray_popup_row(
        &mut self,
        depth: usize,
        row: usize,
        keyboard: bool,
        qh: &QueueHandle<Self>,
    ) {
        let Some(popup) = self.tray.popup.as_ref() else {
            return;
        };
        let panel = &popup.panels[depth];
        if !panel.selectable(row) {
            return;
        }
        let entry = &panel.entries[row];
        if entry.submenu {
            self.select_tray_row(depth, row, true, keyboard);
            return;
        }
        match &popup.kind {
            TrayPopupKind::ItemMenu { key } => {
                if let Some(handle) = &self.tray.handle
                    && let Err(err) = handle.trigger_menu_item(key, entry.id)
                {
                    eprintln!("SNI menu trigger failed: {err:#}");
                }
                self.close_tray_menu();
            }
            TrayPopupKind::Overflow { items } => {
                let (key, output, right) = (
                    items[row].key.clone(),
                    popup.output.clone(),
                    popup.anchor_right_x,
                );
                self.close_tray_menu();
                self.activate_tray_item(&key, 0, 0, &output, right, qh);
            }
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
