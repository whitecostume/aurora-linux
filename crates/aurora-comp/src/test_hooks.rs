//! Deterministic test hooks for headless compositor scenes.
//!
//! Everything in this module is compiled only when the opt-in `test-hooks`
//! feature is enabled. Production and release builds compile zero `--test-*`
//! CLI flags, zero `App` test state and zero synthetic input hooks, while
//! keeping the production portal-only input gate intact.

#[cfg(feature = "test-hooks")]
mod enabled {
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicBool, Ordering},
        time::{Duration, Instant},
    };

    use anyhow::{Context, Result};
    use aurora_common::ipc::ShellEvent;
    use clap::Args as ClapArgs;
    use smithay::{
        backend::input::{Axis, AxisSource, ButtonState, KeyState},
        input::{keyboard::FilterResult, pointer::AxisFrame},
        utils::{Logical, Point},
    };
    use tracing::{info, warn};

    use crate::{
        App, Args, Backend, SnapZone, TITLEBAR_HEIGHT, session, titlebar,
        window::{ManagedWindow, WindowLookup},
    };

    /// Set only by `--test-app-scope`: every peer is treated as sandboxed so the
    /// cgroup gate can be exercised on hosts without a systemd user manager.
    static TEST_APP_SCOPE: AtomicBool = AtomicBool::new(false);

    #[derive(Clone, Copy)]
    pub(crate) enum TestPointerAction {
        Click(u32),
        Scroll(i32),
    }

    #[derive(Clone, Debug, PartialEq)]
    pub(crate) enum LayoutActionKind {
        Hover,
        Click,
        Drag { start: f64, end: f64 },
    }

    #[derive(Clone, Debug, PartialEq)]
    pub(crate) struct LayoutAction {
        pub(crate) frame: u64,
        pub(crate) target: String,
        pub(crate) kind: LayoutActionKind,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct LayoutRect {
        pub(crate) x: i32,
        pub(crate) y: i32,
        pub(crate) width: i32,
        pub(crate) height: i32,
    }

    impl LayoutRect {
        fn center(self) -> Point<f64, Logical> {
            Point::from((
                self.x as f64 + self.width as f64 / 2.0,
                self.y as f64 + self.height as f64 / 2.0,
            ))
        }
    }

    #[derive(ClapArgs, Debug, Clone)]
    pub(crate) struct TestArgs {
        /// Test-only: inject "x,y" clicks or append ",right", ",scroll" or ",scroll-up".
        #[arg(long, hide = true)]
        pub(crate) test_click: Vec<String>,

        /// Test-only: frame at which `--test-click` moves the pointer; the press
        /// and release follow on the next two frames.
        #[arg(long, hide = true, default_value_t = 55)]
        pub(crate) test_click_frame: u64,

        /// Test-only: client or shell log files written with `AURORA_LAYOUT_DUMP=1`
        /// (or scene-tree layout JSON dumps) used to resolve named targets.
        #[arg(long, hide = true)]
        pub(crate) test_layout_log: Vec<PathBuf>,

        /// Test-only: generic layout-driven pointer action:
        /// `<frame>:hover:<name>`, `<frame>:click:<name>`, or
        /// `<frame>:drag:<name>:<start_frac>-><end_frac>`.
        #[arg(long, hide = true)]
        pub(crate) test_layout_action: Vec<String>,

        /// Test-only: drag the first window to an edge ("left", "right", "top").
        #[arg(long, hide = true)]
        pub(crate) test_snap: Option<String>,

        /// Test-only: place the first mapped window's frame at "x,y" once.
        #[arg(long, hide = true)]
        pub(crate) test_place: Option<String>,

        /// Test-only: park the pointer over this control of the first mapped
        /// window ("full", "min", "max" or "close") for a hover capture.
        #[arg(long, hide = true)]
        pub(crate) test_hover: Option<String>,

        /// Test-only: click this control of the first mapped window ("full",
        /// "min", "max" or "close") once, through the real hit-test path.
        #[arg(long, hide = true)]
        pub(crate) test_click_control: Option<String>,

        /// Test-only: clear the active window once, so the header/frame can be
        /// captured in the non-focused state.
        #[arg(long, hide = true)]
        pub(crate) test_unfocus: bool,

        /// Test-only: inject Escape into the focused layer after the click.
        #[arg(long, hide = true)]
        pub(crate) test_escape: bool,

        /// Test-only: type a custom search string and press Return.
        #[arg(long, hide = true)]
        pub(crate) test_search_text: Option<String>,

        /// Test-only: type the search string but leave the launcher open.
        #[arg(long, hide = true)]
        pub(crate) test_search_hold: bool,

        /// Test-only: pretend the session has been idle this many seconds.
        #[arg(long, hide = true)]
        pub(crate) test_idle: Option<f64>,

        /// Test-only: drive Alt+Tab, reverse, confirm and cancel through the seat.
        #[arg(long, hide = true)]
        pub(crate) test_switcher: bool,

        /// Test-only: type "echo hi" + Return into the focused terminal.
        #[arg(long, hide = true)]
        pub(crate) test_type: bool,

        /// Test-only: inject two keys for the trusted input method.
        #[arg(long, hide = true)]
        pub(crate) test_ime: bool,

        /// Test-only: open the scaled-window overview around frame 90.
        #[arg(long, hide = true)]
        pub(crate) test_overview: bool,

        /// Test-only: drag the first window's right edge to resize it.
        #[arg(long, hide = true)]
        pub(crate) test_resize: bool,

        /// Test-only: double-click the titlebar to maximize.
        #[arg(long, hide = true)]
        pub(crate) test_double_click: bool,

        /// Test-only: maximize the first window through the real code path.
        #[arg(long, hide = true)]
        pub(crate) test_maximize: bool,

        /// Test-only: high-frequency checkerboard wallpaper for Mica/Acrylic tests.
        #[arg(long, hide = true)]
        pub(crate) test_mica_checker: bool,

        /// Test-only: interrupt a one-finger desktop drag before release.
        #[arg(long, hide = true)]
        pub(crate) test_desktop_touch: bool,

        /// Test-only: inject a three-finger workspace swipe.
        #[arg(long, hide = true)]
        pub(crate) test_touch_swipe: bool,

        /// Test-only: inject touchpad pinch/hold forwarding and a workspace swipe.
        #[arg(long, hide = true)]
        pub(crate) test_touchpad_gesture: bool,

        /// Test-only: treat every peer as if it ran in an appd scope.
        #[arg(long, hide = true)]
        pub(crate) test_app_scope: bool,

        /// Test-only: ask the shell to start a session lock around frame 60.
        #[arg(long, hide = true)]
        pub(crate) test_lock: bool,

        /// Test-only: after the lock is confirmed, type this password and press
        /// Return through the lock surface's keyboard focus.
        #[arg(long, hide = true)]
        pub(crate) test_lock_password: Option<String>,

        /// Test-only: leave the typed password for a later pointer submission.
        #[arg(long, hide = true, requires = "test_lock_password")]
        pub(crate) test_lock_type_only: bool,

        /// Headless test only: deliver comma-separated evdev keys after lock confirmation.
        #[arg(long, hide = true, requires = "test_lock")]
        pub(crate) test_lock_keys: Option<String>,

        /// Test-only: open the shell's control centre around frame 40.
        #[arg(long, hide = true)]
        pub(crate) test_control_centre: bool,

        /// Test-only: inject a notification for the smart centre on this pane at frame 40.
        #[arg(long, hide = true)]
        pub(crate) test_smart_centre: Option<String>,

        /// Test-only: send this many notification events, one every five frames from frame 30.
        #[arg(long, hide = true)]
        pub(crate) test_toasts: Option<usize>,

        /// Test-only: inject XF86AudioRaiseVolume at frame 60 through the real key filter.
        #[arg(long, hide = true)]
        pub(crate) test_volume_key: bool,

        /// Test-only: open the overview and drag the first thumbnail into the third column.
        #[arg(long, hide = true)]
        pub(crate) test_overview_drag: bool,

        /// Test-only: type this script into the focused toplevel starting at frame 40.
        #[arg(long, hide = true)]
        pub(crate) test_installer_keys: Option<String>,

        /// Test-only: open the application grid at frame 20 and type into its search field.
        #[arg(long, hide = true)]
        pub(crate) test_grid_search: Option<String>,

        /// Test-only: run a real cross-window drag between two clients once both map.
        #[arg(long, hide = true)]
        pub(crate) test_dnd: Option<String>,

        /// Test-only: capture the frame while the drag icon is over the target.
        #[arg(long, hide = true)]
        pub(crate) screenshot_on_dnd: bool,

        /// Test-only: capture after the drag has been dropped or cancelled.
        #[arg(long, hide = true)]
        pub(crate) screenshot_on_dnd_end: bool,
    }

    pub(crate) struct TestState {
        pub(crate) click: Vec<(Point<f64, Logical>, TestPointerAction)>,
        pub(crate) click_frame: u64,
        pub(crate) layout_logs: Vec<PathBuf>,
        pub(crate) layout_actions: Vec<LayoutAction>,
        pub(crate) place: Option<Point<f64, Logical>>,
        pub(crate) place_done: bool,
        pub(crate) hover: Option<titlebar::Control>,
        pub(crate) hover_done: bool,
        pub(crate) click_control: Option<titlebar::Control>,
        pub(crate) click_control_step: u8,
        pub(crate) unfocus: bool,
        pub(crate) unfocus_done: bool,
        pub(crate) snap: Option<crate::SnapZone>,
        pub(crate) escape: bool,
        pub(crate) search_text: Option<String>,
        pub(crate) search_hold: bool,
        pub(crate) switcher: bool,
        pub(crate) type_cmd: bool,
        pub(crate) ime: bool,
        pub(crate) overview: bool,
        pub(crate) resize: bool,
        pub(crate) double_click: bool,
        pub(crate) double_click_step: u8,
        pub(crate) maximize: bool,
        pub(crate) maximize_done: bool,
        pub(crate) mica_checker: bool,
        pub(crate) desktop_touch: bool,
        pub(crate) touch_swipe: bool,
        pub(crate) touchpad_gesture: bool,
        pub(crate) lock: bool,
        pub(crate) lock_password: Option<String>,
        pub(crate) lock_type_only: bool,
        pub(crate) lock_keys: Vec<(u32, KeyState)>,
        pub(crate) control_centre: bool,
        pub(crate) smart_centre: Option<String>,
        pub(crate) toasts: Option<usize>,
        pub(crate) volume_key: bool,
        pub(crate) overview_drag: bool,
        pub(crate) installer_keys: Option<String>,
        pub(crate) grid_search: Option<String>,
        pub(crate) dnd: Option<String>,
        pub(crate) dnd_hold: bool,
        pub(crate) dnd_placed: bool,
        pub(crate) dnd_at: Option<Instant>,
        pub(crate) dnd_stage: u8,
        pub(crate) dnd_ready: bool,
        pub(crate) dnd_end_ready: bool,
    }

    impl TestState {
        pub(crate) fn from_args(args: &Args) -> Result<Self> {
            let t = &args.test;
            let click = t
                .test_click
                .iter()
                .map(|point| {
                    let (point, action) = if let Some(point) = point.strip_suffix(",right") {
                        (point, TestPointerAction::Click(0x111))
                    } else if let Some(point) = point.strip_suffix(",scroll") {
                        (point, TestPointerAction::Scroll(1))
                    } else if let Some(point) = point.strip_suffix(",scroll-up") {
                        (point, TestPointerAction::Scroll(-1))
                    } else {
                        (point.as_str(), TestPointerAction::Click(0x110))
                    };
                    Ok((parse_test_point(point)?, action))
                })
                .collect::<Result<Vec<_>>>()?;
            let layout_actions = t
                .test_layout_action
                .iter()
                .map(|spec| parse_layout_action(spec))
                .collect::<Result<Vec<_>>>()?;
            let snap = t.test_snap.as_deref().map(parse_snap_zone).transpose()?;
            let place = t.test_place.as_deref().map(parse_test_point).transpose()?;
            let hover = t
                .test_hover
                .as_deref()
                .map(parse_hover_control)
                .transpose()?;
            let click_control = t
                .test_click_control
                .as_deref()
                .map(parse_hover_control)
                .transpose()?;
            let lock_keys = if matches!(args.backend, Backend::Headless) && cfg!(debug_assertions) {
                t.test_lock_keys
                    .as_deref()
                    .map(parse_lock_test_keys)
                    .transpose()?
                    .unwrap_or_default()
            } else {
                Vec::new()
            };

            Ok(Self {
                click,
                click_frame: t.test_click_frame,
                layout_logs: t.test_layout_log.clone(),
                layout_actions,
                place,
                place_done: false,
                hover,
                hover_done: false,
                click_control,
                click_control_step: 0,
                unfocus: t.test_unfocus,
                unfocus_done: false,
                snap,
                escape: t.test_escape,
                search_text: t.test_search_text.clone(),
                search_hold: t.test_search_hold,
                switcher: t.test_switcher,
                type_cmd: t.test_type,
                ime: t.test_ime,
                overview: t.test_overview,
                resize: t.test_resize,
                double_click: t.test_double_click,
                double_click_step: 0,
                maximize: t.test_maximize,
                maximize_done: false,
                mica_checker: t.test_mica_checker,
                desktop_touch: t.test_desktop_touch,
                touch_swipe: t.test_touch_swipe,
                touchpad_gesture: t.test_touchpad_gesture,
                lock: t.test_lock,
                lock_password: t.test_lock_password.clone(),
                lock_type_only: t.test_lock_type_only,
                lock_keys,
                control_centre: t.test_control_centre,
                smart_centre: t.test_smart_centre.clone(),
                toasts: t.test_toasts,
                volume_key: t.test_volume_key,
                overview_drag: t.test_overview_drag,
                installer_keys: t.test_installer_keys.clone(),
                grid_search: t.test_grid_search.clone(),
                dnd: t.test_dnd.clone(),
                dnd_hold: t.screenshot_on_dnd,
                dnd_placed: false,
                dnd_at: None,
                dnd_stage: 0,
                dnd_ready: false,
                dnd_end_ready: false,
            })
        }
    }

    pub(crate) fn init_app_scope(args: &Args) {
        if args.test.test_app_scope {
            TEST_APP_SCOPE.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn forced_app_scope() -> Option<String> {
        TEST_APP_SCOPE
            .load(Ordering::Relaxed)
            .then(|| "aurora-app-test-0.scope".to_string())
    }

    pub(crate) fn initial_last_input(args: &Args) -> Instant {
        args.test
            .test_idle
            .map(|seconds| {
                Instant::now()
                    .checked_sub(Duration::from_secs_f64(seconds.max(0.0)))
                    .unwrap_or_else(Instant::now)
            })
            .unwrap_or_else(Instant::now)
    }

    pub(crate) fn mica_checker(state: &App) -> bool {
        state.test.mica_checker
    }

    pub(crate) fn dnd_screenshot_pending(args: &Args) -> bool {
        args.test.screenshot_on_dnd || args.test.screenshot_on_dnd_end
    }

    pub(crate) fn dnd_screenshot_due(args: &Args, state: &App) -> bool {
        (args.test.screenshot_on_dnd && state.test.dnd_ready)
            || (args.test.screenshot_on_dnd_end && state.test.dnd_end_ready)
    }

    pub(crate) fn parse_layout_action(spec: &str) -> Result<LayoutAction> {
        let mut parts = spec.splitn(3, ':');
        let frame = parts
            .next()
            .context("missing frame in --test-layout-action")?
            .parse::<u64>()
            .context("invalid frame in --test-layout-action")?;
        let op = parts
            .next()
            .context("missing operation in --test-layout-action")?;
        let rest = parts
            .next()
            .context("missing target in --test-layout-action")?;
        match op {
            "hover" => Ok(LayoutAction {
                frame,
                target: rest.to_string(),
                kind: LayoutActionKind::Hover,
            }),
            "click" => Ok(LayoutAction {
                frame,
                target: rest.to_string(),
                kind: LayoutActionKind::Click,
            }),
            "drag" => {
                let (target, range) = rest
                    .rsplit_once(':')
                    .context("drag action must be <frame>:drag:<target>:<start>-><end>")?;
                let (start, end) = range
                    .split_once("->")
                    .context("drag range must be <start>-><end>")?;
                Ok(LayoutAction {
                    frame,
                    target: target.to_string(),
                    kind: LayoutActionKind::Drag {
                        start: start.parse::<f64>().context("invalid drag start")?,
                        end: end.parse::<f64>().context("invalid drag end")?,
                    },
                })
            }
            other => anyhow::bail!(
                "unknown --test-layout-action op {other:?}; expected hover, click or drag"
            ),
        }
    }

    /// Look up the latest named rectangle from a client/shell log written with
    /// `AURORA_LAYOUT_DUMP=1` or from an `aurora-scene` layout JSON array.
    pub(crate) fn find_layout_rect_in_text(contents: &str, name: &str) -> Option<LayoutRect> {
        let mut latest = None;
        let prefix = format!("layout name={name} ");
        for line in contents.lines() {
            if let Some(rest) = line.strip_prefix(&prefix) {
                let mut x = None;
                let mut y = None;
                let mut w = None;
                let mut h = None;
                for token in rest.split_whitespace() {
                    if let Some((k, v)) = token.split_once('=') {
                        match k {
                            "x" => x = v.parse::<i32>().ok(),
                            "y" => y = v.parse::<i32>().ok(),
                            "w" => w = v.parse::<i32>().ok(),
                            "h" => h = v.parse::<i32>().ok(),
                            _ => {}
                        }
                    }
                }
                if let (Some(x), Some(y), Some(width), Some(height)) = (x, y, w, h) {
                    latest = Some(LayoutRect {
                        x,
                        y,
                        width,
                        height,
                    });
                }
            }
        }
        if latest.is_some() {
            return latest;
        }
        // Fallback: `aurora-scene` `Snapshot::layout_json()` array.
        let trimmed = contents.trim();
        if trimmed.starts_with('[')
            && let Ok(serde_json::Value::Array(items)) = serde_json::from_str(trimmed)
        {
            for item in items.iter().rev() {
                let label = item
                    .get("semantics")
                    .and_then(|s| s.get("label"))
                    .and_then(|v| v.as_str());
                if label == Some(name)
                    && let Some(bounds) = item.get("bounds")
                    && let (Some(l), Some(t), Some(r), Some(b)) = (
                        bounds.get("left").and_then(|v| v.as_i64()),
                        bounds.get("top").and_then(|v| v.as_i64()),
                        bounds.get("right").and_then(|v| v.as_i64()),
                        bounds.get("bottom").and_then(|v| v.as_i64()),
                    )
                {
                    return Some(LayoutRect {
                        x: l as i32,
                        y: t as i32,
                        width: (r - l) as i32,
                        height: (b - t) as i32,
                    });
                }
            }
        }
        None
    }

    fn find_layout_rect_in_files(paths: &[PathBuf], name: &str) -> Option<LayoutRect> {
        for path in paths.iter().rev() {
            if let Ok(contents) = fs::read_to_string(path)
                && let Some(rect) = find_layout_rect_in_text(&contents, name)
            {
                return Some(rect);
            }
        }
        None
    }

    /// Map a printable ASCII character to an xkb keycode (evdev + 8).
    fn evdev_keycode(character: char) -> Option<u32> {
        let evdev = match character {
            'a'..='z' => {
                const ROW1: [u32; 10] = [30, 48, 46, 32, 18, 33, 34, 35, 23, 36];
                const ROW2: [u32; 9] = [37, 38, 50, 49, 24, 25, 16, 19, 31];
                const ROW3: [u32; 7] = [20, 22, 47, 17, 45, 21, 44];
                let index = (character as u8 - b'a') as usize;
                match index {
                    0..=9 => ROW1[index],
                    10..=18 => ROW2[index - 10],
                    19..=25 => ROW3[index - 19],
                    _ => return None,
                }
            }
            '0'..='9' => {
                const DIGITS: [u32; 10] = [11, 2, 3, 4, 5, 6, 7, 8, 9, 10];
                DIGITS[(character as u8 - b'0') as usize]
            }
            '-' => 12,
            ' ' => 57,
            _ => return None,
        };
        Some(evdev + 8)
    }

    fn parse_snap_zone(value: &str) -> Result<SnapZone> {
        match value {
            "left" => Ok(SnapZone::Left),
            "right" => Ok(SnapZone::Right),
            "top" => Ok(SnapZone::Top),
            "top-left" => Ok(SnapZone::TopLeft),
            "top-right" => Ok(SnapZone::TopRight),
            "bottom-left" => Ok(SnapZone::BottomLeft),
            "bottom-right" => Ok(SnapZone::BottomRight),
            other => anyhow::bail!("unknown snap zone: {other}"),
        }
    }

    fn parse_hover_control(value: &str) -> Result<titlebar::Control> {
        match value {
            "full" | "fullscreen" | "expand" => Ok(titlebar::Control::Fullscreen),
            "min" | "minimize" => Ok(titlebar::Control::Minimize),
            "max" | "maximize" => Ok(titlebar::Control::Maximize),
            "close" => Ok(titlebar::Control::Close),
            other => anyhow::bail!(
                "unknown --test-hover control {other:?}; expected full, min, max or close"
            ),
        }
    }

    fn parse_lock_test_keys(value: &str) -> Result<Vec<(u32, KeyState)>> {
        let mut events = Vec::new();
        for token in value.split(',') {
            let (token, state) = match token.as_bytes().first() {
                Some(b'+') => (&token[1..], Some(KeyState::Pressed)),
                Some(b'-') => (&token[1..], Some(KeyState::Released)),
                _ => (token, None),
            };
            let code = token.parse::<u16>()? as u32 + 8;
            if let Some(state) = state {
                events.push((code, state));
            } else {
                events.extend([(code, KeyState::Pressed), (code, KeyState::Released)]);
            }
        }
        Ok(events)
    }

    fn parse_test_point(value: &str) -> Result<Point<f64, Logical>> {
        let (x, y) = value
            .split_once(',')
            .context("--test-click must look like 400,300")?;
        Ok(Point::from((
            x.trim().parse::<f64>().context("invalid x")?,
            y.trim().parse::<f64>().context("invalid y")?,
        )))
    }

    impl App {
        /// Resolve a named layout target into desktop-logical coordinates using
        /// either the shell's published Dock targets or the exported layout
        /// rects from `--test-layout-log`, translated by the owning surface's
        /// live position in the compositor.
        fn resolve_layout_target(&self, target: &str) -> Option<LayoutRect> {
            if let Some(app_id) = target.strip_prefix("dock.target.") {
                let window = self.windows.iter().find(|window| window.app_id == app_id)?;
                let target = self
                    .dock_targets
                    .iter()
                    .find(|entry| entry.id == window.id)?;
                let output = self
                    .layout
                    .outputs
                    .get(target.output as usize)
                    .map(|output| output.position)
                    .unwrap_or_default();
                return Some(LayoutRect {
                    x: output.x + target.x - 1,
                    y: output.y + target.y - 1,
                    width: 2,
                    height: 2,
                });
            }
            let local = find_layout_rect_in_files(&self.test.layout_logs, target)?;
            let origin = self.layout_target_origin(target)?;
            Some(LayoutRect {
                x: origin.x + local.x,
                y: origin.y + local.y,
                width: local.width,
                height: local.height,
            })
        }

        fn layout_target_origin(&self, target: &str) -> Option<Point<i32, Logical>> {
            let layer_ns = if target.starts_with("toast.") {
                Some("aurora-toast")
            } else if target.starts_with("quick.")
                || target.starts_with("notifications.")
                || target.starts_with("ai.")
            {
                Some("aurora-smart-centre")
            } else if target.starts_with("dock.") {
                Some("aurora-dock")
            } else if target.starts_with("ribbon.") {
                Some("aurora-ribbon")
            } else if target.starts_with("launcher.") {
                Some("aurora-launcher")
            } else if target.starts_with("clipboard.") {
                Some("aurora-clipboard")
            } else if target.starts_with("calendar.") {
                Some("aurora-calendar")
            } else {
                None
            };
            if let Some(ns) = layer_ns {
                return self
                    .layers
                    .iter()
                    .rev()
                    .find(|layer| layer.namespace == ns)
                    .map(|layer| layer.position);
            }
            let app_id = if target.starts_with("files.") {
                Some("org.aurora.Files")
            } else if target.starts_with("editor.") {
                Some("org.aurora.Editor")
            } else if target.starts_with("term.") {
                Some("org.aurora.Terminal")
            } else if target.starts_with("picker.") {
                Some("org.aurora.Picker")
            } else if target.starts_with("settings.") {
                Some("org.aurora.Settings")
            } else if target.starts_with("store.") {
                Some("org.aurora.Store")
            } else {
                None
            };
            if let Some(app_id) = app_id {
                return self
                    .windows
                    .iter()
                    .filter_map(ManagedWindow::as_xdg)
                    .find(|window| window.mapped && window.app_id == app_id)
                    .map(|window| window.content_origin());
            }
            Some(Point::from((0, 0)))
        }

        fn step_layout_actions(&mut self) {
            let actions = self.test.layout_actions.clone();
            for action in actions {
                match action.kind {
                    LayoutActionKind::Hover if self.frames == action.frame => {
                        let Some(rect) = self.resolve_layout_target(&action.target) else {
                            warn!(target = %action.target, "test layout target not found for hover");
                            continue;
                        };
                        let point = rect.center();
                        info!(target = %action.target, ?point, "layout hook: hovering target");
                        self.on_pointer_motion(point, 0);
                    }
                    LayoutActionKind::Click if self.frames == action.frame => {
                        let Some(rect) = self.resolve_layout_target(&action.target) else {
                            warn!(target = %action.target, "test layout target not found for click");
                            continue;
                        };
                        let point = rect.center();
                        info!(target = %action.target, ?point, "layout hook: clicking target");
                        self.on_pointer_motion(point, 0);
                        self.on_pointer_button(0x110, ButtonState::Pressed, 0);
                        self.on_pointer_button(0x110, ButtonState::Released, 16);
                    }
                    LayoutActionKind::Drag { start, end } => {
                        if self.frames == action.frame {
                            let Some(rect) = self.resolve_layout_target(&action.target) else {
                                warn!(target = %action.target, "test layout target not found for drag");
                                continue;
                            };
                            let point = Point::from((
                                rect.x as f64 + rect.width as f64 * start,
                                rect.center().y,
                            ));
                            info!(target = %action.target, ?point, "layout hook: drag press");
                            self.on_pointer_motion(point, 0);
                            self.on_pointer_button(0x110, ButtonState::Pressed, 0);
                        } else if self.frames == action.frame + 4 {
                            let Some(rect) = self.resolve_layout_target(&action.target) else {
                                continue;
                            };
                            let point = Point::from((
                                rect.x as f64 + rect.width as f64 * end,
                                rect.center().y,
                            ));
                            info!(target = %action.target, ?point, "layout hook: drag move");
                            self.on_pointer_motion(point, 0);
                        } else if self.frames == action.frame + 8 {
                            info!(target = %action.target, "layout hook: drag release");
                            self.on_pointer_button(0x110, ButtonState::Released, 0);
                        }
                    }
                    _ => {}
                }
            }
        }

        fn inject_installer_keys(&mut self, script: &str) {
            const START: u64 = 40;
            const TAB: u32 = 15 + 8;
            const ENTER: u32 = 28 + 8;
            let mut tokens: Vec<u32> = Vec::new();
            let mut rest = script;
            while !rest.is_empty() {
                if let Some(tail) = rest.strip_prefix("TAB") {
                    tokens.push(TAB);
                    rest = tail;
                    continue;
                }
                if let Some(tail) = rest.strip_prefix("RET") {
                    tokens.push(ENTER);
                    rest = tail;
                    continue;
                }
                if let Some(tail) = rest.strip_prefix('\\') {
                    rest = tail.get(1..).unwrap_or("");
                    continue;
                }
                let character = rest.chars().next().expect("a non-empty remainder");
                rest = &rest[character.len_utf8()..];
                if let Some(code) = evdev_keycode(character) {
                    tokens.push(code);
                }
            }
            let steps = (tokens.len() * 2) as u64;
            if self.frames < START || self.frames >= START + steps + 4 {
                return;
            }
            let step = self.frames - START;
            if step == 0 {
                info!(keys = tokens.len(), "installer typed");
            }
            if step >= steps {
                return;
            }
            let index = (step / 2) as usize;
            let state = if step.is_multiple_of(2) {
                KeyState::Pressed
            } else {
                KeyState::Released
            };
            let serial = self.next_serial();
            let keyboard = self.keyboard.clone();
            let _ =
                keyboard.input::<(), _>(self, tokens[index].into(), state, serial, 0, |_, _, _| {
                    FilterResult::Forward
                });
        }

        fn place_test_window(&mut self, index: usize, x: i32, y: i32) {
            let frame = self.windows[index].xdg().frame_size();
            let desktop = self.layout.desktop_size;
            let x = x.clamp(0, (desktop.w - frame.w).max(0));
            let y = y.clamp(0, (desktop.h - frame.h).max(0));
            let output = self.layout.output_for_position(Point::from((x, y)));
            let workspace = self.active_workspace(output);
            let window = self.windows[index].xdg_mut();
            if window.output != output {
                window.workspace = workspace;
            }
            window.position = Point::from((x, y));
            window.output = output;
            window.snap_geometry();
            self.shell_dirty = true;
            self.note_scene_change();
        }

        fn step_test_dnd(&mut self) {
            let Some(spec) = self.test.dnd.clone() else {
                return;
            };
            if self.locked || self.overview {
                return;
            }
            let target_app = if spec.starts_with("files->editor") {
                "org.aurora.Editor"
            } else {
                "org.aurora.Terminal"
            };
            if !self.test.dnd_placed {
                let Some(files) = self
                    .windows
                    .find_xdg(|window| window.mapped && window.app_id == "org.aurora.Files")
                else {
                    return;
                };
                let Some(target) = self
                    .windows
                    .find_xdg(|window| window.mapped && window.app_id == target_app)
                else {
                    return;
                };
                let desktop = self.layout.desktop_size;
                let files_frame = self.windows[files].xdg().frame_size();
                let target_frame = self.windows[target].xdg().frame_size();
                let area = self.work_area_for_output(0);
                let source = session::clamp_frame(
                    Point::from((desktop.w - files_frame.w, 0)),
                    files_frame,
                    area,
                );
                let dest = session::clamp_frame(
                    Point::from((0, desktop.h - target_frame.h)),
                    target_frame,
                    area,
                );
                self.place_test_window(files, source.x, source.y);
                self.place_test_window(target, dest.x, dest.y);
                self.test.dnd_placed = true;
                self.test.dnd_at = Some(Instant::now());
                info!(
                    %spec,
                    files = ?self.windows[files].xdg().frame_rect(),
                    target = ?self.windows[target].xdg().frame_rect(),
                    "test dnd: both windows placed"
                );
                return;
            }
            let Some(started) = self.test.dnd_at else {
                return;
            };
            let Some(files) = self
                .windows
                .find_xdg(|window| window.mapped && window.app_id == "org.aurora.Files")
            else {
                return;
            };
            let Some(target) = self
                .windows
                .find_xdg(|window| window.mapped && window.app_id == target_app)
            else {
                return;
            };
            let files_left = self.windows[files].xdg().frame_rect().loc.x;
            let target_top = self.windows[target].xdg().frame_rect().loc.y;
            let target_origin = self.windows[target].xdg().content_origin();
            let outside = Point::from((
                f64::from((files_left / 2).max(1)),
                f64::from((target_top / 2).max(1)),
            ));
            // Resolve press and drop points from client-exported layouts when
            // available (`files.row.0`, `editor.canvas`, `term.canvas`), falling
            // back to window content origins for synthetic `aurora-test-client`
            // / `AURORA_FILES_APP_ID` fixtures in `test-files-drop.sh`.
            let files_origin = self.windows[files].xdg().content_origin();
            let press = self.resolve_layout_target("files.row.0").map_or_else(
                || {
                    Point::from((
                        f64::from(files_origin.x + 220),
                        f64::from(files_origin.y + 88),
                    ))
                },
                |rect| {
                    Point::from((
                        rect.x as f64 + 24.0_f64.min(rect.width as f64 / 2.0),
                        rect.center().y,
                    ))
                },
            );
            let drop_target_name = if target_app == "org.aurora.Editor" {
                "editor.canvas"
            } else {
                "term.canvas"
            };
            let drop = self.resolve_layout_target(drop_target_name).map_or_else(
                || {
                    Point::from((
                        f64::from(target_origin.x + 238),
                        f64::from(target_origin.y + 106),
                    ))
                },
                |rect| {
                    Point::from((
                        rect.x as f64 + 60.0_f64.min(rect.width as f64 / 2.0),
                        rect.y as f64 + 70.0_f64.min(rect.height as f64 / 2.0),
                    ))
                },
            );
            let elapsed = started.elapsed();
            let reached = |millis: u64| elapsed >= Duration::from_millis(millis);
            match self.test.dnd_stage {
                0 if reached(0) => {
                    info!(?press, "test dnd: pressing the first file row");
                    self.on_pointer_motion(press, 0);
                    self.on_pointer_button(0x110, ButtonState::Pressed, 0);
                    self.test.dnd_stage = 1;
                }
                1 if reached(90) => {
                    self.on_pointer_motion(Point::from((press.x + 30.0, press.y + 12.0)), 0);
                    self.test.dnd_stage = 2;
                }
                2 if reached(180) => {
                    info!(?outside, "test dnd: dragging out of the file manager");
                    self.on_pointer_motion(outside, 0);
                    self.test.dnd_stage = 3;
                }
                3 if reached(320) => {
                    info!(?drop, ?target_origin, "test dnd: moving over the target");
                    self.on_pointer_motion(drop, 0);
                    self.test.dnd_stage = 4;
                }
                4 if reached(440) => {
                    self.on_pointer_motion(Point::from((drop.x + 1.0, drop.y + 1.0)), 0);
                    self.test.dnd_stage = 5;
                }
                5 if reached(600) => {
                    if self.test.dnd_hold {
                        info!("test dnd: holding over the target for capture");
                        self.test.dnd_ready = true;
                        self.test.dnd_stage = 6;
                    } else if spec.ends_with(":escape") {
                        info!("test dnd: pressing Escape over the target");
                        self.handle_key_event(
                            smithay::input::keyboard::Keycode::new(9),
                            KeyState::Pressed,
                        );
                        self.handle_key_event(
                            smithay::input::keyboard::Keycode::new(9),
                            KeyState::Released,
                        );
                        self.test.dnd_stage = 6;
                    } else {
                        info!("test dnd: releasing over the target");
                        self.on_pointer_button(0x110, ButtonState::Released, 0);
                        self.test.dnd_stage = 6;
                    }
                    self.note_scene_change();
                }
                6 if reached(1300) => {
                    self.test.dnd_end_ready = true;
                    self.test.dnd_stage = 7;
                    self.note_scene_change();
                }
                _ => {}
            }
        }

        // Emulate high-rate mouse input between compositor repaints. The real
        // client must show intermediate sizes and settle on the final one.
        fn resize_burst(&mut self) {
            match self.frames {
                60 => {
                    if let Some(window) = self
                        .windows
                        .iter()
                        .filter_map(ManagedWindow::as_xdg)
                        .find(|w| w.mapped)
                    {
                        let corner =
                            window.visual_position() + window.visual_frame_size().to_point();
                        eprintln!(
                            "resize-start {} {} {} {}",
                            window.content_size.w,
                            window.content_size.h,
                            window.visual_frame_size().w,
                            window.visual_frame_size().h
                        );
                        self.on_pointer_motion((corner - Point::from((3, 3))).to_f64(), 0);
                    }
                }
                61 => self.on_pointer_button(0x110, ButtonState::Pressed, 0),
                62..=77 => {
                    let step = if self.frames <= 69 { 1.0 } else { -1.0 };
                    for _ in 0..8 {
                        self.on_pointer_motion(
                            self.pointer_location + Point::from((step, step)),
                            0,
                        );
                    }
                }
                78 => self.on_pointer_button(0x110, ButtonState::Released, 0),
                _ => {}
            }
            if (62..=150).contains(&self.frames)
                && let Some(w) = self
                    .windows
                    .iter()
                    .filter_map(ManagedWindow::as_xdg)
                    .find(|w| w.mapped)
            {
                eprintln!(
                    "resize-frame {} {} {} {} {} {}",
                    self.frames,
                    w.content_size.w,
                    w.content_size.h,
                    w.interactive_resize.is_some(),
                    w.visual_frame_size().w,
                    w.visual_frame_size().h
                );
            }
        }

        pub(crate) fn inject_test_input(&mut self) {
            if self.test.dnd.is_some() {
                self.step_test_dnd();
            }
            if !self.test.layout_actions.is_empty() {
                self.step_layout_actions();
            }
            if self.test.control_centre && self.frames == 40 {
                info!("injecting control-centre toggle");
                self.send_shell_event(ShellEvent::ToggleControlCentre);
            }
            if let Some(count) = self.test.toasts {
                let start = 30;
                let step = 5;
                let index = (self.frames.saturating_sub(start)) / step;
                if self.frames >= start
                    && (self.frames - start).is_multiple_of(step)
                    && index < count as u64
                {
                    let ordinal = index + 1;
                    info!(ordinal, "injecting toast {ordinal} of {count}");
                    self.send_shell_event(ShellEvent::Notification {
                        title: format!("Toast {ordinal}"),
                        body: format!(
                            "aurora-image: component {ordinal} staged and signed for the test image"
                        ),
                        app_id: String::new(),
                        icon: String::new(),
                        notification_id: String::new(),
                        actions: Vec::new(),
                    });
                }
            }
            if self.test.volume_key && self.frames == 60 {
                info!("injecting XF86AudioRaiseVolume");
                self.handle_key_event(
                    smithay::input::keyboard::Keycode::new(123),
                    KeyState::Pressed,
                );
            }
            if self.test.overview_drag {
                match self.frames {
                    50 => {
                        info!("opening the overview for a drag");
                        self.toggle_overview();
                    }
                    60 => {
                        let layout = self.overview_layout();
                        let first = layout.columns[0];
                        let grab = Point::from((
                            f64::from(first.rect.x + first.rect.width / 2),
                            f64::from(first.content_top + 60),
                        ));
                        info!(?grab, "grabbing the first overview thumbnail");
                        self.on_pointer_motion(grab, 0);
                        self.on_pointer_button(0x110, ButtonState::Pressed, 0);
                    }
                    64 => {
                        let layout = self.overview_layout();
                        let third = layout.columns[2];
                        let target = Point::from((
                            f64::from(third.rect.x + third.rect.width / 2),
                            f64::from(third.content_top + 60),
                        ));
                        info!(?target, "dragging it to the third column");
                        self.on_pointer_motion(target, 0);
                    }
                    68 => {
                        self.on_pointer_button(0x110, ButtonState::Released, 0);
                        info!("released the thumbnail");
                    }
                    _ => {}
                }
            }
            if let Some(pane) = self.test.smart_centre.clone() {
                if self.frames == 30 {
                    info!("injecting a notification for the drawer");
                    self.send_shell_event(ShellEvent::Notification {
                        title: "Build finished".to_string(),
                        body: "aurora-image: 29 components staged".to_string(),
                        app_id: String::new(),
                        icon: String::new(),
                        notification_id: String::new(),
                        actions: Vec::new(),
                    });
                }
                if self.frames == 40 {
                    info!(%pane, "injecting smart-centre open");
                    match pane.as_str() {
                        "notifications" => self.send_shell_event(ShellEvent::ToggleSmartCentre),
                        "quick" => self.send_shell_event(ShellEvent::ToggleControlCentre),
                        _ => self.send_shell_event(ShellEvent::ToggleSmartCentre),
                    }
                }
            }
            if let Some(script) = self.test.installer_keys.clone() {
                self.inject_installer_keys(&script);
            }
            if let Some(text) = self.test.grid_search.clone() {
                if self.frames == 20 {
                    info!("injecting app-grid toggle");
                    self.send_shell_event(ShellEvent::ToggleLauncher);
                }
                const START: u64 = 50;
                let keys: Vec<u32> = text.chars().filter_map(evdev_keycode).collect();
                let steps = (keys.len() * 2) as u64;
                if self.frames >= START && self.frames < START + steps {
                    let step = (self.frames - START) as usize;
                    let state = if step.is_multiple_of(2) {
                        KeyState::Pressed
                    } else {
                        KeyState::Released
                    };
                    let serial = self.next_serial();
                    let keyboard = self.keyboard.clone();
                    let _ = keyboard.input::<(), _>(
                        self,
                        keys[step / 2].into(),
                        state,
                        serial,
                        0,
                        |_, _, _| FilterResult::Forward,
                    );
                }
            }
            if self.test.lock && self.frames == 30 {
                info!("injecting session lock request");
                self.request_session_lock();
            }
            if let Some(index) = self
                .lock_mapped_frame
                .and_then(|frame| self.frames.checked_sub(frame + 30))
                && let Some(&(keycode, state)) = self.test.lock_keys.get(index as usize)
            {
                let serial = self.next_serial();
                let keyboard = self.keyboard.clone();
                let _ =
                    keyboard.input::<(), _>(self, keycode.into(), state, serial, 0, |_, _, _| {
                        FilterResult::Forward
                    });
            }
            if let (Some(password), Some(mapped)) =
                (self.test.lock_password.clone(), self.lock_mapped_frame)
            {
                let keys: Vec<u32> = password.chars().filter_map(evdev_keycode).collect();
                let start = mapped + 20;
                let steps = (keys.len() * 2 + if self.test.lock_type_only { 0 } else { 2 }) as u64;
                if self.frames >= start && self.frames < start + steps {
                    let step = (self.frames - start) as usize;
                    if step == 0 {
                        info!("injecting lock password");
                    }
                    let (keycode, state) = if step < keys.len() * 2 {
                        let index = step / 2;
                        let state = if step.is_multiple_of(2) {
                            KeyState::Pressed
                        } else {
                            KeyState::Released
                        };
                        (keys[index], state)
                    } else if step == keys.len() * 2 {
                        (36, KeyState::Pressed)
                    } else {
                        (36, KeyState::Released)
                    };
                    let serial = self.next_serial();
                    let keyboard = self.keyboard.clone();
                    let _ = keyboard.input::<(), _>(
                        self,
                        keycode.into(),
                        state,
                        serial,
                        0,
                        |_, _, _| FilterResult::Forward,
                    );
                    if step as u64 + 1 == steps {
                        info!("lock test input finished");
                    }
                }
            }

            if self.test.desktop_touch {
                let time = self.frames as u32 * 16;
                match self.frames {
                    90 => self.on_touch_down(1, Point::from((1372., 84.)), time),
                    98 => self.on_touch_motion(1, Point::from((1256., 84.)), time),
                    106 => self.on_touch_cancel(),
                    114 => self.on_touch_up(1, time),
                    _ => {}
                }
            }
            if self.test.touch_swipe {
                let slots = [(1, 900.0, 400.0), (2, 940.0, 430.0), (3, 980.0, 400.0)];
                match self.frames {
                    60 => {
                        for (slot, x, y) in slots {
                            self.on_touch_down(slot, Point::from((x, y)), 60 * 16);
                        }
                    }
                    61..=80 => {
                        let step = (self.frames - 61) as f64 * 20.0;
                        for (slot, x, y) in slots {
                            self.on_touch_motion(
                                slot,
                                Point::from((x - step, y)),
                                self.frames as u32 * 16,
                            );
                        }
                    }
                    82 => {
                        for (slot, _, _) in slots {
                            self.on_touch_up(slot, 82 * 16);
                        }
                    }
                    _ => {}
                }
            }

            if self.test.touchpad_gesture {
                let time = |frame: u64| frame as u32 * 16;
                match self.frames {
                    60 => self.on_pointer_motion(Point::from((500.0, 300.0)), time(60)),
                    70 => self.on_touchpad_pinch_begin(2, time(70)),
                    72 => {
                        self.on_touchpad_pinch_update(Point::from((4.0, 2.0)), 1.25, 3.0, time(72))
                    }
                    74 => self.on_touchpad_pinch_end(false, time(74)),
                    80 => self.on_touchpad_hold_begin(2, time(80)),
                    82 => self.on_touchpad_hold_end(false, time(82)),
                    90 => self.on_touchpad_swipe_begin(3, time(90)),
                    91..=100 => self.on_touchpad_swipe_update(0.0, -20.0, time(self.frames)),
                    102 => self.on_touchpad_swipe_end(false, time(102)),
                    110 => self.on_touchpad_swipe_begin(3, time(110)),
                    111..=120 => self.on_touchpad_swipe_update(0.0, 20.0, time(self.frames)),
                    122 => self.on_touchpad_swipe_end(false, time(122)),
                    130 => self.on_touchpad_swipe_begin(3, time(130)),
                    131..=150 => self.on_touchpad_swipe_update(-20.0, 0.0, time(self.frames)),
                    152 => self.on_touchpad_swipe_end(false, time(152)),
                    160 => self.switch_workspace(2),
                    162 => self.on_touchpad_swipe_begin(3, time(162)),
                    163..=180 => self.on_touchpad_swipe_update(20.0, 0.0, time(self.frames)),
                    182 => self.on_touchpad_swipe_end(false, time(182)),
                    // UF37: 4-finger pinch inward -> Launcher (never leaked to client).
                    205 => self.on_touchpad_pinch_begin(4, time(205)),
                    206..=214 => {
                        let s = 1.0 - (self.frames - 205) as f64 * 0.035;
                        self.on_touchpad_pinch_update(
                            Point::from((0.0, 0.0)),
                            s,
                            0.0,
                            time(self.frames),
                        );
                    }
                    215 => self.on_touchpad_pinch_end(false, time(215)),
                    // UF37: 3-finger right-edge inward swipe -> Smart Centre drawer.
                    220 => {
                        let out = &self.layout.outputs[self.workspace_input_output()];
                        let edge_x = f64::from(out.position.x + out.logical_size.w - 12);
                        self.on_pointer_motion(Point::from((edge_x, 300.0)), time(220));
                    }
                    222 => self.on_touchpad_swipe_begin(3, time(222)),
                    223..=230 => self.on_touchpad_swipe_update(-15.0, 0.0, time(self.frames)),
                    231 => self.on_touchpad_swipe_end(false, time(231)),
                    _ => {}
                }
            }

            if self.test.overview {
                if self.frames == 90 {
                    self.toggle_overview();
                } else if self.frames == 110 {
                    self.move_overview_selection(1);
                }
            }

            if self.test.maximize
                && !self.test.maximize_done
                && let Some(index) = self
                    .windows
                    .find_xdg(|window| !window.maximized && window.mapped)
            {
                self.test.maximize_done = true;
                info!("test hook: maximizing window");
                self.toggle_maximize(index);
            }

            if let Some(point) = self.test.place
                && !self.test.place_done
                && let Some(index) = self.windows.find_xdg(|window| window.mapped)
            {
                self.test.place_done = true;
                self.place_test_window(index, point.x.round() as i32, point.y.round() as i32);
                info!(
                    x = point.x.round() as i32,
                    y = point.y.round() as i32,
                    "test hook: placed window"
                );
            }

            if self.test.unfocus
                && !self.test.unfocus_done
                && self
                    .windows
                    .iter()
                    .filter_map(ManagedWindow::as_xdg)
                    .any(|window| window.mapped)
            {
                self.test.unfocus_done = true;
                self.active = None;
                self.note_scene_change();
                info!("test hook: cleared the active window");
            }

            if let Some(control) = self.test.hover
                && !self.test.hover_done
                && let Some(index) = self.windows.find_xdg(|window| {
                    window.mapped
                        && window.opacity.is_settled()
                        && window.slide.is_settled()
                        && window.motion.pos_x.is_settled()
                        && window.motion.pos_y.is_settled()
                })
            {
                let cell =
                    self.windows[index].xdg().titlebar_layout().controls[control.index()].cell;
                self.test.hover_done = true;
                let point = Point::from((cell.center_x() as f64, cell.center_y() as f64));
                self.on_pointer_motion(point, 0);
                self.pointer_visible = false;
                info!(
                    ?control,
                    x = point.x,
                    y = point.y,
                    "test hook: hovering control"
                );
            }

            if let Some(control) = self.test.click_control {
                match self.test.click_control_step {
                    0 => {
                        if let Some(index) = self.windows.find_xdg(|window| {
                            window.mapped
                                && window.slide.is_settled()
                                && window.motion.pos_x.is_settled()
                                && window.motion.pos_y.is_settled()
                        }) {
                            let cell = self.windows[index].xdg().titlebar_layout().controls
                                [control.index()]
                            .cell;
                            let point =
                                Point::from((cell.center_x() as f64, cell.center_y() as f64));
                            self.test.click_control_step = 1;
                            self.on_pointer_motion(point, 0);
                        }
                    }
                    1 => {
                        self.test.click_control_step = 2;
                        self.on_pointer_button(0x110, ButtonState::Pressed, 0);
                    }
                    _ => {
                        self.test.click_control_step = 0;
                        self.test.click_control = None;
                        self.on_pointer_button(0x110, ButtonState::Released, 0);
                    }
                }
            }

            if self.test.double_click
                && let Some(window) =
                    self.windows
                        .iter()
                        .filter_map(ManagedWindow::as_xdg)
                        .find(|window| {
                            window.mapped
                                && window.slide.is_settled()
                                && window.motion.pos_x.is_settled()
                                && window.motion.pos_y.is_settled()
                        })
            {
                let x = (window.position.x + window.content_size.w / 2) as f64;
                let y = window.position.y as f64 + (TITLEBAR_HEIGHT / 2) as f64;
                match self.test.double_click_step {
                    0 => {
                        self.on_pointer_motion(Point::from((x, y)), 0);
                        self.test.double_click_step = 1;
                    }
                    1 => {
                        self.on_pointer_button(0x110, ButtonState::Pressed, 0);
                        self.test.double_click_step = 2;
                    }
                    2 => {
                        self.on_pointer_button(0x110, ButtonState::Released, 0);
                        self.test.double_click_step = 3;
                    }
                    3 => {
                        self.on_pointer_button(0x110, ButtonState::Pressed, 0);
                        self.test.double_click_step = 4;
                    }
                    4 => {
                        self.on_pointer_button(0x110, ButtonState::Released, 0);
                        self.test.double_click_step = 5;
                    }
                    _ => {}
                }
            }

            if self.test.resize && std::env::var_os("AURORA_TEST_RESIZE_BURST").is_some() {
                self.resize_burst();
            } else if self.test.resize {
                match self.frames {
                    60 => {
                        if let Some(window) = self
                            .windows
                            .iter()
                            .filter_map(ManagedWindow::as_xdg)
                            .find(|window| window.mapped)
                        {
                            let corner =
                                window.visual_position() + window.visual_frame_size().to_point();
                            self.on_pointer_motion((corner - Point::from((3, 3))).to_f64(), 0);
                        }
                    }
                    61 => self.on_pointer_button(0x110, ButtonState::Pressed, 0),
                    64 => self
                        .on_pointer_motion(self.pointer_location - Point::from((500.0, 340.0)), 0),
                    70 => self
                        .on_pointer_motion(self.pointer_location + Point::from((700.0, 430.0)), 0),
                    71 => {
                        self.on_pointer_motion(self.pointer_location + Point::from((1.0, 0.0)), 0)
                    }
                    72 => self.on_pointer_button(0x110, ButtonState::Released, 0),
                    _ => {}
                }
            }

            if self.test.switcher {
                if self.frames == 54
                    && std::env::var_os("AURORA_TEST_SWITCHER_MINIMIZED").is_some()
                    && let Some(index) = self.windows.find_xdg(|window| {
                        window.mapped && Some(window.surface()) != self.active.as_ref()
                    })
                {
                    self.begin_minimize(index);
                }
                let key = match self.frames {
                    70 | 115 | 127 => Some((64, KeyState::Pressed)),
                    71 | 75 | 80 | 116 | 128 => Some((23, KeyState::Pressed)),
                    72 | 76 | 81 | 117 | 129 => Some((23, KeyState::Released)),
                    79 => Some((50, KeyState::Pressed)),
                    82 => Some((50, KeyState::Released)),
                    110 | 125 => Some((64, KeyState::Released)),
                    120 => Some((9, KeyState::Pressed)),
                    121 => Some((9, KeyState::Released)),
                    _ => None,
                };
                if let Some((code, state)) = key {
                    self.handle_key_event(smithay::input::keyboard::Keycode::new(code), state);
                }
            }

            if self.test.escape && matches!(self.frames, 80 | 81) {
                let state = if self.frames == 80 {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                };
                self.handle_key_event(9u32.into(), state);
            }

            if let Some(text) = self.test.search_text.clone() {
                let keycodes = text
                    .bytes()
                    .filter_map(|character| match character.to_ascii_lowercase() {
                        b'a' => Some(38u32),
                        b'b' => Some(56),
                        b'c' => Some(54),
                        b'd' => Some(40),
                        b'e' => Some(26),
                        b'f' => Some(41),
                        b'g' => Some(42),
                        b'h' => Some(43),
                        b'i' => Some(31),
                        b'j' => Some(44),
                        b'k' => Some(45),
                        b'l' => Some(46),
                        b'm' => Some(58),
                        b'n' => Some(57),
                        b'o' => Some(32),
                        b'p' => Some(33),
                        b'q' => Some(24),
                        b'r' => Some(27),
                        b's' => Some(39),
                        b't' => Some(28),
                        b'u' => Some(30),
                        b'v' => Some(55),
                        b'w' => Some(25),
                        b'x' => Some(53),
                        b'y' => Some(29),
                        b'z' => Some(52),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                let start = 70u64;
                let end = start + keycodes.len() as u64 * 2;
                let injection = if (start..end).contains(&self.frames) {
                    let step = (self.frames - start) as usize;
                    Some((keycodes[step / 2], step.is_multiple_of(2)))
                } else if !self.test.search_hold && self.frames == end {
                    Some((36, true))
                } else if !self.test.search_hold && self.frames == end + 1 {
                    Some((36, false))
                } else {
                    None
                };
                if let Some((keycode, pressed)) = injection {
                    let state = if pressed {
                        KeyState::Pressed
                    } else {
                        KeyState::Released
                    };
                    let serial = self.next_serial();
                    let keyboard = self.keyboard.clone();
                    let _ = keyboard.input::<(), _>(
                        self,
                        keycode.into(),
                        state,
                        serial,
                        0,
                        |_, _, _| FilterResult::Forward,
                    );
                }
            }

            if self.test.type_cmd {
                const COMMAND: [u32; 8] = [26, 54, 43, 32, 65, 43, 31, 36];
                let start = 100u64;
                let end = start + COMMAND.len() as u64 * 2;
                if (start..end).contains(&self.frames) {
                    let step = (self.frames - start) as usize;
                    let state = if step.is_multiple_of(2) {
                        KeyState::Pressed
                    } else {
                        KeyState::Released
                    };
                    if step == 0 {
                        info!("injecting terminal input");
                    }
                    let serial = self.next_serial();
                    let keyboard = self.keyboard.clone();
                    let _ = keyboard.input::<(), _>(
                        self,
                        COMMAND[step / 2].into(),
                        state,
                        serial,
                        0,
                        |_, _, _| FilterResult::Forward,
                    );
                }
            }

            if self.test.ime {
                if cfg!(debug_assertions) && std::env::var_os("AURORA_TEST_IME_TRIGGER").is_some() {
                    match self.frames {
                        75 => self.handle_key_event(37u32.into(), KeyState::Pressed),
                        76 => self.handle_key_event(65u32.into(), KeyState::Pressed),
                        77 => self.handle_key_event(65u32.into(), KeyState::Released),
                        78 => self.handle_key_event(37u32.into(), KeyState::Released),
                        _ => {}
                    }
                }
                const KEYS: [u32; 6] = [57, 31, 43, 38, 32, 65];
                let start = 100u64;
                let end = start + KEYS.len() as u64 * 2;
                if (start..end).contains(&self.frames) {
                    let step = (self.frames - start) as usize;
                    let state = if step.is_multiple_of(2) {
                        KeyState::Pressed
                    } else {
                        KeyState::Released
                    };
                    self.handle_key_event(KEYS[step / 2].into(), state);
                }
                if cfg!(debug_assertions)
                    && matches!(self.frames, 120 | 121 | 130 | 131)
                    && std::env::var_os("AURORA_TEST_IME_SWITCH").is_some()
                {
                    let key = if self.frames < 130 { 50u32 } else { 38u32 };
                    let state = if self.frames.is_multiple_of(2) {
                        KeyState::Pressed
                    } else {
                        KeyState::Released
                    };
                    self.handle_key_event(key.into(), state);
                }
            }

            if let Some(zone) = self.test.snap {
                let Some(window) = self.windows.iter().find_map(ManagedWindow::as_xdg) else {
                    return;
                };
                let start = Point::from((
                    (window.position.x + 100) as f64,
                    (window.position.y + 18) as f64,
                ));
                let edge = match zone {
                    crate::SnapZone::Left => (2.0, 300.0),
                    crate::SnapZone::Right => (self.output_size().w as f64 - 2.0, 300.0),
                    crate::SnapZone::Top => (self.output_size().w as f64 / 2.0, 2.0),
                    _ => return,
                };
                match self.frames {
                    50 => {
                        info!("injecting snap drag");
                        self.on_pointer_motion(start, 0);
                    }
                    51 => self.on_pointer_button(0x110, ButtonState::Pressed, 0),
                    58 => self.on_pointer_motion(Point::from(edge), 0),
                    60 => self.on_pointer_button(0x110, ButtonState::Released, 0),
                    _ => {}
                }
                return;
            }

            let Some(elapsed) = self.frames.checked_sub(self.test.click_frame) else {
                return;
            };
            let Some(&(point, action)) = self.test.click.get((elapsed / 30) as usize) else {
                return;
            };
            match (elapsed % 30, action) {
                (0, _) => {
                    info!(?point, "injecting test pointer move");
                    self.on_pointer_motion(point, 0);
                }
                (1, TestPointerAction::Click(button)) => {
                    self.on_pointer_button(button, ButtonState::Pressed, 0);
                }
                (2, TestPointerAction::Click(button)) => {
                    self.on_pointer_button(button, ButtonState::Released, 0);
                }
                (1, TestPointerAction::Scroll(direction)) => self.on_pointer_axis(
                    AxisFrame::new(self.now_ms())
                        .source(AxisSource::Wheel)
                        .value(Axis::Vertical, 120.0 * f64::from(direction))
                        .v120(Axis::Vertical, 8 * 120 * direction),
                ),
                _ => {}
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn parses_layout_dump_and_scene_json_targets() {
            let log = "\
layout name=toast.card x=6 y=6 w=336 h=61
layout name=toast.close x=313 y=17 w=18 h=18
layout name=toast.close x=313 y=19 w=18 h=18
";
            assert_eq!(
                find_layout_rect_in_text(log, "toast.close"),
                Some(LayoutRect {
                    x: 313,
                    y: 19,
                    width: 18,
                    height: 18,
                })
            );
            let json = r#"[{"id":1,"bounds":{"left":41,"top":288,"right":349,"bottom":292},"visible":{"left":41,"top":288,"right":349,"bottom":292},"interactive":true,"semantics":{"role":"slider","label":"quick.slider.volume","disabled":false}}]"#;
            assert_eq!(
                find_layout_rect_in_text(json, "quick.slider.volume"),
                Some(LayoutRect {
                    x: 41,
                    y: 288,
                    width: 308,
                    height: 4,
                })
            );
        }

        #[test]
        fn parses_generic_layout_actions() {
            assert_eq!(
                parse_layout_action("60:hover:toast.card").unwrap(),
                LayoutAction {
                    frame: 60,
                    target: "toast.card".into(),
                    kind: LayoutActionKind::Hover,
                }
            );
            assert_eq!(
                parse_layout_action("60:click:toast.close").unwrap(),
                LayoutAction {
                    frame: 60,
                    target: "toast.close".into(),
                    kind: LayoutActionKind::Click,
                }
            );
            assert_eq!(
                parse_layout_action("70:drag:quick.slider.volume:0.52->0.93").unwrap(),
                LayoutAction {
                    frame: 70,
                    target: "quick.slider.volume".into(),
                    kind: LayoutActionKind::Drag {
                        start: 0.52,
                        end: 0.93,
                    },
                }
            );
        }
    }
}

#[cfg(not(feature = "test-hooks"))]
mod disabled {
    use std::time::Instant;

    use crate::{App, Args};

    pub(crate) fn init_app_scope(_args: &Args) {}

    pub(crate) fn forced_app_scope() -> Option<String> {
        None
    }

    pub(crate) fn initial_last_input(_args: &Args) -> Instant {
        Instant::now()
    }

    pub(crate) fn mica_checker(_state: &App) -> bool {
        false
    }

    pub(crate) fn dnd_screenshot_pending(_args: &Args) -> bool {
        false
    }

    pub(crate) fn dnd_screenshot_due(_args: &Args, _state: &App) -> bool {
        false
    }

    impl App {
        pub(crate) fn inject_test_input(&mut self) {}
    }
}

#[cfg(feature = "test-hooks")]
pub(crate) use enabled::*;

#[cfg(not(feature = "test-hooks"))]
pub(crate) use disabled::*;
