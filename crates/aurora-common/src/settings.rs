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
mod tests;
