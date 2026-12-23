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
mod tests {
    use super::*;

    fn settings(blank: u32, suspend: u32, inhibit: bool) -> PowerSettings {
        PowerSettings {
            blank_minutes: blank,
            suspend_minutes: suspend,
            inhibit,
            profile: PowerProfile::Balanced,
        }
    }

    #[test]
    fn power_profile_round_trips_dbus_and_json() {
        for profile in PowerProfile::ALL {
            assert_eq!(
                PowerProfile::from_dbus_name(profile.dbus_name()),
                Some(profile)
            );
            let json = serde_json::to_string(&profile).unwrap();
            let parsed: PowerProfile = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, profile);
        }
        let legacy: PowerSettings =
            serde_json::from_str(r#"{"blank_minutes":5,"suspend_minutes":15,"inhibit":true}"#)
                .unwrap();
        assert_eq!(legacy.profile, PowerProfile::Balanced);
    }

    #[test]
    fn idle_time_maps_to_blank_then_suspend() {
        let policy = settings(10, 30, false);
        assert_eq!(idle_action(0.0, &policy), IdleAction::Nothing);
        assert_eq!(idle_action(9.9 * 60.0, &policy), IdleAction::Nothing);
        assert_eq!(idle_action(10.0 * 60.0, &policy), IdleAction::Blank);
        assert_eq!(idle_action(29.9 * 60.0, &policy), IdleAction::Blank);
        assert_eq!(idle_action(30.0 * 60.0, &policy), IdleAction::Suspend);
        assert_eq!(idle_action(9_999.0, &policy), IdleAction::Suspend);
    }

    #[test]
    fn zero_means_never() {
        assert_eq!(
            idle_action(1e9, &settings(0, 0, false)),
            IdleAction::Nothing
        );
        // Blanking off but suspend on still suspends.
        assert_eq!(
            idle_action(3600.0, &settings(0, 5, false)),
            IdleAction::Suspend
        );
        // Suspend off but blank on still blanks.
        assert_eq!(
            idle_action(3600.0, &settings(1, 0, false)),
            IdleAction::Blank
        );
    }

    #[test]
    fn an_inhibitor_blocks_sleep_but_not_blanking() {
        let policy = settings(1, 5, true);
        assert_eq!(idle_action(2.0 * 60.0, &policy), IdleAction::Blank);
        assert_eq!(idle_action(60.0 * 60.0, &policy), IdleAction::Blank);
    }

    #[test]
    fn nonsensical_idle_values_are_not_actions() {
        assert_eq!(
            idle_action(-1.0, &settings(1, 1, false)),
            IdleAction::Nothing
        );
        assert_eq!(
            idle_action(f64::NAN, &settings(1, 1, false)),
            IdleAction::Nothing
        );
        assert_eq!(
            idle_action(f64::INFINITY, &settings(1, 1, false)),
            IdleAction::Nothing
        );
    }

    #[test]
    fn hand_edited_values_are_clamped_and_land_on_a_choice() {
        let mut policy = settings(999_999, 999_999, false);
        assert_eq!(policy.blank_minutes(), MAX_MINUTES);
        assert_eq!(policy.suspend_minutes(), MAX_MINUTES);
        // The arrows still work from a value that is not in the list.
        assert_eq!(policy.blank_choice(), BLANK_CHOICES.len() - 1);
        policy.cycle_blank(false);
        assert_eq!(policy.blank_minutes, BLANK_CHOICES[BLANK_CHOICES.len() - 2]);
    }

    #[test]
    fn cycling_stops_at_the_ends_instead_of_wrapping() {
        let mut policy = settings(0, 0, false);
        assert_eq!(policy.blank_choice(), 0);
        policy.cycle_blank(false);
        assert_eq!(policy.blank_minutes, 0, "already at the first choice");
        for _ in 0..BLANK_CHOICES.len() + 3 {
            policy.cycle_blank(true);
        }
        assert_eq!(policy.blank_minutes, *BLANK_CHOICES.last().unwrap());
        policy.cycle_blank(false);
        assert_eq!(policy.blank_minutes, BLANK_CHOICES[BLANK_CHOICES.len() - 2]);
    }

    #[test]
    fn a_suspend_before_the_blank_is_flagged() {
        assert!(!settings(10, 30, false).suspend_before_blank());
        assert!(settings(10, 5, false).suspend_before_blank());
        assert!(
            !settings(0, 5, false).suspend_before_blank(),
            "no blank at all"
        );
        assert!(
            !settings(10, 10, false).suspend_before_blank(),
            "equal is fine"
        );
    }

    #[test]
    fn the_policy_round_trips_through_json() {
        let policy = settings(5, 20, true);
        let json = serde_json::to_string(&policy).unwrap();
        let back: PowerSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, policy);
        // And an older settings file without a `power` key gets the defaults.
        let old: PowerSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(old, PowerSettings::default());
    }

    #[test]
    fn can_suspend_accepts_only_yes_and_challenge() {
        assert!(parse_can_suspend("yes"));
        assert!(parse_can_suspend("challenge"));
        assert!(!parse_can_suspend("no"));
        assert!(!parse_can_suspend("na"));
        assert!(!parse_can_suspend(""));
    }
}
