//! Bidirectional Wayland `wl_data_device` <-> X11 XDND (v5) drag-and-drop bridge.
//!
//! Smithay 0.7's `X11Wm` bridges `CLIPBOARD` and `PRIMARY` selections, but does
//! not implement the X11 XDND protocol. This module opens a dedicated `x11rb`
//! connection to the XWayland display once `X11Wm` starts and bridges drags in
//! both directions:
//!
//! 1. **Wayland -> X11**: tracks `XdndAware` target windows under the pointer,
//!    owns `XdndSelection` on an invisible proxy window, sends `XdndEnter` /
//!    `XdndPosition` / `XdndLeave` / `XdndDrop`, maps `XdndStatus` back to the
//!    Wayland `wl_data_source`, serves `SelectionRequest` by reading from
//!    `wl_data_source.send` on a bounded background worker, and ends the source
//!    on `XdndFinished` (or timeout/cancel).
//! 2. **X11 -> Wayland**: listens to `XFixesSelectionNotify` on `XdndSelection`
//!    and maps an `InputOnly` `XdndAware=5` drop-proxy window behind X11
//!    windows while an external X11 client owns `XdndSelection`. When the drag
//!    moves over Wayland surfaces, the X11 source sends `XdndEnter` /
//!    `XdndPosition` / `XdndDrop` / `XdndLeave` to the proxy window, which
//!    drives Smithay's `ServerDnDGrab` and responds with `XdndStatus`,
//!    `ConvertSelection`, and `XdndFinished`.

use std::{
    collections::HashMap,
    io::{Read as _, Write as _},
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    sync::mpsc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use smithay::reexports::wayland_server::protocol::{
    wl_data_device_manager::DndAction, wl_data_source::WlDataSource,
};
use tracing::{debug, info, warn};
use wayland_server::Resource;
use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::{
        Event,
        xfixes::{self, ConnectionExt as _, SelectionEventMask},
        xproto::{
            Atom, AtomEnum, ClientMessageData, ClientMessageEvent, ConfigureWindowAux,
            ConnectionExt as _, CreateWindowAux, EventMask, PropMode, SelectionNotifyEvent,
            SelectionRequestEvent, StackMode, Window, WindowClass,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

const XDND_VERSION: u32 = 5;
const MAX_XFER_BYTES: usize = 256 * 1024;
const XFER_TIMEOUT: Duration = Duration::from_secs(5);
const FINISHED_TIMEOUT: Duration = Duration::from_secs(10);

struct Atoms {
    xdnd_aware: Atom,
    xdnd_enter: Atom,
    xdnd_position: Atom,
    xdnd_status: Atom,
    xdnd_leave: Atom,
    xdnd_drop: Atom,
    xdnd_finished: Atom,
    xdnd_type_list: Atom,
    xdnd_selection: Atom,
    xdnd_action_copy: Atom,
    xdnd_action_move: Atom,
    xdnd_action_link: Atom,
    xdnd_action_ask: Atom,
    xdnd_action_private: Atom,
    targets: Atom,
    uri_list: Atom,
    text_plain: Atom,
    text_plain_utf8: Atom,
    utf8_string: Atom,
    string: Atom,
    data_prop: Atom,
    incr: Atom,
}

impl Atoms {
    fn intern_all(conn: &RustConnection) -> Result<Self> {
        let intern =
            |name: &[u8]| -> Result<Atom> { Ok(conn.intern_atom(false, name)?.reply()?.atom) };
        Ok(Self {
            xdnd_aware: intern(b"XdndAware")?,
            xdnd_enter: intern(b"XdndEnter")?,
            xdnd_position: intern(b"XdndPosition")?,
            xdnd_status: intern(b"XdndStatus")?,
            xdnd_leave: intern(b"XdndLeave")?,
            xdnd_drop: intern(b"XdndDrop")?,
            xdnd_finished: intern(b"XdndFinished")?,
            xdnd_type_list: intern(b"XdndTypeList")?,
            xdnd_selection: intern(b"XdndSelection")?,
            xdnd_action_copy: intern(b"XdndActionCopy")?,
            xdnd_action_move: intern(b"XdndActionMove")?,
            xdnd_action_link: intern(b"XdndActionLink")?,
            xdnd_action_ask: intern(b"XdndActionAsk")?,
            xdnd_action_private: intern(b"XdndActionPrivate")?,
            targets: intern(b"TARGETS")?,
            uri_list: intern(b"text/uri-list")?,
            text_plain: intern(b"text/plain")?,
            text_plain_utf8: intern(b"text/plain;charset=utf-8")?,
            utf8_string: intern(b"UTF8_STRING")?,
            string: AtomEnum::STRING.into(),
            data_prop: intern(b"AURORA_XDND_DATA")?,
            incr: intern(b"INCR")?,
        })
    }

    fn dnd_action_to_atom(&self, action: DndAction) -> Atom {
        if action.contains(DndAction::Move) {
            self.xdnd_action_move
        } else if action.contains(DndAction::Copy) {
            self.xdnd_action_copy
        } else if action.contains(DndAction::Ask) {
            self.xdnd_action_ask
        } else {
            self.xdnd_action_copy
        }
    }

    fn atom_to_dnd_action(&self, atom: Atom) -> DndAction {
        if atom == self.xdnd_action_copy || atom == self.xdnd_action_private {
            DndAction::Copy
        } else if atom == self.xdnd_action_move {
            DndAction::Move
        } else if atom == self.xdnd_action_ask {
            DndAction::Ask
        } else if atom == self.xdnd_action_link {
            DndAction::Copy
        } else {
            DndAction::empty()
        }
    }
}

/// Completed Wayland-source read ready to be written into an X11 `SelectionNotify`.
struct CompletedOutgoingRead {
    requestor: Window,
    selection: Atom,
    target: Atom,
    property: Atom,
    time: u32,
    bytes: Option<Vec<u8>>,
}

struct OutgoingState {
    target_window: Window,
    target_version: u32,
    accepted: bool,
    chosen_action: DndAction,
    offered_atoms: Vec<Atom>,
    atom_to_mime: HashMap<Atom, String>,
    source: Option<WlDataSource>,
    dropped_at: Option<Instant>,
}

struct IncomingState {
    source_window: Window,
    mime_to_atom: HashMap<String, Atom>,
    last_time: u32,
    accepted: bool,
    chosen_action: DndAction,
    pending_fd: Option<OwnedFd>,
    pending_target_atom: Option<Atom>,
}

/// High-level events emitted from X11 XDND into the compositor's Wayland seat.
pub(crate) enum X11DndEvent {
    /// An X11 source accepted or updated status for our outgoing Wayland drag.
    OutgoingStatus {
        accepted: bool,
        mime: Option<String>,
        action: DndAction,
    },
    /// The X11 target finished the dropped Wayland drag.
    OutgoingFinished,
    /// An X11 client dragged onto Wayland surfaces (`drop_proxy`).
    IncomingStart {
        mimes: Vec<String>,
        actions: DndAction,
    },
    /// Pointer position update from the X11 source.
    IncomingPosition { x: i32, y: i32, time: u32 },
    /// The X11 source released the button over Wayland surfaces.
    IncomingDrop,
    /// The X11 source left Wayland surfaces or abandoned the drag.
    IncomingLeave,
}

pub(crate) struct X11DndBridge {
    conn: RustConnection,
    root: Window,
    proxy: Window,
    proxy_mapped: bool,
    atoms: Atoms,
    atom_names: HashMap<Atom, String>,
    mime_atoms: HashMap<String, Atom>,
    outgoing: Option<OutgoingState>,
    incoming: Option<IncomingState>,
    x11_owns_selection: bool,
    read_tx: mpsc::Sender<CompletedOutgoingRead>,
    read_rx: mpsc::Receiver<CompletedOutgoingRead>,
}

impl X11DndBridge {
    pub(crate) fn connect(display_num: u32, width: u16, height: u16) -> Result<Self> {
        let name = format!(":{display_num}");
        let (conn, screen_num) = RustConnection::connect(Some(&name))
            .with_context(|| format!("connecting XDND to {name}"))?;
        let screen = &conn.setup().roots[screen_num];
        let root = screen.root;
        let atoms = Atoms::intern_all(&conn)?;

        let proxy = conn.generate_id()?;
        conn.create_window(
            0,
            proxy,
            root,
            0,
            0,
            width.max(1),
            height.max(1),
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new()
                .override_redirect(1)
                .event_mask(EventMask::PROPERTY_CHANGE),
        )?;
        // Advertise XDND v5 on the proxy window so X11 sources can target it.
        conn.change_property32(
            PropMode::REPLACE,
            proxy,
            atoms.xdnd_aware,
            AtomEnum::ATOM,
            &[XDND_VERSION],
        )?;

        if conn
            .extension_information(xfixes::X11_EXTENSION_NAME)?
            .is_some()
        {
            let _ = conn.xfixes_query_version(5, 0)?.reply();
            let _ = conn.xfixes_select_selection_input(
                root,
                atoms.xdnd_selection,
                SelectionEventMask::SET_SELECTION_OWNER
                    | SelectionEventMask::SELECTION_WINDOW_DESTROY
                    | SelectionEventMask::SELECTION_CLIENT_CLOSE,
            );
        }
        conn.flush()?;

        let mut atom_names = HashMap::new();
        let mut mime_atoms = HashMap::new();
        for (atom, mime) in [
            (atoms.uri_list, "text/uri-list"),
            (atoms.text_plain, "text/plain"),
            (atoms.text_plain_utf8, "text/plain;charset=utf-8"),
            (atoms.utf8_string, "text/plain;charset=utf-8"),
            (atoms.string, "text/plain"),
        ] {
            atom_names.insert(atom, mime.to_owned());
            mime_atoms.entry(mime.to_owned()).or_insert(atom);
        }

        let (read_tx, read_rx) = mpsc::channel();
        info!(
            display_number = display_num,
            proxy, "XWayland XDND v5 bridge ready"
        );
        Ok(Self {
            conn,
            root,
            proxy,
            proxy_mapped: false,
            atoms,
            atom_names,
            mime_atoms,
            outgoing: None,
            incoming: None,
            x11_owns_selection: false,
            read_tx,
            read_rx,
        })
    }

    pub(crate) fn has_outgoing_target(&self) -> bool {
        self.outgoing.is_some()
    }

    pub(crate) fn has_incoming(&self) -> bool {
        self.incoming.is_some()
    }

    fn intern_mime(&mut self, mime: &str) -> Option<Atom> {
        if let Some(&atom) = self.mime_atoms.get(mime) {
            return Some(atom);
        }
        let atom = self
            .conn
            .intern_atom(false, mime.as_bytes())
            .ok()?
            .reply()
            .ok()?
            .atom;
        self.mime_atoms.insert(mime.to_owned(), atom);
        self.atom_names.insert(atom, mime.to_owned());
        Some(atom)
    }

    fn resolve_atom_name(&mut self, atom: Atom) -> Option<String> {
        if atom == 0 {
            return None;
        }
        if let Some(name) = self.atom_names.get(&atom) {
            return Some(name.clone());
        }
        let reply = self.conn.get_atom_name(atom).ok()?.reply().ok()?;
        let name = String::from_utf8_lossy(&reply.name).into_owned();
        let normalized = match name.as_str() {
            "UTF8_STRING" => "text/plain;charset=utf-8".to_owned(),
            "STRING" | "TEXT" => "text/plain".to_owned(),
            _ => name,
        };
        self.atom_names.insert(atom, normalized.clone());
        Some(normalized)
    }

    fn xdnd_aware_version(&self, window: Window) -> Option<u32> {
        let reply = self
            .conn
            .get_property(false, window, self.atoms.xdnd_aware, AtomEnum::ANY, 0, 1)
            .ok()?
            .reply()
            .ok()?;
        reply.value32()?.next().filter(|&v| v >= 3)
    }

    /// Walk down from `toplevel` to the deepest `XdndAware` window containing
    /// `(root_x, root_y)`, falling back to `toplevel` itself.
    fn find_xdnd_target(
        &self,
        toplevel: Window,
        root_x: i16,
        root_y: i16,
    ) -> Option<(Window, u32)> {
        let mut current = toplevel;
        let mut best = self.xdnd_aware_version(toplevel).map(|v| (toplevel, v));
        for _ in 0..16 {
            let Ok(cookie) = self
                .conn
                .translate_coordinates(self.root, current, root_x, root_y)
            else {
                break;
            };
            let Ok(reply) = cookie.reply() else {
                break;
            };
            let child = reply.child;
            if child == 0 || child == current || child == self.proxy {
                break;
            }
            if let Some(v) = self.xdnd_aware_version(child) {
                best = Some((child, v));
            }
            current = child;
        }
        best
    }

    fn send_client_message(&self, target: Window, msg_type: Atom, data: [u32; 5]) {
        let event = ClientMessageEvent {
            response_type: x11rb::protocol::xproto::CLIENT_MESSAGE_EVENT,
            format: 32,
            sequence: 0,
            window: target,
            type_: msg_type,
            data: ClientMessageData::from(data),
        };
        let _ = self
            .conn
            .send_event(false, target, EventMask::NO_EVENT, event);
        let _ = self.conn.flush();
    }

    /// Wayland -> X11: hover/motion over an X11 toplevel window.
    pub(crate) fn motion_over_x11(
        &mut self,
        toplevel: Window,
        root: (i16, i16),
        mimes: &[String],
        preferred_action: DndAction,
        time: u32,
        source: Option<WlDataSource>,
    ) {
        let (root_x, root_y) = root;
        let Some((target, version)) = self.find_xdnd_target(toplevel, root_x, root_y) else {
            self.leave_x11();
            return;
        };

        let same_target = self
            .outgoing
            .as_ref()
            .is_some_and(|out| out.target_window == target && out.dropped_at.is_none());

        if !same_target {
            self.leave_x11();

            // Build offered X11 atoms + reverse lookup back to Wayland MIME.
            let mut offered_atoms = Vec::new();
            let mut atom_to_mime = HashMap::new();
            for mime in mimes {
                if let Some(atom) = self.intern_mime(mime)
                    && !offered_atoms.contains(&atom)
                {
                    offered_atoms.push(atom);
                    atom_to_mime.insert(atom, mime.clone());
                }
                if mime == "text/plain" || mime == "text/plain;charset=utf-8" {
                    for alias in [self.atoms.utf8_string, self.atoms.string] {
                        if !offered_atoms.contains(&alias) {
                            offered_atoms.push(alias);
                            atom_to_mime.insert(alias, mime.clone());
                        }
                    }
                }
            }
            if offered_atoms.is_empty() {
                return;
            }

            let _ = self
                .conn
                .set_selection_owner(self.proxy, self.atoms.xdnd_selection, time);
            let more_than_three = offered_atoms.len() > 3;
            if more_than_three {
                let _ = self.conn.change_property32(
                    PropMode::REPLACE,
                    self.proxy,
                    self.atoms.xdnd_type_list,
                    AtomEnum::ATOM,
                    &offered_atoms,
                );
            }
            let proto_ver = version.min(XDND_VERSION);
            let flags = (proto_ver << 24) | u32::from(more_than_three);
            self.send_client_message(
                target,
                self.atoms.xdnd_enter,
                [
                    self.proxy,
                    flags,
                    *offered_atoms.first().unwrap_or(&0),
                    *offered_atoms.get(1).unwrap_or(&0),
                    *offered_atoms.get(2).unwrap_or(&0),
                ],
            );
            debug!(
                target,
                proto_ver,
                types = offered_atoms.len(),
                "XDND enter sent"
            );
            self.outgoing = Some(OutgoingState {
                target_window: target,
                target_version: proto_ver,
                accepted: false,
                chosen_action: DndAction::empty(),
                offered_atoms,
                atom_to_mime,
                source,
                dropped_at: None,
            });
        }

        let pos = ((u32::from(root_x as u16)) << 16) | u32::from(root_y as u16);
        let action_atom = self.atoms.dnd_action_to_atom(preferred_action);
        self.send_client_message(
            target,
            self.atoms.xdnd_position,
            [self.proxy, 0, pos, time, action_atom],
        );
    }

    /// Wayland -> X11: pointer left X11 target or drag cancelled before drop.
    pub(crate) fn leave_x11(&mut self) {
        if let Some(out) = self.outgoing.as_ref()
            && out.dropped_at.is_none()
        {
            let target = out.target_window;
            self.send_client_message(target, self.atoms.xdnd_leave, [self.proxy, 0, 0, 0, 0]);
            debug!(target, "XDND leave sent");
            self.outgoing = None;
        }
    }

    /// Wayland -> X11: user released button while over an X11 window.
    /// Returns `true` when the X11 target accepted and `XdndDrop` was sent.
    pub(crate) fn drop_on_x11(&mut self, source: Option<WlDataSource>, time: u32) -> bool {
        let Some(out) = self.outgoing.as_mut() else {
            return false;
        };
        if !out.accepted || out.chosen_action.is_empty() {
            let target = out.target_window;
            self.outgoing = None;
            self.send_client_message(target, self.atoms.xdnd_leave, [self.proxy, 0, 0, 0, 0]);
            return false;
        }
        if source.is_some() {
            out.source = source;
        }
        out.dropped_at = Some(Instant::now());
        let target = out.target_window;
        let version = out.target_version;
        let ts = if version >= 1 { time } else { 0 };
        self.send_client_message(target, self.atoms.xdnd_drop, [self.proxy, 0, ts, 0, 0]);
        info!(target, "XDND drop sent to X11 target");
        true
    }

    /// Cancel any active outgoing or incoming XDND session cleanly (e.g. Escape).
    pub(crate) fn cancel_all(&mut self) {
        if let Some(out) = self.outgoing.take() {
            if out.dropped_at.is_none() {
                self.send_client_message(
                    out.target_window,
                    self.atoms.xdnd_leave,
                    [self.proxy, 0, 0, 0, 0],
                );
            }
            if let Some(src) = out.source
                && src.is_alive()
            {
                src.cancelled();
            }
        }
        if let Some(inc) = self.incoming.take() {
            self.send_client_message(
                inc.source_window,
                self.atoms.xdnd_finished,
                [self.proxy, 0, 0, 0, 0],
            );
        }
        self.unmap_proxy();
    }

    /// X11 -> Wayland: Wayland target updated MIME acceptance.
    pub(crate) fn set_incoming_accept(&mut self, accepted: bool) {
        if let Some(inc) = self.incoming.as_mut() {
            inc.accepted = accepted;
            self.send_incoming_status();
        }
    }

    /// X11 -> Wayland: Wayland target updated chosen action.
    pub(crate) fn set_incoming_action(&mut self, action: DndAction) {
        if let Some(inc) = self.incoming.as_mut() {
            inc.chosen_action = action;
            self.send_incoming_status();
        }
    }

    fn send_incoming_status(&self) {
        let Some(inc) = self.incoming.as_ref() else {
            return;
        };
        let accepted = inc.accepted && !inc.chosen_action.is_empty();
        // Bit 0 = will accept drop; Bit 1 = want XdndPosition for every motion.
        let flags = if accepted { 0b11 } else { 0b10 };
        let action_atom = if accepted {
            self.atoms.dnd_action_to_atom(inc.chosen_action)
        } else {
            0
        };
        self.send_client_message(
            inc.source_window,
            self.atoms.xdnd_status,
            [self.proxy, flags, 0, 0, action_atom],
        );
    }

    /// X11 -> Wayland: Wayland target requested data (`wl_data_offer.receive`).
    pub(crate) fn request_incoming_data(&mut self, mime: &str, fd: OwnedFd) {
        let Some(inc) = self.incoming.as_mut() else {
            return;
        };
        let atom = inc.mime_to_atom.get(mime).copied().or_else(|| {
            if mime == "text/plain" {
                inc.mime_to_atom
                    .get("text/plain;charset=utf-8")
                    .copied()
                    .or(Some(self.atoms.utf8_string))
            } else {
                None
            }
        });
        let Some(target_atom) = atom else {
            return;
        };
        inc.pending_fd = Some(fd);
        inc.pending_target_atom = Some(target_atom);
        let _ = self.conn.convert_selection(
            self.proxy,
            self.atoms.xdnd_selection,
            target_atom,
            self.atoms.data_prop,
            inc.last_time,
        );
        let _ = self.conn.flush();
    }

    /// X11 -> Wayland: Wayland target finished (or cancelled) receiving.
    pub(crate) fn finish_incoming(&mut self, accepted: bool) {
        if let Some(inc) = self.incoming.take() {
            let flags = u32::from(accepted);
            let action = if accepted {
                self.atoms.dnd_action_to_atom(inc.chosen_action)
            } else {
                0
            };
            self.send_client_message(
                inc.source_window,
                self.atoms.xdnd_finished,
                [self.proxy, flags, action, 0, 0],
            );
            info!(
                source = inc.source_window,
                accepted, "XDND finished sent to X11 source"
            );
        }
        self.unmap_proxy();
    }

    fn map_proxy_below(&mut self) {
        if self.proxy_mapped {
            return;
        }
        let _ = self.conn.map_window(self.proxy);
        let _ = self.conn.configure_window(
            self.proxy,
            &ConfigureWindowAux::new().stack_mode(StackMode::BELOW),
        );
        let _ = self.conn.flush();
        self.proxy_mapped = true;
    }

    fn unmap_proxy(&mut self) {
        if !self.proxy_mapped {
            return;
        }
        let _ = self.conn.unmap_window(self.proxy);
        let _ = self.conn.flush();
        self.proxy_mapped = false;
    }

    /// Pump pending X11 XDND events and completed Wayland-source pipe reads.
    pub(crate) fn poll(&mut self) -> Vec<X11DndEvent> {
        let mut out_events = Vec::new();

        // 1. Drain completed background reads for Wayland -> X11 SelectionRequests.
        while let Ok(done) = self.read_rx.try_recv() {
            self.reply_selection(done);
        }

        // 2. Guard against a hung/crashed X11 target never sending XdndFinished.
        if let Some(out) = self.outgoing.as_ref()
            && let Some(dropped_at) = out.dropped_at
            && dropped_at.elapsed() >= FINISHED_TIMEOUT
        {
            warn!("XDND target timed out without XdndFinished; cleaning up");
            if let Some(out) = self.outgoing.take()
                && let Some(src) = out.source
                && src.is_alive()
            {
                src.dnd_finished();
            }
            out_events.push(X11DndEvent::OutgoingFinished);
        }

        // 3. Drain all non-blocking X11 events from our bridge connection.
        while let Ok(Some(event)) = self.conn.poll_for_event() {
            match event {
                Event::XfixesSelectionNotify(ev) if ev.selection == self.atoms.xdnd_selection => {
                    let external = ev.owner != 0 && ev.owner != self.proxy;
                    self.x11_owns_selection = external;
                    if external {
                        self.map_proxy_below();
                    } else {
                        if self.incoming.take().is_some() {
                            out_events.push(X11DndEvent::IncomingLeave);
                        }
                        self.unmap_proxy();
                    }
                }
                Event::ClientMessage(msg) => {
                    self.handle_client_message(msg, &mut out_events);
                }
                Event::SelectionRequest(req) if req.selection == self.atoms.xdnd_selection => {
                    self.handle_selection_request(req);
                }
                Event::SelectionNotify(ev)
                    if ev.requestor == self.proxy && ev.selection == self.atoms.xdnd_selection =>
                {
                    self.handle_selection_notify(ev);
                }
                _ => {}
            }
        }
        out_events
    }

    fn handle_client_message(&mut self, msg: ClientMessageEvent, events: &mut Vec<X11DndEvent>) {
        let data = msg.data.as_data32();
        if msg.type_ == self.atoms.xdnd_status {
            let accepted = (data[1] & 1) != 0;
            let action = self.atoms.atom_to_dnd_action(data[4]);
            let chosen = if accepted {
                if action.is_empty() {
                    DndAction::Copy
                } else {
                    action
                }
            } else {
                DndAction::empty()
            };
            if let Some(out) = self.outgoing.as_mut() {
                out.accepted = accepted;
                out.chosen_action = chosen;
                let mime = accepted.then(|| {
                    out.atom_to_mime
                        .values()
                        .next()
                        .cloned()
                        .unwrap_or_else(|| "text/uri-list".to_owned())
                });
                events.push(X11DndEvent::OutgoingStatus {
                    accepted,
                    mime,
                    action: chosen,
                });
            }
        } else if msg.type_ == self.atoms.xdnd_finished {
            if let Some(out) = self.outgoing.take()
                && let Some(src) = out.source
                && src.is_alive()
            {
                src.dnd_finished();
            }
            events.push(X11DndEvent::OutgoingFinished);
        } else if msg.type_ == self.atoms.xdnd_enter && msg.window == self.proxy {
            let source_window = data[0];
            let has_type_list = (data[1] & 1) != 0;
            let mut type_atoms = Vec::new();
            if has_type_list {
                if let Ok(cookie) = self.conn.get_property(
                    false,
                    source_window,
                    self.atoms.xdnd_type_list,
                    AtomEnum::ATOM,
                    0,
                    256,
                ) && let Ok(reply) = cookie.reply()
                    && let Some(iter) = reply.value32()
                {
                    type_atoms.extend(iter);
                }
            } else {
                for &a in &data[2..5] {
                    if a != 0 {
                        type_atoms.push(a);
                    }
                }
            }
            let mut mimes = Vec::new();
            let mut mime_to_atom = HashMap::new();
            for atom in type_atoms {
                if let Some(mime) = self.resolve_atom_name(atom) {
                    if !mimes.contains(&mime) {
                        mimes.push(mime.clone());
                    }
                    mime_to_atom.entry(mime).or_insert(atom);
                }
            }
            if !mimes.is_empty() {
                info!(source = source_window, ?mimes, "XDND enter from X11 source");
                self.incoming = Some(IncomingState {
                    source_window,
                    mime_to_atom,
                    last_time: 0,
                    accepted: false,
                    chosen_action: DndAction::empty(),
                    pending_fd: None,
                    pending_target_atom: None,
                });
                events.push(X11DndEvent::IncomingStart {
                    mimes,
                    actions: DndAction::Copy | DndAction::Move,
                });
            }
        } else if msg.type_ == self.atoms.xdnd_position && msg.window == self.proxy {
            let x = (data[2] >> 16) as i16 as i32;
            let y = (data[2] & 0xFFFF) as i16 as i32;
            let time = data[3];
            if let Some(inc) = self.incoming.as_mut() {
                inc.last_time = time;
                self.send_incoming_status();
                events.push(X11DndEvent::IncomingPosition { x, y, time });
            }
        } else if msg.type_ == self.atoms.xdnd_drop && msg.window == self.proxy {
            if let Some(inc) = self.incoming.as_mut() {
                inc.last_time = data[2];
                events.push(X11DndEvent::IncomingDrop);
            }
        } else if msg.type_ == self.atoms.xdnd_leave
            && msg.window == self.proxy
            && self.incoming.take().is_some()
        {
            events.push(X11DndEvent::IncomingLeave);
        }
    }

    fn handle_selection_request(&mut self, req: SelectionRequestEvent) {
        let property = if req.property == 0 {
            req.target
        } else {
            req.property
        };
        let Some(out) = self.outgoing.as_ref() else {
            self.send_selection_notify(req.requestor, req.selection, req.target, 0, req.time);
            return;
        };
        if req.target == self.atoms.targets {
            let mut targets = vec![self.atoms.targets];
            targets.extend_from_slice(&out.offered_atoms);
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                req.requestor,
                property,
                AtomEnum::ATOM,
                &targets,
            );
            self.send_selection_notify(
                req.requestor,
                req.selection,
                req.target,
                property,
                req.time,
            );
            return;
        }
        let Some(mime) = out.atom_to_mime.get(&req.target).cloned() else {
            self.send_selection_notify(req.requestor, req.selection, req.target, 0, req.time);
            return;
        };
        let Some(source) = out.source.as_ref().filter(|s| s.is_alive()) else {
            self.send_selection_notify(req.requestor, req.selection, req.target, 0, req.time);
            return;
        };
        let Ok((mut read_end, write_end)) = UnixStream::pair() else {
            self.send_selection_notify(req.requestor, req.selection, req.target, 0, req.time);
            return;
        };
        source.send(mime, write_end.as_fd());
        drop(write_end);
        let tx = self.read_tx.clone();
        std::thread::spawn(move || {
            let _ = read_end.set_read_timeout(Some(XFER_TIMEOUT));
            let mut bytes = Vec::new();
            let ok = (&mut read_end)
                .take(MAX_XFER_BYTES as u64)
                .read_to_end(&mut bytes)
                .is_ok();
            let _ = tx.send(CompletedOutgoingRead {
                requestor: req.requestor,
                selection: req.selection,
                target: req.target,
                property,
                time: req.time,
                bytes: ok.then_some(bytes),
            });
        });
    }

    fn reply_selection(&self, done: CompletedOutgoingRead) {
        if let Some(bytes) = done.bytes {
            let _ = self.conn.change_property8(
                PropMode::REPLACE,
                done.requestor,
                done.property,
                done.target,
                &bytes,
            );
            self.send_selection_notify(
                done.requestor,
                done.selection,
                done.target,
                done.property,
                done.time,
            );
        } else {
            self.send_selection_notify(done.requestor, done.selection, done.target, 0, done.time);
        }
    }

    fn send_selection_notify(
        &self,
        requestor: Window,
        selection: Atom,
        target: Atom,
        property: Atom,
        time: u32,
    ) {
        let ev = SelectionNotifyEvent {
            response_type: x11rb::protocol::xproto::SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time,
            requestor,
            selection,
            target,
            property,
        };
        let _ = self
            .conn
            .send_event(false, requestor, EventMask::NO_EVENT, ev);
        let _ = self.conn.flush();
    }

    fn handle_selection_notify(&mut self, ev: SelectionNotifyEvent) {
        let Some(inc) = self.incoming.as_mut() else {
            return;
        };
        let Some(fd) = inc.pending_fd.take() else {
            return;
        };
        inc.pending_target_atom = None;
        if ev.property == 0 {
            return;
        }
        let Ok(cookie) = self.conn.get_property(
            true,
            self.proxy,
            ev.property,
            AtomEnum::ANY,
            0,
            (MAX_XFER_BYTES / 4) as u32,
        ) else {
            return;
        };
        let Ok(reply) = cookie.reply() else {
            return;
        };
        if reply.type_ == self.atoms.incr {
            warn!("XDND INCR transfer from X11 source skipped (oversized)");
            return;
        }
        let bytes = reply.value;
        std::thread::spawn(move || {
            let mut file = std::fs::File::from(fd);
            let _ = file.write_all(&bytes);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_atom_mapping_round_trips_copy_move_ask() {
        let atoms = Atoms {
            xdnd_aware: 1,
            xdnd_enter: 2,
            xdnd_position: 3,
            xdnd_status: 4,
            xdnd_leave: 5,
            xdnd_drop: 6,
            xdnd_finished: 7,
            xdnd_type_list: 8,
            xdnd_selection: 9,
            xdnd_action_copy: 10,
            xdnd_action_move: 11,
            xdnd_action_link: 12,
            xdnd_action_ask: 13,
            xdnd_action_private: 14,
            targets: 15,
            uri_list: 16,
            text_plain: 17,
            text_plain_utf8: 18,
            utf8_string: 19,
            string: 20,
            data_prop: 21,
            incr: 22,
        };
        assert_eq!(
            atoms.atom_to_dnd_action(atoms.xdnd_action_copy),
            DndAction::Copy
        );
        assert_eq!(
            atoms.atom_to_dnd_action(atoms.xdnd_action_move),
            DndAction::Move
        );
        assert_eq!(
            atoms.atom_to_dnd_action(atoms.xdnd_action_ask),
            DndAction::Ask
        );
        assert_eq!(atoms.atom_to_dnd_action(0), DndAction::empty());
        assert_eq!(
            atoms.dnd_action_to_atom(DndAction::Move),
            atoms.xdnd_action_move
        );
        assert_eq!(
            atoms.dnd_action_to_atom(DndAction::Copy),
            atoms.xdnd_action_copy
        );
    }
}
