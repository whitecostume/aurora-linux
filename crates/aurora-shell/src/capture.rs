//! Native screenshot and screen-recording overlay toolbar (UF46).
//!
//! Reference design: `Aurora_Design/aurora-studio/screenshot-v1.html` and
//! `docs/screenshot-v1.md` (`.capture-bar`, `.cb-seg`, `.cb-btn`, `.cb-opt`,
//! `.cb-primary`, `.cb-close`, `.capture-scrim`, `.capture-selection`,
//! `.capture-dim-badge`, `.capture-win-tag`, `.capture-countdown`, `.rec-pill`).
//!
//! Built with `aurora_ui::flex` (`taffy`) + native `aurora_scene::Node` and
//! rendered at physical output scale via `surface_scale`. Captures use the
//! trusted `zwlr_screencopy_manager_v1` protocol directly for screenshots and
//! sibling `aurora-screencast --record` for MP4/WebM screen recordings.

use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use aurora_common::ipc::NotificationAction;
use aurora_scene::{CursorHint, Image as SceneImage, Label as SceneLabel, Semantics, TextAlign};
use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};
use smithay_client_toolkit::{
    delegate_shm,
    reexports::{
        calloop::channel,
        client::{
            Connection, Dispatch, QueueHandle,
            globals::{GlobalListContents, registry_queue_init},
            protocol::{wl_output, wl_registry},
        },
    },
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{Event as FrameEvent, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::{Event as ManagerEvent, ZwlrScreencopyManagerV1},
};

use super::*;

// Selectors from screenshot-v1.html / docs/screenshot-v1.md.
const BAR_H: f32 = 56.0;
const BAR_BOTTOM: f32 = 36.0;
const BAR_RADIUS: f32 = 16.0;
const SEG_H: f32 = 40.0;
const SEG_RADIUS: f32 = 11.0;
const BTN_H: f32 = 34.0;
const BTN_RADIUS: f32 = 8.0;
const OPT_RADIUS: f32 = 9.0;
const PRIMARY_H: f32 = 36.0;
const PRIMARY_RADIUS: f32 = 10.0;
const CLOSE_SIZE: f32 = 34.0;
const HANDLE_SIZE: f32 = 8.0;
const HANDLE_HIT: f64 = 14.0;
const MIN_SEL: f64 = 24.0;
const COUNTDOWN_SIZE: f32 = 108.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CaptureMode {
    Screenshot,
    Record,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CaptureTarget {
    Region,
    Window,
    Fullscreen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CaptureDelay {
    Off,
    Three,
    Five,
}

impl CaptureDelay {
    fn seconds(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Three => 3,
            Self::Five => 5,
        }
    }

    fn cycle(self) -> Self {
        match self {
            Self::Off => Self::Three,
            Self::Three => Self::Five,
            Self::Five => Self::Off,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handle {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Copy, Debug)]
enum DragMode {
    New { start_x: f64, start_y: f64 },
    Move { offset_x: f64, offset_y: f64 },
    Resize { handle: Handle },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureAction {
    ModeScreenshot,
    ModeRecord,
    TargetRegion,
    TargetWindow,
    TargetFullscreen,
    CycleDelay,
    ToggleCursor,
    Execute,
    Close,
}

pub(super) enum CaptureEvent {
    ShotDone {
        path: PathBuf,
        png: Vec<u8>,
        width: u32,
        height: u32,
        thumbnail: Option<SceneImage>,
    },
    RecordDone {
        path: PathBuf,
    },
    Failed(String),
}

pub(super) struct ActiveRecording {
    pub(super) pid: u32,
    pub(super) child: Option<Child>,
    pub(super) path: PathBuf,
    pub(super) started: Instant,
    pub(super) stopping: bool,
}

impl ActiveRecording {
    pub(super) fn elapsed_text(&self) -> String {
        format_elapsed(self.started.elapsed().as_secs())
    }
}

pub(super) fn format_elapsed(secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    format!("{mins:02}:{rem:02}")
}

pub(super) struct CaptureOverlay {
    pub(super) output_index: u32,
    pub(super) output_name: Option<String>,
    pub(super) surface: LayerSurface,
    pub(super) pool: SlotPool,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) configured: bool,
    pub(super) mode: CaptureMode,
    pub(super) target: CaptureTarget,
    pub(super) delay: CaptureDelay,
    pub(super) include_cursor: bool,
    pub(super) selection: Region,
    pub(super) hovered_window: Option<(u64, Region, String)>,
    drag: Option<DragMode>,
    bar_rect: Region,
    buttons: Vec<(Region, CaptureAction)>,
    hover: Option<CaptureAction>,
    pub(super) countdown: Option<(Instant, u8)>,
    pub(super) dirty: bool,
}

fn default_selection(w: i32, h: i32) -> Region {
    let sw = ((w as f64) * 0.48)
        .round()
        .clamp(160.0, (w - 80).max(160) as f64);
    let sh = ((h as f64) * 0.46)
        .round()
        .clamp(120.0, (h - 140).max(120) as f64);
    let sx = ((w as f64 - sw) * 0.5).round().max(0.0);
    let sy = ((h as f64 - sh - 40.0) * 0.5).round().max(0.0);
    Region::new(sx as i32, sy as i32, sw as i32, sh as i32)
}

fn clamp_region(r: Region, max_w: f64, max_h: f64) -> Region {
    let w = r.width.clamp(MIN_SEL.min(max_w), max_w.max(1.0));
    let h = r.height.clamp(MIN_SEL.min(max_h), max_h.max(1.0));
    let x = r.x.clamp(0.0, (max_w - w).max(0.0));
    let y = r.y.clamp(0.0, (max_h - h).max(0.0));
    Region::new(
        x.round() as i32,
        y.round() as i32,
        w.round() as i32,
        h.round() as i32,
    )
}

fn hit_handle(sel: Region, x: f64, y: f64) -> Option<Handle> {
    let corners = [
        (Handle::TopLeft, sel.x, sel.y),
        (Handle::TopRight, sel.x + sel.width, sel.y),
        (Handle::BottomLeft, sel.x, sel.y + sel.height),
        (Handle::BottomRight, sel.x + sel.width, sel.y + sel.height),
    ];
    corners
        .into_iter()
        .find(|&(_, cx, cy)| (x - cx).abs() <= HANDLE_HIT && (y - cy).abs() <= HANDLE_HIT)
        .map(|(h, _, _)| h)
}

fn resize_with_handle(
    sel: Region,
    handle: Handle,
    x: f64,
    y: f64,
    max_w: f64,
    max_h: f64,
) -> Region {
    let mut left = sel.x;
    let mut top = sel.y;
    let mut right = sel.x + sel.width;
    let mut bottom = sel.y + sel.height;
    let x = x.clamp(0.0, max_w);
    let y = y.clamp(0.0, max_h);
    match handle {
        Handle::TopLeft => {
            left = x.min(right - MIN_SEL);
            top = y.min(bottom - MIN_SEL);
        }
        Handle::TopRight => {
            right = x.max(left + MIN_SEL);
            top = y.min(bottom - MIN_SEL);
        }
        Handle::BottomLeft => {
            left = x.min(right - MIN_SEL);
            bottom = y.max(top + MIN_SEL);
        }
        Handle::BottomRight => {
            right = x.max(left + MIN_SEL);
            bottom = y.max(top + MIN_SEL);
        }
    }
    clamp_region(
        Region::new(
            left.round() as i32,
            top.round() as i32,
            (right - left).round() as i32,
            (bottom - top).round() as i32,
        ),
        max_w,
        max_h,
    )
}

/// Resolve `$XDG_PICTURES_DIR/Screenshots` (falling back to `$HOME/Pictures/Screenshots`).
pub(super) fn screenshots_dir() -> PathBuf {
    if let Some(pic) = env::var_os("XDG_PICTURES_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(pic).join("Screenshots");
    }
    if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
        let user_dirs = PathBuf::from(&home).join(".config/user-dirs.dirs");
        if let Ok(text) = fs::read_to_string(user_dirs) {
            for line in text.lines() {
                if let Some(rest) = line.trim().strip_prefix("XDG_PICTURES_DIR=") {
                    let val = rest.trim().trim_matches('"');
                    let expanded = val.replace("$HOME", &PathBuf::from(&home).to_string_lossy());
                    if !expanded.is_empty() {
                        return PathBuf::from(expanded).join("Screenshots");
                    }
                }
            }
        }
        return PathBuf::from(home).join("Pictures").join("Screenshots");
    }
    PathBuf::from("/tmp/Aurora-Screenshots")
}

fn capture_file_path(ext: &str) -> PathBuf {
    let dir = screenshots_dir();
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let mut candidate = dir.join(format!("Aurora-{stamp}.{ext}"));
    let mut n = 1u32;
    while candidate.exists() {
        candidate = dir.join(format!("Aurora-{stamp}-{n}.{ext}"));
        n += 1;
    }
    candidate
}

fn sibling_binary(name: &str) -> PathBuf {
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(name);
        if sibling.is_file() {
            return sibling;
        }
    }
    PathBuf::from(name)
}

impl Shell {
    /// Open or toggle the capture overlay toolbar (`PrintScreen` / `Super+Shift+S`).
    /// If a screen recording is currently active, stops and finalizes it instead.
    pub(super) fn toggle_capture(&mut self, output_idx: u32, qh: &QueueHandle<Self>) -> Result<()> {
        if self.recording.is_some() {
            self.stop_recording();
            return Ok(());
        }
        if self.capture.is_some() {
            self.close_capture();
            return Ok(());
        }
        self.close_launcher();
        self.close_drawer();
        self.close_calendar();
        self.close_clipboard();
        self.close_app_menu();
        self.close_dock_windows();
        self.close_workspace_popup();

        let (output, output_name, size) = self
            .ribbons
            .get(output_idx as usize)
            .or_else(|| self.ribbons.first())
            .map(|r| {
                let info = self.output_state.info(&r.output);
                let name = info.as_ref().and_then(|i| i.name.clone());
                let sz = info
                    .and_then(|i| i.logical_size)
                    .map(|(w, h)| (w.max(1) as u32, h.max(1) as u32))
                    .unwrap_or(self.screen_size);
                (r.output.clone(), name, sz)
            })
            .or_else(|| {
                self.output_state.outputs().next().map(|o| {
                    let info = self.output_state.info(&o);
                    let name = info.as_ref().and_then(|i| i.name.clone());
                    let sz = info
                        .and_then(|i| i.logical_size)
                        .map(|(w, h)| (w.max(1) as u32, h.max(1) as u32))
                        .unwrap_or(self.screen_size);
                    (o, name, sz)
                })
            })
            .context("no output available for capture overlay")?;

        let surface = self.create_layer_surface(
            qh,
            Layer::Overlay,
            Some("aurora-capture-overlay"),
            Some(&output),
        );
        surface.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::BOTTOM | Anchor::RIGHT);
        surface.set_size(0, 0);
        surface.set_exclusive_zone(-1);
        surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        surface.commit();

        let pool = SlotPool::new((size.0 * size.1 * 4).max(4096) as usize, &self.shm)
            .context("creating capture overlay shm pool")?;
        let sel = default_selection(size.0 as i32, size.1 as i32);
        let mut overlay = CaptureOverlay {
            output_index: output_idx,
            output_name,
            surface,
            pool,
            width: size.0,
            height: size.1,
            configured: false,
            mode: CaptureMode::Screenshot,
            target: CaptureTarget::Region,
            delay: CaptureDelay::Off,
            include_cursor: true,
            selection: sel,
            hovered_window: None,
            drag: None,
            bar_rect: Region::new(0, 0, 0, 0),
            buttons: Vec::new(),
            hover: None,
            countdown: None,
            dirty: true,
        };
        overlay.hovered_window = self.window_at_capture_point(
            output_idx,
            f64::from(size.0) * 0.5,
            f64::from(size.1) * 0.5,
        );
        self.capture = Some(overlay);
        self.dirty = true;
        eprintln!("capture overlay opened on output {output_idx}");
        Ok(())
    }

    pub(super) fn close_capture(&mut self) {
        if self.capture.take().is_some() {
            self.dirty = true;
            eprintln!("capture overlay closed");
        }
    }

    pub(super) fn capture_countdown_timeout(&self) -> Option<Duration> {
        let overlay = self.capture.as_ref()?;
        let (deadline, _) = overlay.countdown?;
        Some(
            deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(120)),
        )
    }

    pub(super) fn tick_capture(&mut self) {
        let ready = if let Some(overlay) = self.capture.as_mut() {
            if let Some((deadline, last_shown)) = overlay.countdown {
                let now = Instant::now();
                if now >= deadline {
                    overlay.countdown = None;
                    true
                } else {
                    let rem = deadline.saturating_duration_since(now).as_secs_f32().ceil() as u8;
                    if rem != last_shown {
                        overlay.countdown = Some((deadline, rem.max(1)));
                        overlay.dirty = true;
                        self.dirty = true;
                    }
                    false
                }
            } else {
                false
            }
        } else {
            false
        };
        if ready {
            self.execute_capture_now();
        }
    }

    fn window_at_capture_point(
        &self,
        output_index: u32,
        x: f64,
        y: f64,
    ) -> Option<(u64, Region, String)> {
        let workspace = self.workspace_on(output_index);
        // Prefer MRU (topmost) visible window containing `(x, y)`, falling back
        // to the active or first visible window on that output/workspace.
        let mut candidates: Vec<&WindowInfo> = self
            .windows
            .iter()
            .filter(|w| {
                w.output == output_index
                    && w.workspace == workspace
                    && !w.minimized
                    && w.width > 0
                    && w.height > 0
            })
            .collect();
        candidates.sort_by_key(|w| w.mru_rank.unwrap_or(usize::MAX));
        let chosen = candidates
            .iter()
            .copied()
            .find(|w| {
                let r = Region::new(w.x, w.y, w.width, w.height);
                r.contains(x, y)
            })
            .or_else(|| candidates.first().copied())?;
        let title = if chosen.title.is_empty() {
            chrome::app_display_name(&chosen.app_id)
        } else {
            chosen.title.clone()
        };
        Some((
            chosen.id,
            Region::new(chosen.x, chosen.y, chosen.width, chosen.height),
            title,
        ))
    }

    pub(super) fn handle_capture_key(&mut self, event: KeyEvent) {
        let Some(overlay) = self.capture.as_mut() else {
            return;
        };
        match event.keysym {
            Keysym::Escape => {
                if overlay.countdown.is_some() {
                    overlay.countdown = None;
                    overlay.dirty = true;
                    self.dirty = true;
                } else {
                    self.close_capture();
                }
            }
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                self.trigger_capture();
            }
            Keysym::_1 => {
                overlay.target = CaptureTarget::Region;
                overlay.dirty = true;
                self.dirty = true;
            }
            Keysym::_2 => {
                overlay.target = CaptureTarget::Window;
                let out_idx = overlay.output_index;
                let (cx, cy) = (
                    f64::from(overlay.width) * 0.5,
                    f64::from(overlay.height) * 0.5,
                );
                let win = self.window_at_capture_point(out_idx, cx, cy);
                if let Some(ov) = self.capture.as_mut() {
                    ov.hovered_window = win;
                    ov.dirty = true;
                }
                self.dirty = true;
            }
            Keysym::_3 => {
                overlay.target = CaptureTarget::Fullscreen;
                overlay.dirty = true;
                self.dirty = true;
            }
            Keysym::r | Keysym::R => {
                overlay.mode = match overlay.mode {
                    CaptureMode::Screenshot => CaptureMode::Record,
                    CaptureMode::Record => CaptureMode::Screenshot,
                };
                overlay.dirty = true;
                self.dirty = true;
            }
            Keysym::d | Keysym::D => {
                overlay.delay = overlay.delay.cycle();
                overlay.dirty = true;
                self.dirty = true;
            }
            Keysym::c | Keysym::C => {
                overlay.include_cursor = !overlay.include_cursor;
                overlay.dirty = true;
                self.dirty = true;
            }
            _ => {}
        }
    }

    pub(super) fn handle_capture_pointer(&mut self, kind: PointerEventKind, x: f64, y: f64) {
        let Some((w, h, target, countdown_active)) = self.capture.as_ref().map(|ov| {
            (
                f64::from(ov.width.max(1)),
                f64::from(ov.height.max(1)),
                ov.target,
                ov.countdown.is_some(),
            )
        }) else {
            return;
        };
        if countdown_active {
            return;
        }
        match kind {
            PointerEventKind::Motion { .. } => {
                let drag = self.capture.as_ref().and_then(|ov| ov.drag);
                if let Some(drag) = drag {
                    if let Some(ov) = self.capture.as_mut() {
                        match drag {
                            DragMode::New { start_x, start_y } => {
                                let left = start_x.min(x).clamp(0.0, w);
                                let top = start_y.min(y).clamp(0.0, h);
                                let right = start_x.max(x).clamp(0.0, w);
                                let bottom = start_y.max(y).clamp(0.0, h);
                                ov.selection = clamp_region(
                                    Region::new(
                                        left.round() as i32,
                                        top.round() as i32,
                                        (right - left).round() as i32,
                                        (bottom - top).round() as i32,
                                    ),
                                    w,
                                    h,
                                );
                            }
                            DragMode::Move { offset_x, offset_y } => {
                                let nx =
                                    (x - offset_x).clamp(0.0, (w - ov.selection.width).max(0.0));
                                let ny =
                                    (y - offset_y).clamp(0.0, (h - ov.selection.height).max(0.0));
                                ov.selection.x = nx.round();
                                ov.selection.y = ny.round();
                            }
                            DragMode::Resize { handle } => {
                                ov.selection = resize_with_handle(ov.selection, handle, x, y, w, h);
                            }
                        }
                        ov.dirty = true;
                        self.dirty = true;
                    }
                    return;
                }
                let out_idx = self.capture.as_ref().map_or(0, |ov| ov.output_index);
                let win = if target == CaptureTarget::Window {
                    self.window_at_capture_point(out_idx, x, y)
                } else {
                    None
                };
                if let Some(ov) = self.capture.as_mut() {
                    let hovered = ov
                        .buttons
                        .iter()
                        .find(|(r, _)| r.contains(x, y))
                        .map(|(_, a)| *a);
                    if ov.hover != hovered {
                        ov.hover = hovered;
                        ov.dirty = true;
                        self.dirty = true;
                    }
                    if target == CaptureTarget::Window && ov.hovered_window != win {
                        ov.hovered_window = win;
                        ov.dirty = true;
                        self.dirty = true;
                    }
                }
            }
            PointerEventKind::Press { button: 0x110, .. } => {
                let clicked_action = self.capture.as_ref().and_then(|ov| {
                    ov.buttons
                        .iter()
                        .find(|(r, _)| r.contains(x, y))
                        .map(|(_, a)| *a)
                });
                if let Some(action) = clicked_action {
                    self.activate_capture_action(action);
                    return;
                }
                if self
                    .capture
                    .as_ref()
                    .is_some_and(|ov| ov.bar_rect.contains(x, y))
                {
                    return;
                }
                match target {
                    CaptureTarget::Region => {
                        if let Some(ov) = self.capture.as_mut() {
                            if let Some(handle) = hit_handle(ov.selection, x, y) {
                                ov.drag = Some(DragMode::Resize { handle });
                            } else if ov.selection.contains(x, y) {
                                ov.drag = Some(DragMode::Move {
                                    offset_x: x - ov.selection.x,
                                    offset_y: y - ov.selection.y,
                                });
                            } else {
                                ov.drag = Some(DragMode::New {
                                    start_x: x,
                                    start_y: y,
                                });
                            }
                        }
                    }
                    CaptureTarget::Window | CaptureTarget::Fullscreen => {
                        self.trigger_capture();
                    }
                }
            }
            PointerEventKind::Release { button: 0x110, .. } => {
                if let Some(ov) = self.capture.as_mut() {
                    ov.drag = None;
                }
            }
            _ => {}
        }
    }

    fn activate_capture_action(&mut self, action: CaptureAction) {
        let Some(ov) = self.capture.as_mut() else {
            return;
        };
        match action {
            CaptureAction::ModeScreenshot => {
                ov.mode = CaptureMode::Screenshot;
                ov.dirty = true;
                self.dirty = true;
            }
            CaptureAction::ModeRecord => {
                ov.mode = CaptureMode::Record;
                ov.dirty = true;
                self.dirty = true;
            }
            CaptureAction::TargetRegion => {
                ov.target = CaptureTarget::Region;
                ov.dirty = true;
                self.dirty = true;
            }
            CaptureAction::TargetWindow => {
                ov.target = CaptureTarget::Window;
                let out_idx = ov.output_index;
                let (cx, cy) = (f64::from(ov.width) * 0.5, f64::from(ov.height) * 0.5);
                let win = self.window_at_capture_point(out_idx, cx, cy);
                if let Some(ov) = self.capture.as_mut() {
                    ov.hovered_window = win;
                    ov.dirty = true;
                }
                self.dirty = true;
            }
            CaptureAction::TargetFullscreen => {
                ov.target = CaptureTarget::Fullscreen;
                ov.dirty = true;
                self.dirty = true;
            }
            CaptureAction::CycleDelay => {
                ov.delay = ov.delay.cycle();
                ov.dirty = true;
                self.dirty = true;
            }
            CaptureAction::ToggleCursor => {
                ov.include_cursor = !ov.include_cursor;
                ov.dirty = true;
                self.dirty = true;
            }
            CaptureAction::Execute => {
                self.trigger_capture();
            }
            CaptureAction::Close => {
                self.close_capture();
            }
        }
    }

    fn trigger_capture(&mut self) {
        let delay_secs = self.capture.as_ref().map_or(0, |ov| ov.delay.seconds());
        if delay_secs > 0 {
            if let Some(ov) = self.capture.as_mut() {
                ov.countdown = Some((
                    Instant::now() + Duration::from_secs(u64::from(delay_secs)),
                    delay_secs,
                ));
                ov.dirty = true;
            }
            self.dirty = true;
            return;
        }
        self.execute_capture_now();
    }

    fn execute_capture_now(&mut self) {
        let Some(ov) = self.capture.take() else {
            return;
        };
        // Drop the overlay layer surface immediately so it is gone from the
        // compositor before screencopy grabs pixels.
        let mode = ov.mode;
        let target = ov.target;
        let include_cursor = ov.include_cursor;
        let output_name = ov.output_name.clone();
        let region = match target {
            CaptureTarget::Fullscreen => None,
            CaptureTarget::Window => ov
                .hovered_window
                .as_ref()
                .map(|(_, r, _)| (r.x as i32, r.y as i32, r.width as i32, r.height as i32)),
            CaptureTarget::Region => Some((
                ov.selection.x as i32,
                ov.selection.y as i32,
                ov.selection.width as i32,
                ov.selection.height as i32,
            )),
        };
        drop(ov);
        let _ = self.wayland.flush();
        self.dirty = true;

        match mode {
            CaptureMode::Screenshot => {
                let tx = self.capture_tx.clone();
                thread::Builder::new()
                    .name("aurora-screenshot".to_string())
                    .spawn(move || {
                        // Allow one compositor frame for overlay teardown.
                        thread::sleep(Duration::from_millis(45));
                        match run_screenshot(output_name.as_deref(), region, include_cursor) {
                            Ok(event) => {
                                let _ = tx.send(event);
                            }
                            Err(err) => {
                                let _ = tx.send(CaptureEvent::Failed(format!("{err:#}")));
                            }
                        }
                    })
                    .ok();
            }
            CaptureMode::Record => {
                self.start_recording(output_name.as_deref(), region, include_cursor);
            }
        }
    }

    fn start_recording(
        &mut self,
        output_name: Option<&str>,
        region: Option<(i32, i32, i32, i32)>,
        include_cursor: bool,
    ) {
        let path = capture_file_path("mp4");
        let bin = sibling_binary("aurora-screencast");
        let mut cmd = Command::new(&bin);
        cmd.arg("--record").arg(&path).args(["--fps", "30"]);
        if include_cursor {
            cmd.arg("--overlay-cursor");
        }
        if let Some(name) = output_name {
            cmd.arg("--output").arg(name);
        }
        if let Some((x, y, w, h)) = region {
            cmd.arg("--region").arg(format!("{x},{y},{w},{h}"));
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        match cmd.spawn() {
            Ok(child) => {
                let pid = child.id();
                self.recording = Some(ActiveRecording {
                    pid,
                    child: Some(child),
                    path: path.clone(),
                    started: Instant::now(),
                    stopping: false,
                });
                self.dirty = true;
                eprintln!("screen recording started pid={pid} path={}", path.display());
            }
            Err(err) => {
                let _ = self.capture_tx.send(CaptureEvent::Failed(format!(
                    "failed to start recorder: {err}"
                )));
            }
        }
    }

    pub(super) fn stop_recording(&mut self) {
        let Some(mut rec) = self.recording.take() else {
            return;
        };
        if rec.stopping {
            return;
        }
        rec.stopping = true;
        let pid = rec.pid;
        let path = rec.path.clone();
        let child = rec.child.take();
        let tx = self.capture_tx.clone();
        self.dirty = true;
        eprintln!("stopping screen recording pid={pid}");
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGINT);
        }
        thread::Builder::new()
            .name("aurora-recording-stop".to_string())
            .spawn(move || {
                if let Some(mut child) = child {
                    let deadline = Instant::now() + Duration::from_secs(6);
                    loop {
                        match child.try_wait() {
                            Ok(Some(status)) => {
                                if status.success() && path.is_file() {
                                    let _ = tx.send(CaptureEvent::RecordDone { path });
                                } else {
                                    let _ = tx.send(CaptureEvent::Failed(format!(
                                        "recorder exited with {status}"
                                    )));
                                }
                                return;
                            }
                            Ok(None) if Instant::now() < deadline => {
                                thread::sleep(Duration::from_millis(40));
                            }
                            _ => {
                                let _ = child.kill();
                                let _ = child.wait();
                                if path.is_file() {
                                    let _ = tx.send(CaptureEvent::RecordDone { path });
                                } else {
                                    let _ = tx.send(CaptureEvent::Failed(
                                        "recording did not finalize in time".to_string(),
                                    ));
                                }
                                return;
                            }
                        }
                    }
                }
            })
            .ok();
    }

    pub(super) fn handle_capture_event(&mut self, event: CaptureEvent, qh: &QueueHandle<Self>) {
        match event {
            CaptureEvent::ShotDone {
                path,
                png,
                width,
                height,
                thumbnail,
            } => {
                // Copy PNG image directly into Wayland clipboard.
                if let Some(restore) = &self.clip_restore {
                    let _ = restore.send(clipboard_watch::Command::Restore(Arc::new(
                        aurora_clipboard::Content::Png(png),
                    )));
                }
                self.play_sound(aurora_common::ipc::SoundEvent::Screenshot, None);
                let path_str = path.to_string_lossy().into_owned();
                let body = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path_str.clone());
                let actions = vec![
                    NotificationAction {
                        id: format!("aurora-open:{path_str}"),
                        label: l10n::t(l10n::Key::CaptureToastOpen),
                    },
                    NotificationAction {
                        id: format!("aurora-folder:{path_str}"),
                        label: l10n::t(l10n::Key::CaptureToastFolder),
                    },
                ];
                self.show_capture_notification(
                    l10n::t(l10n::Key::CaptureToastShotTitle),
                    body,
                    thumbnail,
                    actions,
                    qh,
                );
                eprintln!("screenshot saved path={path_str} size={width}x{height}");
            }
            CaptureEvent::RecordDone { path } => {
                self.play_sound(aurora_common::ipc::SoundEvent::Notification, None);
                let path_str = path.to_string_lossy().into_owned();
                let body = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path_str.clone());
                let actions = vec![
                    NotificationAction {
                        id: format!("aurora-open:{path_str}"),
                        label: l10n::t(l10n::Key::CaptureToastOpen),
                    },
                    NotificationAction {
                        id: format!("aurora-folder:{path_str}"),
                        label: l10n::t(l10n::Key::CaptureToastFolder),
                    },
                ];
                self.show_capture_notification(
                    l10n::t(l10n::Key::CaptureToastRecTitle),
                    body,
                    None,
                    actions,
                    qh,
                );
                eprintln!("recording saved path={path_str}");
            }
            CaptureEvent::Failed(reason) => {
                eprintln!("capture failed: {reason}");
                self.play_sound(aurora_common::ipc::SoundEvent::Error, None);
                self.show_notification(l10n::t(l10n::Key::CaptureToastErrorTitle), reason, qh);
            }
        }
    }

    /// Draw the capture overlay scrim, selection/window cutout, countdown pill,
    /// and bottom-centered frosted glass floating toolbar via `taffy` + Skia.
    pub(super) fn draw_capture(&mut self) -> Result<()> {
        let Some(configured) = self.capture.as_ref().map(|ov| ov.configured && ov.dirty) else {
            return Ok(());
        };
        if !configured {
            return Ok(());
        }
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let dark = self.settings.dark;
        let opaque = self.settings.opaque_panels();
        let ov = self.capture.as_ref().unwrap();
        let w = ov.width.max(1) as i32;
        let h = ov.height.max(1) as i32;
        let mode = ov.mode;
        let target = ov.target;
        let delay = ov.delay;
        let include_cursor = ov.include_cursor;
        let hover = ov.hover;
        let countdown = ov.countdown.map(|(_, s)| s);

        let active_rect = match target {
            CaptureTarget::Fullscreen => Region::new(0, 0, w, h),
            CaptureTarget::Window => ov
                .hovered_window
                .as_ref()
                .map(|(_, r, _)| clamp_region(*r, f64::from(w), f64::from(h)))
                .unwrap_or_else(|| Region::new(0, 0, w, h)),
            CaptureTarget::Region => clamp_region(ov.selection, f64::from(w), f64::from(h)),
        };
        let win_label = if target == CaptureTarget::Window {
            ov.hovered_window
                .as_ref()
                .map(|(_, _, t)| l10n::capture_window_tag(t.as_str()))
        } else {
            None
        };

        let scrim = if dark {
            [3, 6, 8, 132]
        } else {
            [11, 20, 18, 96]
        };
        let glass = if opaque {
            if dark {
                [12, 18, 22, 245]
            } else {
                [255, 255, 255, 247]
            }
        } else if dark {
            [14, 21, 24, 212]
        } else {
            [255, 255, 255, 220]
        };
        let danger = if dark {
            [255, 69, 58, 255]
        } else {
            [217, 45, 32, 255]
        };
        let danger_soft = if dark {
            [255, 69, 58, 46]
        } else {
            [217, 45, 32, 36]
        };
        let danger_line = if dark {
            [255, 69, 58, 128]
        } else {
            [217, 45, 32, 108]
        };
        let accent = palette.accent.as_rgba();
        let accent_soft = theme.accent_soft;
        let accent_line = [accent[0], accent[1], accent[2], 115];

        let mut root = E::box_()
            .size(w as f32, h as f32)
            .relative()
            .semantics(Semantics {
                role: "dialog".into(),
                label: "capture".into(),
                disabled: false,
            });

        // `.capture-scrim` — four surrounding darkened rectangles outside active_rect.
        let rx = active_rect.x as i32;
        let ry = active_rect.y as i32;
        let rw = active_rect.width as i32;
        let rh = active_rect.height as i32;
        if ry > 0 {
            root = root.child(
                E::box_()
                    .size(w as f32, ry as f32)
                    .bg(scrim)
                    .absolute()
                    .inset(Some(0.0), None, None, Some(0.0)),
            );
        }
        let bottom_h = (h - (ry + rh)).max(0);
        if bottom_h > 0 {
            root = root.child(
                E::box_()
                    .size(w as f32, bottom_h as f32)
                    .bg(scrim)
                    .absolute()
                    .inset(Some((ry + rh) as f32), None, None, Some(0.0)),
            );
        }
        if rx > 0 && rh > 0 {
            root = root.child(
                E::box_()
                    .size(rx as f32, rh as f32)
                    .bg(scrim)
                    .absolute()
                    .inset(Some(ry as f32), None, None, Some(0.0)),
            );
        }
        let right_w = (w - (rx + rw)).max(0);
        if right_w > 0 && rh > 0 {
            root = root.child(
                E::box_()
                    .size(right_w as f32, rh as f32)
                    .bg(scrim)
                    .absolute()
                    .inset(Some(ry as f32), None, None, Some((rx + rw) as f32)),
            );
        }

        // `.capture-selection` crisp border + 4 corner handles + `.capture-dim-badge`.
        if target != CaptureTarget::Fullscreen && rw > 0 && rh > 0 {
            root = root.child(
                E::box_()
                    .name("capture.selection")
                    .size(rw as f32, rh as f32)
                    .radius(2.0)
                    .border(accent, 1.5)
                    .absolute()
                    .inset(Some(ry as f32), None, None, Some(rx as f32)),
            );
            if target == CaptureTarget::Region {
                let half = HANDLE_SIZE * 0.5;
                for (hx, hy) in [
                    (rx as f32 - half, ry as f32 - half),
                    ((rx + rw) as f32 - half, ry as f32 - half),
                    (rx as f32 - half, (ry + rh) as f32 - half),
                    ((rx + rw) as f32 - half, (ry + rh) as f32 - half),
                ] {
                    root = root.child(
                        E::box_()
                            .size(HANDLE_SIZE, HANDLE_SIZE)
                            .radius(HANDLE_SIZE * 0.5)
                            .bg([255, 255, 255, 255])
                            .border(accent, 1.5)
                            .absolute()
                            .inset(Some(hy.max(0.0)), None, None, Some(hx.max(0.0))),
                    );
                }
            }
            // `.capture-dim-badge`
            let dim_text = format!("{rw} × {rh}");
            let dim_style = TextStyle::new(10.5, 14.0, "JetBrains Mono").weight(WEIGHT_LABEL);
            let dim_w = (self.ribbon_text.width(&dim_text, dim_style, palette.text) + 18).max(66);
            let badge_x = rx.clamp(12, (w - dim_w - 12).max(12));
            let badge_y = (ry - 32).max(40);
            root = root.child(
                E::row()
                    .name("capture.dim")
                    .size(dim_w as f32, 24.0)
                    .radius(6.0)
                    .bg(glass)
                    .border(palette.glass_border.as_rgba(), 1.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(LayoutJustify::CENTER)
                    .absolute()
                    .inset(Some(badge_y as f32), None, None, Some(badge_x as f32))
                    .child(
                        E::label(
                            SceneLabel::new(&dim_text, dim_style)
                                .color(palette.text.as_rgba())
                                .align(TextAlign::Center)
                                .single_line()
                                .vertical_center(),
                        )
                        .size(dim_w as f32, 24.0),
                    ),
            );
            if let Some(tag) = win_label {
                let tag_style = TextStyle::new(11.0, 14.0, "Inter").weight(WEIGHT_STRONG);
                let tag_w = (self.ribbon_text.width(&tag, tag_style, palette.on_accent) + 20)
                    .clamp(80, (rw - 24).max(80));
                root = root.child(
                    E::row()
                        .name("capture.wintag")
                        .size(tag_w as f32, 26.0)
                        .radius(7.0)
                        .bg(accent)
                        .align_items(LayoutAlignItems::CENTER)
                        .justify_content(LayoutJustify::CENTER)
                        .absolute()
                        .inset(Some((ry + 12) as f32), None, None, Some((rx + 12) as f32))
                        .child(
                            E::label(
                                SceneLabel::new(&tag, tag_style)
                                    .color(palette.on_accent.as_rgba())
                                    .align(TextAlign::Center)
                                    .single_line()
                                    .vertical_center(),
                            )
                            .size((tag_w - 12) as f32, 26.0),
                        ),
                );
            }
        }

        // Countdown circle or bottom-centered `.capture-bar`.
        let mut action_names: Vec<(&'static str, CaptureAction)> = Vec::new();
        if let Some(secs) = countdown {
            let num = secs.to_string();
            let style = TextStyle::new(44.0, 52.0, "JetBrains Mono").weight(WEIGHT_STRONG);
            let cx = ((w as f32 - COUNTDOWN_SIZE) * 0.5).round();
            let cy = ((h as f32 - COUNTDOWN_SIZE) * 0.5).round();
            root = root.child(
                E::row()
                    .name("capture.countdown")
                    .size(COUNTDOWN_SIZE, COUNTDOWN_SIZE)
                    .radius(COUNTDOWN_SIZE * 0.5)
                    .bg(glass)
                    .border(accent_line, 1.5)
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(LayoutJustify::CENTER)
                    .absolute()
                    .inset(Some(cy), None, None, Some(cx))
                    .child(
                        E::label(
                            SceneLabel::new(&num, style)
                                .color(accent)
                                .align(TextAlign::Center)
                                .single_line()
                                .vertical_center(),
                        )
                        .size(COUNTDOWN_SIZE, COUNTDOWN_SIZE),
                    ),
            );
        } else {
            let btn_style = TextStyle::new(11.5, 15.0, "Inter").weight(WEIGHT_LABEL);
            let opt_style = TextStyle::new(11.0, 14.0, "Inter").weight(WEIGHT_LABEL);
            let primary_style = TextStyle::new(11.5, 15.0, "Inter").weight(WEIGHT_STRONG);

            let make_seg_btn = |ribbon_text: &mut ribbon_text::RibbonText,
                                name: &'static str,
                                label: String,
                                active: bool,
                                rec_active: bool,
                                hovered: bool| {
                let tw = ribbon_text.width(&label, btn_style, palette.text);
                let bw = (tw + 22).max(52) as f32;
                let mut el = E::row()
                    .name(name)
                    .size(bw, BTN_H)
                    .radius(BTN_RADIUS)
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(LayoutJustify::CENTER)
                    .interactive()
                    .cursor(CursorHint::Pointer)
                    .flex_shrink(0.0);
                if active {
                    if rec_active {
                        el = el.bg(danger_soft).border(danger_line, 1.0);
                    } else {
                        el = el.bg(accent_soft).border(accent_line, 1.0);
                    }
                } else if hovered {
                    el = el.bg(theme.card_hover());
                }
                let fg = if active || hovered {
                    palette.text.as_rgba()
                } else {
                    palette.secondary.as_rgba()
                };
                el.child(
                    E::label(
                        SceneLabel::new(&label, btn_style)
                            .color(fg)
                            .align(TextAlign::Center)
                            .single_line()
                            .vertical_center(),
                    )
                    .size(bw, BTN_H),
                )
            };

            let mode_seg = E::row()
                .h(SEG_H)
                .padding(3.0, 3.0, 3.0, 3.0)
                .gap(2.0)
                .radius(SEG_RADIUS)
                .bg(palette.card.as_rgba())
                .border(palette.hairline.as_rgba(), 1.0)
                .align_items(LayoutAlignItems::CENTER)
                .flex_shrink(0.0)
                .child(make_seg_btn(
                    &mut self.ribbon_text,
                    "cb.mode.shot",
                    l10n::t(l10n::Key::CaptureModeScreenshot),
                    mode == CaptureMode::Screenshot,
                    false,
                    hover == Some(CaptureAction::ModeScreenshot),
                ))
                .child(make_seg_btn(
                    &mut self.ribbon_text,
                    "cb.mode.rec",
                    l10n::t(l10n::Key::CaptureModeRecord),
                    mode == CaptureMode::Record,
                    true,
                    hover == Some(CaptureAction::ModeRecord),
                ));
            action_names.push(("cb.mode.shot", CaptureAction::ModeScreenshot));
            action_names.push(("cb.mode.rec", CaptureAction::ModeRecord));

            let target_seg = E::row()
                .h(SEG_H)
                .padding(3.0, 3.0, 3.0, 3.0)
                .gap(2.0)
                .radius(SEG_RADIUS)
                .bg(palette.card.as_rgba())
                .border(palette.hairline.as_rgba(), 1.0)
                .align_items(LayoutAlignItems::CENTER)
                .flex_shrink(0.0)
                .child(make_seg_btn(
                    &mut self.ribbon_text,
                    "cb.target.region",
                    l10n::t(l10n::Key::CaptureTargetRegion),
                    target == CaptureTarget::Region,
                    false,
                    hover == Some(CaptureAction::TargetRegion),
                ))
                .child(make_seg_btn(
                    &mut self.ribbon_text,
                    "cb.target.window",
                    l10n::t(l10n::Key::CaptureTargetWindow),
                    target == CaptureTarget::Window,
                    false,
                    hover == Some(CaptureAction::TargetWindow),
                ))
                .child(make_seg_btn(
                    &mut self.ribbon_text,
                    "cb.target.full",
                    l10n::t(l10n::Key::CaptureTargetFullscreen),
                    target == CaptureTarget::Fullscreen,
                    false,
                    hover == Some(CaptureAction::TargetFullscreen),
                ));
            action_names.push(("cb.target.region", CaptureAction::TargetRegion));
            action_names.push(("cb.target.window", CaptureAction::TargetWindow));
            action_names.push(("cb.target.full", CaptureAction::TargetFullscreen));

            let delay_label = if delay == CaptureDelay::Off {
                l10n::t(l10n::Key::CaptureDelayOff)
            } else {
                let s = delay.seconds().to_string();
                l10n::capture_delay_seconds(s.as_str())
            };
            let delay_w = (self
                .ribbon_text
                .width(&delay_label, opt_style, palette.text)
                + 20)
                .max(68) as f32;
            let delay_on = delay != CaptureDelay::Off;
            let delay_btn = E::row()
                .name("cb.delay")
                .size(delay_w, BTN_H)
                .radius(OPT_RADIUS)
                .bg(if delay_on {
                    accent_soft
                } else if hover == Some(CaptureAction::CycleDelay) {
                    theme.card_hover()
                } else {
                    palette.card.as_rgba()
                })
                .border(
                    if delay_on {
                        accent_line
                    } else {
                        palette.hairline.as_rgba()
                    },
                    1.0,
                )
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .interactive()
                .cursor(CursorHint::Pointer)
                .flex_shrink(0.0)
                .child(
                    E::label(
                        SceneLabel::new(&delay_label, opt_style)
                            .color(if delay_on {
                                palette.text.as_rgba()
                            } else {
                                palette.secondary.as_rgba()
                            })
                            .align(TextAlign::Center)
                            .single_line()
                            .vertical_center(),
                    )
                    .size(delay_w, BTN_H),
                );
            action_names.push(("cb.delay", CaptureAction::CycleDelay));

            let cursor_label = l10n::t(l10n::Key::CaptureCursor);
            let cursor_w = (self
                .ribbon_text
                .width(&cursor_label, opt_style, palette.text)
                + 20)
                .max(64) as f32;
            let cursor_btn = E::row()
                .name("cb.cursor")
                .size(cursor_w, BTN_H)
                .radius(OPT_RADIUS)
                .bg(if include_cursor {
                    accent_soft
                } else if hover == Some(CaptureAction::ToggleCursor) {
                    theme.card_hover()
                } else {
                    palette.card.as_rgba()
                })
                .border(
                    if include_cursor {
                        accent_line
                    } else {
                        palette.hairline.as_rgba()
                    },
                    1.0,
                )
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .interactive()
                .cursor(CursorHint::Pointer)
                .flex_shrink(0.0)
                .child(
                    E::label(
                        SceneLabel::new(&cursor_label, opt_style)
                            .color(if include_cursor {
                                palette.text.as_rgba()
                            } else {
                                palette.secondary.as_rgba()
                            })
                            .align(TextAlign::Center)
                            .single_line()
                            .vertical_center(),
                    )
                    .size(cursor_w, BTN_H),
                );
            action_names.push(("cb.cursor", CaptureAction::ToggleCursor));

            let primary_label = match mode {
                CaptureMode::Screenshot => l10n::t(l10n::Key::CaptureActionShoot),
                CaptureMode::Record => l10n::t(l10n::Key::CaptureActionRecord),
            };
            let primary_w =
                (self
                    .ribbon_text
                    .width(&primary_label, primary_style, palette.on_accent)
                    + 30)
                    .max(64) as f32;
            let (p_bg, p_fg) = match mode {
                CaptureMode::Screenshot => (accent, palette.on_accent.as_rgba()),
                CaptureMode::Record => (danger, [255, 255, 255, 255]),
            };
            let primary_btn = E::row()
                .name("cb.execute")
                .size(primary_w, PRIMARY_H)
                .radius(PRIMARY_RADIUS)
                .bg(p_bg)
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .interactive()
                .cursor(CursorHint::Pointer)
                .flex_shrink(0.0)
                .child(
                    E::label(
                        SceneLabel::new(&primary_label, primary_style)
                            .color(p_fg)
                            .align(TextAlign::Center)
                            .single_line()
                            .vertical_center(),
                    )
                    .size(primary_w, PRIMARY_H),
                );
            action_names.push(("cb.execute", CaptureAction::Execute));

            let close_btn = E::row()
                .name("cb.close")
                .size(CLOSE_SIZE, CLOSE_SIZE)
                .radius(OPT_RADIUS)
                .bg(if hover == Some(CaptureAction::Close) {
                    theme.card_hover()
                } else {
                    palette.card.as_rgba()
                })
                .border(palette.hairline.as_rgba(), 1.0)
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .interactive()
                .cursor(CursorHint::Pointer)
                .flex_shrink(0.0)
                .child(
                    E::label(
                        SceneLabel::new("×", TextStyle::new(15.0, 18.0, "Inter"))
                            .color(palette.secondary.as_rgba())
                            .align(TextAlign::Center)
                            .single_line()
                            .vertical_center(),
                    )
                    .size(CLOSE_SIZE, CLOSE_SIZE),
                );
            action_names.push(("cb.close", CaptureAction::Close));

            let sep = || {
                E::box_()
                    .size(1.0, 24.0)
                    .bg(palette.hairline.as_rgba())
                    .margin(0.0, 2.0, 0.0, 2.0)
                    .flex_shrink(0.0)
            };

            let bar = E::row()
                .name("capture.bar")
                .h(BAR_H)
                .padding(8.0, 10.0, 8.0, 10.0)
                .gap(8.0)
                .radius(BAR_RADIUS)
                .bg(glass)
                .border(palette.glass_border.as_rgba(), 1.0)
                .align_items(LayoutAlignItems::CENTER)
                .child(mode_seg)
                .child(sep())
                .child(target_seg)
                .child(sep())
                .child(delay_btn)
                .child(cursor_btn)
                .child(primary_btn)
                .child(close_btn);

            // Center `.capture-bar` at `bottom: 36 px` via Flex row wrapper.
            let bar_wrapper = E::row()
                .w_full()
                .h(BAR_H)
                .justify_content(LayoutJustify::CENTER)
                .align_items(LayoutAlignItems::CENTER)
                .absolute()
                .inset(
                    Some((h as f32 - BAR_BOTTOM - BAR_H).max(8.0)),
                    None,
                    None,
                    Some(0.0),
                )
                .child(bar);
            root = root.child(bar_wrapper);
        }

        let fonts = self.ribbon_text.engine();
        let out = layout_to_scene(root, w, h, Some(fonts));

        let Some(ov) = self.capture.as_mut() else {
            return Ok(());
        };
        ov.buttons.clear();
        for (name, action) in action_names {
            if let Some(r) = out.rect(name) {
                ov.buttons
                    .push((Region::new(r.left, r.top, r.width(), r.height()), action));
            }
        }
        ov.bar_rect = out
            .rect("capture.bar")
            .map(|r| Region::new(r.left, r.top, r.width(), r.height()))
            .unwrap_or_else(|| Region::new(0, 0, 0, 0));
        ov.dirty = false;

        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            dump_region("capture.bar", ov.bar_rect);
            dump_region("capture.selection", active_rect);
        }

        dock::submit_scene(
            &ov.surface,
            &mut ov.pool,
            fonts,
            &theme,
            &out.root,
            (w, h),
            1.0,
        )
    }
}

// --- Background screenshot worker via trusted zwlr_screencopy_manager_v1 ----

struct ShotOutput {
    output: wl_output::WlOutput,
    name: Option<String>,
}

struct ShotState {
    shm: Shm,
    pool: Option<SlotPool>,
    buffer: Option<Buffer>,
    size: Option<(i32, i32, i32)>,
    outputs: Vec<ShotOutput>,
    rgba: Option<Vec<u8>>,
    failed: Option<String>,
}

impl ShmHandler for ShotState {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_shm!(ShotState);

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ShotState {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_output::WlOutput, usize> for ShotState {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some(entry) = state.outputs.get_mut(*index)
        {
            entry.name = Some(name);
        }
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for ShotState {
    fn event(
        _: &mut Self,
        _: &ZwlrScreencopyManagerV1,
        _: ManagerEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for ShotState {
    fn event(
        state: &mut Self,
        frame: &ZwlrScreencopyFrameV1,
        event: FrameEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            FrameEvent::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                let smithay_client_toolkit::reexports::client::WEnum::Value(format) = format else {
                    state.failed = Some("unknown shm format".into());
                    return;
                };
                let (w, h, s) = (width as i32, height as i32, stride as i32);
                let result = (|| -> Result<(SlotPool, Buffer)> {
                    let mut pool = SlotPool::new((s * h) as usize, &state.shm)
                        .context("creating capture pool")?;
                    let (buf, _) = pool
                        .create_buffer(w, h, s, format)
                        .context("creating capture buffer")?;
                    Ok((pool, buf))
                })();
                match result {
                    Ok((pool, buf)) => {
                        frame.copy(buf.wl_buffer());
                        state.pool = Some(pool);
                        state.buffer = Some(buf);
                        state.size = Some((w, h, s));
                    }
                    Err(err) => state.failed = Some(format!("capture buffer failed: {err:#}")),
                }
            }
            FrameEvent::Ready { .. } => {
                let Some((w, h, s)) = state.size else {
                    state.failed = Some("ready before buffer".into());
                    return;
                };
                if let (Some(pool), Some(buf)) = (state.pool.as_mut(), state.buffer.as_ref())
                    && let Some(canvas) = buf.canvas(pool)
                {
                    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
                    for y in 0..h as usize {
                        let src_row = &canvas[y * s as usize..][..w as usize * 4];
                        let dst_row = &mut rgba[y * w as usize * 4..][..w as usize * 4];
                        for (dst, src) in dst_row
                            .as_chunks_mut::<4>()
                            .0
                            .iter_mut()
                            .zip(src_row.as_chunks::<4>().0)
                        {
                            // Xrgb8888 / Argb8888 little-endian bytes are [B, G, R, A].
                            dst[0] = src[2];
                            dst[1] = src[1];
                            dst[2] = src[0];
                            dst[3] = 255;
                        }
                    }
                    state.rgba = Some(rgba);
                } else {
                    state.failed = Some("capture buffer not mapped".into());
                }
            }
            FrameEvent::Failed => {
                state.failed = Some("screencopy frame failed".into());
            }
            _ => {}
        }
    }
}

fn run_screenshot(
    output_name: Option<&str>,
    region: Option<(i32, i32, i32, i32)>,
    overlay_cursor: bool,
) -> Result<CaptureEvent> {
    let conn = Connection::connect_to_env().context("connecting to Wayland for screenshot")?;
    let (globals, mut queue) = registry_queue_init::<ShotState>(&conn)?;
    let qh = queue.handle();
    let shm = Shm::bind(&globals, &qh).context("wl_shm unavailable")?;
    let manager = globals
        .bind::<ZwlrScreencopyManagerV1, _, _>(&qh, 1..=1, ())
        .context("zwlr_screencopy_manager_v1 unavailable")?;

    let mut state = ShotState {
        shm,
        pool: None,
        buffer: None,
        size: None,
        outputs: Vec::new(),
        rgba: None,
        failed: None,
    };

    let output_globals: Vec<_> = globals.contents().with_list(|list| {
        list.iter()
            .filter(|g| g.interface == "wl_output")
            .map(|g| (g.name, g.version.min(4)))
            .collect()
    });
    if output_globals.is_empty() {
        bail!("no wl_output available");
    }
    let registry = globals.registry();
    for (name, version) in output_globals {
        let idx = state.outputs.len();
        let output: wl_output::WlOutput = registry.bind(name, version, &qh, idx);
        state.outputs.push(ShotOutput { output, name: None });
    }
    queue.roundtrip(&mut state)?;

    let target_output = output_name
        .and_then(|wanted| {
            state
                .outputs
                .iter()
                .find(|entry| entry.name.as_deref() == Some(wanted))
        })
        .unwrap_or(&state.outputs[0])
        .output
        .clone();

    let _frame = match region {
        Some((x, y, w, h)) => manager.capture_output_region(
            i32::from(overlay_cursor),
            &target_output,
            x,
            y,
            w,
            h,
            &qh,
            (),
        ),
        None => manager.capture_output(i32::from(overlay_cursor), &target_output, &qh, ()),
    };

    let deadline = Instant::now() + Duration::from_secs(5);
    while state.rgba.is_none() && state.failed.is_none() && Instant::now() < deadline {
        queue.roundtrip(&mut state)?;
        if state.rgba.is_none() && state.failed.is_none() {
            thread::sleep(Duration::from_millis(8));
        }
    }
    if let Some(err) = state.failed {
        bail!("{err}");
    }
    let rgba = state.rgba.context("screencopy timed out")?;
    let (w, h, _) = state.size.context("missing screenshot dimensions")?;
    let (uw, uh) = (w as u32, h as u32);

    let img = image::RgbaImage::from_raw(uw, uh, rgba)
        .context("building RGBA image from screencopy pixels")?;
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img.clone())
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .context("encoding screenshot PNG")?;

    let path = capture_file_path("png");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    fs::write(&path, &png).with_context(|| format!("writing {}", path.display()))?;

    let thumb_img = image::imageops::resize(&img, 64, 44, image::imageops::FilterType::Triangle);
    let thumbnail = Some(SceneImage::Rgba {
        width: 64,
        height: 44,
        pixels: thumb_img.into_raw().into(),
    });

    Ok(CaptureEvent::ShotDone {
        path,
        png,
        width: uw,
        height: uh,
        thumbnail,
    })
}

pub(super) fn setup_channel(
    event_loop: &EventLoop<Shell>,
    qh: &QueueHandle<Shell>,
) -> Result<channel::Sender<CaptureEvent>> {
    let (tx, rx) = channel::channel::<CaptureEvent>();
    let qh = qh.clone();
    event_loop
        .handle()
        .insert_source(rx, move |event, _, shell: &mut Shell| {
            if let channel::Event::Msg(msg) = event {
                shell.handle_capture_event(msg, &qh);
            }
        })
        .map_err(|err| anyhow::anyhow!("registering capture channel: {err}"))?;
    Ok(tx)
}

pub(super) fn open_capture_file(path: &Path) {
    let _ = Command::new(sibling_binary("aurora-open"))
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub(super) fn open_capture_folder(path: &Path) {
    let dir = path.parent().unwrap_or_else(|| Path::new("/"));
    let _ = Command::new(sibling_binary("aurora-files"))
        .arg(dir)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_elapsed_renders_tabular_mm_ss() {
        assert_eq!(format_elapsed(0), "00:00");
        assert_eq!(format_elapsed(14), "00:14");
        assert_eq!(format_elapsed(75), "01:15");
        assert_eq!(format_elapsed(3661), "61:01");
    }

    #[test]
    fn handle_resize_respects_min_size_and_output_bounds() {
        let sel = Region::new(200, 150, 400, 300);
        let shrunk = resize_with_handle(sel, Handle::TopLeft, 700.0, 600.0, 1440.0, 900.0);
        assert!(shrunk.width >= MIN_SEL);
        assert!(shrunk.height >= MIN_SEL);
        let expanded = resize_with_handle(sel, Handle::BottomRight, 2000.0, 1200.0, 1440.0, 900.0);
        assert!(expanded.x + expanded.width <= 1440.0);
        assert!(expanded.y + expanded.height <= 900.0);
    }

    #[test]
    fn delay_cycles_through_off_three_five() {
        assert_eq!(CaptureDelay::Off.cycle(), CaptureDelay::Three);
        assert_eq!(CaptureDelay::Three.cycle(), CaptureDelay::Five);
        assert_eq!(CaptureDelay::Five.cycle(), CaptureDelay::Off);
    }
}
