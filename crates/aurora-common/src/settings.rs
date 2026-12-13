//! Shared Aurora appearance settings.
//!
//! The settings app writes this file; the compositor and shell poll its mtime
//! so changes apply without a restart.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde::{Deserialize, Serialize};

// The accent tables live in `theme.rs` with the rest of the design tokens;
// they are re-exported here because every caller imports them from this module.
pub use crate::theme::{ACCENTS, ACCENTS_LIGHT};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub file_places: FilePlaces,
    pub dark: bool,
    pub accent: usize,
    pub reduce_motion: bool,
    pub reduce_transparency: bool,
    pub high_contrast: bool,
    pub text_size: TextSize,
    pub hide_dock_on_maximize: bool,
    pub clipboard_history: bool,
    /// Which wallpaper the desktop draws. `Auto` follows `dark`.
    pub wallpaper: Wallpaper,
    /// Do not disturb: incoming notifications are recorded but not shown.
    pub dnd: bool,
    /// Interface language. First-party clients read this file, so changing it
    /// updates the next paint without a restart; third-party apps receive it
    /// through `LANG`/`LANGUAGE` when they start.
    pub language: crate::i18n::Language,
    /// Per-output display configuration keyed by output name. The compositor
    /// applies it at startup and rewrites it when a display request succeeds,
    /// so a scale chosen in Settings survives a restart.
    pub displays: Vec<DisplaySetting>,
    /// Pointer speed and acceleration. The compositor applies it through
    /// libinput when it starts and whenever this file changes.
    pub pointer: PointerSettings,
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
    /// Calendar events written before the standalone app was introduced.
    pub calendar: Vec<CalendarEvent>,
    /// Editable events and recurring series created in Calendar.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub calendar_series: Vec<CalendarSeries>,
    /// How often each application has been launched, keyed by desktop id.
    ///
    /// The launcher's "常用" chip sorts by this. It lives here rather than in a
    /// private file because the settings file is already the one piece of
    /// per-user state every Aurora component reads, and `serde(default)` means
    /// an older file without the field loads unchanged.
    pub launches: std::collections::HashMap<String, u32>,
    /// Explicit Dock order. Old accounts inherit the image defaults on first use.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dock_pins: Option<Vec<String>>,
    /// Installed applications explicitly added to the next graphical login.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub startup_apps: BTreeMap<String, bool>,
    /// XDG autostart overrides, keyed by the desktop filename stem.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub disabled_autostart: BTreeSet<String>,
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
    #[serde(default)]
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
        }
    }
}

impl PointerSettings {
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
            file_places: FilePlaces::default(),
            dark: true,
            // The redesign's signature accent is mint (index 2). A settings
            // file written by an older build keeps whatever index it stored;
            // only a fresh install starts on mint. See plan Q8.
            accent: 2,
            reduce_motion: false,
            hide_dock_on_maximize: true,
            reduce_transparency: false,
            high_contrast: false,
            text_size: TextSize::default(),
            clipboard_history: false,
            wallpaper: Wallpaper::default(),
            dnd: false,
            language: crate::i18n::Language::ZhCn,
            displays: Vec::new(),
            pointer: PointerSettings::default(),
            power: crate::power::PowerSettings::default(),
            lock: LockSettings::default(),
            store: StoreSettings::default(),
            calendar: Vec::new(),
            calendar_series: Vec::new(),
            launches: std::collections::HashMap::new(),
            dock_pins: None,
            startup_apps: Default::default(),
            disabled_autostart: Default::default(),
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

    pub fn load() -> Self {
        Self::path()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = Self::edit(|stored| {
            let file_places = std::mem::take(&mut stored.file_places);
            let clipboard_history = stored.clipboard_history;
            let high_contrast = stored.high_contrast;
            let text_size = stored.text_size;
            let calendar = std::mem::take(&mut stored.calendar);
            let calendar_series = std::mem::take(&mut stored.calendar_series);
            let displays = std::mem::take(&mut stored.displays);
            let startup_apps = std::mem::take(&mut stored.startup_apps);
            let disabled_autostart = std::mem::take(&mut stored.disabled_autostart);
            *stored = self.clone();
            // The shell and Settings keep this struct in memory. Preserve
            // independently edited state even if their copy is stale.
            stored.file_places = file_places;
            stored.clipboard_history = clipboard_history;
            stored.high_contrast = high_contrast;
            stored.text_size = text_size;
            stored.calendar = calendar;
            stored.calendar_series = calendar_series;
            stored.displays = displays;
            stored.startup_apps = startup_apps;
            stored.disabled_autostart = disabled_autostart;
            Ok(())
        });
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

    pub fn save_calendar_series(
        edit: &CalendarEdit,
        event: CalendarEvent,
        zone: String,
        repeat: CalendarRepeat,
    ) -> io::Result<()> {
        Self::edit(|settings| settings.write_calendar_series(edit, event, zone, repeat))
    }

    fn write_calendar_series(
        &mut self,
        edit: &CalendarEdit,
        event: CalendarEvent,
        zone: String,
        repeat: CalendarRepeat,
    ) -> io::Result<()> {
        let changed = || io::Error::other("the calendar event changed in another window");
        if let CalendarEdit::Series(original) = edit {
            let current = self
                .calendar_series
                .iter_mut()
                .find(|item| *item == original);
            let current = current.ok_or_else(changed)?;
            *current = CalendarSeries {
                id: original.id,
                event,
                zone,
                repeat,
            };
            return Ok(());
        }
        let id = self
            .calendar_series
            .iter()
            .map(|item| item.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| io::Error::other("calendar event IDs exhausted"))?;
        if let CalendarEdit::Legacy(original) = edit {
            let index = self
                .calendar
                .iter()
                .position(|item| item == original)
                .ok_or_else(changed)?;
            self.calendar.remove(index);
        }
        self.calendar_series.push(CalendarSeries {
            id,
            event,
            zone,
            repeat,
        });
        Ok(())
    }

    pub fn set_clipboard_history(enabled: bool) -> io::Result<()> {
        Self::edit(|settings| {
            settings.clipboard_history = enabled;
            Ok(())
        })
    }

    pub fn set_file_starred(path: &Path, starred: bool) -> io::Result<()> {
        Self::edit(|settings| {
            let paths = &mut settings.file_places.starred;
            paths.retain(|existing| existing != path);
            if starred {
                paths.push(path.to_owned());
            }
            Ok(())
        })
    }

    pub fn record_recent_file(path: &Path) -> io::Result<()> {
        Self::edit(|settings| {
            let paths = &mut settings.file_places.recent;
            paths.retain(|existing| existing.path != path);
            paths.insert(
                0,
                RecentFile {
                    path: path.to_owned(),
                    opened: SystemTime::now()
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs(),
                },
            );
            paths.truncate(200);
            Ok(())
        })
    }

    fn edit(change: impl FnOnce(&mut Self) -> io::Result<()>) -> io::Result<()> {
        let path = Self::path().ok_or_else(|| io::Error::other("settings path is unavailable"))?;
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("settings directory is unavailable"))?;
        fs::create_dir_all(parent)?;
        // Lock a stable inode: the settings file itself is atomically replaced.
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(parent.join("settings.lock"))?;
        lock.lock()?;
        let mut settings = Self::load();
        change(&mut settings)?;
        let temp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(temp.as_file(), &settings)?;
        temp.persist(path)?;
        Ok(())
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
    fn launch_counts_round_trip_and_older_files_still_load() {
        let mut settings = Settings::default();
        assert!(
            settings.launches.is_empty(),
            "a fresh account has no history"
        );
        settings.launches.insert("org.aurora.Files".to_string(), 7);
        let json = serde_json::to_string(&settings).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.launches.get("org.aurora.Files"), Some(&7));

        // A file written before the field existed must not fail to load; the
        // whole point of putting it here was that `serde(default)` covers it.
        let old = r#"{"dark":true,"accent":2,"reduce_motion":false,"displays":[]}"#;
        let loaded: Settings = serde_json::from_str(old).unwrap();
        assert!(loaded.launches.is_empty());
        assert_eq!(loaded.accent, 2, "the rest of the file still applies");
    }

    #[test]
    fn wallpaper_and_dnd_default_and_round_trip() {
        let mut settings = Settings::default();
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

        settings.dnd = true;
        let json = serde_json::to_string(&settings).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.wallpaper, Wallpaper::Light);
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
        assert_eq!(settings.accent, 1);
        assert!(settings.reduce_motion);
        assert!(settings.reduce_transparency);
        assert_eq!(settings.wallpaper, Wallpaper::Auto);
        assert!(!settings.dnd);
    }
}
