//! Cross-client drag-and-drop bridge: Wayland `ServerDnDGrab` mediation,
//! `aurora-appd` FUSE document-portal rewriting (UF43), XWayland XDND v5
//! integration (UF44), and Ctrl force-copy semantics (UF45).

use std::os::fd::AsFd;

use smithay::wayland::selection::data_device::{
    ClientDndGrabHandler, DND_ICON_ROLE, DataDeviceHandler, DataDeviceUserData, DataSourceUserData,
    ServerDndGrabHandler, SourceMetadata, start_dnd, with_source_metadata,
};

use super::*;

/// Extra bridge state kept on `App` alongside the core `dnd_active` /
/// `dnd_source` / `dnd_icon` fields.
pub(crate) struct DndBridgeState {
    pub(crate) source_sandboxed: bool,
    pub(crate) metadata: SourceMetadata,
    pub(crate) drop_source: Option<WlDataSource>,
    pub(crate) drop_target: Option<WlSurface>,
    pub(crate) hover_surface: Option<WlSurface>,
    pub(crate) accepted: bool,
    pub(crate) chosen_action: DndAction,
    pub(crate) dropped: bool,
    pub(crate) incoming_x11: bool,
    pub(crate) x11_outgoing_drop: bool,
}

impl DndBridgeState {
    pub(crate) fn new() -> Self {
        Self {
            source_sandboxed: false,
            metadata: SourceMetadata::default(),
            drop_source: None,
            drop_target: None,
            hover_surface: None,
            accepted: true,
            chosen_action: DndAction::empty(),
            dropped: false,
            incoming_x11: false,
            x11_outgoing_drop: false,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.source_sandboxed = false;
        self.metadata = SourceMetadata::default();
        self.drop_source = None;
        self.drop_target = None;
        self.hover_surface = None;
        self.accepted = true;
        self.chosen_action = DndAction::empty();
        self.dropped = false;
        self.incoming_x11 = false;
        self.x11_outgoing_drop = false;
    }
}

/// Extract the application ID from an `aurora-app-<id>-<pid>.scope` cgroup name.
pub(crate) fn parse_aurora_scope_app_id(scope: &str) -> Option<String> {
    let rest = scope.strip_prefix("aurora-app-")?.strip_suffix(".scope")?;
    let (id, suffix) = rest.rsplit_once('-')?;
    if !id.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
        Some(id.to_owned())
    } else {
        None
    }
}

fn ancestor_doc_binding_app_id(start_pid: i32) -> Option<String> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    let bindings_dir = PathBuf::from(runtime).join("aurora").join("doc-bindings");
    let entries = fs::read_dir(&bindings_dir).ok()?;
    let mut by_pid: HashMap<i32, String> = HashMap::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(contents) = fs::read_to_string(entry.path()) else {
            continue;
        };
        if let Some(pid) = contents
            .lines()
            .nth(1)
            .and_then(|l| l.trim().parse::<i32>().ok())
            && pid > 1
        {
            by_pid.insert(pid, name);
        }
    }
    if by_pid.is_empty() {
        return None;
    }
    let mut cur = start_pid;
    for _ in 0..16 {
        if let Some(app_id) = by_pid.get(&cur) {
            return Some(app_id.clone());
        }
        let status = fs::read_to_string(format!("/proc/{cur}/status")).ok()?;
        let ppid = status
            .lines()
            .find_map(|line| line.strip_prefix("PPid:"))
            .and_then(|val| val.trim().parse::<i32>().ok())?;
        if ppid <= 1 || ppid == cur {
            break;
        }
        cur = ppid;
    }
    None
}

/// Unforgeable `aurora-appd` sandbox application ID for `client`, if any.
///
/// Resolved from (1) `wp_security_context_v1` (excluding Flatpak), (2) the
/// kernel cgroup `aurora-app-<id>-<pid>.scope`, or (3) a parent `aurora-appd`
/// process recorded in the owner-only `$XDG_RUNTIME_DIR/aurora/doc-bindings/`
/// marker directory (which also covers WSL / no-cgroup sandboxes).
pub(crate) fn sandboxed_aurora_app_id(client: &Client) -> Option<String> {
    let state = client.get_data::<ClientState>()?;
    if let Some(ctx) = &state.security_context
        && ctx.sandbox_engine.as_deref() != Some("flatpak")
        && let Some(app_id) = ctx.app_id.as_deref().filter(|id| !id.is_empty())
    {
        return Some(app_id.to_owned());
    }
    if let Some(scope) = state.app_scope.as_deref()
        && let Some(app_id) = parse_aurora_scope_app_id(scope)
    {
        return Some(app_id);
    }
    state.pid.and_then(ancestor_doc_binding_app_id)
}

impl App {
    /// Abandon the client drag in progress.
    pub(crate) fn cancel_dnd(&mut self) {
        if !self.dnd_active {
            if let Some(bridge) = self.x11_dnd.as_mut() {
                bridge.cancel_all();
            }
            return;
        }
        let serial = self.next_serial();
        let time = self.now_ms();
        let location = self.pointer_location;
        let pointer = self.pointer.clone();
        self.dnd_bridge.hover_surface = None;
        self.dnd_bridge.accepted = false;
        self.dnd_bridge.chosen_action = DndAction::empty();
        pointer.motion(
            self,
            None,
            &MotionEvent {
                location,
                serial,
                time,
            },
        );
        pointer.frame(self);
        pointer.unset_grab(self, serial, time);
        if let Some(bridge) = self.x11_dnd.as_mut() {
            bridge.cancel_all();
        }
        self.pointer_focus_pending = false;
        self.pointer_entered_ids.clear();
        self.dnd_source = None;
        self.dnd_bridge.reset();
        self.dnd_icon = None;
        self.dnd_active = false;
        self.dnd_needs_focus = false;
        self.dnd_focus_target = None;
        self.note_scene_change();
        info!("drag and drop cancelled");
    }

    /// Tear down a drag whose Wayland source disconnected mid-gesture.
    pub(crate) fn poll_dnd_source(&mut self) {
        if self.dnd_active
            && self
                .dnd_source
                .as_ref()
                .is_some_and(|source| !source.is_alive())
        {
            debug!("the drag source disconnected; cancelling the drag");
            self.cancel_dnd();
        }
    }

    /// Pump XWayland XDND v5 events and bridge them with the Wayland seat.
    pub(crate) fn poll_x11_dnd(&mut self) {
        let events = match self.x11_dnd.as_mut() {
            Some(bridge) => bridge.poll(),
            None => return,
        };
        for event in events {
            match event {
                xwayland::dnd::X11DndEvent::OutgoingStatus {
                    accepted,
                    mime,
                    action,
                } => {
                    if let Some(src) = self.dnd_source.as_ref().filter(|s| s.is_alive()) {
                        src.target(if accepted { mime } else { None });
                        if src.version() >= 3 {
                            src.action(if accepted { action } else { DndAction::empty() });
                        }
                    }
                }
                xwayland::dnd::X11DndEvent::OutgoingFinished => {
                    debug!("XDND outgoing transfer finished");
                }
                xwayland::dnd::X11DndEvent::IncomingStart { mimes, actions } => {
                    if self.dnd_active {
                        continue;
                    }
                    let serial = self.next_serial();
                    let metadata = SourceMetadata {
                        mime_types: mimes,
                        dnd_action: actions,
                    };
                    self.dnd_source = None;
                    self.dnd_bridge.reset();
                    self.dnd_bridge.metadata = metadata.clone();
                    self.dnd_bridge.incoming_x11 = true;
                    self.dnd_icon = None;
                    self.dnd_active = true;
                    self.dnd_needs_focus = true;
                    let start_data = smithay::input::pointer::GrabStartData {
                        focus: None,
                        button: 0x110,
                        location: self.pointer_location,
                    };
                    let dh = self.display_handle.clone();
                    let seat = self.seat.clone();
                    start_dnd(&dh, &seat, self, serial, Some(start_data), None, metadata);
                    info!("X11 -> Wayland XDND drag started");
                }
                xwayland::dnd::X11DndEvent::IncomingPosition { x, y, time } => {
                    if !self.dnd_bridge.incoming_x11 || !self.dnd_active {
                        continue;
                    }
                    self.pointer_location = (f64::from(x), f64::from(y)).into();
                    let focus = self.wayland_dnd_focus_at(self.pointer_location);
                    self.update_dnd_hover_surface(focus.as_ref().map(|(s, _)| s));
                    self.deliver_pointer_motion(focus, self.pointer_location, time, true);
                }
                xwayland::dnd::X11DndEvent::IncomingDrop => {
                    if !self.dnd_bridge.incoming_x11 || !self.dnd_active {
                        continue;
                    }
                    let serial = self.next_serial();
                    let time = self.now_ms();
                    let pointer = self.pointer.clone();
                    pointer.unset_grab(self, serial, time);
                }
                xwayland::dnd::X11DndEvent::IncomingLeave => {
                    if self.dnd_bridge.incoming_x11 {
                        self.cancel_dnd();
                    }
                }
            }
        }
    }

    pub(super) fn update_dnd_hover_surface(&mut self, surface: Option<&WlSurface>) {
        if self.dnd_bridge.hover_surface.as_ref() != surface {
            self.dnd_bridge.hover_surface = surface.cloned();
            self.dnd_bridge.accepted = true;
            self.dnd_bridge.chosen_action = DndAction::empty();
        }
    }

    pub(super) fn route_dnd_motion_to_x11(
        &mut self,
        x11_win: Option<u32>,
        location: Point<f64, Logical>,
        time: u32,
    ) {
        if !(self.dnd_active && self.dnd_source.is_some()) {
            return;
        }
        if let Some(x11_win) = x11_win {
            let mimes = self.dnd_bridge.metadata.mime_types.clone();
            let preferred = if self.keyboard.modifier_state().ctrl {
                DndAction::Copy
            } else if self
                .dnd_bridge
                .metadata
                .dnd_action
                .contains(DndAction::Move)
            {
                DndAction::Move
            } else {
                DndAction::Copy
            };
            let src = self.dnd_source.clone();
            if let Some(bridge) = self.x11_dnd.as_mut() {
                bridge.motion_over_x11(
                    x11_win,
                    (location.x.round() as i16, location.y.round() as i16),
                    &mimes,
                    preferred,
                    time,
                    src,
                );
            }
        } else if let Some(bridge) = self.x11_dnd.as_mut() {
            bridge.leave_x11();
        }
    }

    pub(super) fn prepare_x11_dnd_release(&mut self, state: ButtonState, time: u32) {
        if state == ButtonState::Released
            && self.dnd_source.is_some()
            && self
                .x11_dnd
                .as_ref()
                .is_some_and(xwayland::dnd::X11DndBridge::has_outgoing_target)
        {
            let src = self.dnd_source.clone();
            let accepted = self
                .x11_dnd
                .as_mut()
                .is_some_and(|bridge| bridge.drop_on_x11(src.clone(), time));
            if accepted {
                self.dnd_bridge.x11_outgoing_drop = true;
                if let Some(src) = src.as_ref()
                    && src.is_alive()
                    && src.version() >= 3
                {
                    src.dnd_drop_performed();
                }
            }
        }
    }

    pub(super) fn finish_x11_dnd_release(&mut self) {
        if self.dnd_bridge.x11_outgoing_drop {
            self.dnd_bridge.x11_outgoing_drop = false;
            self.dnd_active = false;
            self.dnd_source = None;
            self.dnd_icon = None;
            self.dnd_needs_focus = false;
            self.dnd_bridge.hover_surface = None;
            self.note_scene_change();
            info!(validated = true, "drag and drop ended (X11 XDND)");
        }
    }

    fn wayland_dnd_focus_at(
        &self,
        location: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        if let Some((surface, origin, _)) = self.layer_hit(location) {
            return Some((surface, origin.to_f64()));
        }
        if let Some(focus) = self.xdg_popup_hit(location) {
            return Some(focus);
        }
        match self.hit_test(location) {
            Some((index, Hit::Content)) => {
                let window = self.windows[index].xdg();
                Some(Self::xdg_content_focus(window, location))
            }
            _ => None,
        }
    }
}

/// Intercept `wl_data_device.start_drag` when a `wl_data_source` is present so
/// every cross-client drag runs through Smithay's `ServerDnDGrab`.
impl
    wayland_server::Dispatch<
        wayland_server::protocol::wl_data_device::WlDataDevice,
        DataDeviceUserData,
    > for App
{
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &wayland_server::protocol::wl_data_device::WlDataDevice,
        request: wayland_server::protocol::wl_data_device::Request,
        data: &DataDeviceUserData,
        dh: &DisplayHandle,
        data_init: &mut wayland_server::DataInit<'_, Self>,
    ) {
        use wayland_server::protocol::wl_data_device::{self, Request};
        match request {
            Request::StartDrag {
                source: Some(source),
                origin,
                icon,
                serial,
            } => {
                let serial = Serial::from(serial);
                let seat = state.seat.clone();
                let pointer_grab = state
                    .pointer
                    .has_grab(serial)
                    .then(|| state.pointer.grab_start_data())
                    .flatten();
                let touch_grab = if pointer_grab.is_none() {
                    state
                        .touch
                        .has_grab(serial)
                        .then(|| state.touch.grab_start_data())
                        .flatten()
                } else {
                    None
                };
                if pointer_grab.is_none() && touch_grab.is_none() {
                    debug!(
                        ?serial,
                        ?client,
                        "denying drag from client without implicit grab"
                    );
                    return;
                }
                if let Some(ref icon_surface) = icon
                    && smithay::wayland::compositor::give_role(icon_surface, DND_ICON_ROLE).is_err()
                {
                    resource.post_error(
                        wl_data_device::Error::Role,
                        "Given surface already has another role",
                    );
                    return;
                }
                let metadata = with_source_metadata(&source, |m| m.clone()).unwrap_or_default();
                let _ = origin;
                state.dnd_source = Some(source);
                state.dnd_bridge.reset();
                state.dnd_bridge.source_sandboxed = trust::sandboxed_client(client);
                state.dnd_bridge.metadata = metadata.clone();
                state.dnd_icon = icon;
                state.dnd_active = true;
                state.dnd_needs_focus = true;
                state.dnd_focus_target = None;
                state.dnd_icon_logged = false;
                state.note_scene_change();
                info!(icon = state.dnd_icon.is_some(), "drag and drop started");
                start_dnd(dh, &seat, state, serial, pointer_grab, touch_grab, metadata);
            }
            other => {
                <DataDeviceState as wayland_server::Dispatch<
                    wayland_server::protocol::wl_data_device::WlDataDevice,
                    DataDeviceUserData,
                    Self,
                >>::request(state, client, resource, other, data, dh, data_init);
            }
        }
    }
}

impl DataDeviceHandler for App {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }

    fn action_choice(&mut self, available: DndAction, preferred: DndAction) -> DndAction {
        if self.keyboard.modifier_state().ctrl && available.contains(DndAction::Copy) {
            return DndAction::Copy;
        }
        let preferred = if preferred == DndAction::Ask {
            DndAction::empty()
        } else {
            preferred
        };
        if !preferred.is_empty() && available.contains(preferred) {
            return preferred;
        }
        if available.contains(DndAction::Copy) {
            return DndAction::Copy;
        }
        if available.contains(DndAction::Move) {
            return DndAction::Move;
        }
        if available.contains(DndAction::Ask) {
            return DndAction::Ask;
        }
        DndAction::empty()
    }
}

impl ClientDndGrabHandler for App {
    fn started(
        &mut self,
        source: Option<WlDataSource>,
        icon: Option<WlSurface>,
        _seat: Seat<Self>,
    ) {
        self.dnd_source = source;
        self.dnd_icon = icon;
        self.dnd_active = true;
        self.dnd_needs_focus = true;
        self.dnd_focus_target = None;
        self.dnd_icon_logged = false;
        self.note_scene_change();
        info!(icon = self.dnd_icon.is_some(), "drag and drop started");
    }

    fn dropped(&mut self, target: Option<WlSurface>, validated: bool, _seat: Seat<Self>) {
        self.dnd_source = None;
        self.dnd_icon = None;
        self.dnd_active = false;
        self.dnd_needs_focus = false;
        self.note_scene_change();
        if validated && let Some(target) = target.as_ref() {
            self.dnd_focus_target = Some(target.clone());
        }
        info!(
            validated,
            target = ?target.as_ref().map(|surface| surface.id()),
            "drag and drop ended"
        );
    }
}

impl ServerDndGrabHandler for App {
    fn accept(&mut self, mime_type: Option<String>, _seat: Seat<Self>) {
        self.dnd_bridge.accepted = mime_type.is_some();
        if self.dnd_bridge.incoming_x11 {
            if let Some(bridge) = self.x11_dnd.as_mut() {
                bridge.set_incoming_accept(self.dnd_bridge.accepted);
            }
        } else if let Some(src) = self.dnd_source.as_ref().filter(|s| s.is_alive()) {
            src.target(mime_type);
        }
    }

    fn action(&mut self, action: DndAction, _seat: Seat<Self>) {
        self.dnd_bridge.chosen_action = action;
        if self.dnd_bridge.incoming_x11 {
            if let Some(bridge) = self.x11_dnd.as_mut() {
                bridge.set_incoming_action(action);
            }
        } else if let Some(src) = self.dnd_source.as_ref().filter(|s| s.is_alive())
            && src.version() >= 3
        {
            src.action(action);
        }
    }

    fn dropped(&mut self, _seat: Seat<Self>) {
        if self.dnd_bridge.x11_outgoing_drop {
            return;
        }
        let target = self.dnd_bridge.hover_surface.clone();
        let validated = target.is_some()
            && self.dnd_bridge.accepted
            && !self.dnd_bridge.chosen_action.is_empty();
        self.dnd_active = false;
        self.dnd_icon = None;
        self.dnd_needs_focus = false;
        self.dnd_bridge.dropped = validated;
        self.dnd_bridge.drop_target = if validated { target.clone() } else { None };
        self.note_scene_change();
        if validated {
            if let Some(src) = self.dnd_source.take() {
                if src.is_alive() && src.version() >= 3 {
                    src.dnd_drop_performed();
                }
                self.dnd_bridge.drop_source = Some(src);
            }
            if let Some(ref surface) = target {
                self.dnd_focus_target = Some(surface.clone());
            }
        }
        info!(
            validated,
            target = ?target.as_ref().map(|surface| surface.id()),
            "drag and drop ended"
        );
    }

    fn cancelled(&mut self, _seat: Seat<Self>) {
        if self.dnd_bridge.x11_outgoing_drop {
            return;
        }
        if let Some(src) = self.dnd_source.take()
            && src.is_alive()
        {
            src.cancelled();
        }
        if self.dnd_bridge.incoming_x11 {
            if let Some(bridge) = self.x11_dnd.as_mut() {
                bridge.finish_incoming(false);
            }
            self.dnd_bridge.incoming_x11 = false;
        }
        self.dnd_active = false;
        self.dnd_bridge.dropped = false;
        self.dnd_icon = None;
        self.dnd_bridge.drop_source = None;
        self.dnd_bridge.drop_target = None;
        self.dnd_bridge.hover_surface = None;
        self.note_scene_change();
    }

    fn send(&mut self, mime_type: String, fd: std::os::unix::io::OwnedFd, _seat: Seat<Self>) {
        if self.dnd_bridge.incoming_x11 || self.x11_dnd.as_ref().is_some_and(|b| b.has_incoming()) {
            if let Some(bridge) = self.x11_dnd.as_mut() {
                bridge.request_incoming_data(&mime_type, fd);
            }
            return;
        }
        let Some(source) = self
            .dnd_bridge
            .drop_source
            .as_ref()
            .or(self.dnd_source.as_ref())
            .filter(|s| s.is_alive())
            .cloned()
        else {
            return;
        };

        let target_client = self
            .dnd_bridge
            .drop_target
            .as_ref()
            .or(self.dnd_bridge.hover_surface.as_ref())
            .and_then(|s| s.client());
        let target_sandboxed = target_client.as_ref().is_some_and(trust::sandboxed_client);

        if target_sandboxed && !self.dnd_bridge.dropped {
            warn!(%mime_type, "refusing hover-time drag receive from sandboxed client");
            return;
        }

        let is_file_mime = mime_type == "text/uri-list"
            || mime_type == "text/plain"
            || mime_type == "text/plain;charset=utf-8";
        if is_file_mime
            && !self.dnd_bridge.source_sandboxed
            && self.dnd_bridge.dropped
            && let Some(app_id) = target_client.as_ref().and_then(sandboxed_aurora_app_id)
        {
            let source_mime = if self
                .dnd_bridge
                .metadata
                .mime_types
                .iter()
                .any(|m| m == "text/uri-list")
            {
                "text/uri-list".to_string()
            } else {
                mime_type.clone()
            };
            let Ok((mut source_read, source_write)) = UnixStream::pair() else {
                return;
            };
            source.send(source_mime.clone(), source_write.as_fd());
            drop(source_write);
            let want_uri_list = mime_type == "text/uri-list";
            std::thread::spawn(move || {
                use std::io::{Read as _, Write as _};
                let _ = source_read.set_read_timeout(Some(Duration::from_secs(5)));
                let mut raw = Vec::new();
                if (&mut source_read)
                    .take(256 * 1024)
                    .read_to_end(&mut raw)
                    .is_err()
                {
                    return;
                }
                let Ok(text) = String::from_utf8(raw) else {
                    return;
                };
                let host_paths =
                    aurora_common::filetransfer::parse_local_paths(&source_mime, &text);
                if host_paths.is_empty() {
                    return;
                }
                match aurora_common::filetransfer::share_drop_for_app(&app_id, &host_paths) {
                    Ok(sandbox_paths) if !sandbox_paths.is_empty() => {
                        let rewritten = if want_uri_list {
                            aurora_common::filetransfer::format_sandbox_uri_list(&sandbox_paths)
                        } else {
                            aurora_common::filetransfer::format_sandbox_plain_paths(&sandbox_paths)
                        };
                        let mut out = fs::File::from(fd);
                        let _ = out.write_all(rewritten.as_bytes());
                        info!(
                            app_id,
                            count = sandbox_paths.len(),
                            "rewrote dropped files through aurora-portal FUSE"
                        );
                    }
                    Ok(_) => {
                        warn!(
                            app_id,
                            "aurora-portal ShareDrop returned no accessible files"
                        );
                    }
                    Err(err) => {
                        warn!(%err, app_id, "aurora-portal ShareDrop failed");
                    }
                }
            });
            return;
        }

        source.send(mime_type, fd.as_fd());
    }

    fn finished(&mut self, _seat: Seat<Self>) {
        if let Some(src) = self.dnd_bridge.drop_source.take()
            && src.is_alive()
            && src.version() >= 3
        {
            src.dnd_finished();
        }
        if self.dnd_bridge.incoming_x11 {
            if let Some(bridge) = self.x11_dnd.as_mut() {
                bridge.finish_incoming(true);
            }
            self.dnd_bridge.incoming_x11 = false;
        }
        self.dnd_bridge.drop_target = None;
        self.dnd_bridge.dropped = false;
    }
}

wayland_server::delegate_global_dispatch!(App: [
    wayland_server::protocol::wl_data_device_manager::WlDataDeviceManager: ()
] => DataDeviceState);
wayland_server::delegate_dispatch!(App: [
    wayland_server::protocol::wl_data_device_manager::WlDataDeviceManager: ()
] => DataDeviceState);
wayland_server::delegate_dispatch!(App: [
    wayland_server::protocol::wl_data_source::WlDataSource: DataSourceUserData
] => DataDeviceState);
