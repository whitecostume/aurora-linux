//! Small line-delimited JSON protocol between the compositor and the shell.
//!
//! The socket lives at `$XDG_RUNTIME_DIR/aurora-shell.sock`. It is deliberately
//! boring: one JSON object per line, no framing, no version negotiation yet.

use serde::{Deserialize, Serialize};

pub const SHELL_SOCKET_NAME: &str = "aurora-shell.sock";
pub const NOTIFY_SOCKET_NAME: &str = "aurora-notify.sock";
pub const LAUNCH_FAILURE_KIND: &str = "launch-failure";
pub const APP_CRASH_KIND: &str = "app-crash";
pub const SOUND_KIND: &str = "sound";
pub const MAX_CRASH_TRACE_BYTES: usize = 32 * 1024;
pub const CONTROL_SOCKET_NAME: &str = "aurora-control.sock";
pub const CONTROL_PROTOCOL_VERSION: u32 = 2;
pub const CONTROL_PROTOCOL_MIN_VERSION: u32 = 2;

/// Structured error code returned by `aurora-control.sock`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlErrorCode {
    IncompatibleVersion,
    HandshakeRequired,
    UnknownRequest,
    MalformedRequest,
    PermissionDenied,
    SessionLocked,
    InvalidArgument,
    Busy,
    Timeout,
    Internal,
}

/// Payload returned in [`ControlResponse::data`] for a successful `hello`
/// version handshake.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlHello {
    pub version: u32,
    pub min_version: u32,
    pub max_version: u32,
}

/// Typed control requests accepted over `aurora-control.sock`.
///
/// Every connection negotiates a protocol version with [`ControlRequest::Hello`]
/// before sending one command.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum ControlRequest {
    #[serde(rename = "hello")]
    Hello { min_version: u32, max_version: u32 },
    #[serde(rename = "snapshot")]
    Snapshot,
    #[serde(rename = "screenshot")]
    Screenshot { path: String },
    /// Portal-only placement hint. No pixels or capture permission are granted.
    #[serde(rename = "screenshot.selection")]
    SelectionWindow { appd_pid: u32 },
    /// Bounded observation window for live desktop performance sampling.
    #[serde(rename = "perf.sample")]
    PerfSample {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
    },
    #[serde(rename = "display.list")]
    DisplayList,
    #[serde(rename = "display.scale")]
    DisplayScale {
        #[serde(default)]
        output: String,
        scale: f64,
    },
    #[serde(rename = "display.mode")]
    DisplayMode {
        #[serde(default)]
        output: String,
        width: i32,
        height: i32,
    },
    /// `WIDTHxHEIGHT[+X+Y][@SCALE][~HZ]` for runtime virtual output attach.
    #[serde(rename = "display.attach")]
    DisplayAttach { spec: String },
    #[serde(rename = "display.detach")]
    DisplayDetach {
        #[serde(default)]
        output: String,
    },
    #[serde(rename = "display.position")]
    DisplayPosition {
        #[serde(default)]
        output: String,
        x: i32,
        y: i32,
    },
    /// Evdev keycode for remote input. Accepted only from the portal binary.
    #[serde(rename = "input.key")]
    InputKey {
        keycode: u32,
        #[serde(default)]
        pressed: bool,
    },
    #[serde(rename = "input.pointer.motion")]
    InputPointerMotion {
        #[serde(default)]
        delta_x: f64,
        #[serde(default)]
        delta_y: f64,
    },
    /// Evdev button code for remote pointer clicks.
    #[serde(rename = "input.pointer.button")]
    InputPointerButton {
        button: u32,
        #[serde(default)]
        pressed: bool,
    },
    /// Smooth scroll deltas for remote pointer wheel events.
    #[serde(rename = "input.pointer.axis")]
    InputPointerAxis {
        #[serde(default)]
        delta_x: f64,
        #[serde(default)]
        delta_y: f64,
    },
    /// Live pointer speed (-1..=1), acceleration profile, and touchpad toggles.
    #[serde(rename = "pointer.apply")]
    PointerApply {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        speed: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        acceleration: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        natural_scroll: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tap_to_click: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mouse_natural_scroll: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scroll_speed: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        touchpad_gestures: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        natural_gestures: Option<bool>,
    },
    #[serde(rename = "keyboard.apply")]
    KeyboardApply {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repeat_delay: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repeat_rate: Option<i32>,
    },
    /// Query the focused text-input cursor rectangle and active output work
    /// area in logical coordinates for trusted IME candidate panel placement.
    #[serde(rename = "ime.cursor")]
    ImeCursor,
}

/// Logical rectangle reported in [`ImeCursorSnapshot`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImeRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Focused text-input cursor & output bounds returned by `ime.cursor`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImeCursorSnapshot {
    pub cursor: Option<ImeRect>,
    pub output: ImeRect,
    pub scale_120: u32,
    pub sensitive: bool,
    /// True when a non-sensitive text input field is actively enabled/focused.
    #[serde(default)]
    pub active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused_app_id: Option<String>,
}

impl ControlRequest {
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Hello { .. } => "hello",
            Self::Snapshot => "snapshot",
            Self::Screenshot { .. } => "screenshot",
            Self::SelectionWindow { .. } => "screenshot.selection",
            Self::PerfSample { .. } => "perf.sample",
            Self::DisplayList => "display.list",
            Self::DisplayScale { .. } => "display.scale",
            Self::DisplayMode { .. } => "display.mode",
            Self::DisplayAttach { .. } => "display.attach",
            Self::DisplayDetach { .. } => "display.detach",
            Self::DisplayPosition { .. } => "display.position",
            Self::InputKey { .. } => "input.key",
            Self::InputPointerMotion { .. } => "input.pointer.motion",
            Self::InputPointerButton { .. } => "input.pointer.button",
            Self::InputPointerAxis { .. } => "input.pointer.axis",
            Self::PointerApply { .. } => "pointer.apply",
            Self::KeyboardApply { .. } => "keyboard.apply",
            Self::ImeCursor => "ime.cursor",
        }
    }

    pub const fn is_input(&self) -> bool {
        matches!(
            self,
            Self::InputKey { .. }
                | Self::InputPointerMotion { .. }
                | Self::InputPointerButton { .. }
                | Self::InputPointerAxis { .. }
        )
    }
}

/// Known `kind` tags accepted by [`ControlRequest`].
const KNOWN_CONTROL_KINDS: &[&str] = &[
    "hello",
    "snapshot",
    "screenshot",
    "screenshot.selection",
    "perf.sample",
    "display.list",
    "display.scale",
    "display.mode",
    "display.attach",
    "display.detach",
    "display.position",
    "input.key",
    "input.pointer.motion",
    "input.pointer.button",
    "input.pointer.axis",
    "pointer.apply",
    "keyboard.apply",
    "ime.cursor",
];

/// Decode a single JSON control line, distinguishing unknown requests from
/// malformed JSON or wrong field shapes.
pub fn parse_control_request(bytes: &[u8]) -> Result<ControlRequest, (ControlErrorCode, String)> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|err| {
        (
            ControlErrorCode::MalformedRequest,
            format!("invalid json: {err}"),
        )
    })?;
    let Some(object) = value.as_object() else {
        return Err((
            ControlErrorCode::MalformedRequest,
            "control request must be a JSON object".to_string(),
        ));
    };
    let Some(kind_value) = object.get("kind") else {
        return Err((
            ControlErrorCode::MalformedRequest,
            "missing request kind".to_string(),
        ));
    };
    let Some(kind) = kind_value.as_str() else {
        return Err((
            ControlErrorCode::MalformedRequest,
            "request kind must be a string".to_string(),
        ));
    };
    let kind = kind.to_owned();
    if !KNOWN_CONTROL_KINDS.contains(&kind.as_str()) {
        return Err((
            ControlErrorCode::UnknownRequest,
            format!("unsupported request: {kind}"),
        ));
    }
    // Serde's `deny_unknown_fields` does not inspect extra keys on internally
    // tagged unit variants, so enforce exact key sets for them explicitly.
    if matches!(kind.as_str(), "snapshot" | "display.list" | "ime.cursor") && object.len() != 1 {
        return Err((
            ControlErrorCode::MalformedRequest,
            format!("malformed {kind} request: unexpected field"),
        ));
    }
    serde_json::from_value(value).map_err(|err| {
        (
            ControlErrorCode::MalformedRequest,
            format!("malformed {kind} request: {err}"),
        )
    })
}

/// Negotiate the highest shared control protocol version in the client's range.
pub fn negotiate_control_version(min_version: u32, max_version: u32) -> Result<u32, String> {
    if min_version == 0 || min_version > max_version {
        return Err(format!(
            "invalid control protocol version range {min_version}..={max_version}"
        ));
    }
    let negotiated = max_version.min(CONTROL_PROTOCOL_VERSION);
    if negotiated >= min_version.max(CONTROL_PROTOCOL_MIN_VERSION) {
        Ok(negotiated)
    } else {
        Err(format!(
            "incompatible control protocol version {min_version}..={max_version}; server supports {CONTROL_PROTOCOL_MIN_VERSION}..={CONTROL_PROTOCOL_VERSION}"
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<ControlErrorCode>,
    #[serde(default)]
    pub error: String,
    /// JSON payload for queries (`display.list`, `snapshot`, `hello`, `perf.sample`).
    #[serde(default)]
    pub data: String,
}

impl ControlResponse {
    pub fn ok() -> Self {
        Self {
            ok: true,
            version: Some(CONTROL_PROTOCOL_VERSION),
            error_code: None,
            error: String::new(),
            data: String::new(),
        }
    }

    pub fn ok_data(data: impl Into<String>) -> Self {
        Self {
            ok: true,
            version: Some(CONTROL_PROTOCOL_VERSION),
            error_code: None,
            error: String::new(),
            data: data.into(),
        }
    }

    pub fn ok_hello(version: u32) -> Self {
        let payload = ControlHello {
            version,
            min_version: CONTROL_PROTOCOL_MIN_VERSION,
            max_version: CONTROL_PROTOCOL_VERSION,
        };
        Self {
            ok: true,
            version: Some(version),
            error_code: None,
            error: String::new(),
            data: serde_json::to_string(&payload).unwrap_or_default(),
        }
    }

    pub fn err(code: ControlErrorCode, error: impl Into<String>) -> Self {
        Self {
            ok: false,
            version: Some(CONTROL_PROTOCOL_VERSION),
            error_code: Some(code),
            error: error.into(),
            data: String::new(),
        }
    }
}

/// Transport-level failure while talking to `aurora-control.sock`.
#[derive(Debug)]
pub enum ControlClientError {
    Connect(std::io::Error),
    Io(std::io::Error),
    Encode(serde_json::Error),
    Decode(serde_json::Error),
    EmptyReply,
}

impl std::fmt::Display for ControlClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Connect(err) => write!(f, "connecting to control socket: {err}"),
            Self::Io(err) => write!(f, "control socket I/O failed: {err}"),
            Self::Encode(err) => write!(f, "encoding control request: {err}"),
            Self::Decode(err) => write!(f, "decoding control response: {err}"),
            Self::EmptyReply => f.write_str("control socket closed without a response"),
        }
    }
}

impl std::error::Error for ControlClientError {}

/// Connect to `aurora-control.sock`, negotiate the current protocol version,
/// send one typed request and return the server's structured response.
pub fn control_call(
    socket: &std::path::Path,
    request: &ControlRequest,
    timeout: std::time::Duration,
) -> Result<ControlResponse, ControlClientError> {
    control_call_with_versions(
        socket,
        CONTROL_PROTOCOL_MIN_VERSION,
        CONTROL_PROTOCOL_VERSION,
        request,
        timeout,
    )
}

/// Like [`control_call`], with an explicit version range for handshake tests.
pub fn control_call_with_versions(
    socket: &std::path::Path,
    min_version: u32,
    max_version: u32,
    request: &ControlRequest,
    timeout: std::time::Duration,
) -> Result<ControlResponse, ControlClientError> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

    let mut stream = UnixStream::connect(socket).map_err(ControlClientError::Connect)?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let write_request = |stream: &mut UnixStream, req: &ControlRequest| {
        let mut line = serde_json::to_vec(req).map_err(ControlClientError::Encode)?;
        line.push(b'\n');
        stream.write_all(&line).map_err(ControlClientError::Io)?;
        stream.flush().map_err(ControlClientError::Io)
    };

    let mut reader = BufReader::new(stream.try_clone().map_err(ControlClientError::Io)?);
    let read_reply =
        |reader: &mut BufReader<UnixStream>| -> Result<ControlResponse, ControlClientError> {
            let mut line = String::new();
            reader
                .read_line(&mut line)
                .map_err(ControlClientError::Io)?;
            if line.trim().is_empty() {
                return Err(ControlClientError::EmptyReply);
            }
            serde_json::from_str(line.trim()).map_err(ControlClientError::Decode)
        };

    let hello = ControlRequest::Hello {
        min_version,
        max_version,
    };
    write_request(&mut stream, &hello)?;
    let hello_reply = read_reply(&mut reader)?;
    if !hello_reply.ok {
        return Ok(hello_reply);
    }
    write_request(&mut stream, request)?;
    read_reply(&mut reader)
}

/// One output as reported by `display.list`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutputInfo {
    pub name: String,
    pub x: i32,
    pub y: i32,
    /// Logical (application-visible) size.
    pub width: i32,
    pub height: i32,
    /// Physical mode size.
    pub mode_width: i32,
    pub mode_height: i32,
    pub refresh_mhz: i32,
    pub scale: f64,
    /// One timing per selectable pixel size, in descending size order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub available_modes: Vec<DisplayMode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayMode {
    pub width: i32,
    pub height: i32,
    pub refresh_mhz: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationAction {
    pub id: String,
    pub label: String,
}

/// Semantic system sound events carried over `aurora-notify.sock` and
/// `aurora-shell.sock` (UF39/UF40).
///
/// Only trusted first-party session components may emit these; sandboxed apps
/// are refused on `aurora-notify.sock` and cannot spoof system error, lock or
/// shutdown cues.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SoundEvent {
    DesktopLogin,
    DesktopLogout,
    ScreenLock,
    ScreenUnlock,
    ButtonClick,
    ToggleOn,
    ToggleOff,
    TabSwitch,
    MenuOpen,
    MenuClose,
    VolumeFeedback,
    Error,
    Notification,
    NotificationUrgent,
    AiApproval,
    TrashMove,
    TrashEmpty,
    Screenshot,
    DeviceAdded,
    DeviceRemoved,
    PowerPlug,
    BatteryLow,
    WindowAnimation,
}

/// High-level policy category used to evaluate `SoundSettings`, DND and
/// fullscreen suppression rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundCategory {
    Startup,
    Shutdown,
    Interaction,
    VolumeOsd,
    Notification,
    NotificationUrgent,
    System,
    RichAnimation,
}

impl SoundEvent {
    pub const ALL: [Self; 23] = [
        Self::DesktopLogin,
        Self::DesktopLogout,
        Self::ScreenLock,
        Self::ScreenUnlock,
        Self::ButtonClick,
        Self::ToggleOn,
        Self::ToggleOff,
        Self::TabSwitch,
        Self::MenuOpen,
        Self::MenuClose,
        Self::VolumeFeedback,
        Self::Error,
        Self::Notification,
        Self::NotificationUrgent,
        Self::AiApproval,
        Self::TrashMove,
        Self::TrashEmpty,
        Self::Screenshot,
        Self::DeviceAdded,
        Self::DeviceRemoved,
        Self::PowerPlug,
        Self::BatteryLow,
        Self::WindowAnimation,
    ];

    /// Freedesktop Sound Theme filename stem under `stereo/<stem>.ogg`.
    pub const fn theme_file(self) -> &'static str {
        match self {
            Self::DesktopLogin => "desktop-login",
            Self::DesktopLogout => "desktop-logout",
            Self::ScreenLock => "screen-lock",
            Self::ScreenUnlock => "screen-unlock",
            Self::ButtonClick => "button-pressed",
            Self::ToggleOn => "button-toggle-on",
            Self::ToggleOff => "button-toggle-off",
            Self::TabSwitch => "tab-switch",
            Self::MenuOpen => "menu-popup",
            Self::MenuClose => "menu-popdown",
            Self::VolumeFeedback => "audio-volume-change",
            Self::Error => "dialog-error",
            Self::Notification => "message-new-instant",
            Self::NotificationUrgent => "dialog-warning",
            Self::AiApproval => "ai-approval",
            Self::TrashMove => "trash-move",
            Self::TrashEmpty => "trash-empty",
            Self::Screenshot => "camera-shutter",
            Self::DeviceAdded => "device-added",
            Self::DeviceRemoved => "device-removed",
            Self::PowerPlug => "power-plug",
            Self::BatteryLow => "battery-low",
            Self::WindowAnimation => "window-slide",
        }
    }

    /// Canonical CLI/wire identifier (`kebab-case`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DesktopLogin => "desktop-login",
            Self::DesktopLogout => "desktop-logout",
            Self::ScreenLock => "screen-lock",
            Self::ScreenUnlock => "screen-unlock",
            Self::ButtonClick => "button-click",
            Self::ToggleOn => "toggle-on",
            Self::ToggleOff => "toggle-off",
            Self::TabSwitch => "tab-switch",
            Self::MenuOpen => "menu-open",
            Self::MenuClose => "menu-close",
            Self::VolumeFeedback => "volume-feedback",
            Self::Error => "error",
            Self::Notification => "notification",
            Self::NotificationUrgent => "notification-urgent",
            Self::AiApproval => "ai-approval",
            Self::TrashMove => "trash-move",
            Self::TrashEmpty => "trash-empty",
            Self::Screenshot => "screenshot",
            Self::DeviceAdded => "device-added",
            Self::DeviceRemoved => "device-removed",
            Self::PowerPlug => "power-plug",
            Self::BatteryLow => "battery-low",
            Self::WindowAnimation => "window-animation",
        }
    }

    /// Parse either the canonical `SoundEvent` name or its XDG theme filename stem.
    pub fn parse(raw: &str) -> Option<Self> {
        let key = raw.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|e| e.as_str() == key || e.theme_file() == key)
    }

    pub const fn category(self) -> SoundCategory {
        match self {
            Self::DesktopLogin => SoundCategory::Startup,
            Self::DesktopLogout => SoundCategory::Shutdown,
            Self::ButtonClick
            | Self::ToggleOn
            | Self::ToggleOff
            | Self::TabSwitch
            | Self::MenuOpen
            | Self::MenuClose
            | Self::Error => SoundCategory::Interaction,
            Self::VolumeFeedback => SoundCategory::VolumeOsd,
            Self::Notification | Self::AiApproval => SoundCategory::Notification,
            Self::NotificationUrgent => SoundCategory::NotificationUrgent,
            Self::ScreenLock
            | Self::ScreenUnlock
            | Self::TrashMove
            | Self::TrashEmpty
            | Self::Screenshot
            | Self::DeviceAdded
            | Self::DeviceRemoved
            | Self::PowerPlug
            | Self::BatteryLow => SoundCategory::System,
            Self::WindowAnimation => SoundCategory::RichAnimation,
        }
    }

    /// Short micro-interaction cues subject to 50 ms per-event debounce.
    pub const fn is_micro_interaction(self) -> bool {
        matches!(
            self,
            Self::ButtonClick
                | Self::ToggleOn
                | Self::ToggleOff
                | Self::TabSwitch
                | Self::MenuOpen
                | Self::MenuClose
                | Self::VolumeFeedback
                | Self::WindowAnimation
        )
    }

    /// Critical alerts that remain audible during fullscreen video/games
    /// (unless system-muted or explicitly disabled in `SoundSettings`).
    pub const fn is_critical(self) -> bool {
        matches!(
            self,
            Self::DesktopLogin
                | Self::DesktopLogout
                | Self::VolumeFeedback
                | Self::BatteryLow
                | Self::NotificationUrgent
        )
    }

    /// High-trust semantic events that must never be spoofed by untrusted peers.
    pub const fn is_privileged(self) -> bool {
        matches!(
            self,
            Self::DesktopLogin
                | Self::DesktopLogout
                | Self::ScreenLock
                | Self::ScreenUnlock
                | Self::Error
                | Self::NotificationUrgent
                | Self::AiApproval
                | Self::Screenshot
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyMessage {
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// Optional OSD kind (`volume`, `brightness`, `mute`) or `"sound"`.
    #[serde(default)]
    pub kind: String,
    /// OSD level, 0..=100 (or volume hint for `SoundEvent::VolumeFeedback`).
    #[serde(default)]
    pub value: u8,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notification_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<NotificationAction>,
    /// Semantic system sound trigger (UF39). When `kind == "sound"` and this
    /// is `Some`, the compositor routes it to `ShellEvent::Sound`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<SoundEvent>,
}

/// Best-effort non-blocking trigger for a semantic system sound over
/// `aurora-notify.sock`. Silently ignored when no session socket exists or
/// when called from a sandboxed process.
pub fn emit_sound_event(event: SoundEvent, volume_hint: Option<u8>) {
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let path = std::path::Path::new(&runtime).join(NOTIFY_SOCKET_NAME);
    let Ok(mut socket) = UnixStream::connect(path) else {
        return;
    };
    let _ = socket.set_write_timeout(Some(std::time::Duration::from_millis(20)));
    let message = NotifyMessage {
        title: String::new(),
        body: String::new(),
        kind: SOUND_KIND.to_owned(),
        value: volume_hint.unwrap_or(0).min(100),
        app_id: String::new(),
        icon: String::new(),
        notification_id: String::new(),
        actions: Vec::new(),
        sound: Some(event),
    };
    if serde_json::to_writer(&mut socket, &message).is_ok() {
        let _ = socket.write_all(b"\n");
    }
}

/// Report a fatal application signal through the session's existing notify
/// socket. The sandbox launchers can return 128 + signal instead of the
/// original wait status. Ordinary failures and intentional termination are
/// not crash dialogs.
pub fn report_app_crash(
    app_id: &str,
    status: std::process::ExitStatus,
    wrapped: bool,
    journal_match: Option<&str>,
) {
    use std::os::unix::process::ExitStatusExt;
    let signal = status.signal().or_else(|| {
        if wrapped {
            status.code().map(|code| code - 128)
        } else {
            None
        }
    });
    if !matches!(
        signal,
        Some(
            libc::SIGABRT
                | libc::SIGBUS
                | libc::SIGFPE
                | libc::SIGILL
                | libc::SIGQUIT
                | libc::SIGSEGV
                | libc::SIGSYS
                | libc::SIGTRAP
        )
    ) {
        return;
    }
    let signal = signal.unwrap_or_default();
    send_failure(app_id, APP_CRASH_KIND, signal as u8, || {
        journal_match.map_or_else(String::new, |field| crash_trace(field, signal))
    });
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaunchFailure {
    Architecture(String),
    Damaged,
    Execution,
    Space,
}

pub fn report_launch_failure(app_id: &str, failure: LaunchFailure) {
    send_failure(app_id, LAUNCH_FAILURE_KIND, 0, || {
        serde_json::to_string(&failure).unwrap_or_default()
    });
}

fn send_failure(app_id: &str, kind: &str, value: u8, body: impl FnOnce() -> String) {
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let path = std::path::Path::new(&runtime).join(NOTIFY_SOCKET_NAME);
    if let Ok(mut socket) = UnixStream::connect(path) {
        let _ = socket.set_write_timeout(Some(std::time::Duration::from_millis(100)));
        let message = NotifyMessage {
            title: app_id.to_owned(),
            body: body(),
            kind: kind.to_owned(),
            value,
            app_id: app_id.to_owned(),
            icon: String::new(),
            notification_id: String::new(),
            actions: Vec::new(),
            sound: None,
        };
        if serde_json::to_writer(&mut socket, &message).is_ok() {
            let _ = socket.write_all(b"\n");
        }
    }
}

fn crash_trace(journal_match: &str, signal: i32) -> String {
    use std::{process::Command, thread, time::Duration};

    // The kernel wakes waitpid before systemd-coredump has published its
    // backtrace. Retry briefly, and match this launch as well as the UID.
    let owner = format!("COREDUMP_UID={}", unsafe { libc::geteuid() });
    let signal = format!("COREDUMP_SIGNAL={signal}");
    for _ in 0..8 {
        let Ok(output) = Command::new("/usr/bin/timeout")
            .args([
                "0.35s",
                "/usr/bin/journalctl",
                "--boot",
                "--quiet",
                "--no-pager",
                "--output=cat",
                "--lines=1",
                "--since=-15s",
                "MESSAGE_ID=fc2e22bc6ee647b6b90729ab34a250b1",
                &owner,
                &signal,
                journal_match,
            ])
            .output()
        else {
            break;
        };
        if !output.status.success() {
            break;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        if let Some(start) = text.find("Stack trace of thread") {
            let text = &text[start..];
            return text[..text.floor_char_boundary(MAX_CRASH_TRACE_BYTES)]
                .trim_end()
                .to_owned();
        }
        thread::sleep(Duration::from_millis(100));
    }
    String::new()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppCrash {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<LaunchFailure>,
    pub app_id: String,
    #[serde(default)]
    pub signal: u8,
    #[serde(default)]
    pub trace: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u64,
    pub title: String,
    pub app_id: String,
    pub workspace: u32,
    /// Index of the output whose workspace contains this window.
    #[serde(default)]
    pub output: u32,
    pub active: bool,
    pub minimized: bool,
    /// Position in the compositor's focus history, with zero most recent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mru_rank: Option<usize>,
    /// Output-local logical frame geometry used for window-snap screenshots (UF46).
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    #[serde(default)]
    pub width: i32,
    #[serde(default)]
    pub height: i32,
}

/// Centre of the matching icon, in logical pixels relative to its output.
/// The shell resolves desktop aliases, scroll offsets and the Settings group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockTarget {
    pub id: u64,
    pub output: u32,
    pub x: i32,
    pub y: i32,
}

/// Logical panel-local bounds. Only the compositor samples window pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockPreview {
    pub id: u64,
    pub shot: [i32; 4],
    pub dismiss: [i32; 4],
}

/// A snap position. Mirrors the compositor's own enum over the wire.
///
/// Kept as a separate type so `aurora-common` does not depend on the
/// compositor's geometry types: the wire form is a tag string, and the
/// compositor converts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapZone {
    Left,
    Right,
    Top,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// The area a window may occupy on one output.
///
/// The shell owns this because it knows how wide the ribbon and the Dock are
/// and whether the Dock is hidden; the compositor caches it and uses it for
/// maximise, snap and the overview. Without it, "maximise" covered the ribbon
/// and the Dock, which is the bug the redesign exists to fix.
///
/// Coordinates are desktop-logical, not per-output: a second monitor starts
/// where the first ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkArea {
    pub output: u32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl WorkArea {
    pub fn for_output(output: u32, x: i32, y: i32, width: i32, height: i32, dock: bool) -> Self {
        Self::with_dock(
            output,
            x,
            y,
            width,
            height,
            dock.then(crate::settings::DockSettings::default).as_ref(),
        )
    }

    /// dock-v2.js: the ribbon is independent of the Dock's edge and size.
    pub fn with_dock(
        output: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        dock: Option<&crate::settings::DockSettings>,
    ) -> Self {
        use crate::settings::DockPosition::*;
        let top = crate::theme::METRICS.work_top;
        let (left, right, bottom) = match dock.map(|d| (d.position, d.reserve())) {
            Some((Left, n)) => (n, 0, 0),
            Some((Right, n)) => (0, n, 0),
            Some((Bottom, n)) => (0, 0, n),
            None => (0, 0, 0),
        };
        Self {
            output,
            x: x + left,
            y: y + top,
            width: (width - left - right).max(1),
            height: (height - top - bottom).max(1),
        }
    }
}

#[test]
fn dock_bands_follow_each_output_origin_and_scale() {
    use crate::settings::{DockPosition::*, DockSettings};
    for (size, n) in [
        (0, 76),
        (90, 82),
        (100, 88),
        (110, 94),
        (120, 100),
        (u16::MAX, 100),
    ] {
        for (position, x, w, h) in [
            (Left, n, 800 - n, 568),
            (Right, 0, 800 - n, 568),
            (Bottom, 0, 800, 568 - n),
        ] {
            let d = DockSettings {
                size,
                position,
                ..Default::default()
            };
            assert_eq!(
                WorkArea::with_dock(1, -800, 50, 800, 600, Some(&d)),
                WorkArea {
                    output: 1,
                    x: x - 800,
                    y: 82,
                    width: w,
                    height: h
                }
            );
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ShellEvent {
    AppCrashed {
        #[serde(flatten)]
        report: AppCrash,
    },
    Snapshot {
        windows: Vec<WindowInfo>,
        active: Option<u64>,
        workspace: u32,
        workspace_count: u32,
        /// Active workspace for each output, in the same order as WorkArea.
        #[serde(default)]
        output_workspaces: Vec<u32>,
        #[serde(default)]
        maximized_outputs: Vec<u32>,
        /// Global workspace names (length equals `workspace_count`, empty = unnamed).
        #[serde(default)]
        workspace_names: Vec<String>,
    },
    ToggleLauncher,
    /// Open/toggle the launcher on a specific output index (e.g. Super+Space on
    /// a secondary monitor). Legacy `ToggleLauncher` stays supported for older peers.
    ToggleLauncherOn {
        output: u32,
    },
    ToggleSwitcher,
    /// The compositor asks the shell to start a session lock (Super+L).
    /// The shell owns the `ext-session-lock-v1` object and draws the lock UI.
    Lock,
    /// Ask the shell to unlock. Only used by deterministic tests; a real
    /// unlock always goes through the lock screen's PAM authentication.
    Unlock,
    /// Show a transient on-screen display. `kind` is one of `volume`,
    /// `brightness` or `mute`; `value` is 0..=100. `aurora-osd` emits these
    /// through the notification socket with a `kind` field.
    Osd {
        kind: String,
        value: u8,
    },
    /// Play a semantic system sound through the shell's resident PipeWire
    /// mixer (UF39/UF40). `volume_hint` overrides relative loudness for volume
    /// OSD feedback (`0..=100`).
    Sound {
        event: SoundEvent,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volume_hint: Option<u8>,
    },
    /// Open the smart centre's quick-settings pane (Super+A).
    ///
    /// The name is historical: this used to mean the small control-centre
    /// card, which the smart centre's quick-settings tab replaced.
    ToggleControlCentre,
    /// Open the smart centre on its notification pane (Super+N).
    ToggleSmartCentre,
    /// Toggle the clipboard history popover (Super+V).
    ToggleClipboard,
    /// Open or toggle the native screenshot & screen-recording overlay toolbar
    /// (`PrintScreen` / `Super+Shift+S`, UF46).
    OpenCapture {
        output: u32,
    },
    /// Clear the shell's transient surfaces before cycling window focus.
    DismissOverlays,
    /// The pointer pressed on a surface other than the calendar flyout.
    DismissCalendar,
    /// Enter Dock keyboard navigation on the output under the pointer.
    FocusDock {
        output: u32,
    },
    /// Open or toggle App Exposé for `app_id` on `output` (UF37 3-finger swipe down).
    ToggleAppExpose {
        output: u32,
        app_id: String,
    },
    DismissDockWindows,
    ToggleCalendar,
    Notification {
        title: String,
        body: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        app_id: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        icon: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        notification_id: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        actions: Vec<NotificationAction>,
    },
    /// A window entered or left fullscreen. The shell hides that output's
    /// ribbon and Dock and shows the fullscreen control chip, or restores them.
    FullscreenChanged {
        /// The connector name matches wl_output.name even when indices shift.
        output_name: String,
        output: u32,
        id: u64,
        active: bool,
        app_id: String,
        title: String,
    },
    /// The active workspace or the workspace count changed.
    WorkspaceChanged {
        index: u32,
        count: u32,
    },
    /// A hardware media key. The compositor owns input, so it intercepts the
    /// key and asks the shell to act; the shell owns the level cache, the OSD
    /// and the slider, and is the only component that should decide what
    /// "one step up" means.
    MediaKey {
        key: MediaKey,
    },
    /// The pointer reached the top edge of a fullscreen output.
    ///
    /// The shell draws the fullscreen control capsule, but only the compositor
    /// sees the pointer, and the capsule's own surface cannot report the
    /// approach that should reveal it — while hidden its input region is empty,
    /// which is exactly what makes it click-through. So the compositor sends
    /// this once on entering the band; the shell still owns the hide timer.
    FullscreenEdge {
        output_name: String,
    },
    DockEdge {
        /// Output index and output-local logical y while in the dwell strip.
        edge: Option<(u32, i32)>,
        corridor: Option<u32>,
    },
    RibbonEdge {
        /// Output index while the pointer rests in the top reveal strip.
        edge: Option<u32>,
        /// Output index while the pointer stays within the revealed ribbon band.
        corridor: Option<u32>,
    },
}

/// The media keys the shell handles itself.
///
/// Deliberately a closed enum rather than a string: a typo in a key name would
/// otherwise silently do nothing, and this is the one place the compositor and
/// the shell have to agree on the set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKey {
    VolumeUp,
    VolumeDown,
    VolumeMute,
    BrightnessUp,
    BrightnessDown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ShellCommand {
    Activate {
        id: u64,
    },
    Close {
        id: u64,
    },
    ForceClose {
        ids: Vec<u64>,
    },
    SwitchWorkspace {
        index: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<u32>,
    },
    /// The shell publishes the usable area for an output: at startup, on a
    /// display change, and whenever the Dock shows or hides.
    ///
    /// This is a command, not an event, because the shell owns the layout — it
    /// is the component that knows the ribbon and Dock geometry. The
    /// developer guide lists it under `ShellEvent`; the direction there is a
    /// mistake, and sending it the other way would make the compositor guess
    /// the very numbers the redesign exists to centralise.
    SetWorkArea(WorkArea),
    /// A replacement snapshot. Missing windows have no visible Dock cell.
    SetDockTargets {
        targets: Vec<DockTarget>,
    },
    AppExpose {
        app_id: String,
    },
    SetDockPreviews {
        output: u32,
        app_id: String,
        previews: Vec<DockPreview>,
    },
    ToggleOverview {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<u32>,
    },
    LockSession,
    SessionPower {
        action: crate::power::SessionPowerAction,
    },
    SetFullscreen {
        id: u64,
        fullscreen: bool,
    },
    SetMaximized {
        id: u64,
        maximized: bool,
    },
    SnapWindow {
        id: u64,
        zone: SnapZone,
    },
    MoveWindowToWorkspace {
        id: u64,
        index: u32,
    },
    /// Append a new unnamed workspace (up to 9 total).
    AddWorkspace,
    /// Delete workspace `index` (min 1 remaining); moves its windows to `max(index - 1, 0)`.
    RemoveWorkspace {
        index: u32,
    },
    /// Rename workspace `index` (trimmed, max 24 chars; empty restores default number).
    RenameWorkspace {
        index: u32,
        name: String,
    },
    FocusWindow {
        id: u64,
    },
    InvokeNotificationAction {
        #[serde(default)]
        app_id: String,
        #[serde(default)]
        notification_id: String,
        action_id: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_work_area_reserves_the_ribbon_and_the_dock() {
        // The design's 1440x900 desktop.
        let area = WorkArea::for_output(0, 0, 0, 1440, 900, true);
        assert_eq!(area.x, 88, "the Dock band is 88 px wide");
        assert_eq!(area.y, 32, "the ribbon is 32 px tall");
        assert_eq!(area.width, 1440 - 88);
        assert_eq!(area.height, 900 - 32);
    }

    #[test]
    fn an_output_without_a_dock_starts_at_the_left_edge() {
        let area = WorkArea::for_output(1, 1440, 0, 1440, 900, false);
        assert_eq!(
            area.x, 1440,
            "the second output starts where the first ends"
        );
        assert_eq!(area.width, 1440, "no Dock band is reserved");
        assert_eq!(area.y, 32, "the ribbon is still reserved on every output");
    }

    #[test]
    fn a_tiny_output_still_gets_a_positive_area() {
        // A 40 px-wide fake output would otherwise produce a zero or negative
        // width, and every rectangle operation downstream assumes positive.
        let area = WorkArea::for_output(0, 0, 0, 40, 10, true);
        assert!(
            area.width >= 1,
            "width must stay positive, got {}",
            area.width
        );
        assert!(
            area.height >= 1,
            "height must stay positive, got {}",
            area.height
        );
    }

    #[test]
    fn the_new_messages_round_trip_through_json() {
        let events = [
            ShellEvent::FullscreenChanged {
                output_name: "Aurora-0".into(),
                output: 0,
                id: 7,
                active: true,
                app_id: "org.aurora.Editor".to_string(),
                title: "notes.md".to_string(),
            },
            ShellEvent::FullscreenEdge {
                output_name: "Aurora-0".into(),
            },
            ShellEvent::WorkspaceChanged { index: 2, count: 4 },
            ShellEvent::Sound {
                event: SoundEvent::VolumeFeedback,
                volume_hint: Some(65),
            },
            ShellEvent::ToggleLauncherOn { output: 1 },
            ShellEvent::Snapshot {
                windows: Vec::new(),
                active: None,
                workspace: 1,
                workspace_count: 2,
                output_workspaces: vec![1],
                maximized_outputs: Vec::new(),
                workspace_names: vec!["Dev".into(), "".into()],
            },
        ];
        for event in events {
            let json = serde_json::to_string(&event).expect("serialises");
            let back: ShellEvent = serde_json::from_str(&json).expect("deserialises");
            assert_eq!(back, event, "round trip failed for {json}");
        }
    }

    #[test]
    fn snap_zone_tags_are_the_documented_names() {
        // The shell and the compositor agree on these strings; a rename would
        // silently stop snapping instead of failing to compile.
        assert_eq!(
            serde_json::to_string(&SnapZone::TopLeft).unwrap(),
            "\"top_left\""
        );
        assert_eq!(
            serde_json::to_string(&SnapZone::BottomRight).unwrap(),
            "\"bottom_right\""
        );
        let commands = [
            ShellCommand::SetWorkArea(WorkArea::for_output(0, 0, 0, 1440, 900, true)),
            ShellCommand::SetDockTargets {
                targets: vec![DockTarget {
                    id: 42,
                    output: 1,
                    x: 45,
                    y: 217,
                }],
            },
            ShellCommand::ToggleOverview { output: None },
            ShellCommand::ToggleOverview { output: Some(1) },
            ShellCommand::SwitchWorkspace {
                index: 2,
                output: Some(1),
            },
            ShellCommand::SetFullscreen {
                id: 7,
                fullscreen: true,
            },
            ShellCommand::SetMaximized {
                id: 7,
                maximized: false,
            },
            ShellCommand::SnapWindow {
                id: 7,
                zone: SnapZone::Right,
            },
            ShellCommand::MoveWindowToWorkspace { id: 7, index: 3 },
            ShellCommand::AddWorkspace,
            ShellCommand::RemoveWorkspace { index: 2 },
            ShellCommand::RenameWorkspace {
                index: 1,
                name: "Design".into(),
            },
            ShellCommand::FocusWindow { id: 7 },
            ShellCommand::ForceClose { ids: vec![7, 8] },
        ];
        for command in commands {
            let json = serde_json::to_string(&command).expect("serialises");
            let back: ShellCommand = serde_json::from_str(&json).expect("deserialises");
            assert_eq!(back, command, "round trip failed for {json}");
        }
    }

    #[test]
    fn an_old_shell_event_still_parses() {
        // A shell binary from before P1 must keep working: the new variants
        // are additive, and the old ones keep their tags.
        let json =
            r#"{"type":"snapshot","windows":[],"active":null,"workspace":0,"workspace_count":3}"#;
        let event: ShellEvent = serde_json::from_str(json).expect("old event parses");
        assert!(matches!(event, ShellEvent::Snapshot { .. }));
        let json = r#"{"type":"switch_workspace","index":1}"#;
        let command: ShellCommand = serde_json::from_str(json).expect("old command parses");
        assert_eq!(
            command,
            ShellCommand::SwitchWorkspace {
                index: 1,
                output: None
            }
        );
    }

    #[test]
    fn window_focus_rank_is_optional_and_round_trips_zero() {
        let legacy = r#"{"id":7,"title":"Editor","app_id":"aurora-editor","workspace":0,"active":false,"minimized":true}"#;
        let mut window: WindowInfo = serde_json::from_str(legacy).unwrap();
        assert_eq!(window.mru_rank, None);
        assert!(
            serde_json::to_value(&window)
                .unwrap()
                .get("mru_rank")
                .is_none()
        );
        window.mru_rank = Some(0);
        let json = serde_json::to_string(&window).unwrap();
        assert_eq!(serde_json::from_str::<WindowInfo>(&json).unwrap(), window);
    }

    #[test]
    fn media_keys_round_trip_with_their_documented_names() {
        // The compositor matches on these tags, so a rename has to be a
        // compile error on both sides rather than a silent no-op.
        let keys = [
            (MediaKey::VolumeUp, "volume_up"),
            (MediaKey::VolumeDown, "volume_down"),
            (MediaKey::VolumeMute, "volume_mute"),
            (MediaKey::BrightnessUp, "brightness_up"),
            (MediaKey::BrightnessDown, "brightness_down"),
        ];
        for (key, tag) in keys {
            let event = ShellEvent::MediaKey { key };
            let json = serde_json::to_string(&event).expect("serialises");
            assert!(
                json.contains(&format!("\"key\":\"{tag}\"")),
                "expected key tag {tag:?} in {json}"
            );
            let back: ShellEvent = serde_json::from_str(&json).expect("deserialises");
            assert_eq!(back, event);
        }
    }

    #[test]
    fn control_request_distinguishes_unknown_and_malformed_requests() {
        let ok = parse_control_request(br#"{"kind":"display.scale","output":"eDP-1","scale":1.5}"#)
            .expect("valid request");
        assert_eq!(
            ok,
            ControlRequest::DisplayScale {
                output: "eDP-1".to_string(),
                scale: 1.5,
            }
        );

        let (code, _) =
            parse_control_request(br#"{"kind":"no.such.op"}"#).expect_err("unknown kind");
        assert_eq!(code, ControlErrorCode::UnknownRequest);

        for malformed in [
            br#"{"kind":"display.scale","output":"eDP-1"}"#.as_slice(),
            br#"{"kind":"display.scale","output":"eDP-1","scale":"big"}"#.as_slice(),
            br#"{"kind":"snapshot","unexpected":1}"#.as_slice(),
            br#"not json"#.as_slice(),
            br#"[]"#.as_slice(),
        ] {
            let (code, _) = parse_control_request(malformed).expect_err("malformed");
            assert_eq!(code, ControlErrorCode::MalformedRequest);
        }
    }

    #[test]
    fn control_version_negotiation_accepts_overlap_and_rejects_mismatch() {
        assert_eq!(
            negotiate_control_version(CONTROL_PROTOCOL_MIN_VERSION, CONTROL_PROTOCOL_VERSION),
            Ok(CONTROL_PROTOCOL_VERSION)
        );
        assert_eq!(
            negotiate_control_version(1, CONTROL_PROTOCOL_VERSION + 3),
            Ok(CONTROL_PROTOCOL_VERSION)
        );
        assert!(negotiate_control_version(0, CONTROL_PROTOCOL_VERSION).is_err());
        assert!(negotiate_control_version(3, 2).is_err());
        assert!(negotiate_control_version(1, 1).is_err());
        assert!(
            negotiate_control_version(CONTROL_PROTOCOL_VERSION + 1, CONTROL_PROTOCOL_VERSION + 2)
                .is_err()
        );
    }

    #[test]
    fn sound_events_parse_and_round_trip() {
        for event in SoundEvent::ALL {
            assert_eq!(SoundEvent::parse(event.as_str()), Some(event));
            assert_eq!(SoundEvent::parse(event.theme_file()), Some(event));
            let json = serde_json::to_string(&event).unwrap();
            let back: SoundEvent = serde_json::from_str(&json).unwrap();
            assert_eq!(back, event);
        }
        assert_eq!(SoundEvent::parse("unknown-cue"), None);
    }
}
