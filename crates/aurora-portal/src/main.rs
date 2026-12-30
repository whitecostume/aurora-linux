//! Aurora's xdg-desktop-portal backend.
//!
//! Implemented interfaces:
//! * `org.freedesktop.impl.portal.Notification` — forwards to the shell toast channel.
//! * `org.freedesktop.impl.portal.Screenshot` — asks the compositor for a PNG
//!   through its private control socket.
//! * `org.freedesktop.impl.portal.FileChooser` — picks a host file and exposes
//!   it through the FUSE document portal (`docs`), or falls back to a
//!   copy + write-back delivery when FUSE is unavailable.

mod access;
mod app_chooser;
mod appimage_capture;
mod appimage_links;
mod clipboard;
mod docs;
mod file_manager;
mod file_transfer;
mod settings;

use std::{
    collections::{HashMap, HashSet},
    env,
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Write, copy},
    os::unix::ffi::OsStrExt,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, bail};
use aurora_appd::{AppId, AppSpace, AuditLog};
use aurora_common::ipc::{
    CONTROL_SOCKET_NAME, ControlRequest, ControlResponse, NOTIFY_SOCKET_NAME, NotifyMessage,
    control_call,
};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{fdo, message::Header, names::BusName};

const SERVICE_NAME: &str = "org.freedesktop.impl.portal.desktop.aurora";
const OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";
static SHOT_COUNTER: AtomicU64 = AtomicU64::new(1);
static CHOICE_COUNTER: AtomicU64 = AtomicU64::new(1);
static WRITEBACK_COUNTER: AtomicU64 = AtomicU64::new(1);
const MAX_DELIVERY_BYTES: u64 = 4 * 1024 * 1024 * 1024;

struct NotificationBackend {
    socket: PathBuf,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Notification")]
impl NotificationBackend {
    #[allow(clippy::too_many_arguments)]
    fn add_notification(
        &self,
        id: String,
        app_id: String,
        icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
    ) {
        let _ = hints;
        let title = if summary.is_empty() {
            app_id.clone()
        } else {
            summary
        };
        let body = if body.is_empty() {
            app_id.clone()
        } else {
            body
        };
        let parsed_actions = actions
            .as_chunks::<2>()
            .0
            .iter()
            .filter(|pair| !pair[0].is_empty() && !pair[1].is_empty())
            .map(|pair| aurora_common::ipc::NotificationAction {
                id: pair[0].clone(),
                label: pair[1].clone(),
            })
            .collect();
        // Portal notifications are always toasts; OSDs are a session-level
        // signal from aurora-notify, never from an application.
        let message = NotifyMessage {
            title,
            body,
            kind: String::new(),
            value: 0,
            app_id,
            icon,
            notification_id: id,
            actions: parsed_actions,
            sound: None,
        };
        if let Err(err) = send(&self.socket, &message) {
            eprintln!("aurora-portal: could not forward notification: {err:?}");
        }
    }

    fn remove_notification(&self, id: String, app_id: String) {
        let _ = (id, app_id);
    }
}

/// Shared state for session-based portals. Sessions are exported as
/// `org.freedesktop.impl.portal.Session` objects at the handle path, so the
/// frontend can close them without another round trip.
#[derive(Clone)]
struct PortalRuntime {
    control: PathBuf,
    picker: PathBuf,
    screencast: PathBuf,
    sessions: Arc<Mutex<HashMap<OwnedObjectPath, RemoteSession>>>,
    screencast_sessions: Arc<Mutex<HashMap<OwnedObjectPath, ScreenCastSession>>>,
    connection: Arc<Mutex<Option<zbus::blocking::Connection>>>,
    /// The selection bridge, once the Wayland connection is up.
    clipboard: Arc<Mutex<Option<clipboard::Bridge>>>,
    /// Sessions that asked for clipboard access and started successfully.
    clipboard_sessions: Arc<Mutex<HashSet<OwnedObjectPath>>>,
}

struct ScreenCastSession {
    app_id: String,
    overlay_cursor: bool,
    started: bool,
    child: Option<std::process::Child>,
}

#[derive(Clone, Debug)]
struct RemoteSession {
    app_id: String,
    devices: u32,
    started: bool,
    clipboard: bool,
}

impl PortalRuntime {
    /// One request/response round trip on the compositor's control socket.
    fn control(&self, request: ControlRequest) -> Result<ControlResponse> {
        let reply = control_call(&self.control, &request, Duration::from_secs(2))
            .with_context(|| format!("calling control socket {}", self.control.display()))?;
        if !reply.ok {
            bail!("compositor rejected {}: {}", request.kind(), reply.error);
        }
        Ok(reply)
    }

    /// Ask the user before granting remote input. Tests use a debug-only
    /// auto-approve switch; a release build always shows the picker card.
    fn approve(&self, app_id: &str, prompt: &str, scope: Option<&str>) -> bool {
        if cfg!(debug_assertions) && env::var_os("AURORA_PORTAL_AUTO_APPROVE").is_some() {
            return true;
        }
        let label = if app_id.is_empty() {
            "An application"
        } else {
            app_id
        };
        let mut picker = Command::new(&self.picker);
        if let Some(scope) = scope {
            picker.env("AURORA_PERMISSION_SCOPE", scope);
        }
        picker
            .arg(prompt)
            .arg(format!("--app={label}"))
            .status()
            .map(|status| status.success())
            .unwrap_or_else(|err| {
                eprintln!("aurora-portal: consent prompt failed: {err}");
                false
            })
    }
}

struct RemoteDesktopBackend {
    runtime: PortalRuntime,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.RemoteDesktop")]
impl RemoteDesktopBackend {
    /// Version 2 is required by the frontend's Clipboard portal
    /// (`remote_desktop_session_can_request_clipboard` checks it).
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        2
    }

    /// Keyboard (1) and pointer (2).
    #[zbus(property)]
    fn available_device_types(&self) -> u32 {
        3
    }

    fn create_session(
        &self,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let _ = (handle, options);
        // The frontend passes an empty app-id for unconfined callers (a
        // script without a desktop file). Keep it: every later call uses the
        // same value, and the consent card substitutes a generic label.
        if app_id.len() > 255 {
            return (2, HashMap::new());
        }
        self.runtime.sessions.lock().unwrap().insert(
            session_handle.clone(),
            RemoteSession {
                app_id,
                devices: 3,
                started: false,
                clipboard: false,
            },
        );
        let Some(connection) = self.runtime.connection.lock().unwrap().clone() else {
            self.runtime
                .sessions
                .lock()
                .unwrap()
                .remove(&session_handle);
            return (2, HashMap::new());
        };
        let path = session_handle.clone();
        let session = PortalSession {
            runtime: self.runtime.clone(),
            path,
        };
        match connection.object_server().at(&session_handle, session) {
            Ok(_) => {}
            Err(err) => {
                eprintln!("session export failed: {err}");
                self.runtime
                    .sessions
                    .lock()
                    .unwrap()
                    .remove(&session_handle);
                return (2, HashMap::new());
            }
        }
        (0, HashMap::new())
    }

    fn select_devices(
        &self,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let _ = handle;
        let mut sessions = self.runtime.sessions.lock().unwrap();
        let Some(session) = sessions.get_mut(&session_handle) else {
            return (2, HashMap::new());
        };
        if session.app_id != app_id {
            return (2, HashMap::new());
        }
        let types = option_u32(&options, "types").unwrap_or(3) & 3;
        if types == 0 {
            return (2, HashMap::new());
        }
        session.devices = types;
        (0, HashMap::new())
    }

    fn start(
        &self,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let _ = (handle, parent_window, options);
        let session = self
            .runtime
            .sessions
            .lock()
            .unwrap()
            .get(&session_handle)
            .cloned();
        let Some(session) = session else {
            return (2, HashMap::new());
        };
        if session.app_id != app_id {
            return (2, HashMap::new());
        }
        if !self
            .runtime
            .approve(&session.app_id, "--confirm-remote", None)
        {
            return (1, HashMap::new());
        }
        if let Some(session) = self
            .runtime
            .sessions
            .lock()
            .unwrap()
            .get_mut(&session_handle)
        {
            session.started = true;
        }
        let clipboard_available = self.runtime.clipboard.lock().unwrap().is_some();
        let clipboard_enabled = session.clipboard && clipboard_available;
        if clipboard_enabled {
            self.runtime
                .clipboard_sessions
                .lock()
                .unwrap()
                .insert(session_handle.clone());
            if let Some(bridge) = self.runtime.clipboard.lock().unwrap().as_ref() {
                bridge.refresh();
            }
        }
        let mut results = HashMap::new();
        if let Ok(value) = OwnedValue::try_from(Value::U32(session.devices)) {
            results.insert("devices".to_string(), value);
        }
        if let Ok(value) = OwnedValue::try_from(Value::Bool(clipboard_enabled)) {
            results.insert("clipboard_enabled".to_string(), value);
        }
        (0, results)
    }

    fn notify_keyboard_keycode(
        &self,
        session_handle: OwnedObjectPath,
        options: HashMap<String, OwnedValue>,
        keycode: i32,
        state: u32,
    ) {
        let _ = options;
        if keycode < 0 || !self.runtime.active(&session_handle) {
            return;
        }
        let request = ControlRequest::InputKey {
            keycode: keycode as u32,
            pressed: state != 0,
        };
        if let Err(err) = self.runtime.control(request) {
            eprintln!("aurora-portal: remote key failed: {err:#}");
        }
    }

    fn notify_keyboard_keysym(
        &self,
        _session_handle: OwnedObjectPath,
        _options: HashMap<String, OwnedValue>,
        _keysym: i32,
        _state: u32,
    ) {
        // Keysyms need an xkb keymap; clients should use keycodes for now.
    }

    fn notify_pointer_motion(
        &self,
        session_handle: OwnedObjectPath,
        options: HashMap<String, OwnedValue>,
        dx: f64,
        dy: f64,
    ) {
        let _ = options;
        if !self.runtime.active(&session_handle) {
            return;
        }
        let request = ControlRequest::InputPointerMotion {
            delta_x: dx,
            delta_y: dy,
        };
        if let Err(err) = self.runtime.control(request) {
            eprintln!("aurora-portal: remote motion failed: {err:#}");
        }
    }

    fn notify_pointer_motion_absolute(
        &self,
        _session_handle: OwnedObjectPath,
        _options: HashMap<String, OwnedValue>,
        _stream: u32,
        _x: f64,
        _y: f64,
    ) {
        // Absolute motion needs a ScreenCast stream to map coordinates into;
        // relative motion is the supported v1 path.
    }

    fn notify_pointer_button(
        &self,
        session_handle: OwnedObjectPath,
        options: HashMap<String, OwnedValue>,
        button: i32,
        state: u32,
    ) {
        let _ = options;
        if button < 0 || !self.runtime.active(&session_handle) {
            return;
        }
        let request = ControlRequest::InputPointerButton {
            button: button as u32,
            pressed: state != 0,
        };
        if let Err(err) = self.runtime.control(request) {
            eprintln!("aurora-portal: remote button failed: {err:#}");
        }
    }

    fn notify_pointer_axis(
        &self,
        session_handle: OwnedObjectPath,
        options: HashMap<String, OwnedValue>,
        dx: f64,
        dy: f64,
    ) {
        let _ = options;
        if !self.runtime.active(&session_handle) {
            return;
        }
        let request = ControlRequest::InputPointerAxis {
            delta_x: dx,
            delta_y: dy,
        };
        if let Err(err) = self.runtime.control(request) {
            eprintln!("aurora-portal: remote axis failed: {err:#}");
        }
    }

    fn notify_pointer_axis_discrete(
        &self,
        session_handle: OwnedObjectPath,
        options: HashMap<String, OwnedValue>,
        axis: u32,
        steps: i32,
    ) {
        let _ = options;
        if !self.runtime.active(&session_handle) {
            return;
        }
        let delta = steps as f64 * 15.0;
        let (dx, dy) = if axis == 0 {
            (0.0, delta)
        } else {
            (delta, 0.0)
        };
        let request = ControlRequest::InputPointerAxis {
            delta_x: dx,
            delta_y: dy,
        };
        if let Err(err) = self.runtime.control(request) {
            eprintln!("aurora-portal: remote discrete axis failed: {err:#}");
        }
    }

    fn notify_touch_down(
        &self,
        _session_handle: OwnedObjectPath,
        _options: HashMap<String, OwnedValue>,
        _stream: u32,
        _slot: u32,
        _x: f64,
        _y: f64,
    ) {
    }

    fn notify_touch_motion(
        &self,
        _session_handle: OwnedObjectPath,
        _options: HashMap<String, OwnedValue>,
        _stream: u32,
        _slot: u32,
        _x: f64,
        _y: f64,
    ) {
    }

    fn notify_touch_up(
        &self,
        _session_handle: OwnedObjectPath,
        _options: HashMap<String, OwnedValue>,
        _slot: u32,
    ) {
    }

    /// RemoteDesktop v2 method. Aurora does not expose EIS yet; the method
    /// exists so the interface version 2 (needed for clipboard access) is
    /// complete, and returns a clear error.
    fn connect_to_eis(
        &self,
        _session_handle: OwnedObjectPath,
        _app_id: String,
        _options: HashMap<String, OwnedValue>,
    ) -> fdo::Result<zbus::zvariant::OwnedFd> {
        Err(fdo::Error::NotSupported(
            "the Aurora backend does not provide EIS".to_string(),
        ))
    }
}

struct ScreenCastBackend {
    runtime: PortalRuntime,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.ScreenCast")]
impl ScreenCastBackend {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        4
    }

    /// Monitors only.
    #[zbus(property)]
    fn available_source_types(&self) -> u32 {
        1
    }

    /// Hidden and embedded cursor modes. Network Displays requests embedded.
    #[zbus(property)]
    fn available_cursor_modes(&self) -> u32 {
        1 | 2
    }

    fn create_session(
        &self,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let _ = (handle, options);
        if app_id.len() > 255 {
            return (2, HashMap::new());
        }
        self.runtime.screencast_sessions.lock().unwrap().insert(
            session_handle.clone(),
            ScreenCastSession {
                app_id,
                overlay_cursor: false,
                started: false,
                child: None,
            },
        );
        let Some(connection) = self.runtime.connection.lock().unwrap().clone() else {
            self.runtime
                .screencast_sessions
                .lock()
                .unwrap()
                .remove(&session_handle);
            return (2, HashMap::new());
        };
        let session = PortalSession {
            runtime: self.runtime.clone(),
            path: session_handle.clone(),
        };
        if connection
            .object_server()
            .at(&session_handle, session)
            .is_err()
        {
            self.runtime
                .screencast_sessions
                .lock()
                .unwrap()
                .remove(&session_handle);
            return (2, HashMap::new());
        }
        (0, HashMap::new())
    }

    fn select_sources(
        &self,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let _ = handle;
        let mut sessions = self.runtime.screencast_sessions.lock().unwrap();
        let Some(session) = sessions.get_mut(&session_handle) else {
            return (2, HashMap::new());
        };
        if session.app_id != app_id {
            return (2, HashMap::new());
        }
        let types = option_u32(&options, "types").unwrap_or(1);
        if types & 1 == 0 {
            // Only monitors are advertised.
            return (2, HashMap::new());
        }
        let cursor = option_u32(&options, "cursor_mode").unwrap_or(1);
        if !matches!(cursor, 1 | 2) {
            return (2, HashMap::new());
        }
        session.overlay_cursor = cursor == 2;
        (0, HashMap::new())
    }

    #[allow(clippy::too_many_arguments)]
    async fn start(
        &self,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        options: HashMap<String, OwnedValue>,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let _ = (parent_window, options);
        let (session, overlay_cursor) = {
            let sessions = self.runtime.screencast_sessions.lock().unwrap();
            let Some(session) = sessions.get(&session_handle) else {
                return (2, HashMap::new());
            };
            if session.app_id != app_id {
                return (2, HashMap::new());
            }
            (session.app_id.clone(), session.overlay_cursor)
        };
        let Ok(launch) = appimage_links::request_launch(connection, &header, &handle).await else {
            return (2, HashMap::new());
        };
        let label = launch
            .as_ref()
            .map_or(session.as_str(), |app| app.id.as_str());
        if !self.runtime.approve(
            label,
            "--confirm-screencast",
            launch.as_ref().map(|app| app.scope.as_str()),
        ) {
            return (1, HashMap::new());
        }

        let mut producer = Command::new(&self.runtime.screencast);
        producer.args(["--fps", "30"]);
        if overlay_cursor {
            producer.arg("--overlay-cursor");
        }
        let mut child = match producer
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
        {
            Ok(child) => child,
            Err(err) => {
                eprintln!("aurora-portal: cannot start aurora-screencast: {err}");
                return (2, HashMap::new());
            }
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return (2, HashMap::new());
        };
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let _ = tx.send(line);
        });
        let line = rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default();
        let Some((node_id, width, height)) = parse_stream_line(&line) else {
            eprintln!("aurora-portal: aurora-screencast did not report a node: {line:?}");
            let _ = child.kill();
            let _ = child.wait();
            return (2, HashMap::new());
        };

        let mut sessions = self.runtime.screencast_sessions.lock().unwrap();
        let Some(session) = sessions.get_mut(&session_handle) else {
            let _ = child.kill();
            let _ = child.wait();
            return (2, HashMap::new());
        };
        session.started = true;
        session.child = Some(child);
        (0, stream_results(node_id, width, height))
    }
}

fn stream_results(node_id: u32, width: i32, height: i32) -> HashMap<String, OwnedValue> {
    let mut properties = HashMap::new();
    if let Ok(value) = OwnedValue::try_from(Value::new((0i32, 0i32))) {
        properties.insert("position".to_string(), value);
    }
    if let Ok(value) = OwnedValue::try_from(Value::new((width, height))) {
        properties.insert("size".to_string(), value);
    }
    if let Ok(value) = OwnedValue::try_from(Value::U32(1)) {
        properties.insert("source_type".to_string(), value);
    }
    let streams = vec![(node_id, properties)];
    let mut results = HashMap::new();
    if let Ok(value) = OwnedValue::try_from(Value::new(streams)) {
        results.insert("streams".to_string(), value);
    }
    results
}

fn parse_stream_line(line: &str) -> Option<(u32, i32, i32)> {
    let mut parts = line.split_whitespace();
    if parts.next()? != "node-id" {
        return None;
    }
    let node_id = parts.next()?.parse().ok()?;
    if parts.next()? != "size" {
        return None;
    }
    let (width, height) = parts.next()?.split_once('x')?;
    Some((node_id, width.parse().ok()?, height.parse().ok()?))
}

impl PortalRuntime {
    fn active(&self, session_handle: &OwnedObjectPath) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(session_handle)
            .is_some_and(|session| session.started)
    }

    fn clipboard_active(&self, session_handle: &OwnedObjectPath) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(session_handle)
            .is_some_and(|session| session.started && session.clipboard)
    }

    fn bridge(&self) -> Option<clipboard::Bridge> {
        self.clipboard.lock().unwrap().clone()
    }
}

struct ClipboardBackend {
    runtime: PortalRuntime,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Clipboard")]
impl ClipboardBackend {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }

    /// The frontend calls this before starting a RemoteDesktop session.
    /// `Start` reports `clipboard_enabled` only after the bridge is ready.
    fn request_clipboard(
        &self,
        session_handle: OwnedObjectPath,
        options: HashMap<String, OwnedValue>,
    ) {
        let _ = options;
        if let Some(session) = self
            .runtime
            .sessions
            .lock()
            .unwrap()
            .get_mut(&session_handle)
        {
            session.clipboard = true;
        }
    }

    /// The session claims the selection with the listed mime types. An empty
    /// list releases it.
    fn set_selection(&self, session_handle: OwnedObjectPath, options: HashMap<String, OwnedValue>) {
        if !self.runtime.clipboard_active(&session_handle) {
            return;
        }
        let mime_types = options
            .get("mime_types")
            .and_then(|value| Vec::<String>::try_from(value.clone()).ok())
            .unwrap_or_default();
        let Some(bridge) = self.runtime.bridge() else {
            return;
        };
        if let Err(err) = bridge.set_selection(session_handle, mime_types) {
            eprintln!("aurora-portal: SetSelection failed: {err:#}");
        }
    }

    /// Hand the app a pipe it writes the selection into for a transfer the
    /// compositor asked for.
    fn selection_write(
        &self,
        session_handle: OwnedObjectPath,
        serial: u32,
    ) -> fdo::Result<zbus::zvariant::OwnedFd> {
        if !self.runtime.clipboard_active(&session_handle) {
            return Err(fdo::Error::AccessDenied(
                "clipboard access is not enabled for this session".to_string(),
            ));
        }
        let Some(bridge) = self.runtime.bridge() else {
            return Err(fdo::Error::Failed(
                "the clipboard bridge is unavailable".to_string(),
            ));
        };
        let Some(writer) = bridge.take_write(serial) else {
            return Err(fdo::Error::Failed(format!(
                "no pending clipboard transfer {serial}"
            )));
        };
        let fd: std::os::fd::OwnedFd = writer.into();
        Ok(zbus::zvariant::OwnedFd::from(fd))
    }

    fn selection_write_done(&self, session_handle: OwnedObjectPath, serial: u32, success: bool) {
        let _ = (session_handle, serial, success);
    }

    /// Return a read end for the current selection. The compositor writes into
    /// the pipe when the owning client services the request.
    fn selection_read(
        &self,
        session_handle: OwnedObjectPath,
        mime_type: String,
    ) -> fdo::Result<zbus::zvariant::OwnedFd> {
        if !self.runtime.clipboard_active(&session_handle) {
            return Err(fdo::Error::AccessDenied(
                "clipboard access is not enabled for this session".to_string(),
            ));
        }
        let Some(bridge) = self.runtime.bridge() else {
            return Err(fdo::Error::Failed(
                "the clipboard bridge is unavailable".to_string(),
            ));
        };
        let fd = bridge
            .read(mime_type)
            .map_err(|err| fdo::Error::Failed(format!("{err:#}")))?;
        Ok(zbus::zvariant::OwnedFd::from(fd))
    }
}

struct PortalSession {
    runtime: PortalRuntime,
    path: OwnedObjectPath,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Session")]
impl PortalSession {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }

    fn close(&self) {
        self.runtime.sessions.lock().unwrap().remove(&self.path);
        self.runtime
            .clipboard_sessions
            .lock()
            .unwrap()
            .remove(&self.path);
        if let Some(bridge) = self.runtime.bridge() {
            bridge.clear(self.path.clone());
        }
        if let Some(mut session) = self
            .runtime
            .screencast_sessions
            .lock()
            .unwrap()
            .remove(&self.path)
            && let Some(mut child) = session.child.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(connection) = self.runtime.connection.lock().unwrap().clone() {
            let _ = connection
                .object_server()
                .remove::<PortalSession, _>(self.path.clone());
        }
    }
}

fn option_u32(options: &HashMap<String, OwnedValue>, key: &str) -> Option<u32> {
    options
        .get(key)
        .and_then(|value| u32::try_from(value.clone()).ok())
}

async fn verified_frontend(connection: &zbus::Connection, header: &Header<'_>) -> bool {
    let Ok(owner) = app_chooser::frontend_owner(connection, header).await else {
        return false;
    };
    let Ok(bus) = fdo::DBusProxy::new(connection).await else {
        return false;
    };
    let Ok(pid) = bus
        .get_connection_unix_process_id(BusName::Unique(owner.into()))
        .await
    else {
        return false;
    };
    let Ok(path) = fs::read_link(format!("/proc/{pid}/exe")) else {
        return false;
    };
    let mut expected = PathBuf::from("/usr/libexec/xdg-desktop-portal");
    if cfg!(debug_assertions)
        && let Some(driver) = env::var_os("AURORA_TEST_PORTAL_FRONTEND")
    {
        expected = driver.into();
    }
    expected.canonicalize().is_ok_and(|exe| path == exe)
}

struct ScreenshotBackend {
    control: PathBuf,
    directory: PathBuf,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Screenshot")]
impl ScreenshotBackend {
    async fn screenshot(
        &self,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        options: HashMap<String, OwnedValue>,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let _ = (handle, app_id, parent_window, options);
        // A client must not use this signed process as a capture proxy by
        // calling the implementation interface directly. Bind the sender
        // to both the bus owner and the installed desktop portal executable.
        if !verified_frontend(connection, &header).await {
            return (2, HashMap::new());
        }
        match self.capture() {
            Ok(path) => {
                let uri = format!("file://{}", path.display());
                let mut results = HashMap::new();
                if let Ok(value) = OwnedValue::try_from(Value::from(uri)) {
                    results.insert("uri".to_string(), value);
                }
                (0, results)
            }
            Err(err) => {
                eprintln!("aurora-portal: screenshot failed: {err:?}");
                (2, HashMap::new())
            }
        }
    }
}

impl ScreenshotBackend {
    fn capture(&self) -> Result<PathBuf> {
        fs::create_dir_all(&self.directory)
            .with_context(|| format!("creating {}", self.directory.display()))?;
        let path = self.directory.join(format!(
            "screenshot-{}-{}.png",
            std::process::id(),
            SHOT_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let request = ControlRequest::Screenshot {
            path: path.to_string_lossy().into_owned(),
        };
        let reply = control_call(&self.control, &request, Duration::from_secs(3))
            .with_context(|| format!("requesting screenshot via {}", self.control.display()))?;
        if !reply.ok {
            bail!("compositor rejected screenshot: {}", reply.error);
        }
        if !path.exists() {
            bail!("compositor reported success but wrote no file");
        }
        Ok(path)
    }
}

struct FileChooserBackend {
    picker: PathBuf,
    directory: PathBuf,
    docs: Option<docs::DocStore>,
}

/// Extract the sandbox application ID from a systemd app scope name, if any.
///
/// Matches `aurora-app-<id>-<pid>.scope` and `app-flatpak-<id>-<pid>.scope`.
pub(crate) fn parse_app_id_from_scope(scope: &str) -> Option<String> {
    let inner = scope.strip_suffix(".scope")?;
    let rest = inner
        .strip_prefix("aurora-app-")
        .or_else(|| inner.strip_prefix("app-flatpak-"))?;
    let (id, suffix) = rest.rsplit_once('-')?;
    if !id.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
        Some(id.to_owned())
    } else {
        None
    }
}

async fn caller_pid(header: &Header<'_>, conn: &zbus::Connection) -> Option<u32> {
    let sender = header.sender()?.as_str();
    let reply = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetConnectionUnixProcessID",
            &(sender,),
        )
        .await
        .ok()?;
    reply.body().deserialize::<u32>().ok()
}

pub(crate) async fn caller_app_scope(
    header: &Header<'_>,
    conn: &zbus::Connection,
) -> Option<String> {
    let pid = caller_pid(header, conn).await?;
    let contents = fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    contents.lines().find_map(|line| {
        let path = line.strip_prefix("0::")?;
        path.split('/').rev().find_map(parse_app_id_from_scope)
    })
}

pub(crate) async fn caller_is_sandboxed(header: &Header<'_>, conn: &zbus::Connection) -> bool {
    caller_app_scope(header, conn).await.is_some()
}

pub(crate) fn copy_readonly_drop_into_appspace(
    app_id: &AppId,
    source: &Path,
) -> Result<std::ffi::OsString> {
    let canonical = source
        .canonicalize()
        .with_context(|| format!("resolving {}", source.display()))?;
    let meta = fs::symlink_metadata(&canonical)
        .with_context(|| format!("reading metadata of {}", canonical.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        bail!("drop source is not a regular file");
    }
    if meta.len() > MAX_DELIVERY_BYTES {
        bail!("drop source exceeds delivery size limit");
    }
    let space = AppSpace::for_current_user(app_id)?;
    let portal_dir = space.home().join("portal");
    // The sandbox owns its home. Pin the portal directory before creating
    // files and never follow a replacement symlink when setting modes.
    fs::create_dir_all(&portal_dir)?;
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(&portal_dir)?;
    directory.set_permissions(fs::Permissions::from_mode(0o700))?;
    use std::os::fd::AsRawFd;
    let portal_dir = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()));
    let base_name = canonical
        .file_name()
        .map(|n| n.to_string_lossy().replace('/', "_"))
        .filter(|n| !n.is_empty() && n != "." && n != "..")
        .unwrap_or_else(|| "file".to_string());
    let mut reader = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&canonical)?;
    let (stem, ext) = match base_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, Some(e)),
        _ => (base_name.as_str(), None),
    };
    for counter in 0..10_000u32 {
        let candidate = if counter == 0 {
            base_name.clone()
        } else if let Some(ext) = ext {
            format!("{stem}-{counter}.{ext}")
        } else {
            format!("{stem}-{counter}")
        };
        let target = portal_dir.join(&candidate);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&target)
        {
            Ok(mut writer) => {
                copy(&mut reader, &mut writer)?;
                writer.sync_all().ok();
                writer.set_permissions(fs::Permissions::from_mode(0o444))?;
                return Ok(std::ffi::OsString::from(candidate));
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.into()),
        }
    }
    bail!("could not reserve a free portal file name")
}

/// Trusted document lifecycle interface. A session component (or the test
/// harness) can revoke a single document or drop everything for an app. This
/// is Aurora-specific because the standard document portal does not expose
/// per-app lifetime management.
struct DocumentsBackend {
    docs: Option<docs::DocStore>,
    mount: PathBuf,
}

#[zbus::interface(name = "org.aurora.DocumentPortal1")]
impl DocumentsBackend {
    fn list_documents(&self) -> Vec<(String, String)> {
        self.docs
            .as_ref()
            .map(docs::DocStore::list)
            .unwrap_or_default()
    }

    fn revoke_document(&self, app_id: String, name: String) -> bool {
        let removed = self
            .docs
            .as_ref()
            .is_some_and(|docs| docs.revoke(&app_id, OsStr::new(&name)));
        if removed {
            eprintln!("aurora-portal: revoked document {app_id}/{name}");
        }
        removed
    }

    fn close_app_documents(&self, app_id: String) -> u32 {
        let closed = self
            .docs
            .as_ref()
            .map(|docs| docs.close_app(&app_id))
            .unwrap_or(0);
        if closed > 0 {
            eprintln!("aurora-portal: closed {closed} document(s) for {app_id}");
        }
        closed as u32
    }

    fn mount_point(&self) -> String {
        self.mount.to_string_lossy().into_owned()
    }

    /// Expose host files dropped onto a sandboxed `aurora-appd` application
    /// read-only under `/app/home/portal/<name>` and record the authorization
    /// in the tamper-evident audit log.
    ///
    /// Callable only by unsandboxed session components (such as `aurora-comp`
    /// after `drop_performed`); sandboxed apps are refused.
    async fn share_drop(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
        app_id: String,
        paths: Vec<String>,
    ) -> fdo::Result<Vec<String>> {
        if caller_is_sandboxed(&header, conn).await {
            return Err(fdo::Error::AccessDenied(
                "sandboxed clients cannot invoke ShareDrop".into(),
            ));
        }
        let parsed = AppId::parse(&app_id)
            .map_err(|err| fdo::Error::InvalidArgs(format!("invalid app_id: {err}")))?;
        let binding = self
            .docs
            .as_ref()
            .map(|d| d.binding(parsed.as_str()))
            .unwrap_or(docs::Binding::Absent);
        if binding == docs::Binding::Stale {
            return Err(fdo::Error::Failed(
                "application holds a stale document-portal mount".into(),
            ));
        }
        let mut exposed = Vec::new();
        let mut names = Vec::new();
        let mode = if binding == docs::Binding::Current {
            "fuse"
        } else {
            "copy"
        };
        for raw in paths {
            let path = PathBuf::from(&raw);
            if !path.is_absolute()
                || path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                continue;
            }
            let shared = if binding == docs::Binding::Current {
                self.docs
                    .as_ref()
                    .unwrap()
                    .share_readonly(parsed.as_str(), &path)
            } else {
                copy_readonly_drop_into_appspace(&parsed, &path)
            };
            match shared {
                Ok(name) => {
                    let name_str = name.to_string_lossy().into_owned();
                    names.push(name_str.clone());
                    exposed.push(format!("/app/home/portal/{name_str}"));
                }
                Err(err) => {
                    eprintln!(
                        "aurora-portal: ShareDrop skipped {} for {}: {err:#}",
                        path.display(),
                        parsed.as_str()
                    );
                }
            }
        }
        if !names.is_empty()
            && let Err(err) = AuditLog::record_dnd_share(&parsed, mode, &names)
        {
            eprintln!("aurora-portal: failed to audit ShareDrop: {err:#}");
        }
        eprintln!(
            "aurora-portal: ShareDrop app={} mode={} count={}",
            parsed.as_str(),
            mode,
            exposed.len()
        );
        Ok(exposed)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PortalFilter {
    label: String,
    rules: Vec<(u32, String)>,
}

/// Parse XDG Desktop Portal `FileChooser` `filters` (`a(sa(us))`),
/// `current_filter` (`(sa(us))`), and `current_folder` (`ay`) options.
fn parse_file_chooser_filters(
    options: &HashMap<String, OwnedValue>,
) -> (Vec<PortalFilter>, Option<usize>, Option<PathBuf>) {
    let filters = options
        .get("filters")
        .and_then(|v| <Vec<(String, Vec<(u32, String)>)>>::try_from(v.clone()).ok())
        .map(|list| {
            list.into_iter()
                .map(|(label, rules)| PortalFilter { label, rules })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let current = options
        .get("current_filter")
        .and_then(|v| <(String, Vec<(u32, String)>)>::try_from(v.clone()).ok())
        .map(|(label, rules)| PortalFilter { label, rules });

    let mut all_filters = filters;
    let current_index = if let Some(cur) = current {
        if let Some(pos) = all_filters.iter().position(|f| *f == cur) {
            Some(pos)
        } else {
            all_filters.insert(0, cur);
            Some(0)
        }
    } else if !all_filters.is_empty() {
        Some(0)
    } else {
        None
    };

    let current_folder = options
        .get("current_folder")
        .and_then(|v| Vec::<u8>::try_from(v.clone()).ok())
        .and_then(|bytes| {
            let trimmed = bytes.strip_suffix(&[0]).unwrap_or(&bytes);
            std::str::from_utf8(trimmed).ok().map(PathBuf::from)
        })
        .filter(|p| p.is_dir());

    (all_filters, current_index, current_folder)
}

fn encode_portal_filter(filter: &PortalFilter) -> Option<OwnedValue> {
    let val = Value::from((filter.label.clone(), filter.rules.clone()));
    OwnedValue::try_from(val).ok()
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooserBackend {
    #[allow(clippy::too_many_arguments)]
    async fn open_file(
        &self,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: HashMap<String, OwnedValue>,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let _ = (parent_window, title);
        let directory = options
            .get("directory")
            .and_then(|value| bool::try_from(value).ok())
            .unwrap_or(false);
        let (filters, current_filter, current_folder) = parse_file_chooser_filters(&options);
        let Ok(recipient) = self.recipient(connection, &header, &handle, app_id).await else {
            return (2, HashMap::new());
        };
        // /app/home and /tmp are not host folders. Start in the user's home.
        let current_folder = current_folder.filter(|_| !recipient.appimage);
        match self
            .pick(
                &recipient,
                directory,
                &filters,
                current_filter,
                current_folder.as_deref(),
            )
            .await
        {
            Ok((uri, chosen_filter)) => response(0, Some(uri), chosen_filter.as_ref()),
            Err(err) => {
                eprintln!("aurora-portal: file chooser cancelled: {err:?}");
                (1, HashMap::new())
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn save_file(
        &self,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: HashMap<String, OwnedValue>,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let _ = (parent_window, title);
        let name = option_string(&options, "current_name").unwrap_or_else(|| "untitled".into());
        let (filters, current_filter, current_folder) = parse_file_chooser_filters(&options);
        let Ok(recipient) = self.recipient(connection, &header, &handle, app_id).await else {
            return (2, HashMap::new());
        };
        // /app/home and /tmp are not host folders. Start in the user's home.
        let current_folder = current_folder.filter(|_| !recipient.appimage);
        match self
            .pick_save(
                &recipient.id,
                &name,
                recipient.host_path,
                &filters,
                current_filter,
                current_folder.as_deref(),
            )
            .await
        {
            Ok((uri, chosen_filter)) => response(0, Some(uri), chosen_filter.as_ref()),
            Err(err) => {
                eprintln!("aurora-portal: save chooser cancelled: {err:?}");
                (1, HashMap::new())
            }
        }
    }
}

fn response(
    code: u32,
    uri: Option<String>,
    chosen_filter: Option<&PortalFilter>,
) -> (u32, HashMap<String, OwnedValue>) {
    let mut results = HashMap::new();
    if let Some(uri) = uri
        && let Ok(value) = OwnedValue::try_from(Value::from(vec![uri]))
    {
        results.insert("uris".to_string(), value);
    }
    if let Some(filter) = chosen_filter
        && let Some(val) = encode_portal_filter(filter)
    {
        results.insert("current_filter".to_string(), val);
    }
    (code, results)
}

fn option_string(options: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    options
        .get(key)
        .and_then(|value| String::try_from(value.clone()).ok())
        .filter(|value| !value.is_empty())
}

struct ChooserRecipient {
    id: String,
    host_path: bool,
    appimage: bool,
}

impl FileChooserBackend {
    async fn recipient(
        &self,
        connection: &zbus::Connection,
        header: &Header<'_>,
        handle: &OwnedObjectPath,
        id: String,
    ) -> Result<ChooserRecipient> {
        if let Some(launch) = appimage_links::request_launch(connection, header, handle).await? {
            return Ok(ChooserRecipient {
                id: launch.id.to_string(),
                host_path: false,
                appimage: true,
            });
        }
        let host_path = self.frontend_delivers(connection, header, &id).await;
        Ok(ChooserRecipient {
            id,
            host_path,
            appimage: false,
        })
    }

    async fn frontend_delivers(
        &self,
        connection: &zbus::Connection,
        header: &Header<'_>,
        app_id: &str,
    ) -> bool {
        let Ok(proxy) = fdo::DBusProxy::new(connection).await else {
            return false;
        };
        let owner = proxy
            .get_name_owner(
                BusName::from_static_str("org.freedesktop.portal.Desktop")
                    .expect("portal bus name"),
            )
            .await
            .ok();
        owner.is_some_and(|owner| header.sender() == Some(&*owner))
            && (app_id.is_empty()
                || aurora_apps::flatpak::valid_id(app_id)
                    && aurora_apps::Registry::load()
                        .get(app_id)
                        .is_some_and(|entry| {
                            matches!(entry.source, aurora_apps::AppSource::Flatpak { .. })
                        }))
    }

    async fn pick(
        &self,
        recipient: &ChooserRecipient,
        directory: bool,
        filters: &[PortalFilter],
        current_filter: Option<usize>,
        current_folder: Option<&Path>,
    ) -> Result<(String, Option<PortalFilter>)> {
        if directory && !recipient.host_path {
            bail!("directory selection requires the desktop portal frontend");
        }
        let (choice, chosen_filter) = self
            .run_picker(None, directory, filters, current_filter, current_folder)
            .await?;
        let path = choice
            .canonicalize()
            .with_context(|| format!("resolving {}", choice.display()))?;
        if (directory && !path.is_dir()) || (!directory && !path.is_file()) {
            bail!("selected path does not match the requested type");
        }
        let app_id = recipient.id.as_str();
        let uri = if recipient.appimage {
            let id = AppId::parse(app_id)?;
            let name = match self.docs.as_ref().map(|docs| docs.binding(app_id)) {
                Some(docs::Binding::Current) => {
                    self.docs.as_ref().unwrap().share_readonly(app_id, &path)?
                }
                Some(docs::Binding::Stale) => bail!("stale AppImage document mount"),
                _ => copy_readonly_drop_into_appspace(&id, &path)?,
            };
            format!("file:///app/home/portal/{}", encode_uri_component(&name))
        } else {
            self.deliver(app_id, &path, false, recipient.host_path)?
        };
        Ok((uri, chosen_filter))
    }

    async fn pick_save(
        &self,
        app_id: &str,
        current_name: &str,
        host_path: bool,
        filters: &[PortalFilter],
        current_filter: Option<usize>,
        current_folder: Option<&Path>,
    ) -> Result<(String, Option<PortalFilter>)> {
        let (choice, chosen_filter) = self
            .run_picker(
                Some(current_name),
                false,
                filters,
                current_filter,
                current_folder,
            )
            .await?;
        let parent = choice
            .parent()
            .context("save target has no parent directory")?
            .canonicalize()
            .with_context(|| format!("resolving {}", choice.display()))?;
        if !parent.is_dir() {
            bail!("save target directory is not a directory");
        }
        let name = choice.file_name().context("save target has no file name")?;
        if name == OsStr::new(".") || name == OsStr::new("..") || name.as_bytes().contains(&b'/') {
            bail!("invalid save file name");
        }
        let path = parent.join(name);
        if let Ok(metadata) = fs::symlink_metadata(&path) {
            if metadata.file_type().is_symlink() {
                bail!("refusing to save through a symlink");
            }
            if !metadata.is_file() {
                bail!("save target is not a regular file");
            }
        }
        let uri = self.deliver(app_id, &path, true, host_path)?;
        Ok((uri, chosen_filter))
    }

    async fn run_picker(
        &self,
        save_name: Option<&str>,
        directory: bool,
        filters: &[PortalFilter],
        current_filter: Option<usize>,
        current_folder: Option<&Path>,
    ) -> Result<(PathBuf, Option<PortalFilter>)> {
        fs::create_dir_all(&self.directory)
            .with_context(|| format!("creating {}", self.directory.display()))?;
        let seq = CHOICE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let out = self.directory.join(format!("choice-{seq}.txt"));
        let filters_file = self.directory.join(format!("filters-{seq}.json"));
        let filter_out = self.directory.join(format!("filter-out-{seq}.txt"));
        let _ = fs::remove_file(&out);
        let _ = fs::remove_file(&filters_file);
        let _ = fs::remove_file(&filter_out);
        let start = current_folder
            .filter(|p| p.is_dir())
            .map(Path::to_path_buf)
            .or_else(|| env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"));
        let mut command = Command::new(&self.picker);
        command.arg("--start").arg(&start).arg("--out").arg(&out);
        if let Some(name) = save_name {
            command.arg("--save").arg("--name").arg(name);
        }
        if directory {
            command.arg("--directory");
        } else if !filters.is_empty() {
            let payload = serde_json::json!({
                "filters": filters.iter().map(|f| serde_json::json!({
                    "label": f.label,
                    "rules": f.rules.iter().map(|(kind, pattern)| serde_json::json!({
                        "kind": kind,
                        "pattern": pattern,
                    })).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
                "current_filter": current_filter,
            });
            if fs::write(&filters_file, payload.to_string()).is_ok() {
                command
                    .arg("--filters-file")
                    .arg(&filters_file)
                    .arg("--filter-out")
                    .arg(&filter_out);
            }
        }
        let mut picker = command.spawn().context("starting aurora-picker")?;
        let status = loop {
            if let Some(status) = picker.try_wait()? {
                break status;
            }
            async_io::Timer::after(std::time::Duration::from_millis(50)).await;
        };
        let chosen_filter = fs::read_to_string(&filter_out)
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .and_then(|idx| filters.get(idx).cloned());
        let _ = fs::remove_file(&filters_file);
        let _ = fs::remove_file(&filter_out);
        if !status.success() {
            let _ = fs::remove_file(&out);
            bail!("picker exited with {status}");
        }
        let choice = fs::read_to_string(&out).unwrap_or_default();
        let _ = fs::remove_file(&out);
        let choice = choice.trim();
        if choice.is_empty() {
            bail!("no file selected");
        }
        Ok((PathBuf::from(choice), chosen_filter))
    }

    fn deliver(&self, app_id: &str, path: &Path, save: bool, host_path: bool) -> Result<String> {
        // The frontend forwards this URI to host apps and grants Flatpaks
        // access through its document mount. Appd uses Aurora's FUSE mount.
        if host_path {
            let encoded = path
                .components()
                .filter(|part| *part != std::path::Component::RootDir)
                .map(|part| encode_uri_component(part.as_os_str()))
                .collect::<Vec<_>>()
                .join("/");
            return Ok(format!("file:///{encoded}"));
        }
        if let Ok(id) = AppId::parse(app_id) {
            // Preferred path: the sandbox was launched with the current FUSE
            // mount bound at /app/home/portal. Share the original inode; reads
            // and writes are served on demand and edits hit the original.
            let binding = self
                .docs
                .as_ref()
                .map(|docs| docs.binding(id.as_str()))
                .unwrap_or(docs::Binding::Absent);
            match binding {
                docs::Binding::Current => {
                    let docs = self.docs.as_ref().expect("binding requires a store");
                    let name = if save {
                        docs.share_save(id.as_str(), path)?
                    } else {
                        docs.share(id.as_str(), path)?
                    };
                    return Ok(format!(
                        "file:///app/home/portal/{}",
                        encode_uri_component(&name)
                    ));
                }
                docs::Binding::Stale => {
                    bail!(
                        "the document portal was restarted; restart {} before opening files",
                        id
                    );
                }
                docs::Binding::Absent => {}
            }

            // Fallback for environments without FUSE: deliver a copy into the
            // caller's app space and mirror writes back.
            if let Ok(space) = AppSpace::for_current_user(&id) {
                let name = if save {
                    deliver_save_copy(&space, path)?
                } else {
                    deliver_copy(&space, path)?
                };
                return Ok(format!(
                    "file:///app/home/portal/{}",
                    encode_uri_component(OsStr::new(&name))
                ));
            }
        }
        Ok(format!("file://{}", path.display()))
    }
}

fn deliver_copy(space: &AppSpace, source: &Path) -> Result<String> {
    let metadata = fs::metadata(source)
        .with_context(|| format!("reading metadata of {}", source.display()))?;
    if !metadata.is_file() {
        bail!("selection is not a regular file");
    }
    if metadata.len() > MAX_DELIVERY_BYTES {
        bail!("file is larger than 4 GiB");
    }
    let name = delivery_name(source);
    let directory = space.home().join("portal");
    fs::create_dir_all(&directory).with_context(|| format!("creating {}", directory.display()))?;
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).ok();
    let mut target = directory.join(&name);
    let mut counter = 1;
    while target.exists() {
        target = directory.join(format!("{counter}-{name}"));
        counter += 1;
    }
    copy_streaming(source, &target)
        .with_context(|| format!("copying {} into the app space", source.display()))?;
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("securing {}", target.display()))?;
    let initial = fingerprint(&target);
    spawn_write_back(source.to_path_buf(), target.clone(), initial);
    Ok(target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or(name))
}

/// Fallback SaveFile delivery: create an empty app-space file and let the
/// write-back watcher create/replace the host file once the app writes it.
fn deliver_save_copy(space: &AppSpace, source: &Path) -> Result<String> {
    let name = delivery_name(source);
    let directory = space.home().join("portal");
    fs::create_dir_all(&directory).with_context(|| format!("creating {}", directory.display()))?;
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).ok();
    let mut target = directory.join(&name);
    let mut counter = 1;
    while target.exists() {
        target = directory.join(format!("{counter}-{name}"));
        counter += 1;
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&target)
        .with_context(|| format!("creating {}", target.display()))?;
    let initial = fingerprint(&target);
    spawn_write_back(source.to_path_buf(), target.clone(), initial);
    Ok(target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or(name))
}

fn delivery_name(source: &Path) -> String {
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let name = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || ".-_".contains(character) {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    if name.is_empty() {
        "file".to_string()
    } else {
        name
    }
}

/// Copy with bounded memory. `std::io::copy` uses copy_file_range/sendfile
/// where available, so multi-hundred-MiB files do not get buffered in RAM.
fn copy_streaming(source: &Path, target: &Path) -> Result<()> {
    let mut input = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(source)
        .with_context(|| format!("opening {}", source.display()))?;
    let metadata = input.metadata().context("reading source metadata")?;
    if !metadata.is_file() {
        bail!("source is not a regular file");
    }
    if metadata.len() > MAX_DELIVERY_BYTES {
        bail!("file is larger than 4 GiB");
    }
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(target)
        .with_context(|| format!("creating {}", target.display()))?;
    copy(&mut input, &mut output).context("copying file contents")?;
    output.sync_all().context("syncing delivered file")?;
    Ok(())
}

/// Watch the app-space copy and mirror modifications back to the original
/// file. The app can only influence its own copy; the write-back itself is
/// performed by the trusted portal and refuses symlinks.
fn spawn_write_back(source: PathBuf, copy: PathBuf, initial: Option<(Option<SystemTime>, u64)>) {
    thread::spawn(move || {
        let mut last = initial;
        let mut missing = 0u32;
        loop {
            thread::sleep(Duration::from_millis(300));
            match fs::symlink_metadata(&copy) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    eprintln!("aurora-portal: write-back refused: copy became a symlink");
                    break;
                }
                Ok(metadata) => {
                    missing = 0;
                    let current = Some((metadata.modified().ok(), metadata.len()));
                    if current != last {
                        last = current;
                        thread::sleep(Duration::from_millis(150));
                        if let Err(err) = write_back(&source, &copy) {
                            eprintln!("aurora-portal: write-back failed: {err:?}");
                        }
                    }
                }
                Err(_) => {
                    missing += 1;
                    if missing > 20 {
                        break;
                    }
                }
            }
        }
    });
}

fn fingerprint(path: &Path) -> Option<(Option<SystemTime>, u64)> {
    let metadata = fs::symlink_metadata(path).ok()?;
    Some((metadata.modified().ok(), metadata.len()))
}

fn write_back(source: &Path, copy_path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(copy_path)?;
    if !metadata.is_file() {
        bail!("copy is not a regular file");
    }
    if metadata.len() > MAX_DELIVERY_BYTES {
        bail!("copy exceeds the write-back limit");
    }
    let source_metadata = match fs::symlink_metadata(source) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                bail!("original became a symlink");
            }
            if !metadata.is_file() {
                bail!("original is not a regular file");
            }
            Some(metadata)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            return Err(err).with_context(|| format!("reading original {}", source.display()));
        }
    };
    let mut input = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(copy_path)
        .with_context(|| format!("opening copy {}", copy_path.display()))?;
    let parent = source
        .parent()
        .context("original has no parent directory")?;
    let temp = parent.join(format!(
        ".aurora-writeback-{}-{}.tmp",
        std::process::id(),
        WRITEBACK_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> Result<()> {
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)
            .with_context(|| format!("creating {}", temp.display()))?;
        copy(&mut input, &mut output).context("copying write-back data")?;
        output.sync_all().context("syncing write-back data")?;
        let permissions = source_metadata
            .as_ref()
            .map(|metadata| metadata.permissions())
            .unwrap_or_else(|| fs::Permissions::from_mode(0o600));
        fs::set_permissions(&temp, permissions).context("preserving original permissions")?;
        fs::rename(&temp, source).context("replacing the original file")?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Is the well-known portal name already owned on the session bus?
fn service_name_taken() -> Result<bool> {
    let connection =
        zbus::blocking::Connection::session().context("connecting to the session bus")?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &(SERVICE_NAME,),
        )
        .context("querying the portal service name")?;
    reply
        .body()
        .deserialize::<bool>()
        .context("decoding NameHasOwner")
}

/// zbus' RequestName call succeeds even when another process owns the name,
/// so compare the bus owner with our unique name.
fn ensure_name_owner(connection: &zbus::blocking::Connection) -> Result<()> {
    let reply = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &(SERVICE_NAME,),
        )
        .context("querying the portal name owner")?;
    let owner: String = reply
        .body()
        .deserialize()
        .context("decoding the portal name owner")?;
    let unique = connection
        .unique_name()
        .map(|name| name.to_string())
        .unwrap_or_default();
    if owner == unique {
        Ok(())
    } else {
        bail!("{SERVICE_NAME} is owned by {owner}, not {unique}")
    }
}

/// Percent-encode one path component for a file URI. The sandbox path itself
/// stays ASCII (`/app/home/portal/`); only the document name can contain
/// spaces or non-ASCII bytes.
fn encode_uri_component(name: &OsStr) -> String {
    let mut encoded = String::new();
    for &byte in name.as_bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn send(path: &Path, message: &NotifyMessage) -> Result<()> {
    let mut stream =
        UnixStream::connect(path).with_context(|| format!("connecting to {}", path.display()))?;
    serde_json::to_writer(&mut stream, message).context("encoding notification")?;
    stream.write_all(b"\n").context("sending notification")?;
    stream.flush().context("flushing notification")?;
    Ok(())
}

fn main() -> Result<()> {
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .context("XDG_RUNTIME_DIR is not set")?;
    let notify_socket = runtime.join(NOTIFY_SOCKET_NAME);
    let control_socket = runtime.join(CONTROL_SOCKET_NAME);
    let screenshot_directory = runtime.join("aurora-portal");
    let picker = env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.parent()
                .map(|directory| directory.join("aurora-picker"))
        })
        .unwrap_or_else(|| PathBuf::from("aurora-picker"));

    // Fail before mounting anything if another backend already owns the
    // well-known name; a second portal must never disturb the live FUSE mount.
    if service_name_taken()? {
        bail!("{SERVICE_NAME} is already owned");
    }

    // The document portal is best-effort: without /dev/fuse or fusermount the
    // copy + write-back path remains available.
    let doc_service = match docs::DocService::start(&runtime) {
        Ok(service) => Some(service),
        Err(err) => {
            eprintln!("aurora-portal: FUSE document portal unavailable: {err:?}");
            None
        }
    };
    let doc_store = doc_service.as_ref().map(|service| service.store());
    let documents_mount = runtime.join("aurora").join("doc");
    let screencast = env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.parent()
                .map(|directory| directory.join("aurora-screencast"))
        })
        .unwrap_or_else(|| PathBuf::from("aurora-screencast"));
    let portal = PortalRuntime {
        control: control_socket.clone(),
        picker: picker.clone(),
        screencast,
        sessions: Arc::new(Mutex::new(HashMap::new())),
        screencast_sessions: Arc::new(Mutex::new(HashMap::new())),
        connection: Arc::new(Mutex::new(None)),
        clipboard: Arc::new(Mutex::new(None)),
        clipboard_sessions: Arc::new(Mutex::new(HashSet::new())),
    };

    let connection = zbus::blocking::connection::Builder::session()
        .context("connecting to the session bus")?
        .name(SERVICE_NAME)
        .context("claiming portal service name")?
        .name(file_manager::NAME)
        .context("claiming file manager service name")?
        .serve_at(file_manager::PATH, file_manager::FileManager)
        .context("exporting file manager interface")?
        .serve_at(OBJECT_PATH, settings::SettingsBackend)
        .context("exporting settings interface")?
        .serve_at(
            OBJECT_PATH,
            NotificationBackend {
                socket: notify_socket,
            },
        )
        .context("exporting notification interface")?
        .serve_at(
            OBJECT_PATH,
            appimage_capture::Capture {
                picker: picker.clone(),
                backend: ScreenshotBackend {
                    control: control_socket.clone(),
                    directory: screenshot_directory.clone(),
                },
            },
        )
        .context("exporting AppImage capture")?
        .serve_at(
            OBJECT_PATH,
            ScreenshotBackend {
                control: control_socket,
                directory: screenshot_directory.clone(),
            },
        )
        .context("exporting screenshot interface")?
        .serve_at(
            OBJECT_PATH,
            FileChooserBackend {
                picker: picker.clone(),
                directory: screenshot_directory,
                docs: doc_store.clone(),
            },
        )
        .context("exporting file chooser interface")?
        .serve_at(
            OBJECT_PATH,
            app_chooser::AppChooser {
                files: picker.with_file_name("aurora-files"),
                requests: Mutex::new(HashMap::new()),
            },
        )
        .context("exporting application chooser interface")?
        .serve_at(
            OBJECT_PATH,
            access::AccessBackend {
                picker: picker.clone(),
            },
        )
        .context("exporting camera access interface")?
        .serve_at(
            OBJECT_PATH,
            DocumentsBackend {
                docs: doc_store.clone(),
                mount: documents_mount,
            },
        )
        .context("exporting document lifecycle interface")?
        .serve_at(
            OBJECT_PATH,
            file_transfer::FileTransferBackend::new(doc_store),
        )
        .context("exporting file transfer interface")?
        .serve_at(
            OBJECT_PATH,
            RemoteDesktopBackend {
                runtime: portal.clone(),
            },
        )
        .context("exporting remote desktop interface")?
        .serve_at(
            OBJECT_PATH,
            ClipboardBackend {
                runtime: portal.clone(),
            },
        )
        .context("exporting clipboard interface")?
        .serve_at(
            OBJECT_PATH,
            ScreenCastBackend {
                runtime: portal.clone(),
            },
        )
        .context("exporting screen cast interface")?
        .build()
        .context("building D-Bus connection")?;
    *portal.connection.lock().unwrap() = Some(connection.clone());
    let bridge = clipboard::Bridge::start(connection.clone(), portal.clipboard_sessions.clone());
    *portal.clipboard.lock().unwrap() = bridge;
    // DoNotQueue still reports success at the call level even when the name
    // belongs to someone else, so verify the actual owner before advertising.
    ensure_name_owner(&connection)?;

    eprintln!("aurora-portal ready: {SERVICE_NAME}");

    // A SIGTERM/SIGINT should unmount the document filesystem cleanly instead
    // of leaving a dead FUSE mount behind.
    static SHUTDOWN: AtomicBool = AtomicBool::new(false);
    extern "C" fn request_shutdown(_: libc::c_int) {
        SHUTDOWN.store(true, Ordering::SeqCst);
    }
    unsafe {
        let handler = request_shutdown as *const () as libc::sighandler_t;
        libc::signal(libc::SIGTERM, handler);
        libc::signal(libc::SIGINT, handler);
    }
    while !SHUTDOWN.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(100));
    }
    drop(doc_service);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    static TEST_ID: AtomicU32 = AtomicU32::new(1);

    fn temp_dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "aurora-portal-test-{}-{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn write_back_creates_a_missing_save_target() {
        let dir = temp_dir();
        let copy = dir.join("copy");
        fs::write(&copy, b"saved contents").unwrap();
        let target = dir.join("new-file.txt");
        write_back(&target, &copy).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"saved contents");
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delivery_names_stay_inside_the_portal_directory() {
        assert_eq!(delivery_name(Path::new("/tmp/a b.txt")), "a_b.txt");
        assert_eq!(delivery_name(Path::new("/tmp/..")), "file");
        assert_eq!(delivery_name(Path::new("/")), "file");
    }

    #[test]
    fn file_chooser_parses_blender_filters_and_encodes_current_filter_response() {
        let mut options = HashMap::new();
        let filters: Vec<(String, Vec<(u32, String)>)> = vec![
            (
                "Blender files".to_string(),
                vec![
                    (0, "*.blend".to_string()),
                    (1, "application/x-blender".to_string()),
                ],
            ),
            ("All files".to_string(), vec![(0, "*".to_string())]),
        ];
        options.insert(
            "filters".to_string(),
            OwnedValue::try_from(Value::from(filters.clone())).unwrap(),
        );
        options.insert(
            "current_filter".to_string(),
            OwnedValue::try_from(Value::from(filters[0].clone())).unwrap(),
        );
        let (parsed, current_idx, _) = parse_file_chooser_filters(&options);
        assert_eq!(parsed.len(), 2);
        assert_eq!(current_idx, Some(0));
        assert_eq!(parsed[0].label, "Blender files");
        assert_eq!(parsed[0].rules[0], (0, "*.blend".to_string()));

        let (code, resp) = response(0, Some("file:///tmp/scene.blend".into()), Some(&parsed[0]));
        assert_eq!(code, 0);
        assert!(resp.contains_key("uris"));
        let ret_filter =
            <(String, Vec<(u32, String)>)>::try_from(resp.get("current_filter").unwrap().clone())
                .unwrap();
        assert_eq!(ret_filter.0, "Blender files");
        assert_eq!(ret_filter.1[0], (0, "*.blend".to_string()));
    }
}
