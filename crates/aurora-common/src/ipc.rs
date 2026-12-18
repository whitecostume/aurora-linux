//! Small line-delimited JSON protocol between the compositor and the shell.
//!
//! The socket lives at `$XDG_RUNTIME_DIR/aurora-shell.sock`. It is deliberately
//! boring: one JSON object per line, no framing, no version negotiation yet.

use serde::{Deserialize, Serialize};

pub const SHELL_SOCKET_NAME: &str = "aurora-shell.sock";
pub const NOTIFY_SOCKET_NAME: &str = "aurora-notify.sock";
pub const APP_CRASH_KIND: &str = "app-crash";
pub const MAX_CRASH_TRACE_BYTES: usize = 32 * 1024;
pub const CONTROL_SOCKET_NAME: &str = "aurora-control.sock";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ControlRequest {
    pub kind: String,
    /// Bounded observation window for `perf.sample` on the live desktop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub path: String,
    /// Output name for display requests (`kind: "display.apply"`).
    #[serde(default)]
    pub output: String,
    /// Requested scale for `display.scale` / `display.apply`.
    #[serde(default)]
    pub scale: Option<f64>,
    /// Requested mode size in physical pixels for `display.mode`.
    #[serde(default)]
    pub width: Option<i32>,
    #[serde(default)]
    pub height: Option<i32>,
    /// Desktop position for `display.position`.
    #[serde(default)]
    pub x: Option<i32>,
    #[serde(default)]
    pub y: Option<i32>,
    /// `WIDTHxHEIGHT[+X+Y][@SCALE]` for `display.attach`.
    #[serde(default)]
    pub spec: String,
    /// Evdev keycode for `input.key`. The compositor adds the XKB offset.
    /// Input requests are accepted only from the portal executable.
    #[serde(default)]
    pub keycode: Option<u32>,
    #[serde(default)]
    pub pressed: bool,
    /// Evdev button code for `input.pointer.button`.
    #[serde(default)]
    pub button: Option<u32>,
    /// Smooth scroll deltas for `input.pointer.axis`.
    #[serde(default)]
    pub delta_x: Option<f64>,
    #[serde(default)]
    pub delta_y: Option<f64>,
    /// Pointer speed for `pointer.apply`: -1..=1, libinput's own scale.
    #[serde(default)]
    pub speed: Option<f64>,
    /// Adaptive acceleration for `pointer.apply`.
    #[serde(default)]
    pub acceleration: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlResponse {
    pub ok: bool,
    #[serde(default)]
    pub error: String,
    /// JSON payload for queries (`kind: "display.list"`), empty otherwise.
    #[serde(default)]
    pub data: String,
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
pub struct NotifyMessage {
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// Optional OSD kind (`volume`, `brightness`, `mute`). When present the
    /// shell renders a transient level bar instead of a toast.
    #[serde(default)]
    pub kind: String,
    /// OSD level, 0..=100.
    #[serde(default)]
    pub value: u8,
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
    use std::io::Write;
    use std::os::unix::{net::UnixStream, process::ExitStatusExt};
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
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let path = std::path::Path::new(&runtime).join(NOTIFY_SOCKET_NAME);
    if let Ok(mut socket) = UnixStream::connect(path) {
        let signal = signal.unwrap_or_default();
        let _ = socket.set_write_timeout(Some(std::time::Duration::from_millis(100)));
        let message = NotifyMessage {
            title: app_id.to_owned(),
            body: journal_match.map_or_else(String::new, |field| crash_trace(field, signal)),
            kind: APP_CRASH_KIND.to_owned(),
            value: signal as u8,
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
    /// The design's layout: a 32 px ribbon on top and an 88 px band on the
    /// left for the Dock (62 wide, 14 from the edge, 12 gap).
    ///
    /// `dock` is false on an output that does not show the Dock — the
    /// compositor must then start the workspace at x = 0 rather than leave a
    /// strip of unused screen.
    pub fn for_output(output: u32, x: i32, y: i32, width: i32, height: i32, dock: bool) -> Self {
        let m = crate::theme::METRICS;
        let left = if dock { m.work_left } else { 0 };
        Self {
            output,
            x: x + left,
            y: y + m.work_top,
            width: (width - left).max(1),
            height: (height - m.work_top).max(1),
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
    },
    ToggleLauncher,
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
    /// Open the smart centre's quick-settings pane (Super+A).
    ///
    /// The name is historical: this used to mean the small control-centre
    /// card, which the smart centre's quick-settings tab replaced.
    ToggleControlCentre,
    /// Open the smart centre on its notification pane (Super+N).
    ToggleSmartCentre,
    /// Toggle the clipboard history popover (Super+V).
    ToggleClipboard,
    /// Clear the shell's transient surfaces before cycling window focus.
    DismissOverlays,
    /// The pointer pressed on a surface other than the calendar flyout.
    DismissCalendar,
    ToggleCalendar,
    Notification {
        title: String,
        body: String,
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
    FocusWindow {
        id: u64,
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
}
