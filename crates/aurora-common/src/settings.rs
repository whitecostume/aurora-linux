//! Shared Aurora appearance settings.
//!
//! The settings app writes this file; the compositor and shell poll its mtime
//! so changes apply without a restart.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::PathBuf,
    time::SystemTime,
};

use serde::{Deserialize, Serialize};

pub mod data;
mod storage;

// A newer system can add a spelling to a string enum. Invalid JSON types
// still fail the entire read so the original is protected.
fn compatible_enum<'de, D, T>(de: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let name = String::deserialize(de)?;
    Ok(serde_json::from_value(serde_json::Value::String(name)).unwrap_or_default())
}

// The accent tables live in `theme.rs` with the rest of the design tokens;
// they are re-exported here because every caller imports them from this module.
pub use crate::theme::{ACCENTS, ACCENTS_LIGHT};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
    pub dark: bool,
    pub accent: usize,
    /// Opt into seamless variable refresh on fullscreen DRM outputs.
    pub fullscreen_vrr: bool,
    pub reduce_motion: bool,
    pub reduce_transparency: bool,
    pub high_contrast: bool,
    pub text_size: TextSize,
    pub dock: DockSettings,
    /// Hide the top ribbon while a window is maximized and reclaim its 32 px
    /// band for the maximized window, revealing it on top-edge dwell.
    pub hide_topbar_on_maximize: bool,
    pub clipboard_history: bool,
    /// Which wallpaper the desktop draws. `Auto` follows `dark`.
    #[serde(deserialize_with = "compatible_enum")]
    pub wallpaper: Wallpaper,
    /// A single managed basename, relative to the private wallpapers directory.
    pub custom_wallpaper: Option<PathBuf>,
    #[serde(deserialize_with = "compatible_enum")]
    pub wallpaper_fit: WallpaperFit,
    pub lock_wallpaper_sync: bool,
    /// Do not disturb: incoming notifications are recorded but not shown.
    pub dnd: bool,
    /// Interface language. First-party clients read this file, so changing it
    /// updates the next paint without a restart; third-party apps receive it
    /// through `LANG`/`LANGUAGE` when they start.
    #[serde(deserialize_with = "compatible_enum")]
    pub language: crate::i18n::Language,
    /// Per-output display configuration keyed by output name. The compositor
    /// applies it at startup and rewrites it when a display request succeeds,
    /// so a scale chosen in Settings survives a restart.
    pub displays: Vec<DisplaySetting>,
    /// Pointer speed and acceleration. The compositor applies it through
    /// libinput when it starts and whenever this file changes.
    pub pointer: PointerSettings,
    pub keyboard: KeyboardSettings,
    /// Display blanking and automatic suspend.
    pub power: crate::power::PowerSettings,
    /// What the lock screen shows besides the clock and the password field.
    ///
    /// The lock client reads this file directly (it is a trusted component),
    /// so a change here takes effect the next time the session locks rather
    /// than requiring a lock-client restart.
    pub lock: LockSettings,
    /// The store's catalogue location. Absent means the built-in default, so
    /// an ordinary settings file does not pin a URL that may later change.
    pub store: StoreSettings,
    /// Explicit Dock order. Old accounts inherit the image defaults on first use.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dock_pins: Option<Vec<String>>,
    /// Installed applications explicitly added to the next graphical login.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub startup_apps: BTreeMap<String, bool>,
    /// Approval is scoped to one AppImage or Flatpak installation generation. Absence means ask.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub screenshot_grants: BTreeMap<String, String>,
    /// XDG autostart overrides, keyed by the desktop filename stem.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub disabled_autostart: BTreeSet<String>,
    /// User-editable display name of this device shown in About & Updates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    /// System sound theme, effects volume and per-category toggles (UF40).
    pub sound: SoundSettings,
}

/// XDG sound theme shipped under `/usr/share/sounds/`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SoundTheme {
    #[default]
    Aurora,
    Minimal,
    Silent,
}

impl SoundTheme {
    pub const ALL: [Self; 3] = [Self::Aurora, Self::Minimal, Self::Silent];

    /// Directory name under `/usr/share/sounds/` (or `resources/assets/sounds/`).
    pub const fn dir_name(self) -> &'static str {
        match self {
            Self::Aurora => "aurora",
            Self::Minimal => "aurora-minimal",
            Self::Silent => "aurora-silent",
        }
    }
}

/// System sound preferences (UF40), hot-reloaded on `settings.json` mtime changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoundSettings {
    /// Master toggle for all Aurora system sound effects.
    pub enabled: bool,
    /// Independent system effects volume (0..=100), multiplied into PCM gain.
    pub effects_volume: u8,
    /// Selected sound theme (`aurora`, `minimal`, `silent`).
    #[serde(deserialize_with = "compatible_enum")]
    pub theme: SoundTheme,
    /// Login first-frame Aurora chord.
    pub startup: bool,
    /// Shutdown / restart resolving cadence.
    pub shutdown: bool,
    /// Micro-interaction sounds (clicks, toggles, tabs, menus, volume OSD).
    pub interaction: bool,
    /// Notification, urgent alert and AI approval sounds.
    pub notifications: bool,
    /// System cues (lock/unlock, trash, screenshot, peripherals, power).
    pub system_events: bool,
    /// Optional richer window/workspace transition sounds (off by default).
    pub rich_animations: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for SoundSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            effects_volume: 80,
            theme: SoundTheme::Aurora,
            startup: true,
            shutdown: true,
            interaction: true,
            notifications: true,
            system_events: true,
            rich_animations: false,
            extra: BTreeMap::new(),
        }
    }
}

impl SoundSettings {
    pub fn clamped_volume(&self) -> u8 {
        self.effects_volume.min(100)
    }
}

#[derive(Clone, Copy, Hash, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DockPosition {
    #[default]
    Left,
    Bottom,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DockSettings {
    #[serde(deserialize_with = "compatible_enum")]
    pub position: DockPosition,
    /// Percentage of the Studio Dock's logical size, independent of output scale.
    pub size: u16,
    pub hide_on_maximize: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl DockSettings {
    // dock-v2.js: normalize only for display so unknown values round-trip.
    pub fn percent(&self) -> u16 {
        (self.size.clamp(80, 120) + 5) / 10 * 10
    }

    pub fn ratio(&self) -> f32 {
        f32::from(self.percent()) / 100.0
    }

    pub fn thickness(&self) -> i32 {
        (crate::theme::METRICS.dock_w as f32 * self.ratio()).round() as i32
    }

    pub fn reserve(&self) -> i32 {
        self.thickness() + crate::theme::METRICS.dock_left + 12
    }
}

impl Default for DockSettings {
    fn default() -> Self {
        Self {
            position: DockPosition::Left,
            size: 100,
            hide_on_maximize: true,
            extra: BTreeMap::new(),
        }
    }
}

/// UI text size as a percentage of the unscaled layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "u16", into = "u16")]
pub enum TextSize {
    Normal,
    #[default]
    Large,
    Larger,
}

impl TextSize {
    pub const ALL: [Self; 3] = [Self::Normal, Self::Large, Self::Larger];

    pub fn factor(self) -> f32 {
        f32::from(u16::from(self)) / 100.0
    }
}

impl From<u16> for TextSize {
    fn from(percent: u16) -> Self {
        match percent {
            125 => Self::Large,
            150 => Self::Larger,
            _ => Self::Normal,
        }
    }
}

impl From<TextSize> for u16 {
    fn from(size: TextSize) -> Self {
        match size {
            TextSize::Normal => 100,
            TextSize::Large => 125,
            TextSize::Larger => 150,
        }
    }
}

/// What the lock screen shows besides the clock and the password field.
///
/// The design's 锁屏 page groups these as "锁屏内容": a media card, a
/// notification summary and the user dots. All three default to on, which is
/// what the design shows; turning one off removes the card rather than
/// greying it out, because a lock screen has nothing else to say about it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LockSettings {
    /// Show the media card at the bottom left.
    pub media: bool,
    /// Show the notification summary at the bottom right.
    pub notifications: bool,
    /// Show the other local accounts' dots.
    pub users: bool,
}

impl Default for LockSettings {
    fn default() -> Self {
        Self {
            media: true,
            notifications: true,
            users: true,
        }
    }
}

/// One calendar event.
///
/// `date` is `YYYY-MM-DD` rather than a `SystemTime` so a hand-written settings
/// file is readable and a time zone cannot move the event to the wrong day.
/// `start`/`end` are `HH:MM`; an empty `end` is a point-in-time event, which is
/// what the design's second row ("18:00 · Aurora 41.2") is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CalendarEvent {
    pub title: String,
    pub date: String,
    pub start: String,
    pub end: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarSeries {
    pub id: u64,
    #[serde(flatten)]
    pub event: CalendarEvent,
    #[serde(default)]
    pub zone: String,
    #[serde(default, deserialize_with = "compatible_enum")]
    pub repeat: CalendarRepeat,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalendarRepeat {
    #[default]
    None,
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

pub enum CalendarEdit {
    New,
    Series(CalendarSeries),
    Legacy(CalendarEvent),
}

impl CalendarEvent {
    /// The event's date, or `None` when it is not a valid `YYYY-MM-DD`.
    ///
    /// A malformed date is skipped rather than treated as 1 January: a typo in
    /// the settings file should not put an event on a day nobody asked for.
    pub fn day(&self) -> Option<(i32, u32, u32)> {
        let mut parts = self.date.split('-');
        let year = parts.next()?.parse::<i32>().ok()?;
        let month = parts.next()?.parse::<u32>().ok()?;
        let day = parts.next()?.parse::<u32>().ok()?;
        if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        Some((year, month, day))
    }

    /// The one-line time range the flyout shows under the title.
    pub fn time_label(&self) -> String {
        match (self.start.is_empty(), self.end.is_empty()) {
            (true, _) => String::new(),
            (false, true) => self.start.clone(),
            (false, false) => format!("{} – {}", self.start, self.end),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoreSettings {
    /// Catalogue URL override. Empty means the built-in default.
    pub url: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WallpaperFit {
    #[default]
    Fill,
    Fit,
    Stretch,
    Center,
}

/// Which Studio wallpaper the desktop paints.
///
/// `Auto` is the default so a theme switch also swaps the wallpaper without
/// the user having to set it twice; the explicit variants let someone run a
/// light desktop with the dark wallpaper, which the design allows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Wallpaper {
    #[default]
    Auto,
    Dark,
    Light,
}

impl Wallpaper {
    /// Resolve to the wallpaper that should actually be drawn.
    pub fn is_dark(self, dark: bool) -> bool {
        match self {
            Wallpaper::Auto => dark,
            Wallpaper::Dark => true,
            Wallpaper::Light => false,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Wallpaper::Auto => "Follow theme",
            Wallpaper::Dark => "Studio Dark",
            Wallpaper::Light => "Studio Light",
        }
    }

    /// The three choices in display order, for a settings row.
    pub const CHOICES: [Wallpaper; 3] = [Wallpaper::Auto, Wallpaper::Dark, Wallpaper::Light];
}

impl StoreSettings {
    pub fn url_override(&self) -> Option<&str> {
        (!self.url.trim().is_empty()).then_some(self.url.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyboardSettings {
    /// Milliseconds before the first repeat, then characters per second.
    pub repeat_delay: i32,
    pub repeat_rate: i32,
}

impl Default for KeyboardSettings {
    fn default() -> Self {
        Self {
            repeat_delay: 500,
            repeat_rate: 30,
        }
    }
}

impl KeyboardSettings {
    pub fn normalized(self) -> Self {
        Self {
            repeat_delay: (self.repeat_delay.clamp(200, 1000) + 25) / 50 * 50,
            repeat_rate: (self.repeat_rate.clamp(10, 60) + 2) / 5 * 5,
        }
    }
}

/// Pointer configuration, mapped onto libinput's flat/adaptive profiles and
/// its -1..=1 speed scale.
///
/// A slider is a percentage, so the stored value stays in libinput's units and
/// the conversion lives here, where it is unit tested: a settings file written
/// by hand with `speed: 5` must not escape libinput's range, and `NaN` must not
/// reach a C API.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PointerSettings {
    /// libinput `config_accel_set_speed`: -1 (slowest) to 1 (fastest), 0 being
    /// the device's own default.
    pub speed: f64,
    /// Adaptive (true) is what most people expect from a mouse; flat (false)
    /// is a raw linear response, which some games and drawing tools want.
    pub acceleration: bool,
    /// Natural scrolling ("fingers up, content up"), mapped onto libinput's
    /// `config_scroll_set_natural_scroll_enabled`.
    pub natural_scroll: bool,
    pub mouse_natural_scroll: bool,
    /// Only wheel sources are multiplied. Finger gestures stay one-to-one.
    pub scroll_speed: f64,
    /// Touchpad tap-to-click, mapped onto libinput's `config_tap_set_enabled`.
    pub tap_to_click: bool,
    /// Multi-finger touchpad gestures (3-finger workspace/overview/edge drawer,
    /// 4-finger pinch launcher).
    pub touchpad_gestures: bool,
    /// Natural gesture direction (content follows finger movement).
    pub natural_gestures: bool,
}

pub const POINTER_SPEED_MIN: f64 = -1.0;
pub const POINTER_SPEED_MAX: f64 = 1.0;
/// The slider moves in tenths of libinput's range: 21 positions, with the
/// middle one neutral. Fewer would feel coarse, more cannot be aimed at with
/// a mouse.
pub const POINTER_SPEED_STEPS: i32 = 20;

impl Default for PointerSettings {
    fn default() -> Self {
        Self {
            speed: 0.0,
            acceleration: true,
            natural_scroll: true,
            mouse_natural_scroll: false,
            scroll_speed: 1.0,
            tap_to_click: true,
            touchpad_gestures: true,
            natural_gestures: true,
        }
    }
}

impl PointerSettings {
    pub fn wheel_multiplier(&self) -> f64 {
        if !self.scroll_speed.is_finite() {
            return 1.0;
        }
        (self.scroll_speed.clamp(0.5, 3.0) * 10.0).round() / 10.0
    }

    /// The speed libinput should be given: clamped, with `NaN` treated as
    /// neutral rather than passed through to C.
    pub fn clamped_speed(&self) -> f64 {
        if self.speed.is_nan() {
            return 0.0;
        }
        self.speed.clamp(POINTER_SPEED_MIN, POINTER_SPEED_MAX)
    }

    /// The slider position: where the knob sits on the 0..=20 track, measured
    /// from the slow end.
    pub fn speed_step(&self) -> i32 {
        let fraction =
            (self.clamped_speed() - POINTER_SPEED_MIN) / (POINTER_SPEED_MAX - POINTER_SPEED_MIN);
        (fraction * f64::from(POINTER_SPEED_STEPS)).round() as i32
    }

    /// Move the slider, storing the speed the step means.
    pub fn set_speed_step(&mut self, step: i32) {
        let step = step.clamp(0, POINTER_SPEED_STEPS);
        let fraction = f64::from(step) / f64::from(POINTER_SPEED_STEPS);
        self.speed = POINTER_SPEED_MIN + fraction * (POINTER_SPEED_MAX - POINTER_SPEED_MIN);
    }

    /// The speed as a signed percentage, for the label next to the slider.
    pub fn speed_percent(&self) -> i32 {
        (self.clamped_speed() * 100.0).round() as i32
    }

    /// The label the settings page shows.
    pub fn speed_label(&self) -> String {
        let percent = self.speed_percent();
        if percent == 0 {
            "Normal".to_string()
        } else {
            format!("{percent:+}%")
        }
    }

    pub fn acceleration_label(&self) -> &'static str {
        if self.acceleration {
            "Adaptive"
        } else {
            "Flat"
        }
    }

    /// Whether this differs from the defaults, so the compositor can log a
    /// non-default configuration and a test can assert on it.
    pub fn is_default(&self) -> bool {
        self.clamped_speed() == 0.0 && self.acceleration
    }
}

/// One output's remembered configuration. Only the fields the user can change
/// are stored; mode and scale fall back to the connector's own defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DisplaySetting {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// Physical mode size, when the user picked one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode_width: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode_height: Option<i32>,
    /// Desktop position, when the user rearranged the outputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<i32>,
}

impl Settings {
    /// The remembered entry for an output, if any.
    pub fn display(&self, name: &str) -> Option<&DisplaySetting> {
        self.displays.iter().find(|display| display.name == name)
    }

    /// Insert or update an output's entry.
    pub fn set_display(&mut self, name: &str, update: impl FnOnce(&mut DisplaySetting)) {
        if let Some(entry) = self.displays.iter_mut().find(|entry| entry.name == name) {
            update(entry);
            return;
        }
        let mut entry = DisplaySetting {
            name: name.to_string(),
            scale: None,
            mode_width: None,
            mode_height: None,
            x: None,
            y: None,
        };
        update(&mut entry);
        self.displays.push(entry);
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            extra: BTreeMap::new(),
            dark: true,
            // The redesign's signature accent is mint (index 2). A settings
            // file written by an older build keeps whatever index it stored;
            // only a fresh install starts on mint. See plan Q8.
            accent: 2,
            fullscreen_vrr: false,
            reduce_motion: false,
            dock: DockSettings::default(),
            hide_topbar_on_maximize: true,
            reduce_transparency: false,
            high_contrast: false,
            text_size: TextSize::default(),
            clipboard_history: false,
            wallpaper: Wallpaper::default(),
            custom_wallpaper: None,
            wallpaper_fit: WallpaperFit::Fill,
            lock_wallpaper_sync: true,
            dnd: false,
            language: crate::i18n::Language::ZhCn,
            displays: Vec::new(),
            pointer: PointerSettings::default(),
            keyboard: KeyboardSettings::default(),
            power: crate::power::PowerSettings::default(),
            lock: LockSettings::default(),
            store: StoreSettings::default(),
            dock_pins: None,
            startup_apps: Default::default(),
            screenshot_grants: Default::default(),
            disabled_autostart: Default::default(),
            device_name: None,
            sound: SoundSettings::default(),
        }
    }
}

impl Settings {
    pub fn path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
        Some(base.join("aurora").join("settings.json"))
    }

    pub fn opaque_panels(&self) -> bool {
        self.high_contrast || self.reduce_transparency
    }

    pub fn set_high_contrast(enabled: bool) -> io::Result<()> {
        Self::edit(|settings| {
            settings.high_contrast = enabled;
            Ok(())
        })
    }

    pub fn set_text_size(size: TextSize) -> io::Result<()> {
        Self::edit(|settings| {
            settings.text_size = size;
            Ok(())
        })
    }

    pub fn edit_startup_apps(
        change: impl FnOnce(&mut BTreeMap<String, bool>, &mut BTreeSet<String>) -> io::Result<()>,
    ) -> io::Result<()> {
        Self::edit(|settings| change(&mut settings.startup_apps, &mut settings.disabled_autostart))
    }

    pub fn save_display(name: &str, update: impl FnOnce(&mut DisplaySetting)) -> io::Result<()> {
        Self::edit(|settings| {
            settings.set_display(name, update);
            Ok(())
        })
    }

    pub fn set_clipboard_history(enabled: bool) -> io::Result<()> {
        Self::edit(|settings| {
            settings.clipboard_history = enabled;
            Ok(())
        })
    }

    pub fn mtime() -> Option<SystemTime> {
        Self::path()
            .and_then(|path| fs::metadata(path).ok())
            .and_then(|metadata| metadata.modified().ok())
    }

    pub fn accent_rgb(&self, dark: bool) -> [u8; 3] {
        let table = if dark { ACCENTS } else { ACCENTS_LIGHT };
        table[self.accent.min(table.len() - 1)]
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FilePlaces {
    pub starred: Vec<PathBuf>,
    pub recent: Vec<RecentFile>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecentFile {
    pub path: PathBuf,
    pub opened: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accessibility_preferences_default_and_round_trip_as_percentages() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(old.text_size, TextSize::Large);
        assert!(!old.high_contrast);
        assert!(!old.opaque_panels());
        for size in TextSize::ALL {
            let json = format!(
                r#"{{"high_contrast":true,"text_size":{}}}"#,
                u16::from(size)
            );
            let settings: Settings = serde_json::from_str(&json).unwrap();
            assert_eq!(settings.text_size, size);
            assert!(settings.opaque_panels());
            assert!(!settings.reduce_transparency);
            assert_eq!(
                serde_json::to_value(settings).unwrap()["text_size"],
                u16::from(size)
            );
        }
    }

    #[test]
    fn a_calendar_event_skips_a_malformed_date() {
        // A typo must not put an event on 1 January.
        let good = CalendarEvent {
            title: "设计评审".to_string(),
            date: "2026-12-04".to_string(),
            start: "16:00".to_string(),
            end: "17:00".to_string(),
        };
        assert_eq!(good.day(), Some((2026, 12, 4)));
        assert_eq!(good.time_label(), "16:00 – 17:00");
        for bad in [
            "",
            "2026-12",
            "2026-13-01",
            "2026-12-32",
            "2026-12-04-1",
            "x-y-z",
        ] {
            let event = CalendarEvent {
                date: bad.to_string(),
                ..CalendarEvent::default()
            };
            assert_eq!(event.day(), None, "{bad:?} parsed as a date");
        }
    }

    #[test]
    fn an_event_without_an_end_shows_only_its_start() {
        let point = CalendarEvent {
            date: "2026-12-04".to_string(),
            start: "18:00".to_string(),
            ..CalendarEvent::default()
        };
        assert_eq!(point.time_label(), "18:00");
        let untimed = CalendarEvent {
            date: "2026-12-04".to_string(),
            ..CalendarEvent::default()
        };
        assert_eq!(untimed.time_label(), "");
    }

    #[test]
    fn pointer_speed_is_clamped_and_nan_is_neutral() {
        let mut pointer = PointerSettings::default();
        assert_eq!(pointer.clamped_speed(), 0.0);
        pointer.speed = 5.0;
        assert_eq!(pointer.clamped_speed(), 1.0, "out of range clamps high");
        pointer.speed = -5.0;
        assert_eq!(pointer.clamped_speed(), -1.0, "out of range clamps low");
        pointer.speed = f64::NAN;
        assert_eq!(pointer.clamped_speed(), 0.0, "NaN must not reach libinput");
    }

    #[test]
    fn the_slider_and_the_speed_round_trip() {
        let mut pointer = PointerSettings::default();
        assert_eq!(pointer.speed_step(), 10, "defaults to the middle");
        for step in 0..=POINTER_SPEED_STEPS {
            pointer.set_speed_step(step);
            assert_eq!(pointer.speed_step(), step, "step {step} round-trips");
        }
        pointer.set_speed_step(-5);
        assert_eq!(pointer.speed, -1.0, "steps below zero clamp to slowest");
        pointer.set_speed_step(99);
        assert_eq!(pointer.speed, 1.0, "steps above the track clamp to fastest");
    }

    #[test]
    fn speeds_become_readable_labels() {
        let mut pointer = PointerSettings::default();
        assert_eq!(pointer.speed_label(), "Normal");
        assert_eq!(pointer.speed_percent(), 0);
        pointer.speed = 0.5;
        assert_eq!(pointer.speed_label(), "+50%");
        pointer.speed = -0.25;
        assert_eq!(pointer.speed_label(), "-25%");
    }

    #[test]
    fn acceleration_profile_names_itself() {
        let mut pointer = PointerSettings::default();
        assert_eq!(pointer.acceleration_label(), "Adaptive");
        assert!(pointer.is_default());
        pointer.acceleration = false;
        assert_eq!(pointer.acceleration_label(), "Flat");
        assert!(!pointer.is_default(), "flat is not the default");
    }

    #[test]
    fn an_old_settings_file_without_pointer_still_loads() {
        // Files written before N15 have no `pointer` key; the struct-level
        // `#[serde(default)]` must fill it in rather than fail the load and
        // silently reset the user's theme.
        let json = r#"{"dark":false,"accent":2,"reduce_motion":true,"displays":[]}"#;
        let settings: Settings = serde_json::from_str(json).expect("an old file loads");
        assert!(!settings.dark);
        assert_eq!(settings.accent, 2);
        assert_eq!(settings.pointer, PointerSettings::default());
        assert_eq!(settings.language, crate::i18n::Language::ZhCn);
    }

    #[test]
    fn the_language_uses_its_bcp47_spelling_on_disk() {
        // The file is read by third-party session tooling too, so the value is
        // the BCP-47 tag rather than the Rust variant name.
        let settings = Settings {
            language: crate::i18n::Language::En,
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert!(json.contains("\"language\":\"en\""));
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.language, crate::i18n::Language::En);
        let zh = json.replace("\"language\":\"en\"", "\"language\":\"zh-CN\"");
        let back: Settings = serde_json::from_str(&zh).unwrap();
        assert_eq!(back.language, crate::i18n::Language::ZhCn);
    }

    #[test]
    fn a_hand_written_speed_survives_a_round_trip() {
        let mut settings = Settings::default();
        settings.pointer.speed = 0.35;
        settings.pointer.acceleration = false;
        let json = serde_json::to_string(&settings).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.pointer, settings.pointer);
    }

    #[test]
    fn a_fresh_install_starts_on_mint() {
        let settings = Settings::default();
        assert_eq!(settings.accent, 2, "the redesign's default is mint");
        assert_eq!(settings.accent_rgb(true), [0x3D, 0xDB, 0xA0]);
        assert_eq!(
            settings.accent_rgb(false),
            [0x0E, 0x9B, 0x6C],
            "the light theme uses the darker mint so text stays readable"
        );
    }

    #[test]
    fn an_existing_accent_choice_is_not_overwritten() {
        // Someone who picked blue before the redesign must stay on blue: the
        // default only applies to a file with no `accent` key at all.
        let json = r#"{"dark":true,"accent":0}"#;
        let settings: Settings = serde_json::from_str(json).expect("old file loads");
        assert_eq!(settings.accent, 0);
        assert_eq!(settings.accent_rgb(true), [0x40, 0x6E, 0xFF]);
    }

    #[test]
    fn wallpaper_and_dnd_default_and_round_trip() {
        let mut settings = Settings::default();
        assert_eq!(settings.wallpaper_fit, WallpaperFit::Fill);
        assert!(settings.lock_wallpaper_sync && settings.custom_wallpaper.is_none());
        assert_eq!(settings.wallpaper, Wallpaper::Auto);
        assert!(!settings.dnd);
        assert!(
            settings.wallpaper.is_dark(true),
            "auto follows a dark theme"
        );
        assert!(!settings.wallpaper.is_dark(false));

        settings.wallpaper = Wallpaper::Light;
        settings.dark = true;
        assert!(!settings.wallpaper.is_dark(true), "an explicit pick wins");

        settings.custom_wallpaper = Some("my image.webp".into());
        settings.wallpaper_fit = WallpaperFit::Fit;
        settings.lock_wallpaper_sync = false;
        settings.dnd = true;
        let json = serde_json::to_string(&settings).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.wallpaper, Wallpaper::Light);
        assert_eq!(back.custom_wallpaper, settings.custom_wallpaper);
        assert_eq!(back.wallpaper_fit, WallpaperFit::Fit);
        assert!(!back.lock_wallpaper_sync);
        assert!(back.dnd);
        assert!(
            json.contains("\"wallpaper\":\"light\""),
            "the field is kebab-case on disk: {json}"
        );
    }

    #[test]
    fn a_settings_file_from_before_the_redesign_still_loads() {
        // No `wallpaper`, no `dnd`, no `pointer` — every missing key takes its
        // default rather than failing the parse and resetting the theme.
        let json = r#"{"dark":false,"accent":1,"reduce_motion":true,"reduce_transparency":true,"displays":[]}"#;
        let settings: Settings = serde_json::from_str(json).expect("pre-P0 file loads");
        assert!(!settings.dark);
        assert!(settings.pointer.natural_scroll);
        assert!(settings.pointer.tap_to_click);

        let legacy_pointer: PointerSettings =
            serde_json::from_str(r#"{"speed":0.25,"acceleration":false}"#).unwrap();
        assert!(legacy_pointer.natural_scroll);
        assert!(legacy_pointer.tap_to_click);
        assert!(!legacy_pointer.mouse_natural_scroll);
        assert_eq!(legacy_pointer.wheel_multiplier(), 1.0);
        assert_eq!(settings.keyboard, KeyboardSettings::default());
        assert_eq!(
            KeyboardSettings {
                repeat_rate: 99,
                repeat_delay: -1
            }
            .normalized(),
            KeyboardSettings {
                repeat_rate: 60,
                repeat_delay: 200
            }
        );
        for (scroll_speed, expected) in [(0.0, 0.5), (2.28, 2.3), (8.0, 3.0), (f64::NAN, 1.0)] {
            assert_eq!(
                PointerSettings {
                    scroll_speed,
                    ..Default::default()
                }
                .wheel_multiplier(),
                expected
            );
        }

        let custom = PointerSettings {
            speed: -0.25,
            acceleration: false,
            natural_scroll: false,
            mouse_natural_scroll: true,
            scroll_speed: 1.5,
            tap_to_click: false,
            touchpad_gestures: false,
            natural_gestures: false,
        };
        let encoded = serde_json::to_string(&custom).unwrap();
        let decoded: PointerSettings = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, custom);
        assert_eq!(settings.accent, 1);
        assert!(settings.reduce_motion);
        assert!(settings.reduce_transparency);
        assert_eq!(settings.wallpaper, Wallpaper::Auto);
        assert!(!settings.dnd);
        assert_eq!(settings.sound, SoundSettings::default());
    }

    #[test]
    fn sound_settings_default_and_round_trip() {
        let mut settings = Settings::default();
        assert!(settings.sound.enabled);
        assert_eq!(settings.sound.effects_volume, 80);
        assert_eq!(settings.sound.theme, SoundTheme::Aurora);
        assert!(settings.sound.startup);
        assert!(settings.sound.shutdown);
        assert!(settings.sound.interaction);
        assert!(settings.sound.notifications);
        assert!(settings.sound.system_events);
        assert!(!settings.sound.rich_animations);

        settings.sound.theme = SoundTheme::Minimal;
        settings.sound.effects_volume = 55;
        settings.sound.rich_animations = true;
        settings.sound.interaction = false;
        let json = serde_json::to_string(&settings).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.sound, settings.sound);

        // Unknown theme spelling degrades gracefully to the default theme.
        let future: SoundSettings = serde_json::from_str(r#"{"theme":"ocean"}"#).unwrap();
        assert_eq!(future.theme, SoundTheme::Aurora);
    }
}
