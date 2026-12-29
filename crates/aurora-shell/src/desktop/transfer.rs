//! Desktop & Dock drag offers belong to the Shell seat.
//!
//! Security invariants:
//! - Never read file contents, export portal transfers, or mutate files on hover.
//! - The Desktop source and destination can be the same surface.
//! - Dock Trash drops validate every path with `validate_trash_target` before
//!   moving items into the freedesktop Trash.
//! - `application/vnd.portal.filetransfer` and `DESKTOP_TRANSFER` payloads are
//!   only served after `dnd_dropped`, never on hover probes.

use super::*;
use crate::dock_state::DockAction;
use aurora_files_core::ops::drop::{self as files, MAX_BYTES, PORTAL_FILETRANSFER, URI_LIST};
use smithay_client_toolkit::{
    data_device_manager::{
        DataDeviceManagerState, WritePipe,
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{DataSourceHandler, DragSource},
    },
    delegate_data_device,
};
use std::os::{
    fd::{AsFd, AsRawFd, OwnedFd},
    unix::fs::MetadataExt,
};
use wayland_client::{
    globals::GlobalList,
    protocol::{
        wl_data_device::WlDataDevice, wl_data_device_manager::DndAction,
        wl_data_source::WlDataSource, wl_surface::WlSurface, wl_touch::WlTouch,
    },
};

const DOCK_HOVER_RAISE_DELAY: Duration = Duration::from_millis(400);

fn dnd_log(line: &str) {
    if let Some(path) = std::env::var_os("AURORA_SHELL_DND_LOG")
        && let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path)
    {
        use std::io::Write as _;
        let _ = writeln!(file, "{line}");
    }
    eprintln!("shell-dnd: {line}");
}

fn identity(path: &Path) -> Option<(u64, u64)> {
    let meta = path.symlink_metadata().ok()?;
    Some((meta.dev(), meta.ino()))
}

fn from_files(fd: &OwnedFd) -> bool {
    let mut peer = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: fd remains alive and peer is a writable ucred struct.
    let result = unsafe {
        libc::getsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut peer as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if result != 0
        || len as usize != size_of::<libc::ucred>()
        || peer.pid <= 1
        || peer.uid != unsafe { libc::geteuid() }
    {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    fs::read_link(format!("/proc/{}/exe", peer.pid))
        .is_ok_and(|actual| actual == exe.with_file_name("aurora-files"))
}

struct Source {
    drag: DragSource,
    paths: Vec<PathBuf>,
    identities: Vec<(u64, u64)>,
    uris: String,
    plain: String,
    icon: Option<DragIcon>,
    action: DndAction,
    dropped: bool,
    desktop_move_sent: bool,
}

struct DragIcon {
    surface: WlSurface,
    scene: SceneSurface,
    image: Image,
    photo: bool,
}

impl Drop for DragIcon {
    fn drop(&mut self) {
        self.surface.destroy();
    }
}

impl DragIcon {
    fn show(
        &mut self,
        visible: bool,
        action: DndAction,
        settings: &Settings,
        fonts: &aurora_text::TextRenderer,
    ) {
        use aurora_scene::{Label as SceneLabel, TextAlign};
        use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};
        let theme = Theme::from(settings);
        // Match .desk-art, leaving the entire group on the desktop while
        // over its own surface and showing one icon + action badge over external targets.
        let mut root = E::box_().size(64., 64.).relative();
        if visible {
            root = root.child(
                E::row()
                    .absolute()
                    .inset(Some(0.), Some(0.), Some(0.), Some(0.))
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(LayoutJustify::CENTER)
                    .child(view::art_image(&self.image, self.photo)),
            );
            let badge_glyph = if action == DndAction::Move {
                Some("→")
            } else if action == DndAction::Copy {
                Some("+")
            } else {
                None
            };
            if let Some(glyph) = badge_glyph {
                let badge_bg = if action == DndAction::Copy {
                    theme.accent
                } else {
                    theme.glass_strong
                };
                let badge_fg = if action == DndAction::Copy {
                    aurora_common::on_accent([theme.accent[0], theme.accent[1], theme.accent[2]])
                } else {
                    theme.text
                };
                let badge_border = if action == DndAction::Copy {
                    [255, 255, 255, 90]
                } else {
                    theme.accent
                };
                let style = TextStyle::new(11., 14., "Inter").weight(WEIGHT_STRONG);
                let badge = E::row()
                    .absolute()
                    .inset(None, Some(2.), Some(2.), None)
                    .size(18., 18.)
                    .radius(9.)
                    .bg(badge_bg)
                    .border(badge_border, 1.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(LayoutJustify::CENTER)
                    .child(E::label(
                        SceneLabel::new(glyph, style)
                            .color(badge_fg)
                            .align(TextAlign::Center)
                            .single_line()
                            .vertical_center(),
                    ));
                root = root.child(badge);
            }
        }
        let layout = layout_to_scene(root, 64, 64, Some(fonts));
        self.surface.offset(-32, -32);
        if let Err(e) =
            self.scene
                .present_node(&self.surface, &layout.root, &theme, Some(fonts), 64, 64)
        {
            eprintln!("desktop drag icon: {e}");
        }
    }
}

enum TransferOutcome {
    Desktop {
        dir: PathBuf,
        placed: Vec<PathBuf>,
        at: (i32, i32),
        failed: bool,
        existing: BTreeMap<String, Cell>,
    },
    DockTrash {
        trashed: usize,
        failed: usize,
    },
    DockApp {
        app_id: String,
        paths: Vec<PathBuf>,
        failed: bool,
    },
}

#[derive(Clone, Debug)]
enum DropTarget {
    Desktop,
    Dock {
        dock_index: usize,
        action: Option<DockAction>,
        hover_since: Option<Instant>,
        raised: bool,
    },
}

pub(crate) struct Transfer {
    manager: Option<DataDeviceManagerState>,
    device: Option<DataDevice>,
    source: Option<Source>,
    target: Option<DropTarget>,
    pub touch: Option<WlTouch>,
    tx: channel::Sender<TransferOutcome>,
    busy: bool,
}

impl Transfer {
    pub(crate) fn new(
        events: &EventLoop<Shell>,
        globals: &GlobalList,
        qh: &QueueHandle<Shell>,
    ) -> Result<Self> {
        let manager = DataDeviceManagerState::bind(globals, qh).ok();
        let (tx, rx) = channel::channel::<TransferOutcome>();
        let qh = qh.clone();
        events
            .handle()
            .insert_source(rx, move |event, _, shell| {
                let channel::Event::Msg(result) = event else {
                    return;
                };
                shell.transfer.busy = false;
                match result {
                    TransferOutcome::Desktop {
                        dir,
                        placed,
                        at,
                        failed,
                        existing,
                    } => {
                        if let Some(d) = shell.desktop.as_mut().filter(|d| d.dir == dir) {
                            d.refresh(&shell.pacing.peers);
                            d.place_drop(&placed, at, existing);
                        }
                        if failed {
                            use l10n::{Key, t};
                            shell.show_notification(t(Key::AiDesktop), t(Key::DesktopFailed), &qh);
                        }
                    }
                    TransferOutcome::DockTrash { trashed, failed } => {
                        dnd_log(&format!("dock-trash trashed={trashed} failed={failed}"));
                        if let Some(d) = shell.desktop.as_mut() {
                            d.refresh(&shell.pacing.peers);
                        }
                        if trashed > 0 {
                            shell.play_sound(aurora_common::ipc::SoundEvent::TrashMove, None);
                            // Redraw every Dock so the trash icon switches
                            // immediately between empty and full states.
                            for idx in 0..shell.docks.len() {
                                if let Err(err) = shell.draw_dock(idx) {
                                    eprintln!("dock redraw after trash drop failed: {err:?}");
                                }
                            }
                        }
                        if failed > 0 {
                            shell.play_sound(aurora_common::ipc::SoundEvent::Error, None);
                            use l10n::{Key, t};
                            shell.show_notification(t(Key::DockTrash), t(Key::DesktopFailed), &qh);
                        }
                    }
                    TransferOutcome::DockApp {
                        app_id,
                        paths,
                        failed,
                    } => {
                        dnd_log(&format!(
                            "dock-app-drop app={app_id} count={} failed={failed}",
                            paths.len()
                        ));
                        if !paths.is_empty() {
                            shell.open_paths_with_app(&app_id, &paths);
                        } else if failed {
                            shell.play_sound(aurora_common::ipc::SoundEvent::Error, None);
                        }
                    }
                }
            })
            .map_err(|_| anyhow::anyhow!("desktop drop channel"))?;
        Ok(Self {
            manager,
            device: None,
            source: None,
            target: None,
            touch: None,
            tx,
            busy: false,
        })
    }

    pub(crate) fn attach(
        &mut self,
        seats: &mut SeatState,
        qh: &QueueHandle<Shell>,
        seat: &wl_seat::WlSeat,
        cap: Capability,
    ) {
        if self.device.is_none()
            && let Some(m) = &self.manager
        {
            self.device = Some(m.get_data_device(qh, seat));
        }
        if cap == Capability::Touch && self.touch.is_none() {
            self.touch = seats.get_touch(qh, seat).ok();
        }
    }
    pub(crate) fn detach(&mut self, seat: &wl_seat::WlSeat) {
        if self
            .device
            .as_ref()
            .is_some_and(|d| d.data().seat() == seat)
        {
            self.source = None;
            self.target = None;
            self.device = None;
            self.touch = None;
        }
    }
    pub(crate) fn dragging(&self) -> bool {
        self.source.as_ref().is_some_and(|s| !s.dropped)
    }
    pub(crate) fn clear_source(&mut self) {
        self.source = None;
    }
    pub(crate) fn dock_raise_delay(&self, now: Instant) -> Option<Duration> {
        let Some(DropTarget::Dock {
            action: Some(DockAction::App(_)),
            hover_since: Some(since),
            raised: false,
            ..
        }) = &self.target
        else {
            return None;
        };
        let due = *since + DOCK_HOVER_RAISE_DELAY;
        Some(due.saturating_duration_since(now))
    }
    fn offer(&self, device: &WlDataDevice) -> Option<DragOffer> {
        self.device
            .as_ref()
            .filter(|d| d.inner() == device)?
            .data()
            .drag_offer()
    }
    fn owns(&self, source: &WlDataSource) -> bool {
        self.source
            .as_ref()
            .is_some_and(|s| s.drag.inner() == source)
    }
}

impl Desktop {
    fn place_drop(&mut self, paths: &[PathBuf], at: (i32, i32), existing: BTreeMap<String, Cell>) {
        if paths.is_empty() {
            return;
        }
        // Reserve every existing icon before positioning the newcomers. A
        // directory notification can arrive before the worker's completion.
        for file in &self.files {
            if let Some(&cell) = existing.get(&file.key) {
                self.layout.cells.entry(file.key.clone()).or_insert(cell);
            }
        }
        let mut occupied = BTreeSet::new();
        for (idx, cell) in self.grid.assign(&self.files, &self.layout) {
            let entry = &self.files[idx];
            if !paths.contains(&entry.item.path) {
                occupied.insert(cell);
                self.layout.cells.insert(entry.key.clone(), cell);
            }
        }
        self.selected.clear();
        for path in paths {
            let Some(i) = self.files.iter().position(|e| e.item.path == *path) else {
                continue;
            };
            let Some(cell) = self.grid.nearest_vacant(at, occupied.iter().copied()) else {
                break;
            };
            occupied.insert(cell);
            self.layout.offsets.remove(&self.files[i].key);
            self.layout.cells.insert(self.files[i].key.clone(), cell);
            self.selected.insert(i);
        }
        self.persist();
        self.reflow = true;
        self.dirty = true;
    }
}

impl Shell {
    pub(crate) fn tick_dock_drop_raise(&mut self, now: Instant) {
        let app_index = match &mut self.transfer.target {
            Some(DropTarget::Dock {
                action: Some(DockAction::App(idx)),
                hover_since: Some(since),
                raised,
                ..
            }) if !*raised && now.saturating_duration_since(*since) >= DOCK_HOVER_RAISE_DELAY => {
                *raised = true;
                Some(*idx)
            }
            _ => None,
        };
        let Some(idx) = app_index else {
            return;
        };
        let Some(app_id) = self.dock_apps.get(idx).cloned() else {
            return;
        };
        if let Some(window) = self.running_app(&app_id) {
            let id = window.id;
            dnd_log(&format!("dock-hover-raise app={app_id} id={id}"));
            self.queue_command(ShellCommand::Activate { id });
        }
    }

    pub(crate) fn start_desktop_drag(&mut self, qh: &QueueHandle<Self>) {
        if self.transfer.dragging() {
            return;
        }
        let Some(d) = &self.desktop else {
            return;
        };
        let Some(p) = d.press.as_ref().filter(|p| {
            p.moved && p.serial != 0 && p.item.is_some_and(|i| d.selected.contains(&i))
        }) else {
            return;
        };
        if !d.unchanged() {
            return;
        }
        let paths = d.paths();
        let uris = files::uris(&paths);
        if uris.len() as u64 > MAX_BYTES {
            return;
        }
        let identities: Vec<_> = paths.iter().filter_map(|p| identity(p)).collect();
        let plain = paths
            .iter()
            .map(|p| p.to_string_lossy())
            .collect::<Vec<_>>()
            .join("\n");
        let i = p.item.unwrap();
        let serial = p.serial;
        let name = d.files[i].icon();
        let photo = d.thumbs.contains_key(&i);
        let image = d
            .thumbs
            .get(&i)
            .cloned()
            .or_else(|| self.dock_icon(name, 112).map(|img| dock::rgba_icon(&img)));
        let transfer = &mut self.transfer;
        let (Some(manager), Some(device), Some(d)) =
            (&transfer.manager, &transfer.device, &mut self.desktop)
        else {
            return;
        };
        let mut icon = image.and_then(|image| {
            let surface = self.compositor_state.create_surface(qh);
            let Ok(scene) =
                SceneSurface::from_scale_globals(&d.scales, qh, &self.shm, &surface, 64 * 64 * 4)
            else {
                surface.destroy();
                return None;
            };
            Some(DragIcon {
                surface,
                scene,
                image,
                photo,
            })
        });
        let drag = manager.create_drag_and_drop_source(
            qh,
            [
                URI_LIST,
                "text/plain",
                files::DESKTOP_TRANSFER,
                PORTAL_FILETRANSFER,
            ],
            DndAction::Copy | DndAction::Move,
        );
        drag.start_drag(
            device,
            d.layer.wl_surface(),
            icon.as_ref().map(|i| &i.surface),
            serial,
        );
        if let Some(i) = &mut icon {
            i.show(
                true,
                DndAction::Copy,
                &self.settings,
                self.ribbon_text.engine(),
            );
        }
        d.outside = true;
        transfer.source = Some(Source {
            drag,
            paths,
            identities,
            uris,
            plain,
            icon,
            action: DndAction::Copy,
            dropped: false,
            desktop_move_sent: false,
        });
    }

    fn drag_at(&mut self, at: (i32, i32)) {
        let Some(d) = &mut self.desktop else {
            return;
        };
        if self.transfer.dragging() {
            if d.outside
                && let Some(source) = self.transfer.source.as_mut()
                && let Some(icon) = source.icon.as_mut()
            {
                icon.show(
                    false,
                    source.action,
                    &self.settings,
                    self.ribbon_text.engine(),
                );
            }
            d.outside = false;
            d.motion(at);
        } else if d.drop_at != Some(at) {
            d.drop_at = Some(at);
            d.dirty = true;
        }
    }

    fn dock_index_for_surface(&self, surface: &WlSurface) -> Option<usize> {
        self.docks
            .iter()
            .position(|dock| dock.surface.wl_surface() == surface)
    }

    fn dock_drop_action_at(&self, dock_index: usize, x: f64, y: f64) -> Option<DockAction> {
        let dock = self.docks.get(dock_index)?;
        dock.regions
            .iter()
            .find(|(region, _)| region.contains(x, y))
            .map(|(_, action)| *action)
            .filter(|action| matches!(action, DockAction::Trash | DockAction::App(_)))
    }

    fn update_dock_drop_hover(&mut self, dock_index: usize, offer: &DragOffer, x: f64, y: f64) {
        let action = self.dock_drop_action_at(dock_index, x, y);
        let has_uris = offer.with_mime_types(|t| t.iter().any(|s| s == URI_LIST));
        let valid = !self.clip_locked && !self.transfer.busy && has_uris && action.is_some();
        match (valid, action) {
            (true, Some(DockAction::Trash)) => {
                offer.accept_mime_type(offer.serial, Some(URI_LIST.into()));
                offer.set_actions(DndAction::Move | DndAction::Copy, DndAction::Move);
            }
            (true, Some(DockAction::App(_))) => {
                offer.accept_mime_type(offer.serial, Some(URI_LIST.into()));
                offer.set_actions(DndAction::Copy, DndAction::Copy);
            }
            _ => {
                offer.accept_mime_type(offer.serial, None);
                offer.set_actions(DndAction::empty(), DndAction::empty());
            }
        }

        let prev_action = match &self.transfer.target {
            Some(DropTarget::Dock {
                dock_index: prev_idx,
                action,
                ..
            }) if *prev_idx == dock_index => *action,
            _ => None,
        };
        let target_action = valid.then_some(action).flatten();
        if prev_action != target_action {
            if let Some(a) = target_action {
                dnd_log(&format!("dock-hover dock={dock_index} target={a:?}"));
            }
            let hover_since = matches!(target_action, Some(DockAction::App(_))).then(Instant::now);
            self.transfer.target = Some(DropTarget::Dock {
                dock_index,
                action: target_action,
                hover_since,
                raised: false,
            });
            if let Some(dock) = self.docks.get_mut(dock_index) {
                if dock.auto_hidden && target_action.is_some() {
                    dock.auto_hidden = false;
                    dock.reveal.set_target(1.0);
                }
                if dock
                    .motion
                    .set_drop_target(target_action, self.settings.reduce_motion)
                {
                    let _ = self.draw_dock(dock_index);
                }
            }
        } else if !matches!(self.transfer.target, Some(DropTarget::Dock { dock_index: idx, .. }) if idx == dock_index)
        {
            self.transfer.target = Some(DropTarget::Dock {
                dock_index,
                action: target_action,
                hover_since: matches!(target_action, Some(DockAction::App(_))).then(Instant::now),
                raised: false,
            });
        }
    }

    fn clear_dock_drop_hover(&mut self) {
        if let Some(DropTarget::Dock { dock_index, .. }) = self.transfer.target.take()
            && let Some(dock) = self.docks.get_mut(dock_index)
            && dock
                .motion
                .set_drop_target(None, self.settings.reduce_motion)
        {
            let _ = self.draw_dock(dock_index);
        }
    }

    fn end_drag(&mut self, source: &WlDataSource) {
        if self.transfer.owns(source) {
            let active = self.transfer.dragging();
            let refresh_desktop = self
                .transfer
                .source
                .as_ref()
                .is_some_and(|s| s.dropped || s.desktop_move_sent);
            self.transfer.clear_source();
            if let Some(d) = &mut self.desktop {
                if active {
                    d.cancel();
                    d.hover = None;
                } else if refresh_desktop {
                    d.refresh(&self.pacing.peers);
                }
            }
        }
    }
}

fn receive(stream: UnixStream, dir: &Path) -> Result<(Vec<PathBuf>, bool)> {
    let paths = files::read_list(stream)?;
    fs::create_dir_all(dir)?;
    let mut placed = Vec::new();
    let mut failed = false;
    for path in paths {
        match files::copy(&path, dir) {
            Ok(dest) => placed.push(dest),
            Err(e) => {
                failed = true;
                eprintln!("desktop drop: {e}");
            }
        }
    }
    Ok((placed, failed))
}

fn receive_dock_trash(stream: UnixStream) -> (usize, usize) {
    let paths = match files::read_list(stream) {
        Ok(paths) => paths,
        Err(err) => {
            eprintln!("dock trash transfer: {err}");
            return (0, 1);
        }
    };
    let mut trashed = 0;
    let mut failed = 0;
    for path in paths {
        if let Err(err) = files::validate_trash_target(&path) {
            eprintln!("dock trash rejected {}: {err}", path.display());
            failed += 1;
            continue;
        }
        let report = aurora_files_core::ops::trash(&path);
        trashed += report.done.len();
        failed += report.failed.len();
        for (p, reason) in report.failed {
            eprintln!("dock trash failed {}: {reason}", p.display());
        }
    }
    (trashed, failed)
}

fn receive_dock_app(stream: UnixStream) -> (Vec<PathBuf>, bool) {
    match files::read_list(stream) {
        Ok(paths) => {
            let existing: Vec<PathBuf> = paths
                .into_iter()
                .filter(|p| p.symlink_metadata().is_ok())
                .collect();
            let empty = existing.is_empty();
            (existing, empty)
        }
        Err(err) => {
            eprintln!("dock app transfer: {err}");
            (Vec::new(), true)
        }
    }
}

fn drop_mime(offer: &DragOffer) -> &'static str {
    if offer.with_mime_types(|types| types.iter().any(|m| m == files::DESKTOP_TRANSFER)) {
        files::DESKTOP_TRANSFER
    } else {
        URI_LIST
    }
}

impl DataDeviceHandler for Shell {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        x: f64,
        y: f64,
        surface: &WlSurface,
    ) {
        let Some(offer) = self.transfer.offer(device) else {
            return;
        };
        if let Some(dock_index) = self.dock_index_for_surface(surface) {
            if let Some(d) = &mut self.desktop {
                d.dirty |= d.drop_at.take().is_some();
            }
            self.update_dock_drop_hover(dock_index, &offer, x, y);
            return;
        }
        self.clear_dock_drop_hover();
        let desktop = self
            .desktop
            .as_ref()
            .is_some_and(|d| d.layer.wl_surface() == surface && d.popup.is_none());
        let valid = desktop
            && !self.clip_locked
            && (!self.transfer.busy || self.transfer.dragging())
            && offer.with_mime_types(|t| t.iter().any(|s| s == URI_LIST));
        let mime = drop_mime(&offer);
        offer.accept_mime_type(offer.serial, valid.then(|| mime.into()));
        if valid {
            self.transfer.target = Some(DropTarget::Desktop);
            let preferred = if mime == files::DESKTOP_TRANSFER && !self.modifiers.ctrl {
                DndAction::Move
            } else {
                DndAction::Copy
            };
            let allowed = if mime == files::DESKTOP_TRANSFER {
                DndAction::Copy | DndAction::Move
            } else {
                DndAction::Copy
            };
            offer.set_actions(allowed, preferred);
            self.drag_at((x as i32, y as i32));
        } else {
            self.transfer.target = None;
            offer.set_actions(DndAction::empty(), DndAction::empty());
        }
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        x: f64,
        y: f64,
    ) {
        let Some(offer) = self.transfer.offer(device) else {
            return;
        };
        if let Some(dock_index) = self.dock_index_for_surface(&offer.surface) {
            self.update_dock_drop_hover(dock_index, &offer, x, y);
            return;
        }
        if let Some(d) = &self.desktop
            && &offer.surface == d.layer.wl_surface()
            && (d.drop_at.is_some() || self.transfer.dragging())
        {
            self.drag_at((x as i32, y as i32));
        }
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        self.clear_dock_drop_hover();
        if matches!(self.transfer.target, Some(DropTarget::Desktop)) {
            self.transfer.target = None;
        }
        if let Some(d) = &mut self.desktop {
            d.dirty |= d.drop_at.take().is_some();
            if self.transfer.dragging() {
                if !d.outside
                    && let Some(source) = self.transfer.source.as_mut()
                    && let Some(icon) = source.icon.as_mut()
                {
                    icon.show(
                        true,
                        source.action,
                        &self.settings,
                        self.ribbon_text.engine(),
                    );
                }
                d.outside = true;
                d.dirty = true;
            }
        }
    }

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        let Some(offer) = self.transfer.offer(device) else {
            return;
        };
        if let Some(dock_index) = self.dock_index_for_surface(&offer.surface) {
            let action = match self.transfer.target.take() {
                Some(DropTarget::Dock {
                    dock_index: idx,
                    action,
                    ..
                }) if idx == dock_index => action,
                _ => self.dock_drop_action_at(dock_index, offer.x, offer.y),
            };
            if let Some(dock) = self.docks.get_mut(dock_index)
                && dock
                    .motion
                    .set_drop_target(None, self.settings.reduce_motion)
            {
                let _ = self.draw_dock(dock_index);
            }
            if self.clip_locked || self.transfer.busy {
                offer.destroy();
                return;
            }
            match action {
                Some(DockAction::Trash) => {
                    let Ok((read, write)) = UnixStream::pair() else {
                        offer.destroy();
                        return;
                    };
                    offer.inner().receive(URI_LIST.into(), write.as_fd());
                    let tx = self.transfer.tx.clone();
                    self.transfer.busy = true;
                    std::thread::spawn(move || {
                        let (trashed, failed) = receive_dock_trash(read);
                        offer.finish();
                        offer.destroy();
                        let _ = tx.send(TransferOutcome::DockTrash { trashed, failed });
                    });
                }
                Some(DockAction::App(idx)) => {
                    let Some(app_id) = self.dock_apps.get(idx).cloned() else {
                        offer.destroy();
                        return;
                    };
                    let Ok((read, write)) = UnixStream::pair() else {
                        offer.destroy();
                        return;
                    };
                    offer.inner().receive(URI_LIST.into(), write.as_fd());
                    let tx = self.transfer.tx.clone();
                    self.transfer.busy = true;
                    std::thread::spawn(move || {
                        let (paths, failed) = receive_dock_app(read);
                        offer.finish();
                        offer.destroy();
                        let _ = tx.send(TransferOutcome::DockApp {
                            app_id,
                            paths,
                            failed,
                        });
                    });
                }
                _ => {
                    offer.destroy();
                }
            }
            return;
        }

        self.transfer.target = None;
        let Some(d) = self
            .desktop
            .as_mut()
            .filter(|d| !self.clip_locked && d.layer.wl_surface() == &offer.surface)
        else {
            offer.destroy();
            return;
        };
        if self.transfer.dragging() {
            d.pointer(
                &PointerEvent {
                    position: (offer.x, offer.y),
                    surface: offer.surface.clone(),
                    kind: PointerEventKind::Release {
                        time: 0,
                        serial: offer.serial,
                        button: 0x110,
                    },
                },
                self.modifiers,
            );
            d.outside = false;
            self.transfer.clear_source();
            offer.finish();
            offer.destroy();
            return;
        }
        let Some(at) = d.drop_at.take() else {
            offer.destroy();
            return;
        };
        d.dirty = true;
        let Ok((read, write)) = UnixStream::pair() else {
            offer.destroy();
            return;
        };
        offer
            .inner()
            .receive(drop_mime(&offer).into(), write.as_fd());
        let tx = self.transfer.tx.clone();
        self.transfer.busy = true;
        let dir = d.dir.clone();
        let existing = d
            .cells
            .iter()
            .map(|(&i, &cell)| (d.files[i].key.clone(), cell))
            .collect();
        std::thread::spawn(move || {
            let (placed, failed) = receive(read, &dir).unwrap_or_else(|e| {
                eprintln!("desktop transfer: {e}");
                (Vec::new(), true)
            });
            // Receipt ends the Wayland transaction even on a local I/O error.
            // No foreign source is asked to delete anything after a copy.
            offer.finish();
            offer.destroy();
            let _ = tx.send(TransferOutcome::Desktop {
                dir,
                placed,
                existing,
                at,
                failed,
            });
        });
    }
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
}

impl DataOfferHandler for Shell {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl DataSourceHandler for Shell {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }
    fn action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        s: &WlDataSource,
        action: DndAction,
    ) {
        let outside = self.desktop.as_ref().is_some_and(|d| d.outside);
        if let Some(source) = self
            .transfer
            .source
            .as_mut()
            .filter(|src| src.drag.inner() == s)
            && source.action != action
        {
            source.action = action;
            if outside && let Some(icon) = source.icon.as_mut() {
                icon.show(true, action, &self.settings, self.ribbon_text.engine());
            }
        }
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &WlDataSource) {
        // Keep the bytes for receive(), but a slow or disconnected target
        // must not hold the desktop gesture until dnd_finished.
        if let Some(source) = self
            .transfer
            .source
            .as_mut()
            .filter(|source| source.drag.inner() == s)
        {
            source.dropped = true;
            source.icon = None;
            if let Some(d) = &mut self.desktop {
                d.press = None;
                d.outside = false;
                d.hover = None;
                d.dirty = true;
            }
        }
    }
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &WlDataSource) {
        self.end_drag(s);
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &WlDataSource) {
        self.end_drag(s);
    }
    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        s: &WlDataSource,
        mime: String,
        pipe: WritePipe,
    ) {
        let Some(source) = self
            .transfer
            .source
            .as_mut()
            .filter(|src| src.drag.inner() == s)
        else {
            return;
        };
        let fd: OwnedFd = pipe.into();
        match mime.as_str() {
            URI_LIST => {
                let text = source.uris.clone();
                files::send(fd, move || text);
            }
            "text/plain" => {
                let text = source.plain.clone();
                files::send(fd, move || text);
            }
            files::DESKTOP_TRANSFER => {
                // Only our sibling `aurora-files` may request the move-capable
                // desktop transfer, and only after an explicit drop.
                if !source.dropped || source.action != DndAction::Move || !from_files(&fd) {
                    return;
                }
                if !source.paths.iter().map(|p| identity(p)).eq(source
                    .identities
                    .iter()
                    .copied()
                    .map(Some))
                {
                    return;
                }
                source.desktop_move_sent = true;
                let text = source.uris.clone();
                files::send(fd, move || text);
            }
            PORTAL_FILETRANSFER => {
                // Never export files into the document portal during hover.
                if !source.dropped {
                    return;
                }
                let paths = source.paths.clone();
                files::send(fd, move || {
                    match aurora_common::filetransfer::export_portal_file_transfer(&paths) {
                        Ok(key) => {
                            dnd_log(&format!(
                                "portal-filetransfer key={key} count={}",
                                paths.len()
                            ));
                            key
                        }
                        Err(err) => {
                            eprintln!("desktop portal filetransfer failed: {err:#}");
                            String::new()
                        }
                    }
                });
            }
            _ => {}
        }
    }
}
delegate_data_device!(Shell);
