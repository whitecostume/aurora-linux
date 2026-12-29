//! Session layout persistence.
//!
//! Wayland clients cannot be reconnected by the compositor, so "session
//! restore" here means: remember each window's geometry keyed by app-id and
//! apply its size, position and maximized state when the same app-id maps
//! again. Newly opened windows always land on the active workspace of the
//! output where they were launched rather than being sent back to an older
//! workspace.
//!
//! The file is `$XDG_STATE_HOME/aurora/session.json` (or
//! `~/.local/state/aurora/session.json`), mode 0600, written atomically.

use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use smithay::utils::{Logical, Point, Rectangle, Size};

/// One remembered window. App-ids are the Wayland `app_id`, which is stable
/// for a given application; windows without one are not remembered.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedWindow {
    pub app_id: String,
    pub workspace: u32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSession {
    pub windows: Vec<SavedWindow>,
}

impl SavedSession {
    pub fn path() -> Option<PathBuf> {
        let base = std::env::var_os("AURORA_SESSION_FILE")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("XDG_STATE_HOME")
                    .map(PathBuf::from)
                    .or_else(|| {
                        std::env::var_os("HOME")
                            .map(|home| PathBuf::from(home).join(".local").join("state"))
                    })
                    .map(|base| base.join("aurora").join("session.json"))
            })?;
        Some(base)
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        let Ok(text) = fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        write_atomically(&path, self);
    }

    /// The most recently saved geometry for an app-id, if any. Later entries
    /// win, which matches "the last window of that app was closed last".
    pub fn lookup(&self, app_id: &str) -> Option<&SavedWindow> {
        self.windows
            .iter()
            .rev()
            .find(|window| window.app_id == app_id)
    }

    /// Replace every entry for `app_id` with `window`, so closing and
    /// reopening an app updates rather than accumulates.
    pub fn remember(&mut self, window: SavedWindow) {
        self.windows.retain(|saved| saved.app_id != window.app_id);
        self.windows.push(window);
        // Keep the file small; a session with more than 32 remembered apps is
        // not something restore can do anything useful with.
        if self.windows.len() > 32 {
            let excess = self.windows.len() - 32;
            self.windows.drain(..excess);
        }
    }

    /// Remove an app from the saved layout. Not called yet: forgetting is
    /// only useful once a UI exposes "forget window position".
    #[allow(dead_code)]
    pub fn forget(&mut self, app_id: &str) {
        self.windows.retain(|saved| saved.app_id != app_id);
    }
}

fn write_atomically(path: &Path, session: &SavedSession) {
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let Ok(text) = serde_json::to_string_pretty(session) else {
        return;
    };
    let temporary = parent.join(format!(".session-{}.tmp", std::process::id()));
    let Ok(mut file) = fs::File::create(&temporary) else {
        return;
    };
    if file.write_all(text.as_bytes()).is_err() {
        let _ = fs::remove_file(&temporary);
        return;
    }
    let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    let _ = file.sync_all();
    drop(file);
    if fs::rename(&temporary, path).is_err() {
        let _ = fs::remove_file(&temporary);
    }
}

/// Debounced writer. Window moves fire on every pointer frame, so the state
/// file is only rewritten at most once a second.
pub struct SessionStore {
    session: SavedSession,
    dirty: bool,
    last_write: Instant,
    interval: Duration,
}

impl SessionStore {
    pub fn load() -> Self {
        Self {
            session: SavedSession::load(),
            dirty: false,
            last_write: Instant::now(),
            interval: Duration::from_secs(1),
        }
    }

    pub fn lookup(&self, app_id: &str) -> Option<&SavedWindow> {
        self.session.lookup(app_id)
    }

    pub fn remember(&mut self, window: SavedWindow) {
        let unchanged = self
            .session
            .lookup(&window.app_id)
            .is_some_and(|saved| *saved == window);
        self.session.remember(window);
        if !unchanged {
            self.dirty = true;
        }
    }

    /// Drop an app's saved geometry. Reserved for a future "forget position"
    /// action; the compositor has no such UI yet.
    #[allow(dead_code)]
    pub fn forget(&mut self, app_id: &str) {
        self.session.forget(app_id);
        self.dirty = true;
    }

    pub fn flush_deadline(&self) -> Option<Instant> {
        self.dirty.then(|| self.last_write + self.interval)
    }

    /// Write now if anything changed and the interval elapsed. Called from the
    /// frame loop, so a move is persisted within a second.
    pub fn flush_if_due(&mut self) {
        if !self.dirty || self.last_write.elapsed() < self.interval {
            return;
        }
        self.flush();
    }

    pub fn flush(&mut self) {
        if !self.dirty {
            return;
        }
        self.session.save();
        self.dirty = false;
        self.last_write = Instant::now();
    }

    /// Every remembered window. Used by the tests and reserved for a session
    /// inspector.
    #[allow(dead_code)]
    pub fn all(&self) -> &[SavedWindow] {
        &self.session.windows
    }

    /// Test helper: rebuild from a map of app-id -> window.
    #[cfg(test)]
    pub fn from_windows(windows: Vec<SavedWindow>) -> Self {
        let mut session = SavedSession::default();
        for window in windows {
            session.remember(window);
        }
        Self {
            session,
            dirty: false,
            last_write: Instant::now(),
            interval: Duration::from_secs(1),
        }
    }
}

/// Translate a saved window's origin from its previous output onto the output
/// where the user launched it, preserving its relative offset before clamping.
pub fn retarget_to_output(
    saved: &SavedWindow,
    saved_output_origin: Point<i32, Logical>,
    target_output_origin: Point<i32, Logical>,
) -> SavedWindow {
    if saved_output_origin == target_output_origin {
        return saved.clone();
    }
    SavedWindow {
        x: saved
            .x
            .saturating_sub(saved_output_origin.x)
            .saturating_add(target_output_origin.x),
        y: saved
            .y
            .saturating_sub(saved_output_origin.y)
            .saturating_add(target_output_origin.y),
        ..saved.clone()
    }
}

/// Retarget a saved window onto the launch output and clamp it to that
/// output's work area and the client's size limits.
pub fn restore_on_output(
    saved: &SavedWindow,
    saved_output_origin: Point<i32, Logical>,
    target_output_origin: Point<i32, Logical>,
    area: Rectangle<i32, Logical>,
    frame_inset: Size<i32, Logical>,
    min_size: Size<i32, Logical>,
    max_size: Size<i32, Logical>,
) -> SavedWindow {
    let shifted = retarget_to_output(saved, saved_output_origin, target_output_origin);
    clamp_to_work_area(&shifted, area, frame_inset, min_size, max_size)
}

/// Keep the restored frame inside the output's usable rectangle and within the
/// client's declared xdg_toplevel min/max size limits (where 0 means
/// unconstrained on that axis). Otherwise a client-drawn titlebar can end up
/// under the ribbon, or a stale saved size can squash a dialog below its
/// minimum usable geometry.
pub fn clamp_to_work_area(
    saved: &SavedWindow,
    area: Rectangle<i32, Logical>,
    frame_inset: Size<i32, Logical>,
    min_size: Size<i32, Logical>,
    max_size: Size<i32, Logical>,
) -> SavedWindow {
    let clamp_axis = |value: i32, avail: i32, min: i32, max: i32| {
        let avail = avail.max(1);
        let lo = min.max(1).min(avail);
        let hi = if max > 0 {
            max.max(lo).min(avail)
        } else {
            avail
        };
        value.clamp(lo, hi)
    };
    let width = clamp_axis(
        saved.width,
        area.size.w - frame_inset.w,
        min_size.w,
        max_size.w,
    );
    let height = clamp_axis(
        saved.height,
        area.size.h - frame_inset.h,
        min_size.h,
        max_size.h,
    );
    let position = clamp_frame(
        Point::from((saved.x, saved.y)),
        Size::from((width + frame_inset.w, height + frame_inset.h)),
        area,
    );
    SavedWindow {
        app_id: saved.app_id.clone(),
        workspace: saved.workspace,
        x: position.x,
        y: position.y,
        width,
        height,
        maximized: saved.maximized,
    }
}

pub fn clamp_frame(
    position: Point<i32, Logical>,
    frame: Size<i32, Logical>,
    area: Rectangle<i32, Logical>,
) -> Point<i32, Logical> {
    Point::from((
        position
            .x
            .clamp(area.loc.x, area.loc.x + (area.size.w - frame.w).max(0)),
        position
            .y
            .clamp(area.loc.y, area.loc.y + (area.size.h - frame.h).max(0)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(app_id: &str, x: i32) -> SavedWindow {
        SavedWindow {
            app_id: app_id.to_string(),
            workspace: 0,
            x,
            y: 40,
            width: 800,
            height: 520,
            maximized: false,
        }
    }

    #[test]
    fn remember_replaces_previous_geometry() {
        let mut session = SavedSession::default();
        session.remember(window("org.aurora.Term", 10));
        session.remember(window("org.aurora.Term", 300));
        assert_eq!(session.windows.len(), 1);
        assert_eq!(session.lookup("org.aurora.Term").map(|w| w.x), Some(300));
    }

    #[test]
    fn forget_removes_the_app() {
        let mut session = SavedSession::default();
        session.remember(window("a", 1));
        session.remember(window("b", 2));
        session.forget("a");
        assert!(session.lookup("a").is_none());
        assert!(session.lookup("b").is_some());
    }

    #[test]
    fn stored_session_is_capped() {
        let mut session = SavedSession::default();
        for index in 0..40 {
            session.remember(window(&format!("app{index}"), index));
        }
        assert_eq!(session.windows.len(), 32);
        // The newest entries survive.
        assert!(session.lookup("app39").is_some());
        assert!(session.lookup("app0").is_none());
    }

    #[test]
    fn clamp_keeps_windows_on_screen() {
        let saved = SavedWindow {
            app_id: "a".into(),
            workspace: 1,
            x: 5000,
            y: -40,
            width: 4000,
            height: 3000,
            maximized: false,
        };
        let clamped = clamp_to_work_area(
            &saved,
            Rectangle::new(Point::from((88, 32)), Size::from((1352, 868))),
            Size::from((2, 36)),
            Size::from((0, 0)),
            Size::from((0, 0)),
        );
        assert_eq!(clamped.width, 1350);
        assert_eq!(clamped.height, 832);
        assert_eq!(clamped.x, 88);
        assert_eq!(clamped.y, 32);
        assert_eq!(clamped.workspace, 1);
    }

    #[test]
    fn clamp_respects_min_and_max_size_hints() {
        let area = Rectangle::new(Point::from((0, 32)), Size::from((1440, 868)));
        let inset = Size::from((2, 36));
        let stale_small = SavedWindow {
            app_id: "org.aurora.Picker".into(),
            workspace: 0,
            x: 100,
            y: 100,
            width: 300,
            height: 194,
            maximized: false,
        };
        let raised = clamp_to_work_area(
            &stale_small,
            area,
            inset,
            Size::from((420, 320)),
            Size::from((640, 480)),
        );
        assert_eq!((raised.width, raised.height), (420, 320));

        let oversized = SavedWindow {
            width: 900,
            height: 700,
            ..stale_small.clone()
        };
        let capped = clamp_to_work_area(
            &oversized,
            area,
            inset,
            Size::from((420, 320)),
            Size::from((640, 480)),
        );
        assert_eq!((capped.width, capped.height), (640, 480));

        // A tiny output still clamps inside the work area without panicking.
        let tiny_area = Rectangle::new(Point::from((0, 0)), Size::from((300, 200)));
        let tiny = clamp_to_work_area(
            &stale_small,
            tiny_area,
            inset,
            Size::from((420, 320)),
            Size::from((640, 480)),
        );
        assert_eq!((tiny.width, tiny.height), (298, 164));
    }

    #[test]
    fn retarget_preserves_relative_offset_across_outputs() {
        let saved = SavedWindow {
            app_id: "org.aurora.Files".into(),
            workspace: 0,
            x: 300,
            y: 200,
            width: 800,
            height: 520,
            maximized: false,
        };
        let same = retarget_to_output(&saved, Point::from((0, 0)), Point::from((0, 0)));
        assert_eq!((same.x, same.y), (300, 200));
        let shifted = retarget_to_output(&saved, Point::from((0, 0)), Point::from((1440, 128)));
        assert_eq!((shifted.x, shifted.y), (1740, 328));
        assert_eq!((shifted.width, shifted.height), (800, 520));
    }

    #[test]
    fn store_deduplicates_and_tracks_dirtiness() {
        let mut store = SessionStore::from_windows(Vec::new());
        store.remember(window("a", 5));
        assert!(store.dirty);
        // The same geometry again must not mark the store dirty.
        store.flush();
        assert!(!store.dirty);
        store.remember(window("a", 5));
        assert!(!store.dirty);
        store.remember(window("a", 9));
        assert!(store.dirty);
    }
}
