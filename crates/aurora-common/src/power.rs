//! Power policy: when to blank the display and when to suspend.
//!
//! Aurora only does sleep (the plan defers hibernate), so this is a small
//! state machine over idle time. It lives in the shared crate because both the
//! compositor (which acts) and the settings window (which edits) need the same
//! thresholds, and because the decision itself — "is this idle time a blank or
//! a suspend, or nothing, and does an inhibitor block it?" — is worth testing
//! without a session.
//!
//! Conventions: `0` means "never", timers are whole minutes, and the suspend
//! timer always sits above the blank timer. An inhibitor blocks auto-suspend
//! but not blanking: a video that asks the system not to sleep should still
//! turn the panel off when the user has really left.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionPowerAction {
    Sleep,
    Restart,
    PowerOff,
}

impl SessionPowerAction {
    pub fn command(self) -> std::io::Result<std::process::Child> {
        let sibling = std::env::current_exe()?.with_file_name("aurora-power");
        let helper = if sibling.is_file() {
            sibling.as_path()
        } else {
            std::path::Path::new("/usr/bin/aurora-power")
        };
        let arg = match self {
            Self::Sleep => "sleep",
            Self::Restart => "restart",
            Self::PowerOff => "poweroff",
        };
        std::process::Command::new(helper).arg(arg).spawn()
    }
}

/// Interpret a `systemd-logind` `CanSuspend` reply (`"yes"`, `"challenge"`,
/// `"no"`, `"na"`). Only `"yes"` and `"challenge"` permit suspend.
pub fn parse_can_suspend(answer: &str) -> bool {
    matches!(answer.trim(), "yes" | "challenge")
}

/// Optional test override (`AURORA_CAN_SUSPEND=0|1`) so headless scenes can
/// exercise both suspend-capable and suspend-disabled UI without a live logind.
pub fn can_suspend_override() -> Option<bool> {
    match std::env::var("AURORA_CAN_SUSPEND").ok()?.trim() {
        "0" | "false" | "no" => Some(false),
        "1" | "true" | "yes" => Some(true),
        _ => None,
    }
}

/// Ask `systemd-logind` whether this machine supports suspend.
///
/// Falls back to `true` when the system bus or `org.freedesktop.login1` is
/// unavailable (for example in headless tests without systemd), so reference
/// layouts keep all power controls unless logind explicitly refuses suspend.
#[cfg(feature = "logind")]
pub fn can_suspend() -> bool {
    if let Some(value) = can_suspend_override() {
        return value;
    }
    query_logind_can_suspend().unwrap_or(true)
}

#[cfg(feature = "logind")]
fn query_logind_can_suspend() -> Option<bool> {
    let connection = zbus::blocking::Connection::system().ok()?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "CanSuspend",
            &(),
        )
        .ok()?;
    let answer: String = reply.body().deserialize().ok()?;
    Some(parse_can_suspend(&answer))
}

/// Minutes of idle time the settings window offers for blanking. `0` is
/// "Never", which is also the first entry, so the choice index maps directly
/// onto the list.
pub const BLANK_CHOICES: [u32; 6] = [0, 1, 2, 5, 10, 20];
/// Minutes of idle time before an automatic suspend.
pub const SUSPEND_CHOICES: [u32; 6] = [0, 5, 10, 20, 30, 60];
/// A hand-edited file must not ask for a week.
pub const MAX_MINUTES: u32 = 24 * 60;

/// System performance profile shared with `power-profiles-daemon` / `tuned-ppd`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PowerProfile {
    #[default]
    Balanced,
    Performance,
    PowerSaver,
}

impl PowerProfile {
    pub const ALL: [Self; 3] = [Self::Balanced, Self::Performance, Self::PowerSaver];

    pub const fn dbus_name(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::Performance => "performance",
            Self::PowerSaver => "power-saver",
        }
    }

    pub fn from_dbus_name(name: &str) -> Option<Self> {
        match name.trim() {
            "balanced" => Some(Self::Balanced),
            "performance" => Some(Self::Performance),
            "power-saver" => Some(Self::PowerSaver),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PowerSettings {
    /// Minutes until the display blanks; `0` never.
    pub blank_minutes: u32,
    /// Minutes until an automatic suspend; `0` never.
    pub suspend_minutes: u32,
    /// "Prevent sleep": blocks the automatic suspend (not blanking). This is
    /// the user-facing form of a logind idle inhibitor, which is what a video
    /// player would hold through the portal.
    pub inhibit: bool,
    /// Preferred power profile persisted across sessions and synced to
    /// `power-profiles-daemon` / `tuned-ppd` when available.
    pub profile: PowerProfile,
}

impl Default for PowerSettings {
    fn default() -> Self {
        // Ten minutes to blank and thirty to sleep are the defaults a desktop
        // lands on when nobody expressed a preference.
        Self {
            blank_minutes: 10,
            suspend_minutes: 30,
            inhibit: false,
            profile: PowerProfile::Balanced,
        }
    }
}

impl PowerSettings {
    pub fn blank_minutes(&self) -> u32 {
        self.blank_minutes.min(MAX_MINUTES)
    }

    pub fn suspend_minutes(&self) -> u32 {
        self.suspend_minutes.min(MAX_MINUTES)
    }

    /// Whether the configured suspend would fire before the configured blank,
    /// which would leave no time with a dark screen; the settings page warns
    /// about it rather than silently reordering.
    pub fn suspend_before_blank(&self) -> bool {
        self.suspend_minutes() != 0
            && self.blank_minutes() != 0
            && self.suspend_minutes() < self.blank_minutes()
    }

    /// Index into [`BLANK_CHOICES`] for the current value; a hand-edited value
    /// that is not on the list still picks the nearest entry for the arrows.
    pub fn blank_choice(&self) -> usize {
        nearest(&BLANK_CHOICES, self.blank_minutes())
    }

    pub fn suspend_choice(&self) -> usize {
        nearest(&SUSPEND_CHOICES, self.suspend_minutes())
    }

    pub fn cycle_blank(&mut self, forward: bool) {
        let index = cycle(&BLANK_CHOICES, self.blank_choice(), forward);
        self.blank_minutes = BLANK_CHOICES[index];
    }

    pub fn cycle_suspend(&mut self, forward: bool) {
        let index = cycle(&SUSPEND_CHOICES, self.suspend_choice(), forward);
        self.suspend_minutes = SUSPEND_CHOICES[index];
    }
}

/// Index of the closest entry, ties going to the smaller value.
fn nearest(choices: &[u32], value: u32) -> usize {
    let value = value.min(MAX_MINUTES);
    choices
        .iter()
        .enumerate()
        .min_by_key(|(_, candidate)| candidate.abs_diff(value))
        .map(|(index, _)| index)
        .unwrap_or(0)
}

/// Step through a choice list, stopping at the ends. Wrapping would turn one
/// extra click at "Never" into a 20-minute blank, which is a surprising way to
/// lose a screen.
fn cycle(choices: &[u32], index: usize, forward: bool) -> usize {
    if forward {
        (index + 1).min(choices.len() - 1)
    } else {
        index.saturating_sub(1)
    }
}

/// What the idle timer should do now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdleAction {
    Nothing,
    /// Turn the display off; input turns it back on.
    Blank,
    /// Ask logind to suspend.
    Suspend,
}

/// Decide from the idle time and policy.
///
/// Precedence: a due suspend wins over a due blank (suspending implies the
/// screen goes dark anyway), and an inhibitor blocks only the suspend.
pub fn idle_action(idle_seconds: f64, settings: &PowerSettings) -> IdleAction {
    if !idle_seconds.is_finite() || idle_seconds < 0.0 {
        return IdleAction::Nothing;
    }
    let minutes = idle_seconds / 60.0;
    let suspend_due = settings.suspend_minutes() != 0
        && minutes >= f64::from(settings.suspend_minutes())
        && !settings.inhibit;
    if suspend_due {
        return IdleAction::Suspend;
    }
    let blank_due = settings.blank_minutes() != 0 && minutes >= f64::from(settings.blank_minutes());
    if blank_due {
        return IdleAction::Blank;
    }
    IdleAction::Nothing
}

#[cfg(test)]
mod tests;
