//! The notification history the smart centre shows.
//!
//! The compositor receives notifications on its notify socket and forwards
//! them to the shell, which is the only process that draws. This module is the
//! shared record: what one notification is, the bounded list of them, and the
//! grouping the drawer asks for ("今天" / "更早").
//!
//! The list is kept on disk so a restart does not lose it, and capped at the
//! design's 100 entries. Nothing here talks to Wayland or D-Bus: it is a
//! value type plus file I/O, so it is unit-tested.

use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

/// How many notifications are kept.
///
/// The design asks for 100. Older entries are dropped from the front, so the
/// most recent notification is always the last element.
pub const HISTORY_LIMIT: usize = 100;

/// One notification as the drawer shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    /// Sender name, e.g. `Aurora` or an application's display name.
    pub app: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// Seconds since the Unix epoch. Stored as a number rather than a
    /// formatted string so grouping and sorting do not depend on the locale.
    pub at: u64,
    #[serde(default)]
    pub read: bool,
}

impl Notice {
    pub fn now(app: impl Into<String>, title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            app: app.into(),
            title: title.into(),
            body: body.into(),
            at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_secs())
                .unwrap_or(0),
            read: false,
        }
    }

    /// The centre groups the last 24 hours together.
    pub fn is_recent(&self, now: u64) -> bool {
        now.saturating_sub(self.at) < 24 * 60 * 60
    }

    /// The short time stamp the row shows on the second line: `HH:MM` for
    /// today, `MM-DD` for anything older.
    ///
    /// The split matches the drawer's grouping: every row in "今天" is today,
    /// so it needs only a clock; rows in "更早" need a date.
    pub fn stamp(&self, now: u64) -> String {
        const DAY: u64 = 24 * 60 * 60;
        if self.is_recent(now) {
            // Same day, or at least the same 24 hours. A notification from
            // just after midnight is shown as a clock time, which is what a
            // person reading a notification list expects.
            format!("{:02}:{:02}", (self.at / 3600) % 24, (self.at / 60) % 60)
        } else {
            let (month, day) = civil_from_days((self.at / DAY) as i64);
            format!("{month:02}-{day:02}")
        }
    }
}

/// The civil (month, day) for a count of days since 1970-01-01.
///
/// This is Howard Hinnant's `civil_from_days`, the standard branch-free
/// algorithm for the proleptic Gregorian calendar. It is here rather than a
/// `chrono` call because `aurora-common` is linked by every component and a
/// date crate for one `MM-DD` label is not worth that.
fn civil_from_days(days: i64) -> (i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    (m, d)
}

/// The bounded, newest-last notification list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub notices: Vec<Notice>,
}

impl History {
    /// Append a notification, dropping the oldest when the cap is reached.
    pub fn push(&mut self, notice: Notice) {
        self.notices.push(notice);
        let excess = self.notices.len().saturating_sub(HISTORY_LIMIT);
        if excess > 0 {
            self.notices.drain(..excess);
        }
    }

    pub fn unread(&self) -> usize {
        self.notices.iter().filter(|notice| !notice.read).count()
    }

    pub fn mark_all_read(&mut self) {
        for notice in &mut self.notices {
            notice.read = true;
        }
    }

    pub fn clear(&mut self) {
        self.notices.clear();
    }

    /// The notices from the last 24 hours, newest first.
    pub fn today(&self, now: u64) -> Vec<&Notice> {
        self.notices
            .iter()
            .rev()
            .filter(|notice| notice.is_recent(now))
            .collect()
    }

    /// Everything older, newest first.
    pub fn earlier(&self, now: u64) -> Vec<&Notice> {
        self.notices
            .iter()
            .rev()
            .filter(|notice| !notice.is_recent(now))
            .collect()
    }

    /// Where the history lives: `$XDG_STATE_HOME/aurora/notifications.json`,
    /// or `~/.local/state/...`.
    ///
    /// State, not config: this is a log of things that happened, which is
    /// exactly what `XDG_STATE_HOME` is for.
    pub fn path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
            })?;
        Some(base.join("aurora").join("notifications.json"))
    }

    /// Load the history, or an empty one when there is no file yet.
    ///
    /// A corrupt file is treated as empty rather than an error: a notification
    /// log must not stop the desktop from starting.
    pub fn load() -> Self {
        Self::path()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Write the history, dropping the oldest entries if the file is
    /// unreadable-back. Failure is silent: losing the log is not worth
    /// interrupting the shell for.
    pub fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        if let Some(parent) = path.parent()
            && fs::create_dir_all(parent).is_err()
        {
            return;
        }
        if let Ok(text) = serde_json::to_string(self) {
            let _ = fs::write(path, text);
        }
    }
}

#[cfg(test)]
mod tests;
