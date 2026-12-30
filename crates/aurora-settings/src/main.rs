//! Aurora Settings — a small first-party application rendered with
//! `aurora-text` into a wl_shm buffer.
//!
//! The page is composed at the design's 1120×720 reference size and scaled
//! into whatever window the compositor gives it (see `layout::zoom`), so a
//! fixed page keeps its geometry as the window shrinks. The permissions list
//! can grow beyond the reference page and scrolls within its content column.

mod about_view;
mod accessibility;
mod account_ime;
mod account_view;
mod accounts;
mod display;
mod hardware;
mod input_devices;
mod input_method;
mod layout;
mod machine;
mod paper;
mod power_profile;
mod printers;
mod reflow;
mod sound;
mod sound_view;
mod startup_apps;
mod system_storage;
mod widgets;

use std::{
    collections::BTreeSet,
    env, fs,
    os::unix::fs::FileTypeExt,
    path::PathBuf,
    process::Command,
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use aurora_appd::{AppId, AppPolicy, AppSpace, AuditLog};
use aurora_common::i18n::{self, Language};

mod tr {
    include!(concat!(env!("OUT_DIR"), "/i18n_settings.rs"));

    pub fn page_title(id: aurora_common::pages::PageId) -> String {
        use aurora_common::pages::PageId;
        match id {
            PageId::Accessibility
            | PageId::Accounts
            | PageId::InputMethod
            | PageId::Drivers
            | PageId::Startup
            | PageId::Storage
            | PageId::Printers => aurora_i18n::page_label(id),
            PageId::Appearance => t(Key::PageAppearanceTitle),
            PageId::Wallpaper => t(Key::PageWallpaperTitle),
            PageId::Lock => t(Key::PageLockTitle),
            PageId::Display => t(Key::PageDisplayTitle),
            PageId::Pointer => t(Key::PagePointerTitle),
            PageId::Keyboard => t(Key::PageKeyboardTitle),
            PageId::Sound => t(Key::PageSoundTitle),
            PageId::Power => t(Key::PagePowerTitle),
            PageId::Updates => t(Key::PageUpdatesTitle),
            PageId::Network => t(Key::PageNetworkTitle),
            PageId::Bluetooth => t(Key::PageBluetoothTitle),
            PageId::Permissions => t(Key::PagePermissionsTitle),
            PageId::Defaults => t(Key::PageDefaultsTitle),
            PageId::About => t(Key::PageAboutTitle),
            PageId::Language => t(Key::PageLanguageTitle),
        }
    }

    pub fn page_subtitle(id: aurora_common::pages::PageId) -> String {
        use aurora_common::pages::PageId;
        match id {
            PageId::InputMethod => t(Key::ImeSubtitle),
            PageId::Drivers => t(Key::PageDriversSubtitle),
            PageId::Printers => t(Key::PagePrintersSubtitle),
            PageId::Startup => t(Key::PageStartupSubtitle),
            PageId::Storage => t(Key::PageStorageSubtitle),
            PageId::Accessibility => String::new(),
            PageId::Appearance => t(Key::PageAppearanceSubtitle),
            PageId::Wallpaper => t(Key::PageWallpaperSubtitle),
            PageId::Lock => t(Key::PageLockSubtitle),
            PageId::Accounts => t(Key::AccountsSubtitle),
            PageId::Display => t(Key::PageDisplaySubtitle),
            PageId::Pointer => t(Key::PagePointerSubtitle),
            PageId::Keyboard => t(Key::PageKeyboardSubtitle),
            PageId::Sound => t(Key::PageSoundSubtitle),
            PageId::Power => t(Key::PagePowerSubtitle),
            PageId::Updates => t(Key::PageUpdatesSubtitle),
            PageId::Network => t(Key::PageNetworkSubtitle),
            PageId::Bluetooth => t(Key::PageBluetoothSubtitle),
            PageId::Permissions => t(Key::PagePermissionsSubtitle),
            PageId::Defaults => t(Key::PageDefaultsSubtitle),
            PageId::About => t(Key::PageAboutSubtitle),
            PageId::Language => t(Key::PageLanguageSubtitle),
        }
    }
}
use aurora_common::ipc::{
    CONTROL_SOCKET_NAME, ControlRequest, ControlResponse, DisplayMode, OutputInfo, control_call,
};
use aurora_common::pages;
use aurora_common::settings::{Settings, TextSize};
use aurora_net::nm::{NetworkManager, Status as NetworkStatus};
use aurora_text::{
    InputRect, InputStyle, TextColor, TextInput, TextRenderer, TextStyle, TextWeight, WEIGHT_BODY,
    WEIGHT_LABEL, WEIGHT_TITLE,
};
use aurora_ui::{
    app::{
        AppConfig, AppContext, AppKeysym as Keysym, AppModifiers as Modifiers, AppOutputInfo,
        AppPointerKind as PointerEventKind, AuroraApp, KeyInput, PointerInput, SceneNode, run_app,
    },
    ime::TextInputSession,
    scene::{GpuPainter, TextAlign},
};
use widgets::Tone;

/// The nav column, taken from `layout` rather than repeated: the rows are laid
/// out against `layout::NAV_W` (240), and a separate 232 here painted the
/// divider 8 px inside the rows' last column.
const SIDEBAR: i32 = layout::NAV_W;

/// The vertical centre of a card row, which the design's `.row` puts 9 px below
/// its top edge plus half of the two-line label/description stack. Used for
/// switches and badges so a control sits on the pair, not on the label alone.
const ROW_MID: i32 = 22;

/// The design's `.monitor`: a 150 px preview panel inside the display card,
/// with a 230×112 screen box and a stand inside it.
const MONITOR_H: i32 = 150;

/// The power page's mode cards: `.theme-prev` is 46 px, plus the 9 px label.
const POWER_MODE_H: i32 = 74;

/// The defaults page's candidate list: a 26 px row per candidate, and the note
/// that sits under the table.
const DEFAULTS_CANDIDATE_H: i32 = 26;
const DEFAULTS_NOTE_H: i32 = 22;

enum SandboxPermission {
    Network(u64),
    Screenshot { path: PathBuf, generation: String },
}

// settings.html bindPermissions uses one connectionRow per switch. Both
// the reference and reflow layouts consume the same ordered actions.
struct SandboxApp {
    id: AppId,
    enabled: bool,
    permission: SandboxPermission,
}

impl SandboxApp {
    fn action(&self) -> Action {
        match self.permission {
            SandboxPermission::Network(_) => Action::AppNetwork(self.id.clone()),
            SandboxPermission::Screenshot { .. } => Action::AppScreenshot(self.id.clone()),
        }
    }
    fn detail(&self) -> String {
        match self.permission {
            SandboxPermission::Network(memory) => tr::one(
                if self.enabled {
                    tr::Key::NetworkPolicyOn
                } else {
                    tr::Key::NetworkPolicyOff
                },
                memory,
            ),
            SandboxPermission::Screenshot { .. } => tr::t(if self.enabled {
                tr::Key::ScreenshotPolicyOn
            } else {
                tr::Key::ScreenshotPolicyOff
            }),
        }
    }
}

struct SandboxSummary {
    total: usize,
    with_network: usize,
    apps: Vec<SandboxApp>,
}

fn load_sandbox_summary() -> SandboxSummary {
    let mut ids = BTreeSet::new();
    for (directory, policies) in [
        (AppSpace::user_directory(), false),
        (AppSpace::flatpak_user_directory(), false),
        (AppPolicy::user_directory(), true),
    ] {
        let Some(entries) = directory.and_then(|path| fs::read_dir(path).ok()) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let id = if policies && kind.is_file() {
                name.strip_suffix(".json")
            } else if !policies && kind.is_dir() {
                Some(name)
            } else {
                None
            };
            if let Some(id) = id {
                ids.insert(id.to_owned());
            }
        }
    }
    let directory = aurora_apps::appimage_dir();
    let registry = aurora_apps::Registry::load_from(&[], directory.as_deref());
    let settings = Settings::load();
    let mut apps = Vec::new();
    let mut total = 0;
    let mut with_network = 0;
    for id in ids.iter().filter_map(|id| AppId::parse(id).ok()) {
        let policy = AppPolicy::resolve(&id, None)
            .map(|resolved| resolved.policy)
            .unwrap_or_default();
        total += 1;
        with_network += usize::from(policy.network);
        apps.push(SandboxApp {
            id: id.clone(),
            enabled: policy.network,
            permission: SandboxPermission::Network(policy.memory_max_mb),
        });
        if let Some(aurora_apps::AppSource::AppImage { path }) =
            registry.get(id.as_str()).map(|entry| &entry.source)
            && let Ok(generation) = aurora_appd::screenshot_grants::generation(path)
        {
            let enabled = aurora_appd::screenshot_grants::matches(&settings, &id, &generation);
            apps.push(SandboxApp {
                id,
                enabled,
                permission: SandboxPermission::Screenshot {
                    path: path.clone(),
                    generation,
                },
            });
        }
    }
    SandboxSummary {
        total,
        with_network,
        apps,
    }
}

fn load_recent_launches() -> Vec<(String, String)> {
    let Some(path) = AuditLog::path() else {
        return Vec::new();
    };
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|entry| {
            Some((
                entry.get("id")?.as_str()?.to_string(),
                entry.get("program")?.as_str()?.to_string(),
            ))
        })
        .take(3)
        .collect()
}

/// One display as reported by the compositor through `wl_output`.
#[derive(PartialEq)]
struct DisplayInfo {
    name: String,
    /// Logical size, i.e. what applications can use. The display page shows
    /// the mode and the scale instead, but `display.list` reports it and an
    /// arrangement editor will need it, so it is carried rather than dropped.
    #[allow(dead_code)]
    logical: Option<(i32, i32)>,
    /// Desktop position, which is what the arrangement view draws.
    position: Option<(i32, i32)>,
    /// Pixel size of the current mode, if the compositor advertised modes.
    mode: Option<(i32, i32, i32)>,
    available_modes: Vec<DisplayMode>,
    scale: f64,
}

/// The network page's model: what NetworkManager reports, or why it could not
/// be read.
struct NetworkPage {
    /// `None` until the first read, then `Some` even on failure (with
    /// `error` set) so the page does not flicker between states.
    status: Option<NetworkStatus>,
    error: String,
    /// Scan results for the Wi-Fi device, refreshed on demand.
    access_points: Vec<aurora_net::AccessPoint>,
    /// The SSID the passphrase prompt is for, if one is open.
    prompt_ssid: Option<String>,
    prompt: TextInput,
    /// Last action's outcome, shown under the list.
    message: String,
    /// When the devices were last read, so the page can refresh without
    /// blocking every frame on D-Bus.
    last_read: Option<Instant>,
}

impl NetworkPage {
    fn load() -> Self {
        let mut page = Self {
            status: None,
            error: String::new(),
            access_points: Vec::new(),
            prompt_ssid: None,
            prompt: TextInput::new().with_masked(true).with_max_chars(64),
            message: String::new(),
            last_read: None,
        };
        page.refresh();
        page
    }

    fn manager() -> Result<NetworkManager> {
        NetworkManager::connect(None)
    }

    fn refresh_if_due(&mut self) {
        if self.prompt_ssid.is_none()
            && self
                .last_read
                .is_none_or(|last| last.elapsed() > Duration::from_secs(1))
        {
            self.refresh();
        }
    }

    /// Read the devices. A missing NetworkManager is not an error the user can
    /// act on here, so it becomes the page's explanatory line rather than a
    /// failed window.
    fn refresh(&mut self) {
        self.last_read = Some(Instant::now());
        match Self::manager().and_then(|manager| manager.status()) {
            Ok(status) => {
                self.status = Some(status);
                self.error.clear();
            }
            Err(err) => {
                self.status = None;
                self.error = format!("{err:#}");
            }
        }
    }

    fn scan(&mut self) {
        self.message.clear();
        let started = Instant::now();
        let Some(device) = self.status.as_ref().and_then(|status| status.wifi_device()) else {
            self.message = tr::t(tr::Key::NoWifiDevice).to_string();
            return;
        };
        let name = device.name.clone();
        let result = Self::manager().and_then(|manager| {
            let path = manager
                .devices()?
                .into_iter()
                .find(|device| device.name == name)
                .map(|device| device.path)
                .context("the Wi-Fi device disappeared")?;
            let _ = manager.request_scan(&path);
            manager.access_points(&path)
        });
        match result {
            Ok(points) => {
                self.access_points = points;
                self.message = tr::two(
                    tr::Key::ScanResult,
                    self.access_points.len(),
                    started.elapsed().as_millis(),
                );
            }
            Err(err) => {
                self.message = tr::one(tr::Key::ScanFailed, format!("{err:#}"));
            }
        }
    }

    /// Join an SSID; a WPA network needs the passphrase from the prompt.
    fn connect(&mut self, ssid: &str) {
        let Some(point) = self
            .access_points
            .iter()
            .find(|point| point.ssid == ssid)
            .cloned()
        else {
            self.message = tr::one(tr::Key::NotInLastScan, ssid);
            return;
        };
        if point.security.takes_psk() {
            self.prompt_ssid = Some(ssid.to_string());
            self.prompt.clear();
            self.message = tr::one(tr::Key::EnterPasswordFor, ssid);
            return;
        }
        self.join(ssid, None);
    }

    /// Submit the passphrase prompt.
    fn submit_prompt(&mut self) {
        let Some(ssid) = self.prompt_ssid.clone() else {
            return;
        };
        let psk = self.prompt.text().to_string();
        if let Err(reason) = aurora_net::validate_psk(&psk) {
            self.message = reason;
            return;
        }
        self.prompt_ssid = None;
        self.prompt.clear();
        self.join(&ssid, Some(psk));
    }

    fn join(&mut self, ssid: &str, psk: Option<String>) {
        let result = Self::manager().and_then(|manager| {
            let name = manager
                .status()?
                .wifi_device()
                .map(|device| device.name.clone())
                .context("no Wi-Fi device")?;
            let path = manager
                .devices()?
                .into_iter()
                .find(|device| device.name == name)
                .map(|device| device.path)
                .context("the Wi-Fi device disappeared")?;
            manager.connect_wifi(&path, ssid, psk.as_deref())
        });
        match result {
            Ok(_) => {
                self.message = tr::one(tr::Key::ConnectingTo, ssid);
                self.refresh();
                // The list was scanned before the join, so its "Connected"
                // marker is stale until it is read again.
                self.scan();
            }
            Err(err) => {
                self.message = tr::two(tr::Key::CouldNotJoin, ssid, format!("{err:#}"));
            }
        }
    }

    fn disconnect(&mut self) {
        let result = Self::manager().and_then(|manager| {
            let name = manager
                .status()?
                .wifi_device()
                .map(|device| device.name.clone())
                .context("no Wi-Fi device")?;
            let path = manager
                .devices()?
                .into_iter()
                .find(|device| device.name == name)
                .map(|device| device.path)
                .context("the Wi-Fi device disappeared")?;
            manager.disconnect(&path)
        });
        match result {
            Ok(()) => {
                self.message = tr::t(tr::Key::Disconnected).to_string();
                self.refresh();
            }
            Err(err) => {
                self.message = tr::one(tr::Key::DisconnectFailed, format!("{err:#}"));
            }
        }
    }

    fn toggle_radio(&mut self) {
        let enabled = self
            .status
            .as_ref()
            .map(|status| status.wireless_enabled)
            .unwrap_or(true);
        match Self::manager().and_then(|manager| manager.set_wireless_enabled(!enabled)) {
            Ok(()) => {
                self.message = if enabled {
                    tr::t(tr::Key::WifiOffMessage).to_string()
                } else {
                    tr::t(tr::Key::WifiOnMessage).to_string()
                };
                self.refresh();
            }
            Err(err) => {
                self.message = tr::one(tr::Key::CouldNotSwitchWifi, format!("{err:#}"));
            }
        }
    }

    fn forget(&mut self, ssid: &str) {
        match Self::manager().and_then(|manager| manager.forget(ssid)) {
            Ok(0) => self.message = tr::one(tr::Key::NoSavedNetwork, ssid),
            Ok(count) => {
                self.message = tr::two(tr::Key::ForgotNetwork, ssid, count);
                self.refresh();
            }
            Err(err) => {
                self.message = tr::two(tr::Key::CouldNotForget, ssid, format!("{err:#}"));
            }
        }
    }
}

/// The Bluetooth page's model.
///
/// Unlike the network page this goes through the `aurora-bt` CLI rather than
/// linking the client, because pairing needs the process that registered the
/// BlueZ agent to stay alive. Doing it in-process would work, but then a hung
/// daemon would freeze the window that is supposed to report it.
struct BluetoothPage {
    status: Option<aurora_bt::Status>,
    error: String,
    message: String,
    last_read: Option<Instant>,
}

impl BluetoothPage {
    fn load() -> Self {
        let mut page = Self {
            status: None,
            error: String::new(),
            message: String::new(),
            last_read: None,
        };
        page.refresh();
        page
    }

    fn cli(arguments: &[&str]) -> Result<String> {
        let binary = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("aurora-bt")))
            .filter(|path| path.is_file())
            .unwrap_or_else(|| PathBuf::from("aurora-bt"));
        let output = std::process::Command::new(binary)
            .args(arguments)
            .output()
            .context("running aurora-bt")?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            // Exit 3 is a refusal with an explanation; anything else is a bug
            // and keeps its full context.
            let reason = String::from_utf8_lossy(&output.stderr).trim().to_string();
            anyhow::bail!(reason)
        }
    }

    fn refresh(&mut self) {
        self.last_read = Some(Instant::now());
        match Self::cli(&["status", "--json"]).and_then(|json| {
            serde_json::from_str::<aurora_bt::Status>(&json).context("decoding aurora-bt status")
        }) {
            Ok(status) => {
                self.status = Some(status);
                self.error.clear();
            }
            Err(err) => {
                self.status = None;
                // "No adapter" is descriptive, not a failure to show in red;
                // the page says it in the body instead.
                self.error = format!("{err:#}");
            }
        }
    }

    fn refresh_if_due(&mut self) {
        if self
            .last_read
            .is_none_or(|last| last.elapsed() > Duration::from_secs(1))
        {
            self.refresh();
        }
    }

    /// Run an action, then re-read. The CLI's stderr is the message shown.
    fn act(&mut self, arguments: &[&str]) {
        match Self::cli(arguments) {
            Ok(stdout) => {
                self.message = stdout.trim().to_string();
                self.refresh();
            }
            Err(err) => self.message = format!("{err:#}"),
        }
    }

    fn toggle_power(&mut self) {
        let on = self.status.as_ref().is_some_and(|status| status.powered());
        self.set_power(!on);
    }

    /// Set the radio explicitly. The test hook uses this rather than toggling,
    /// because several renders share one daemon and a toggle would depend on
    /// what the previous render left behind.
    fn set_power(&mut self, on: bool) {
        self.act(&["power", if on { "on" } else { "off" }]);
    }

    fn scan(&mut self) {
        // `scan 0` starts discovery and returns; the list comes from status,
        // so refresh once the daemon has had a moment.
        match Self::cli(&["scan", "0"]) {
            Ok(_) => {
                std::thread::sleep(Duration::from_millis(600));
                self.refresh();
                self.message = tr::t(tr::Key::ScanningDevices).to_string();
            }
            Err(err) => self.message = format!("{err:#}"),
        }
    }

    fn pair(&mut self, name: &str) {
        self.act(&["pair", name]);
    }

    fn connect(&mut self, name: &str) {
        self.act(&["connect", name]);
    }

    fn disconnect(&mut self, name: &str) {
        self.act(&["disconnect", name]);
    }

    fn forget(&mut self, name: &str) {
        self.act(&["forget", name]);
    }
}

/// `60000` -> "60 Hz", `59940` -> "59.94 Hz" (locale decimal separator via ICU4X).
fn format_refresh(refresh: i32) -> String {
    if refresh % 1000 == 0 {
        format!(
            "{} Hz",
            aurora_i18n::format_int_current(i64::from(refresh / 1000))
        )
    } else {
        format!(
            "{} Hz",
            aurora_i18n::format_fixed_current(refresh as f64 / 1000.0, 2)
        )
    }
}

/// Read the compositor's current layout for `--list-displays`.
fn list_displays() -> anyhow::Result<String> {
    let outputs = display_layout()?;
    Ok(outputs
        .into_iter()
        .map(|output| {
            format!(
                "{} {}x{} @{}x mode {}x{}@{} x={} y={}",
                output.name,
                output.width,
                output.height,
                output.scale,
                output.mode_width,
                output.mode_height,
                output.refresh_mhz / 1000,
                output.x,
                output.y
            )
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

fn display_layout() -> anyhow::Result<Vec<OutputInfo>> {
    let reply = control_request(ControlRequest::DisplayList)?;
    if !reply.ok {
        anyhow::bail!("{}", reply.error);
    }
    serde_json::from_str(&reply.data).context("parsing display.list")
}

/// One control-socket round trip.
fn control_request(request: ControlRequest) -> anyhow::Result<ControlResponse> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .context("XDG_RUNTIME_DIR is not set")?;
    let path = runtime.join(CONTROL_SOCKET_NAME);
    control_call(&path, &request, std::time::Duration::from_secs(3))
        .with_context(|| format!("calling control socket {}", path.display()))
}

/// Ask the compositor to change one output's scale, then read back the
/// layout so the panel reflects what the session actually runs.
fn apply_scale(output: &str, scale: f64) -> anyhow::Result<()> {
    let reply = control_request(ControlRequest::DisplayScale {
        output: output.to_string(),
        scale,
    })?;
    if !reply.ok {
        anyhow::bail!("{}", reply.error);
    }
    Ok(())
}

/// Push the pointer settings to the compositor, which applies them to the
/// live libinput devices. Returns the device count it applied them to.
fn apply_pointer(pointer: &aurora_common::settings::PointerSettings) -> anyhow::Result<usize> {
    let reply = control_request(ControlRequest::PointerApply {
        speed: Some(pointer.clamped_speed()),
        acceleration: Some(pointer.acceleration),
        natural_scroll: Some(pointer.natural_scroll),
        tap_to_click: Some(pointer.tap_to_click),
        mouse_natural_scroll: Some(pointer.mouse_natural_scroll),
        scroll_speed: Some(pointer.wheel_multiplier()),
        touchpad_gestures: Some(pointer.touchpad_gestures),
        natural_gestures: Some(pointer.natural_gestures),
    })?;
    if !reply.ok {
        anyhow::bail!("{}", reply.error);
    }
    // The data field is `{"speed":…,"acceleration":…,"devices":N}`.
    let devices = reply
        .data
        .split("\"devices\":")
        .nth(1)
        .and_then(|rest| rest.split('}').next())
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    Ok(devices)
}

#[derive(Clone, Copy)]
enum UpdateRequest {
    Check,
    Download,
    Apply,
    CheckApps,
    Rollback,
}

impl UpdateRequest {
    fn command(self, session_bus: bool, user_manager: bool) -> Command {
        let mut command =
            if user_manager && !session_bus && !matches!(self, Self::Check | Self::CheckApps) {
                // The system shell unit is outside the logind user session.
                // Run the D-Bus client in the desktop user's manager so polkit
                // can resolve its active session and reach the password agent.
                let mut command = Command::new("systemd-run");
                command.args([
                    "--user",
                    "--quiet",
                    "--pipe",
                    "--wait",
                    "--collect",
                    "--property=NoNewPrivileges=yes",
                    "--property=PartOf=aurora-session.target",
                    "--",
                    "/usr/bin/dbus-send",
                ]);
                command
            } else {
                Command::new("dbus-send")
            };
        command.args([
            if session_bus { "--session" } else { "--system" },
            "--print-reply",
            "--reply-timeout=180000",
            "--dest=org.aurora.Update1",
            "/org/aurora/Update1",
            match self {
                Self::Check => "org.aurora.Update1.CheckSystem",
                Self::Download => "org.aurora.Update1.Download",
                Self::Apply => "org.aurora.Update1.Apply",
                Self::CheckApps => "org.aurora.Update1.CheckApps",
                Self::Rollback => "org.aurora.Update1.Rollback",
            },
        ]);
        if matches!(self, Self::Apply) {
            command.arg("boolean:true");
        }
        command
    }
}

#[derive(Default, PartialEq)]
struct AppUpdates {
    total: u32,
    components: u32,
    checked: bool,
    failed: bool,
    checking: bool,
    applying: bool,
}

/// What the Updates tab shows. It comes from `org.aurora.Update1`; when the
/// service is missing (a development session without a system bus) the tab
/// still renders and explains why.
struct UpdateInfo {
    phase: String,
    current: Option<String>,
    available: Option<String>,
    staged: Option<String>,
    update_available: bool,
    apps: AppUpdates,
    unchecked: bool,
    progress: f64,
    download_bytes_per_second: Option<u64>,
    download_stage: Option<String>,
    download_bytes: Option<u64>,
    download_total: Option<u64>,
    message: String,
    /// Why the last query or request failed, if it did.
    error: String,
}

fn download_rate(bytes: u64) -> String {
    // Round before promoting units so 999.99 KB/s displays as 1.0 MB/s.
    if bytes < 1_000 {
        return format!("{bytes} B/s");
    }
    let mut rate = bytes as f64 / 1_000.0;
    let mut unit = "KB/s";
    for next in ["MB/s", "GB/s", "TB/s"] {
        if rate < 999.95 {
            break;
        }
        rate /= 1_000.0;
        unit = next;
    }
    format!("{} {unit}", aurora_i18n::format_fixed_current(rate, 1))
}

fn download_size(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB"] {
        if value < 1000.0 {
            break;
        }
        value /= 1000.0;
        unit = next;
    }
    format!(
        "{} {unit}",
        aurora_i18n::format_fixed_current(value, if unit == "B" { 0 } else { 2 })
    )
}

impl UpdateInfo {
    fn transfer_fraction(&self) -> Option<f64> {
        if self.phase != "downloading" {
            return None;
        }
        match self.download_stage.as_deref() {
            Some("pulling") => {
                let total = self.download_total.filter(|&n| n > 0)?;
                Some(self.download_bytes?.min(total) as f64 / total as f64)
            }
            // A previous service only provides a fraction.
            None => Some(self.progress.clamp(0.0, 1.0)),
            _ => None,
        }
    }

    fn transfer_badge(&self) -> String {
        use tr::Key;
        match self.download_stage.as_deref() {
            Some("verifying") => tr::t(Key::UpdateVerifyBadge),
            Some("deploying") => tr::t(Key::UpdateDeployBadge),
            Some("preparing") => tr::t(Key::UpdatePrepareBadge),
            _ => self.transfer_fraction().map_or_else(
                || tr::t(Key::UpdatePulling),
                |value| tr::one(Key::AboutStatusDownloading, (value * 100.0).floor() as u32),
            ),
        }
    }

    fn download_headline(&self) -> (String, String) {
        use tr::Key;
        let labels = match self.download_stage.as_deref() {
            Some("verifying") => (Key::UpdateVerifyTitle, Key::UpdateVerifyNote),
            Some("preparing") => (Key::UpdatePrepareTitle, Key::UpdatePrepareNote),
            Some("deploying") => (Key::UpdateDeployTitle, Key::UpdateDeployNote),
            _ => {
                let speed = self.download_bytes_per_second.map(download_rate);
                if let Some(bytes) = self.download_bytes {
                    let mut detail = download_size(bytes);
                    if let Some(total) = self.download_total.filter(|&n| n > 0) {
                        detail.push_str(&format!(" / {}", download_size(total)));
                    }
                    if let Some(rate) = speed {
                        detail.push_str(&format!(" · {rate}"));
                    }
                    return (tr::t(Key::UpdatePulling), detail);
                }
                return (
                    self.transfer_badge(),
                    speed.unwrap_or_else(|| self.message.clone()),
                );
            }
        };
        (tr::t(labels.0), tr::t(labels.1))
    }

    fn display_version(&self) -> String {
        self.current
            .clone()
            .unwrap_or_else(|| tr::t(tr::Key::Unknown))
    }

    fn empty() -> Self {
        Self {
            phase: "unknown".to_string(),
            current: about_view::release_version(None),
            available: None,
            staged: None,
            update_available: false,
            apps: AppUpdates::default(),
            unchecked: false,
            progress: 0.0,
            download_bytes_per_second: None,
            download_stage: None,
            download_bytes: None,
            download_total: None,
            message: tr::t(tr::Key::UpdateServiceUnreachable).to_string(),
            error: String::new(),
        }
    }

    // A slow reply must never replace a fresher result from the other card.
    fn replace_system(&mut self, mut fresh: Self) {
        std::mem::swap(&mut self.apps, &mut fresh.apps);
        *self = fresh;
    }

    fn headline(&self) -> (String, String) {
        let current = tr::one(tr::Key::CurrentImageIs, self.display_version());
        let title = match self.phase.as_str() {
            "unknown" => tr::Key::UpdateServiceUnreachable,
            _ if !self.error.is_empty() => {
                return (tr::t(tr::Key::UpdateFailed), self.error.clone());
            }
            "checking" => tr::Key::SystemChecking,
            "downloading" => return self.download_headline(),
            "staged" => {
                return (
                    tr::t(tr::Key::UpdateStagedTitle),
                    tr::t(tr::Key::UpdateStagedNote),
                );
            }
            "rebooting" => tr::Key::Rebooting,
            "failed" => tr::Key::UpdateFailed,
            _ if self.update_available => {
                let detail = match &self.available {
                    Some(version) => tr::one(tr::Key::AvailableVersionIs, version),
                    None => current,
                };
                return (tr::t(tr::Key::UpdateAvailable), detail);
            }
            _ if self.unchecked => tr::Key::SystemUnchecked,
            _ => tr::Key::SystemUpToDate,
        };
        (tr::t(title), current)
    }

    /// Read the current status. `dbus-send` keeps the settings app free of a
    /// D-Bus dependency; the service is queried at startup, after every
    /// button press, and every 500 ms while an operation is in flight.
    fn load() -> Self {
        Self::request_status()
    }

    fn request(request: UpdateRequest) -> Self {
        let session_bus = env::var("AURORA_UPDATE_BUS").as_deref() == Ok("session");
        let user_manager = env::var_os("XDG_RUNTIME_DIR").is_some_and(|runtime| {
            fs::metadata(PathBuf::from(runtime).join("systemd/private"))
                .is_ok_and(|metadata| metadata.file_type().is_socket())
        });
        match request.command(session_bus, user_manager).output() {
            Ok(output) if output.status.success() => Self::request_status(),
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let mut info = Self::request_status();
                info.error = stderr
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .map(|line| {
                        line.strip_prefix("Error org.freedesktop.DBus.Error.")
                            .and_then(|error| error.split_once(": "))
                            .map_or(line, |(_, detail)| detail)
                            .to_owned()
                    })
                    .unwrap_or_else(|| output.status.to_string());
                info
            }
            Err(err) => {
                let mut info = Self::request_status();
                info.error = err.to_string();
                info
            }
        }
    }

    fn request_status() -> Self {
        let bus = std::env::var("AURORA_UPDATE_BUS").unwrap_or_else(|_| "system".to_string());
        let flag = if bus == "session" {
            "--session"
        } else {
            "--system"
        };
        let output = std::process::Command::new("dbus-send")
            .args([
                flag,
                "--print-reply=literal",
                "--dest=org.aurora.Update1",
                "/org/aurora/Update1",
                "org.aurora.Update1.GetStatus",
            ])
            .output();
        let output = match output {
            Ok(output) if output.status.success() => output,
            Ok(output) => {
                return Self {
                    error: String::from_utf8_lossy(&output.stderr).trim().to_string(),
                    ..Self::empty()
                };
            }
            Err(err) => {
                return Self {
                    error: format!("cannot run dbus-send: {err}"),
                    ..Self::empty()
                };
            }
        };
        let text = String::from_utf8_lossy(&output.stdout);
        // `print-reply=literal` returns the JSON string body verbatim.
        let Some(start) = text.find('{') else {
            return Self {
                error: "unexpected status reply".to_string(),
                ..Self::empty()
            };
        };
        let Some(end) = text.rfind('}') else {
            return Self {
                error: "unexpected status reply".to_string(),
                ..Self::empty()
            };
        };
        let json = &text[start..=end];
        let value: serde_json::Value = match serde_json::from_str(json) {
            Ok(value) => value,
            Err(err) => {
                return Self {
                    error: format!("invalid status json: {err}"),
                    ..Self::empty()
                };
            }
        };
        Self {
            phase: value
                .get("phase")
                .and_then(|value| value.as_str())
                .unwrap_or("unknown")
                .to_string(),
            current: about_view::release_version(value.get("current").and_then(|v| v.as_str())),
            available: about_view::available_release_version(
                value.get("available").and_then(|v| v.as_str()),
            ),
            staged: value
                .get("staged")
                .and_then(|value| value.as_str())
                .map(str::to_string),
            update_available: value
                .get("update_available")
                .and_then(|value| value.as_bool())
                .unwrap_or(false),
            unchecked: value
                .get("last_checked")
                .is_some_and(serde_json::Value::is_null),
            apps: AppUpdates {
                checked: value["flatpak_checked"].as_bool().unwrap_or(false),
                applying: value["apps_phase"] == "applying",
                checking: false,
                components: value
                    .get("flatpak_runtime_updates")
                    .and_then(|v| v.as_u64())
                    .unwrap_or_default() as u32,
                total: value
                    .get("flatpak_updates")
                    .and_then(|value| value.as_u64())
                    .unwrap_or(0) as u32,
                failed: value
                    .get("flatpak_check_failed")
                    .and_then(|value| value.as_bool())
                    .unwrap_or_else(|| {
                        value
                            .get("flatpak_message")
                            .and_then(|message| message.as_str())
                            .is_some_and(|message| {
                                message.starts_with("system: ") || message.starts_with("user: ")
                            })
                    }),
            },
            progress: value
                .get("progress")
                .and_then(|value| value.as_f64())
                .unwrap_or(0.0),
            download_stage: value
                .pointer("/download/stage")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            download_bytes: value.pointer("/download/bytes").and_then(|v| v.as_u64()),
            download_total: value.pointer("/download/total").and_then(|v| v.as_u64()),
            download_bytes_per_second: value
                .get("download_bytes_per_second")
                .and_then(serde_json::Value::as_u64),
            message: value
                .get("message")
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_string(),
            error: String::new(),
        }
    }
}

/// Read every advertised output into a snapshot the Display tab can draw.
fn collect_outputs(advertised: &[AppOutputInfo]) -> Vec<DisplayInfo> {
    let mut outputs: Vec<DisplayInfo> = advertised
        .iter()
        .map(|info| DisplayInfo {
            name: info
                .name
                .clone()
                .or_else(|| info.description.clone())
                .unwrap_or_else(|| tr::one(tr::Key::OutputFallback, info.id)),
            logical: info.logical_size,
            position: info.logical_position.or(Some(info.location)),
            mode: info.mode,
            available_modes: Vec::new(),
            scale: f64::from(info.scale_factor.max(1)),
        })
        .collect();
    outputs.sort_by_key(|output| output.position);
    outputs
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Appearance,
    Wallpaper,
    Lock,
    Accounts,
    Language,
    Accessibility,
    InputMethod,
    Drivers,
    Printers,
    Startup,
    Storage,
    Display,
    Pointer,
    Keyboard,
    Power,
    Defaults,
    Network,
    Bluetooth,
    Sound,
    Permissions,
    Updates,
    About,
}

/// The page a shared page identity opens.
///
/// The `PageId` enum lives in `aurora-common` so the shell can name a search
/// result; this mapping is the settings window's half of that contract.
pub(crate) fn tab_for(id: pages::PageId) -> Tab {
    match id {
        pages::PageId::Appearance => Tab::Appearance,
        pages::PageId::Wallpaper => Tab::Wallpaper,
        pages::PageId::Lock => Tab::Lock,
        pages::PageId::Accounts => Tab::Accounts,
        pages::PageId::Language => Tab::Language,
        pages::PageId::Accessibility => Tab::Accessibility,
        pages::PageId::Display => Tab::Display,
        pages::PageId::Pointer => Tab::Pointer,
        pages::PageId::Keyboard => Tab::Keyboard,
        pages::PageId::Sound => Tab::Sound,
        pages::PageId::Power => Tab::Power,
        pages::PageId::Updates => Tab::Updates,
        pages::PageId::Network => Tab::Network,
        pages::PageId::Bluetooth => Tab::Bluetooth,
        pages::PageId::Permissions => Tab::Permissions,
        pages::PageId::Defaults => Tab::Defaults,
        pages::PageId::About => Tab::About,
        pages::PageId::InputMethod => Tab::InputMethod,
        pages::PageId::Drivers => Tab::Drivers,
        pages::PageId::Printers => Tab::Printers,
        pages::PageId::Startup => Tab::Startup,
        pages::PageId::Storage => Tab::Storage,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AboutSubpage {
    #[default]
    Overview,
    Drivers,
    Storage,
    Licenses,
    Privacy,
}

#[derive(Clone, PartialEq)]
enum Action {
    Tab(Tab),
    Account(accounts::Control),
    Hardware(hardware::Control),
    Sound(sound::Control),
    Accessibility(accessibility::Control),
    SetTextSize(TextSize),
    /// Focus the nav's search field.
    NavFocus,
    /// Set the theme explicitly rather than flipping it: the design's theme
    /// previews are choices, and clicking the light preview on a light desktop
    /// must not switch it to dark.
    ToggleDarkIf(bool),
    ToggleFullscreenVrr,
    ToggleMotion,
    ToggleTransparency,
    DockPosition(aurora_common::settings::DockPosition),
    ToggleDockAutoHide,
    ToggleTopbarAutoHide,
    Accent(usize),
    /// Switch the interface language and persist it to `settings.json`.
    Language(Language),
    AppNetwork(AppId),
    AppScreenshot(AppId),
    /// Ask the update service to check for a new image.
    UpdateCheck,
    /// Download and stage the next image.
    UpdateDownload,
    /// Reboot into the staged image.
    UpdateApply,
    /// Roll back to the previous image.
    UpdateRollback,
    /// Pick a pending scale for the selected output.
    SelectScale(f64),
    /// Send the pending scale to the compositor.
    ApplyScale,
    ToggleResolution,
    SetResolution(DisplayMode),
    CloseResolution,
    Range(input_devices::Slider),
    SetRange(input_devices::Slider, i32),
    MouseNaturalScroll,
    KeyTest,
    Paper(paper::Control),
    LockMedia,
    /// Toggle the lock screen's notification summary.
    LockNotifications,
    /// Toggle the lock screen's user dots.
    LockUsers,
    /// Focus the auto-lock row. It has no switch of its own; the timer lives
    /// on the Power page, and pressing this jumps there.
    LockAuto,
    /// Flip adaptive vs flat acceleration.
    PointerAcceleration(bool),
    /// Flip touchpad natural scrolling.
    PointerNaturalScroll,
    /// Flip touchpad tap-to-click.
    PointerTapToClick,
    /// Toggle 3/4-finger fluid touchpad gestures (UF37).
    PointerTouchpadGestures,
    /// Toggle natural touchpad gesture direction (UF37).
    PointerNaturalGestures,
    /// Pick a system power profile (Balanced / Performance / Power Saver).
    PowerMode(aurora_common::power::PowerProfile),
    /// Step the blank timer ( = longer).
    PowerBlank(bool),
    /// Step the suspend timer ( = longer).
    PowerSuspend(bool),
    /// Flip "prevent sleep".
    PowerInhibit,
    /// Open the candidate list for this page row.
    DefaultOpen(usize),
    /// Pick candidate `app` for page row `row`.
    DefaultPick(usize, usize),
    /// Reset the four managed default-app categories back to image defaults.
    DefaultsRestore,
    /// Navigate between About overview, Drivers, Storage, Licences and Privacy subviews.
    AboutSubpage(AboutSubpage),
    /// Begin inline editing of the device name in the About Hero card.
    AboutRenameStart,
    /// Focus the inline device name input.
    AboutRenameFocus,
    /// Commit the edited device name.
    AboutRenameSave,
    /// Discard inline device name edits.
    AboutRenameCancel,
    /// Toggle the secondary update channel & safe rollback section.
    AboutToggleAdvanced,
    /// Copy formatted hardware and OS diagnostics to the Wayland clipboard.
    AboutCopyInfo,
    /// Open Aurora Store to review pending Flatpak updates.
    AboutCheckApps,
    AboutOpenStore,
    /// Switch the Wi-Fi radio.
    NetworkToggleRadio,
    /// Refresh the Wi-Fi scan.
    NetworkScan,
    /// Leave the current Wi-Fi network.
    NetworkDisconnect,
    /// Join this network (or prompt for its password).
    NetworkConnect(String),
    /// Delete the saved profile for this network.
    NetworkForget(String),
    /// The passphrase field is the keyboard target.
    NetworkPromptField,
    /// Submit the passphrase.
    NetworkPromptSubmit,
    /// Switch the Bluetooth adapter on or off.
    BluetoothTogglePower,
    /// Start a Bluetooth discovery.
    BluetoothScan,
    /// Pair with this device (named by its display name).
    BluetoothPair(String),
    BluetoothConnect(String),
    BluetoothDisconnect(String),
    BluetoothForget(String),
}

use aurora_ui::Region;

/// The language this window should adopt after another client wrote
/// `settings.json`, or `None` when the file still names the current language.
///
/// Pulled out of the mtime poll so the "read from settings, apply on change"
/// rule is testable without a Wayland connection.
fn language_from_disk(current: Language, disk: &Settings) -> Option<Language> {
    (disk.language != current).then_some(disk.language)
}

/// The BCP-47 tag the language page paints for `language`.
///
/// The delivered list says `zh-Hans` for Simplified Chinese while the settings
/// file has stored `zh-CN` since the first nine-language commit. The display
/// label and the persisted spelling are deliberately separate: changing the
/// serialized value would strand every existing `settings.json`, and
/// [`Language::code`] stays the wire spelling the shell and lock screen read.
fn display_tag(language: Language) -> &'static str {
    match language {
        Language::ZhCn => "zh-Hans",
        other => other.code(),
    }
}

/// Resolve a language from a display tag, a stored code, a locale prefix or an
/// index, for the screenshot harness's `AURORA_SETTINGS_*` hooks.
fn language_index(value: &str) -> Option<usize> {
    let value = value.trim();
    if let Ok(index) = value.parse::<usize>() {
        return (index < Language::ALL.len()).then_some(index);
    }
    Language::ALL.iter().position(|language| {
        display_tag(*language).eq_ignore_ascii_case(value)
            || language.code().eq_ignore_ascii_case(value)
            || display_tag(*language)
                .split('-')
                .next()
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(value))
    })
}

/// A power timer value in the current language (the shared `PowerSettings`
/// labels are Chinese-only, so the page formats its own).
fn timer_label(minutes: u32) -> String {
    if minutes == 0 {
        tr::t(tr::Key::Never).to_string()
    } else {
        tr::one(tr::Key::Minutes, minutes)
    }
}

/// A 1 px line between two points, used by the nav's linear icons.
fn draw_line(canvas: &mut GpuPainter, x0: i32, y0: i32, x1: i32, y1: i32, color: TextColor) {
    draw_polyline(canvas, &[(x0, y0), (x1, y1)], color);
}

fn draw_polyline(canvas: &mut GpuPainter, points: &[(i32, i32)], color: TextColor) {
    let path: Vec<_> = points
        .iter()
        .map(|&(x, y)| (x as f32 + 0.5, y as f32 + 0.5))
        .collect();
    canvas.stroke_path(&path, false, 1., color);
}

fn stroke_circle(canvas: &mut GpuPainter, x: i32, y: i32, size: i32, color: TextColor) {
    canvas.stroke_rounded_rect(
        x as f32,
        y as f32,
        size as f32,
        size as f32,
        size as f32 / 2.0,
        color,
    );
}

/// The search field's 12 px magnifier (`ICONS.search` in settings.html).
fn draw_search_icon(canvas: &mut GpuPainter, x: i32, y: i32, color: TextColor) {
    stroke_circle(canvas, x + 1, y + 1, 9, color);
    draw_line(canvas, x + 8, y + 8, x + 11, y + 11, color);
}

/// The nav's 14 px linear icon, one per page.
///
/// The delivery draws these as SVG paths at 24 units with a 1.7 px stroke;
/// this window has no SVG decoder, so the same shapes are composed from 1 px
/// lines, rounded rectangles and dots. They read as the delivered glyphs at
/// nav size without shipping a font or an image decoder.
fn draw_nav_icon(canvas: &mut GpuPainter, tab: Tab, x: i32, y: i32, color: TextColor) {
    match tab {
        Tab::Drivers | Tab::Printers => draw_nav_icon(canvas, Tab::Display, x, y, color),
        Tab::Startup => draw_nav_icon(canvas, Tab::Defaults, x, y, color),
        Tab::Storage => draw_nav_icon(canvas, Tab::Updates, x, y, color),
        Tab::Appearance => {
            // palette: circle and four paint dots
            stroke_circle(canvas, x + 1, y + 1, 12, color);
            for (dx, dy) in [(4, 5), (7, 3), (10, 5), (9, 9)] {
                canvas.fill_rect(x + dx, y + dy, 1, 1, color);
            }
        }
        Tab::Wallpaper => {
            // image: frame, sun and mountains
            canvas.stroke_rect(x + 1, y + 2, 12, 10, color);
            canvas.fill_rect(x + 4, y + 5, 2, 2, color);
            draw_polyline(
                canvas,
                &[
                    (x + 2, y + 11),
                    (x + 6, y + 7),
                    (x + 9, y + 10),
                    (x + 12, y + 6),
                ],
                color,
            );
        }
        Tab::Lock => {
            // lock: body and shackle
            canvas.stroke_rounded_rect((x + 2) as f32, (y + 6) as f32, 10.0, 7.0, 2.0, color);
            draw_polyline(
                canvas,
                &[
                    (x + 4, y + 6),
                    (x + 4, y + 4),
                    (x + 5, y + 3),
                    (x + 9, y + 3),
                    (x + 10, y + 4),
                    (x + 10, y + 6),
                ],
                color,
            );
        }
        Tab::Accounts => account_view::person(canvas, x, y, layout::ITEM_ICON, color),
        Tab::Display => {
            // monitor and stand
            canvas.stroke_rect(x + 1, y + 2, 12, 9, color);
            draw_polyline(canvas, &[(x + 7, y + 11), (x + 7, y + 13)], color);
            draw_polyline(canvas, &[(x + 4, y + 13), (x + 10, y + 13)], color);
        }
        Tab::Keyboard => {
            draw_polyline(
                canvas,
                &[
                    (x + 1, y + 3),
                    (x + 15, y + 3),
                    (x + 15, y + 13),
                    (x + 1, y + 13),
                    (x + 1, y + 3),
                ],
                color,
            );
            for dx in [4, 7, 10, 13] {
                draw_polyline(canvas, &[(x + dx, y + 6), (x + dx, y + 7)], color);
            }
            draw_polyline(canvas, &[(x + 5, y + 10), (x + 11, y + 10)], color);
        }
        Tab::Pointer => {
            // pointer arrow
            draw_polyline(
                canvas,
                &[
                    (x + 3, y + 2),
                    (x + 12, y + 8),
                    (x + 8, y + 9),
                    (x + 10, y + 13),
                    (x + 8, y + 14),
                    (x + 6, y + 10),
                    (x + 3, y + 12),
                    (x + 3, y + 2),
                ],
                color,
            );
        }
        Tab::Sound => {
            // speaker and two sound waves
            draw_polyline(
                canvas,
                &[
                    (x + 2, y + 6),
                    (x + 5, y + 6),
                    (x + 8, y + 3),
                    (x + 8, y + 11),
                    (x + 5, y + 8),
                    (x + 2, y + 8),
                    (x + 2, y + 6),
                ],
                color,
            );
            draw_polyline(
                canvas,
                &[(x + 10, y + 5), (x + 11, y + 7), (x + 10, y + 9)],
                color,
            );
            draw_polyline(
                canvas,
                &[(x + 12, y + 3), (x + 13, y + 7), (x + 12, y + 11)],
                color,
            );
        }
        Tab::Power => {
            // power ring with the vertical break
            stroke_circle(canvas, x + 2, y + 2, 10, color);
            canvas.fill_rect(x + 7, y + 1, 1, 7, color);
        }
        Tab::Updates => {
            // download: arrow and tray
            canvas.fill_rect(x + 7, y + 2, 1, 7, color);
            draw_polyline(
                canvas,
                &[(x + 4, y + 7), (x + 7, y + 10), (x + 10, y + 7)],
                color,
            );
            canvas.fill_rect(x + 3, y + 12, 9, 1, color);
        }
        Tab::Network => {
            // Wi-Fi: three arcs and a dot
            draw_polyline(
                canvas,
                &[
                    (x + 1, y + 6),
                    (x + 3, y + 4),
                    (x + 7, y + 2),
                    (x + 11, y + 4),
                    (x + 13, y + 6),
                ],
                color,
            );
            draw_polyline(
                canvas,
                &[
                    (x + 3, y + 9),
                    (x + 5, y + 7),
                    (x + 7, y + 6),
                    (x + 9, y + 7),
                    (x + 11, y + 9),
                ],
                color,
            );
            draw_polyline(
                canvas,
                &[(x + 6, y + 11), (x + 7, y + 10), (x + 8, y + 11)],
                color,
            );
            canvas.fill_rect(x + 7, y + 12, 1, 1, color);
        }
        Tab::Bluetooth => {
            // the Bluetooth rune
            draw_polyline(
                canvas,
                &[
                    (x + 4, y + 4),
                    (x + 10, y + 10),
                    (x + 7, y + 13),
                    (x + 7, y + 1),
                    (x + 10, y + 4),
                    (x + 4, y + 10),
                ],
                color,
            );
        }
        Tab::Permissions => {
            // shield with a check
            draw_polyline(
                canvas,
                &[
                    (x + 7, y + 1),
                    (x + 12, y + 3),
                    (x + 12, y + 8),
                    (x + 7, y + 13),
                    (x + 2, y + 8),
                    (x + 2, y + 3),
                    (x + 7, y + 1),
                ],
                color,
            );
            draw_polyline(
                canvas,
                &[(x + 4, y + 7), (x + 6, y + 9), (x + 10, y + 5)],
                color,
            );
        }
        Tab::Defaults => {
            // four tiles
            for (dx, dy) in [(2, 2), (8, 2), (2, 8), (8, 8)] {
                canvas.stroke_rounded_rect((x + dx) as f32, (y + dy) as f32, 5.0, 5.0, 1.0, color);
            }
        }
        Tab::About => {
            // information: ring, dot and stem
            stroke_circle(canvas, x + 1, y + 1, 12, color);
            canvas.fill_rect(x + 7, y + 4, 1, 1, color);
            canvas.fill_rect(x + 7, y + 6, 1, 5, color);
        }
        Tab::InputMethod | Tab::Language => draw_globe(canvas, x, y, layout::ITEM_ICON, color),
        Tab::Accessibility => {
            // stage-three.html #accessibility .titlebar target glyph.
            stroke_circle(canvas, x + 2, y + 2, 10, color);
            stroke_circle(canvas, x + 5, y + 5, 4, color);
            for (dx, dy, w, h) in [(6, 0, 1, 2), (6, 12, 1, 2), (0, 6, 2, 1), (12, 6, 2, 1)] {
                canvas.fill_rect(x + dx, y + dy, w, h, color);
            }
        }
    }
}

/// The design's 14 px check mark, drawn as two 2 px strokes. The language page
/// uses the SVG `ICONS.check` path; at 14 px a bitmap glyph from a text font
/// would not line up with the tick's box.
fn draw_check(canvas: &mut GpuPainter, x: i32, y: i32, size: i32, color: TextColor) {
    // Normalised points of `m4.5 12.5 5 5 10-11` in a 24-unit viewBox.
    let points = [(0.1875_f32, 0.5208_f32), (0.3958, 0.7292), (0.8125, 0.2708)];
    let scale = size as f32;
    let mut previous: Option<(i32, i32)> = None;
    for (px, py) in points {
        let point = (
            x + (px * scale).round() as i32,
            y + (py * scale).round() as i32,
        );
        if let Some((ax, ay)) = previous {
            let steps = ((point.0 - ax).abs().max((point.1 - ay).abs())).max(1);
            for step in 0..=steps {
                let cx = ax + (point.0 - ax) * step / steps;
                let cy = ay + (point.1 - ay) * step / steps;
                canvas.fill_rect(cx - 1, cy - 1, 2, 2, color);
            }
        }
        previous = Some(point);
    }
}

/// The hint's 12 px globe, the `ICONS.globe` outline at this size.
fn draw_globe(canvas: &mut GpuPainter, x: i32, y: i32, size: i32, color: TextColor) {
    canvas.stroke_rounded_rect(
        x as f32,
        y as f32,
        size as f32,
        size as f32,
        size as f32 / 2.0,
        color,
    );
    canvas.fill_rect(x + 1, y + size / 2, size - 2, 1, color);
    canvas.fill_rect(x + size / 2, y + 1, 1, size - 2, color);
}

/// One styled run of the delivered `.lhint` copy.
#[derive(Clone, Copy, PartialEq, Eq)]
enum HintRun {
    Body,
    Bold,
    Mono,
}

/// Split `**bold**` and `` `mono` `` markers into runs.
///
/// The language page is the only surface that needs inline emphasis and the
/// catalogue stores a single sentence per language, so the markers live in the
/// string and are consumed here. Everything outside a marker is body text.
fn hint_runs(text: &str) -> Vec<(std::ops::Range<usize>, HintRun)> {
    let bytes = text.as_bytes();
    let mut runs = Vec::new();
    let mut start = 0;
    let mut index = 0;
    let mut bold = false;
    let mut mono = false;
    while index < bytes.len() {
        if bytes[index..].starts_with(b"**") {
            if start < index {
                runs.push((
                    start..index,
                    if bold {
                        HintRun::Bold
                    } else if mono {
                        HintRun::Mono
                    } else {
                        HintRun::Body
                    },
                ));
            }
            index += 2;
            start = index;
            bold = !bold;
        } else if bytes[index] == b'`' {
            if start < index {
                runs.push((
                    start..index,
                    if bold {
                        HintRun::Bold
                    } else if mono {
                        HintRun::Mono
                    } else {
                        HintRun::Body
                    },
                ));
            }
            index += 1;
            start = index;
            mono = !mono;
        } else {
            // Advance one UTF-8 scalar, not one byte: slicing a multi-byte
            // character in half would panic when a run is drawn.
            index += text[index..].chars().next().map_or(1, char::len_utf8);
        }
    }
    if start < bytes.len() {
        runs.push((
            start..bytes.len(),
            if bold {
                HintRun::Bold
            } else if mono {
                HintRun::Mono
            } else {
                HintRun::Body
            },
        ));
    }
    runs
}

/// One word of the delivered hint, with the style its run carries and whether
/// a space separated it from the previous word.
struct HintWord<'a> {
    text: &'a str,
    style: HintRun,
    space_before: bool,
}

/// A word placed on a wrapped hint line.
struct PlacedHintWord<'a> {
    text: &'a str,
    style: HintRun,
    x: f32,
}

fn hint_style(run: HintRun) -> TextStyle {
    match run {
        HintRun::Body => TextStyle::new(8.5, 13.0, "Inter"),
        HintRun::Bold => TextStyle::new(8.5, 13.0, "Inter").weight(WEIGHT_TITLE),
        HintRun::Mono => TextStyle::new(8.5, 13.0, "JetBrains Mono"),
    }
}

/// Split the marked-up hint into words. The style is per word, so a bold or
/// monospace word keeps its run across a line break.
fn hint_words<'a>(text: &'a str, runs: &[(std::ops::Range<usize>, HintRun)]) -> Vec<HintWord<'a>> {
    let mut words = Vec::new();
    let mut pending_space = false;
    for (range, style) in runs {
        let slice = &text[range.clone()];
        let mut start = 0;
        for (index, character) in slice.char_indices() {
            if character.is_whitespace() {
                if index > start {
                    words.push(HintWord {
                        text: &slice[start..index],
                        style: *style,
                        space_before: pending_space,
                    });
                }
                pending_space = true;
                start = index + character.len_utf8();
            }
        }
        if start < slice.len() {
            words.push(HintWord {
                text: &slice[start..],
                style: *style,
                space_before: pending_space,
            });
            pending_space = false;
        }
    }
    words
}

/// Lay the hint's styled words out at `width`, preserving bold and monospace
/// runs on every line. A single word wider than the box is split by character
/// (the `overflow-wrap:anywhere` rule for German compounds and CJK).
fn hint_layout<'a>(
    text: &'a str,
    renderer: &mut TextRenderer,
    width: f32,
) -> Vec<Vec<PlacedHintWord<'a>>> {
    let space_width = renderer
        .measure_styled(" ", hint_style(HintRun::Body))
        .max(1.0);
    let mut lines: Vec<Vec<PlacedHintWord<'a>>> = Vec::new();
    let mut line: Vec<PlacedHintWord<'a>> = Vec::new();
    let mut x = 0.0f32;
    for word in hint_words(text, &hint_runs(text)) {
        let style = hint_style(word.style);
        let word_width = renderer.measure_styled(word.text, style);
        let gap = if word.space_before && !line.is_empty() {
            space_width
        } else {
            0.0
        };
        if !line.is_empty() && x + gap + word_width > width {
            lines.push(std::mem::take(&mut line));
            x = 0.0;
        }
        let gap = if word.space_before && !line.is_empty() {
            space_width
        } else {
            0.0
        };
        if word_width > width && line.is_empty() {
            let mut chunk_start = 0;
            let mut chunk_width = 0.0f32;
            for (index, character) in word.text.char_indices() {
                let end = index + character.len_utf8();
                let char_width = renderer.measure_styled(&word.text[index..end], style);
                if chunk_start < index && chunk_width + char_width > width {
                    line.push(PlacedHintWord {
                        text: &word.text[chunk_start..index],
                        style: word.style,
                        x: 0.0,
                    });
                    lines.push(std::mem::take(&mut line));
                    chunk_start = index;
                    chunk_width = 0.0;
                }
                chunk_width += char_width;
            }
            if chunk_start < word.text.len() {
                line.push(PlacedHintWord {
                    text: &word.text[chunk_start..],
                    style: word.style,
                    x: 0.0,
                });
                x = chunk_width;
            }
            continue;
        }
        x += gap;
        line.push(PlacedHintWord {
            text: word.text,
            style: word.style,
            x,
        });
        x += word_width;
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(Vec::new());
    }
    lines
}

/// Paint the delivered `.lhint` and return its height.
///
/// The hint grows with the wrapped line count, so a long German or Russian
/// sentence is not clipped; the page composes at 1120×720 and the last line
/// still ends above the reference page's bottom. Every line is drawn word by
/// word so the bold `nicht Koreanisch` / `не корейский` and the monospace
/// `docs/localization.md` survive wrapping.
#[allow(clippy::too_many_arguments)]
fn draw_language_hint(
    canvas: &mut GpuPainter,
    renderer: &mut TextRenderer,
    x: i32,
    top: i32,
    width: i32,
    text: &str,
    card: TextColor,
    hairline_2: TextColor,
    tertiary: TextColor,
    info: TextColor,
) -> i32 {
    let text_width = width
        - 2 * layout::LANG_HINT_BORDER
        - 2 * layout::LANG_HINT_PAD_X
        - layout::LANG_HINT_ICON
        - layout::LANG_HINT_GAP;
    let laid_out = hint_layout(text, renderer, text_width as f32);
    let height = layout::language_hint_height(laid_out.len() as i32);
    let rect = layout::Rect {
        x,
        y: top,
        width,
        height,
    };
    canvas.fill_rounded_rect(
        rect.x as f32,
        rect.y as f32,
        rect.width as f32,
        rect.height as f32,
        layout::LANG_HINT_RADIUS,
        card,
    );
    canvas.stroke_rounded_rect(
        rect.x as f32,
        rect.y as f32,
        rect.width as f32,
        rect.height as f32,
        layout::LANG_HINT_RADIUS,
        hairline_2,
    );
    draw_globe(
        canvas,
        rect.x + layout::LANG_HINT_PAD_X,
        rect.y + layout::LANG_HINT_PAD_Y + 1,
        layout::LANG_HINT_ICON,
        info,
    );
    let text_x = rect.x + layout::LANG_HINT_PAD_X + layout::LANG_HINT_ICON + layout::LANG_HINT_GAP;
    let text_y = rect.y + layout::LANG_HINT_PAD_Y;
    for (line_index, line) in laid_out.iter().enumerate() {
        let y = text_y + line_index as i32 * 13;
        for word in line {
            canvas.draw_styled(
                word.text,
                text_x + word.x.round() as i32,
                y,
                text_width as f32,
                hint_style(word.style),
                tertiary,
            );
        }
    }
    height
}

/// The design's `--accent-soft`: 14 % in the dark theme, 10 % in the light one.
///
/// `theme.accent_soft` is still 14 % for both themes (theme.rs is outside this
/// migration); deriving the alpha here keeps the settings window on the
/// delivered token without changing every other surface.
fn accent_soft_alpha(dark: bool) -> u8 {
    if dark { 36 } else { 26 }
}

/// The Settings catalogue key for one of the 14 curated default-application
/// MIME types.
fn default_type_key(mime: &str) -> Option<tr::Key> {
    Some(match mime {
        "text/markdown" => tr::Key::TypeMarkdown,
        "text/html" => tr::Key::TypeWeb,
        "text/plain" => tr::Key::TypePlainText,
        "application/pdf" => tr::Key::TypePdf,
        "image/png" => tr::Key::TypeImage,
        "image/jpeg" => tr::Key::TypePhotoJpeg,
        "audio/mpeg" => tr::Key::TypeAudio,
        "video/mp4" => tr::Key::TypeVideo,
        "application/zip" => tr::Key::TypeArchive,
        "application/json" => tr::Key::TypeJson,
        "font/ttf" => tr::Key::TypeFont,
        "inode/directory" => tr::Key::TypeFolder,
        "application/x-shellscript" => tr::Key::TypeScript,
        "application/x-bittorrent" => tr::Key::TypeTorrent,
        "x-scheme-handler/mailto" => tr::Key::TypeMail,
        "application/octet-stream" => tr::Key::TypeUnknownFile,
        _ => return None,
    })
}

fn default_category_label(category: &aurora_apps::DefaultCategory) -> String {
    match category.id {
        "markdown" => tr::t(tr::Key::TypeMarkdown),
        "images" => tr::t(tr::Key::TypeImage),
        "web" => tr::t(tr::Key::TypeWeb),
        "mail" => tr::t(tr::Key::TypeMail),
        _ => default_type_label(category.primary_mime),
    }
}

fn default_category_description(row: &aurora_apps::DefaultCategoryRow) -> String {
    if let Some(name) = &row.current_name {
        name.clone()
    } else if row.candidates.is_empty() {
        tr::t(tr::Key::NoAppDefault)
    } else {
        tr::one(tr::Key::FirstMatch, &row.candidates[0].name)
    }
}

fn power_profile_label(profile: aurora_common::power::PowerProfile) -> String {
    use aurora_common::power::PowerProfile;
    tr::t(match profile {
        PowerProfile::Balanced => tr::Key::Balanced,
        PowerProfile::Performance => tr::Key::Performance,
        PowerProfile::PowerSaver => tr::Key::Saver,
    })
}

/// Draw a small app icon (PNG when available, else a tinted initial badge) at `(x, y)`.
#[allow(clippy::too_many_arguments)]
fn draw_app_icon(
    canvas: &mut GpuPainter,
    text: &mut TextRenderer,
    icons: &mut power_profile::IconCache,
    path: Option<&std::path::Path>,
    fallback_label: &str,
    x: i32,
    y: i32,
    size: i32,
    theme: &aurora_common::theme::Theme,
) {
    if let Some(path) = path
        && let Some(bitmap) = icons.get(path, size.max(1) as u32)
    {
        canvas.blend_bitmap(bitmap, x, y);
        return;
    }
    let [r, g, b, a] = theme.accent_soft;
    canvas.fill_rounded_rect(
        x as f32,
        y as f32,
        size as f32,
        size as f32,
        5.0,
        TextColor::rgba(r, g, b, a.max(36)),
    );
    let [ar, ag, ab, aa] = theme.accent;
    let initial = fallback_label
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string());
    let style =
        TextStyle::new((size as f32 * 0.55).max(8.0), size as f32, "Inter").weight(WEIGHT_TITLE);
    let w = text.measure_styled(&initial, style).ceil() as i32;
    canvas.draw_styled(
        &initial,
        x + (size - w) / 2,
        y,
        (w + 2) as f32,
        style,
        TextColor::rgba(ar, ag, ab, aa),
    );
}

/// A default-application row's label. The row's `label` field is the
/// Chinese-only string from `aurora-apps`; the page paints the catalogue's
/// translation keyed by MIME instead.
fn default_type_label(mime: &str) -> String {
    default_type_key(mime).map_or_else(|| tr::t(tr::Key::TypeUnknownFile), tr::t)
}

/// A default-application row's description: the configured app, "no app", or
/// the first candidate, in the interface language.
#[cfg(test)]
fn default_description(row: &aurora_apps::DefaultRow) -> String {
    if let Some(name) = &row.current {
        name.clone()
    } else if row.candidates.is_empty() {
        tr::t(tr::Key::NoAppDefault)
    } else {
        tr::one(tr::Key::FirstMatch, &row.candidates[0])
    }
}

fn net_kind_label(kind: &aurora_net::DeviceKind) -> String {
    match kind {
        aurora_net::DeviceKind::Wired => tr::t(tr::Key::NetWired),
        aurora_net::DeviceKind::Wifi => "Wi-Fi".to_string(),
        aurora_net::DeviceKind::WifiP2p => "Wi-Fi Direct".to_string(),
        aurora_net::DeviceKind::Other => tr::t(tr::Key::NetOther),
    }
}

fn net_state_label(state: aurora_net::DeviceState) -> String {
    use aurora_net::DeviceState;
    match state {
        DeviceState::Unmanaged => tr::t(tr::Key::StateUnmanaged),
        DeviceState::Unavailable => tr::t(tr::Key::Unavailable),
        DeviceState::Disconnected => tr::t(tr::Key::NotConnected),
        DeviceState::Connecting => tr::t(tr::Key::StateConnecting),
        DeviceState::Connected => tr::t(tr::Key::Connected),
        DeviceState::Disconnecting => tr::t(tr::Key::StateDisconnecting),
        DeviceState::Failed => tr::t(tr::Key::StateFailed),
        DeviceState::Unknown(_) => tr::t(tr::Key::Unknown),
    }
}

fn security_label(security: aurora_net::Security) -> String {
    use aurora_net::Security;
    match security {
        Security::Open => tr::t(tr::Key::SecOpen),
        Security::Wep => "WEP".to_string(),
        Security::Wpa => "WPA".to_string(),
        Security::Wpa2 => "WPA2".to_string(),
        Security::Wpa2Wpa3 => "WPA2/WPA3".to_string(),
        Security::Wpa3 => "WPA3".to_string(),
        Security::Enterprise => tr::t(tr::Key::SecEnterprise),
    }
}

/// A network device's two-line detail, with aurora-net's English enum labels
/// replaced by the Settings catalogue.
fn net_device_detail(device: &aurora_net::DeviceSummary) -> String {
    match (&device.ssid, device.state) {
        (Some(ssid), aurora_net::DeviceState::Connected) => {
            format!("{} · {ssid}", net_kind_label(&device.kind))
        }
        (Some(ssid), state) if state.is_busy() => {
            format!("{} · {ssid}", net_state_label(state))
        }
        _ => format!(
            "{} · {}",
            net_kind_label(&device.kind),
            net_state_label(device.state)
        ),
    }
}

fn bt_kind_label(kind: aurora_bt::DeviceKind) -> String {
    use aurora_bt::DeviceKind;
    match kind {
        DeviceKind::Headset => tr::t(tr::Key::BtHeadset),
        DeviceKind::Headphones => tr::t(tr::Key::BtHeadphones),
        DeviceKind::Speaker => tr::t(tr::Key::BtSpeaker),
        DeviceKind::Keyboard => tr::t(tr::Key::BtKeyboard),
        DeviceKind::Mouse => tr::t(tr::Key::BtMouse),
        DeviceKind::Gamepad => tr::t(tr::Key::BtGamepad),
        DeviceKind::Phone => tr::t(tr::Key::BtPhone),
        DeviceKind::Computer => tr::t(tr::Key::BtComputer),
        DeviceKind::Printer => tr::t(tr::Key::BtPrinter),
        DeviceKind::Camera => tr::t(tr::Key::BtCamera),
        DeviceKind::MediaPlayer => tr::t(tr::Key::BtMediaPlayer),
        DeviceKind::Other => tr::t(tr::Key::BtOther),
    }
}

/// A Bluetooth device's detail line, rebuilt from the booleans so the state
/// word is local and the dBm suffix stays numeric.
fn bt_device_detail(device: &aurora_bt::BtDevice) -> String {
    let state = if device.connected {
        tr::t(tr::Key::Connected)
    } else if device.paired {
        tr::t(tr::Key::Paired)
    } else {
        tr::t(tr::Key::AvailableDevice)
    };
    match device.rssi {
        Some(rssi) if !device.connected => format!("{state} · {rssi} dBm"),
        _ => state.to_string(),
    }
}

fn bluetooth_device_action(device: &aurora_bt::BtDevice) -> (tr::Key, Action) {
    if device.can_disconnect() {
        (
            tr::Key::Disconnect,
            Action::BluetoothDisconnect(device.name.clone()),
        )
    } else if device.can_connect() {
        (
            tr::Key::Connect,
            Action::BluetoothConnect(device.name.clone()),
        )
    } else if device.can_pair() {
        (tr::Key::Pair, Action::BluetoothPair(device.name.clone()))
    } else {
        (
            tr::Key::Forget,
            Action::BluetoothForget(device.name.clone()),
        )
    }
}

/// An adapter's detail: its short name and on/off/scanning state.
fn bt_adapter_detail(adapter: &aurora_bt::Adapter) -> String {
    let state = if adapter.powered {
        if adapter.discovering {
            tr::t(tr::Key::Scanning)
        } else {
            tr::t(tr::Key::On)
        }
    } else {
        tr::t(tr::Key::Off)
    };
    format!("{} · {state}", adapter.short_name())
}

fn main() -> Result<()> {
    aurora_common::set_app_oom_score();
    let arguments: Vec<String> = env::args().collect();
    // Headless display control: setting the scale is a control-socket request,
    // not a Wayland operation, so it works without a window. That makes the
    // settings -> compositor path scriptable (and testable) on its own.
    if let Some(index) = arguments
        .iter()
        .position(|argument| argument == "--apply-scale")
    {
        let scale = arguments
            .get(index + 1)
            .context("--apply-scale needs a value")?
            .parse::<f64>()
            .context("--apply-scale value must be a number")?;
        apply_scale("", scale)?;
        println!("applied scale {scale}");
        return Ok(());
    }
    if arguments
        .iter()
        .any(|argument| argument == "--list-displays")
    {
        println!("{}", list_displays()?);
        return Ok(());
    }

    let settings = Settings::load();
    let requested_page = arguments
        .iter()
        .filter_map(|argument| argument.strip_prefix("--"))
        .find_map(pages::resolve_flag);
    let (tab, initial_about_subpage) = match requested_page {
        Some(pages::PageId::Updates) => (Tab::About, AboutSubpage::Overview),
        Some(pages::PageId::Drivers) => (Tab::About, AboutSubpage::Drivers),
        Some(pages::PageId::Storage) => (Tab::About, AboutSubpage::Storage),
        Some(id) => (tab_for(id), AboutSubpage::Overview),
        None => (Tab::Appearance, AboutSubpage::Overview),
    };
    // The interface language is process-wide state, so it has to be in place
    // before the first string is composed — including the xdg title below.
    i18n::set_language(settings.language);

    // `?hover=` and `?focus=1` in settings.html exist because a static page
    // cannot hover or tab. The screenshot harness needs the same: these hooks
    // paint the hovered row and the focus ring without a pointer or keyboard.
    let language_hover = env::var("AURORA_SETTINGS_HOVER")
        .ok()
        .and_then(|value| language_index(&value));
    let language_focus = env::var("AURORA_SETTINGS_FOCUS").ok().and_then(|value| {
        let value = value.trim();
        if value == "1" || value.eq_ignore_ascii_case("true") {
            Some(settings.language.index())
        } else {
            language_index(value)
        }
    });

    let mut app = App {
        switches: aurora_ui::Switches::default(),
        width: 900,
        height: 600,
        exit: false,
        title_dirty: false,
        text: TextRenderer::new(),
        settings: settings.clone(),
        tab,
        sandbox: load_sandbox_summary(),
        launches: load_recent_launches(),
        // Static facts need no disk reads during redraws.
        machine: machine::Machine::read(),
        // Filled in after the first roundtrip, once wl_output info arrives.
        advertised_outputs: Vec::new(),
        outputs: Vec::new(),
        pending_scale: None,
        resolution: display::ResolutionMenu::default(),
        display_status: String::new(),
        display_failed: false,
        pointer_status: String::new(),
        paper: Default::default(),
        device_overlay: None,
        scroll_steps: Default::default(),
        drag_range: None,
        drag_sound: None,
        typing: input_devices::Typing::default(),
        power_daemon_connected: false,
        power_status: String::new(),
        about_subpage: initial_about_subpage,
        about_storage: system_storage::read().unwrap_or_default(),
        about_advanced_open: env::var_os("AURORA_ABOUT_ADVANCED").is_some(),
        page_transition: aurora_ui::widgets::motion::ViewTransition::default(),
        about_renaming: false,
        about_rename_input: TextInput::new().with_max_chars(48),
        about_copied_until: None,
        pending_copy: None,
        output_scale: 1.0,
        icon_cache: power_profile::IconCache::default(),
        update: UpdateInfo::load(),
        update_request: None,
        last_update_poll: Instant::now(),
        last_apps_poll: Instant::now(),
        flatpak_refresh: None,
        network: NetworkPage::load(),
        accounts: accounts::Accounts::default(),
        bluetooth: BluetoothPage::load(),
        defaults: None,
        defaults_open: None,
        defaults_status: String::new(),
        sound: sound::Page::default(),
        hardware: hardware::Page::default(),
        regions: Vec::new(),
        modifiers: Modifiers::default(),
        nav_query: TextInput::new().with_max_chars(64),
        nav_focused: false,
        language_hover,
        language_focus,
        text_size_menu: None,
        reflow: reflow::View::default(),
        keyboard_focus: None,
        previous_tab: Tab::Appearance,
    };
    if tab == Tab::Accounts {
        app.accounts.enter();
    }
    if tab == Tab::Sound {
        app.sound.refresh();
    }
    if tab == Tab::Power {
        app.refresh_power_profile();
    }
    if hardware::is_tab(tab) {
        app.hardware.enter(tab);
    } else if tab == Tab::About {
        match initial_about_subpage {
            AboutSubpage::Drivers => app.hardware.enter(Tab::Drivers),
            AboutSubpage::Storage => app.hardware.enter(Tab::Storage),
            _ => {}
        }
    }

    // Headless hooks: the network page's controls are otherwise only reachable
    // through the pointer, which a screenshot test cannot aim. They call the
    // same methods the click handlers call.
    if env::var_os("AURORA_NETWORK_SCAN").is_some() {
        app.network.scan();
    }
    if let Ok(spec) = env::var("AURORA_NETWORK_JOIN") {
        // `SSID` joins through the normal path; `SSID:psk` supplies the
        // passphrase the prompt would have collected.
        let (ssid, psk) = match spec.split_once(':') {
            Some((ssid, psk)) => (ssid.to_string(), Some(psk.to_string())),
            None => (spec, None),
        };
        app.network.join(&ssid, psk);
    }
    if let Ok(ssid) = env::var("AURORA_NETWORK_FORGET") {
        app.network.forget(&ssid);
    }
    if let Ok(value) = env::var("AURORA_BLUETOOTH_POWER") {
        app.bluetooth.set_power(value != "0" && value != "off");
    }
    if env::var_os("AURORA_BLUETOOTH_SCAN").is_some() {
        app.bluetooth.scan();
    }
    if let Ok(name) = env::var("AURORA_BLUETOOTH_PAIR") {
        app.bluetooth.pair(&name);
    }
    if let Ok(name) = env::var("AURORA_BLUETOOTH_CONNECT") {
        app.bluetooth.connect(&name);
    }
    // Headless hook: the language list is otherwise only reachable through
    // the pointer. It calls the same `set_language` the click path does, then
    // writes the file a real click would write.
    if let Ok(value) = env::var("AURORA_SETTINGS_LANGUAGE") {
        let language = Language::ALL.iter().copied().find(|language| {
            language.code() == value || language.code().split('-').next() == Some(value.as_str())
        });
        match language {
            Some(language) => {
                app.set_language(language);
                Settings::edit(|s| {
                    s.language = language;
                    Ok(())
                })?;
            }
            None => eprintln!("ignoring unknown AURORA_SETTINGS_LANGUAGE {value:?}"),
        }
    }
    if let Ok(spec) = env::var("AURORA_DEFAULTS_OPEN") {
        // `AURORA_DEFAULTS_OPEN=3` opens page row 3.
        app.load_defaults();
        if let Ok(index) = spec.parse::<usize>() {
            app.defaults_open = Some(index);
        }
    }
    if let Ok(spec) = env::var("AURORA_DEFAULTS_PICK") {
        // `AURORA_DEFAULTS_PICK=<row>:<candidate>` is exactly what a click on
        // the candidate list calls. A bad spec or a failed pick leaves a line
        // in `defaults_status` that the page shows, so a test sees why.
        app.load_defaults();
        match spec.split_once(':') {
            Some((row, candidate)) => match (row.parse::<usize>(), candidate.parse::<usize>()) {
                (Ok(row), Ok(candidate)) => app.pick_default(row, candidate),
                _ => app.defaults_status = format!("Bad pick spec {spec:?}"),
            },
            None => {
                app.defaults_status = format!("Pick spec needs row:candidate, got {spec:?}");
            }
        }
    }
    if env::var_os("AURORA_DEFAULTS_RESTORE").is_some() {
        app.load_defaults();
        app.restore_defaults();
    }
    if let Ok(mode) = env::var("AURORA_POWER_MODE")
        && let Some(profile) = aurora_common::power::PowerProfile::from_dbus_name(&mode)
    {
        app.apply_power_mode(profile);
        let _ = Settings::edit(|s| {
            s.power.profile = profile;
            Ok(())
        });
    }
    if let Ok(subpage) = env::var("AURORA_ABOUT_SUBPAGE") {
        app.about_subpage = match subpage.as_str() {
            "drivers" => {
                app.hardware.enter(Tab::Drivers);
                AboutSubpage::Drivers
            }
            "storage" => {
                app.hardware.enter(Tab::Storage);
                AboutSubpage::Storage
            }
            "licenses" => AboutSubpage::Licenses,
            "privacy" => AboutSubpage::Privacy,
            _ => AboutSubpage::Overview,
        };
    }

    let mut config = AppConfig::new(
        "org.aurora.Settings",
        tr::t(tr::Key::SettingsTitle),
        900,
        600,
    );
    config.min_size = Some((640, 360));
    config.initial_size_from_output = Some(|w, h| {
        let (iw, ih) = layout::initial_size((w.max(1) as u32, h.max(1) as u32));
        (iw as i32, ih as i32)
    });
    config.enable_ime = true;
    config.enable_clipboard = true;
    config.tick_interval = Duration::from_millis(100);
    config.settings = Some(app.settings.clone());
    run_app(config, app)?;
    Ok(())
}

struct App {
    switches: aurora_ui::Switches<Action>,
    width: u32,
    height: u32,
    exit: bool,
    title_dirty: bool,
    text: TextRenderer,
    settings: Settings,
    tab: Tab,
    sandbox: SandboxSummary,
    launches: Vec<(String, String)>,
    advertised_outputs: Vec<AppOutputInfo>,
    /// Current displays. Refreshed from the compositor after every apply.
    outputs: Vec<DisplayInfo>,
    /// Scale the user selected but has not applied yet.
    pending_scale: Option<f64>,
    resolution: display::ResolutionMenu,
    /// Result of the last apply, shown under the selector.
    display_status: String,
    /// Whether `display_status` is an error; the page paints it in `danger`.
    display_failed: bool,
    /// Result of the last pointer apply. Kept separate from `display_status`
    /// so a failure on one tab does not show up on the other.
    pointer_status: String,
    paper: paper::Gallery,
    device_overlay: Option<SceneNode>,
    scroll_steps: aurora_ui::app::ScrollSteps,
    drag_range: Option<(input_devices::Slider, Region)>,
    drag_sound: Option<(sound::SliderTarget, Region)>,
    typing: input_devices::Typing,
    /// Whether `power-profiles-daemon` / `tuned-ppd` answered the last probe.
    power_daemon_connected: bool,
    /// Feedback from the last power-mode change.
    power_status: String,
    /// Active subview inside Settings -> About & Updates.
    about_subpage: AboutSubpage,
    about_storage: Vec<system_storage::Entry>,
    about_advanced_open: bool,
    page_transition: aurora_ui::widgets::motion::ViewTransition<Tab>,
    about_renaming: bool,
    about_rename_input: TextInput,
    about_copied_until: Option<Instant>,
    pending_copy: Option<String>,
    output_scale: f32,
    /// Cached decoded PNG app icons for the Defaults table.
    icon_cache: power_profile::IconCache,
    /// Snapshot of `org.aurora.Update1`, refreshed after every action.
    update: UpdateInfo,
    /// PolicyKit can wait for a password. Keep dispatching Wayland events.
    update_request: Option<(UpdateRequest, bool, JoinHandle<UpdateInfo>)>,
    /// Rate limit for refreshing the Updates tab while a service operation
    /// (download or Flatpak apply) is running.
    last_update_poll: Instant,
    last_apps_poll: Instant,
    flatpak_refresh: Option<JoinHandle<UpdateInfo>>,
    network: NetworkPage,
    accounts: accounts::Accounts,
    bluetooth: BluetoothPage,
    /// The registry and the default-application rows, loaded when the tab is
    /// first shown (scanning every data directory on startup would slow the
    /// window's first frame for a page most sessions never open).
    defaults: Option<(aurora_apps::Registry, Vec<aurora_apps::DefaultCategoryRow>)>,
    /// Page row whose candidate list is open, and the outcome of the last pick.
    defaults_open: Option<usize>,
    defaults_status: String,
    sound: sound::Page,
    hardware: hardware::Page,
    machine: machine::Machine,
    regions: Vec<(Region, Action)>,
    modifiers: Modifiers,
    /// What the nav's search field contains. Filtering the page list is what
    /// makes the 12-page nav usable from the keyboard.
    nav_query: TextInput,
    /// True while the search field owns the keyboard.
    nav_focused: bool,
    /// The language row under the pointer, and the row that owns the keyboard
    /// focus ring. Both are indices into [`Language::ALL`].
    language_hover: Option<usize>,
    language_focus: Option<usize>,
    text_size_menu: Option<usize>,
    reflow: reflow::View,
    keyboard_focus: Option<Action>,
    previous_tab: Tab,
}

impl App {
    fn reference_accounts(&self) -> bool {
        matches!(self.tab, Tab::Accounts | Tab::Pointer | Tab::Keyboard)
            && !reflow::enabled(self.settings.text_size)
    }

    fn uses_reflow(&self) -> bool {
        matches!(
            self.tab,
            Tab::About
                | Tab::Sound
                | Tab::Accounts
                | Tab::Appearance
                | Tab::Wallpaper
                | Tab::Pointer
                | Tab::Keyboard
                | Tab::InputMethod
                | Tab::Drivers
                | Tab::Printers
                | Tab::Startup
                | Tab::Storage
        ) || reflow::enabled(self.settings.text_size)
    }

    fn open_tab(&mut self, tab: Tab, from_keyboard: bool) {
        self.drag_range = None;
        self.drag_sound = None;
        self.about_renaming = false;
        if tab != self.tab {
            self.typing = input_devices::Typing::default();
        }
        if hardware::is_tab(tab) && self.tab != tab {
            self.hardware.enter(tab);
        }
        if tab == Tab::Sound && self.tab != tab {
            self.sound.refresh();
        }
        if tab == Tab::About {
            self.machine.graphics = machine::Machine::read_graphics();
            self.about_storage = system_storage::read().unwrap_or_default();
            self.about_subpage = AboutSubpage::Overview;
            self.refresh_display_outputs();
        }
        if tab == Tab::Power && self.tab != tab {
            self.refresh_power_profile();
        }
        if tab == Tab::Permissions {
            self.sandbox = load_sandbox_summary();
            self.launches = load_recent_launches();
        }
        if self.tab == Tab::Accounts && tab != Tab::Accounts {
            self.accounts.leave();
        }
        if tab == Tab::Accounts && self.tab != Tab::Accounts {
            self.accounts.enter();
        }
        if tab == Tab::Accessibility && self.tab != tab {
            self.previous_tab = self.tab;
        }
        self.tab = tab;
        self.reflow.reset_body();
        self.text_size_menu = None;
        self.resolution = display::ResolutionMenu::default();
        if tab == Tab::Display {
            self.refresh_display_outputs();
        }
        self.nav_query.clear();
        self.nav_focused = false;
        self.language_hover = None;
        self.language_focus = None;
        self.keyboard_focus = from_keyboard.then_some(if tab == Tab::Accessibility {
            Action::Accessibility(accessibility::Control::TextSize)
        } else {
            Action::Tab(tab)
        });
    }

    fn refresh_display_outputs(&mut self) -> bool {
        let mut advertised = collect_outputs(&self.advertised_outputs);
        if self.tab == Tab::Display
            && let Ok(outputs) = display_layout()
        {
            for output in &mut advertised {
                if let Some(live) = outputs.iter().find(|live| live.name == output.name) {
                    output.mode = Some((live.mode_width, live.mode_height, live.refresh_mhz));
                    output.scale = live.scale;
                    output.available_modes.clone_from(&live.available_modes);
                }
            }
        }
        if self.outputs == advertised {
            return false;
        }
        if self.outputs.first().map(|output| &output.name)
            != advertised.first().map(|output| &output.name)
        {
            // A scale picked for a disconnected monitor must not be applied
            // to the next monitor just because it took the first position.
            self.pending_scale = None;
            self.display_status.clear();
            self.display_failed = false;
            self.resolution = display::ResolutionMenu::default();
        } else if self.outputs.first().map(|output| &output.available_modes)
            != advertised.first().map(|output| &output.available_modes)
        {
            self.resolution.close();
        }
        self.outputs = advertised;
        if self.tab == Tab::About {
            self.machine.graphics = machine::Machine::read_graphics();
        }
        true
    }

    fn draw_text_size_menu(
        &mut self,
        canvas: &mut GpuPainter,
        theme: &aurora_common::theme::Theme,
    ) {
        if let Some(selected) = self.text_size_menu
            && let Some((anchor, _)) = self.regions.iter().find(|(_, action)| {
                *action == Action::Accessibility(accessibility::Control::TextSize)
            })
        {
            let anchor = InputRect::new(
                anchor.x as i32,
                anchor.y as i32,
                anchor.width as i32,
                anchor.height as i32,
            );
            let options = accessibility::draw_menu(
                canvas,
                &mut self.text,
                &self.settings,
                theme,
                anchor,
                selected,
            );
            self.regions.splice(..0, options);
        }
    }

    fn next_focus(&mut self, reverse: bool) {
        let modal = self.tab == Tab::Network && self.network.prompt_ssid.is_some();
        let actions: Vec<_> = self
            .regions
            .iter()
            .map(|(_, action)| action)
            .filter(|action| {
                !matches!(
                    action,
                    Action::SetResolution(_) | Action::CloseResolution | Action::SetTextSize(_)
                ) && (!modal
                    || matches!(
                        action,
                        Action::NetworkPromptField | Action::NetworkPromptSubmit
                    ))
            })
            .collect();
        if actions.is_empty() {
            return;
        }
        let current = self
            .keyboard_focus
            .as_ref()
            .and_then(|focused| actions.iter().position(|action| *action == focused));
        let index = match (current, reverse) {
            (Some(index), true) => (index + actions.len() - 1) % actions.len(),
            (Some(index), false) => (index + 1) % actions.len(),
            (None, true) => actions.len() - 1,
            (None, false) if self.tab == Tab::Accessibility => actions
                .iter()
                .position(|action| {
                    **action == Action::Accessibility(accessibility::Control::TextSize)
                })
                .unwrap_or(0),
            (None, false) => 0,
        };
        self.keyboard_focus = Some(actions[index].clone());
        self.nav_focused = matches!(actions[index], Action::NavFocus);
        self.language_focus = None;
        self.reflow.reveal = true;
    }

    fn submit_network_prompt(&mut self) {
        self.network.submit_prompt();
        if reflow::enabled(self.settings.text_size) {
            self.keyboard_focus = Some(if self.network.prompt_ssid.is_some() {
                Action::NetworkPromptField
            } else {
                Action::NetworkScan
            });
            self.reflow.reveal = true;
        }
    }

    fn load_defaults(&mut self) {
        // Scanning the application directories is only needed on this page.
        if self.defaults.is_none() {
            let registry = aurora_apps::Registry::load();
            let rows = aurora_apps::default_category_rows(&registry);
            self.defaults = Some((registry, rows));
        }
    }

    /// Write the chosen application as the default for a category row.
    ///
    /// Re-scans the registry afterwards rather than patching the rows in
    /// memory: `set_default_category` normalises desktop ids across every MIME
    /// in the category, and reading back keeps the "current" marker truthful.
    fn pick_default(&mut self, row: usize, candidate: usize) {
        let Some((_, rows)) = self.defaults.as_ref() else {
            self.defaults_status = tr::t(tr::Key::DefaultsNotLoaded).to_string();
            return;
        };
        let Some(page_row) = rows.get(row) else {
            self.defaults_status = tr::one(tr::Key::NoPageRow, row);
            return;
        };
        let category = page_row.category;
        let Some(app) = page_row.candidates.get(candidate) else {
            self.defaults_status = tr::three(
                tr::Key::NoCandidate,
                candidate,
                category.primary_mime,
                page_row.candidates.len(),
            );
            return;
        };
        let id = app.id.clone();
        let name = app.name.clone();
        match aurora_apps::set_default_category(category, &id) {
            Ok(path) => {
                self.defaults_status = tr::three(
                    tr::Key::DefaultSaved,
                    name,
                    default_category_label(category),
                    path.file_name()
                        .map(|file| file.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                );
                let registry = aurora_apps::Registry::load();
                let rows = aurora_apps::default_category_rows(&registry);
                self.defaults = Some((registry, rows));
                self.defaults_open = None;
            }
            Err(err) => {
                self.defaults_status = tr::one(tr::Key::DefaultSaveFailed, err);
            }
        }
    }

    fn restore_defaults(&mut self) {
        match aurora_apps::restore_default_categories() {
            Ok(_) => {
                self.defaults_status = tr::t(tr::Key::DefaultsRestored);
                let registry = aurora_apps::Registry::load();
                let rows = aurora_apps::default_category_rows(&registry);
                self.defaults = Some((registry, rows));
                self.defaults_open = None;
            }
            Err(err) => {
                self.defaults_status = tr::one(tr::Key::DefaultsRestoreFailed, err);
            }
        }
    }

    fn refresh_power_profile(&mut self) {
        match power_profile::read_active() {
            Ok(profile) => {
                self.power_daemon_connected = true;
                self.settings.power.profile = profile;
            }
            Err(_) => {
                self.power_daemon_connected = false;
            }
        }
    }

    fn apply_power_mode(&mut self, profile: aurora_common::power::PowerProfile) {
        self.settings.power.profile = profile;
        let label = power_profile_label(profile);
        match power_profile::set_active(profile) {
            Ok(()) => {
                self.power_daemon_connected = true;
                self.power_status = tr::one(tr::Key::PowerModeApplied, label);
            }
            Err(err) => {
                self.power_daemon_connected = false;
                self.power_status =
                    tr::two(tr::Key::PowerModeSavedOffline, label, format!("{err:#}"));
            }
        }
    }

    /// Apply a language to this process and the window title.
    ///
    /// The settings file is written by the caller so the click path and the
    /// headless test hook share one implementation of the visible switch.
    fn set_language(&mut self, language: Language) {
        self.settings.language = language;
        i18n::set_language(language);
        self.title_dirty = true;
    }

    /// Send the current pointer settings to the compositor and report what
    /// happened in the page's status line.
    fn apply_pointer(&mut self) {
        match apply_pointer(&self.settings.pointer) {
            Ok(0) => self.pointer_status = tr::t(tr::Key::NoPointerDevice).to_string(),
            Ok(count) => self.pointer_status = tr::one(tr::Key::AppliedPointer, count),
            Err(err) => self.pointer_status = tr::one(tr::Key::Failed, format!("{err:#}")),
        }
    }

    fn accent(&self) -> TextColor {
        let [r, g, b, _] = aurora_common::theme::Theme::from(&self.settings).accent;
        TextColor::rgb(r, g, b)
    }

    fn draw(
        &mut self,
        feedback: &mut aurora_ui::Feedback,
        ime: &TextInputSession,
        animator: &mut aurora_ui::anim::Animator,
    ) -> SceneNode {
        aurora_common::profile_scope!("settings.draw");
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        self.regions.clear();
        self.switches.begin_frame(self.settings.reduce_motion);

        // P0: one theme for every Aurora surface. The settings window uses the
        // design's `--win` as its page background (not the desktop ink: the
        // window is an opaque surface, and `settings.html` paints `--win`
        // behind the nav and cards), with its sidebar one step deeper.
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let background = TextColor::rgba(
            theme.surface[0],
            theme.surface[1],
            theme.surface[2],
            theme.surface[3],
        );
        if self.uses_reflow() {
            let mut canvas = self.reflow_canvas(width, height, &theme, ime);
            self.draw_text_size_menu(&mut canvas, &theme);
            return self.commit_page(canvas, 1.0, background, width, height, feedback);
        }
        let sidebar = TextColor::rgba(
            theme.sidebar[0],
            theme.sidebar[1],
            theme.sidebar[2],
            theme.sidebar[3],
        );
        // The design's `--card` is translucent: 5 % white over the dark window,
        // 4.5 % ink over the light one. It is baked opaque here because the page
        // canvas is already opaque and a card should never pick up the band
        // behind it.
        let [cr, cg, cb, _] = theme.card();
        let card = TextColor::rgb(cr, cg, cb);
        let text = TextColor::rgba(theme.text[0], theme.text[1], theme.text[2], theme.text[3]);
        let secondary = TextColor::rgba(
            theme.text_2[0],
            theme.text_2[1],
            theme.text_2[2],
            theme.text_2[3],
        );
        let tertiary = TextColor::rgba(
            theme.text_3[0],
            theme.text_3[1],
            theme.text_3[2],
            theme.text_3[3],
        );
        let divider = TextColor::rgba(
            theme.hairline[0],
            theme.hairline[1],
            theme.hairline[2],
            theme.hairline[3],
        );
        // `--hairline-2` is the same hue at 5 %; cards, the search field and
        // row hover use it (the theme's `hairline` is the 8 % rule).
        let hairline_2 = if theme.high_contrast {
            divider
        } else {
            TextColor::rgba(divider.r(), divider.g(), divider.b(), 13)
        };
        let accent = self.accent();
        // The design's accent-soft is 14 % in the dark theme and 10 % in the
        // light one (settings.html:20-30); theme.rs still carries 14 % for
        // both, so the settings window derives the delivered alpha.
        let accent_soft = if theme.high_contrast {
            let [r, g, b, a] = theme.accent_soft;
            TextColor::rgba(r, g, b, a)
        } else {
            TextColor::rgba(
                accent.r(),
                accent.g(),
                accent.b(),
                accent_soft_alpha(theme.dark),
            )
        };
        let on_accent = TextColor::rgba(
            theme.on_accent[0],
            theme.on_accent[1],
            theme.on_accent[2],
            theme.on_accent[3],
        );
        let info = TextColor::rgba(theme.info[0], theme.info[1], theme.info[2], theme.info[3]);
        let warning = TextColor::rgba(
            theme.warning[0],
            theme.warning[1],
            theme.warning[2],
            theme.warning[3],
        );
        let danger = TextColor::rgba(
            theme.danger[0],
            theme.danger[1],
            theme.danger[2],
            theme.danger[3],
        );
        // Compose at the design's reference size and scale the finished page
        // into the window. `layout::zoom` is capped at 1.0, so a large window
        // shows the page at its natural size and a small one shrinks it —
        // which is what makes "a page never overflows" true by construction
        // instead of depending on every page's arithmetic.
        let zoom = layout::zoom(width, height);
        let (page_w, page_h) = layout::REFERENCE;
        if env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!(
                "settings-standard page={:?} width={width} height={height} nav={SIDEBAR} zoom={zoom}",
                self.tab
            );
        }
        let mut canvas = GpuPainter::new(page_w, page_h);
        canvas.fill_rect(0, 0, page_w, page_h, background);
        canvas.fill_rect(0, 0, SIDEBAR, page_h, sidebar);
        canvas.fill_rect(SIDEBAR, 0, 1, page_h, divider);

        // The nav from `layout`: a search field, then the design's five groups.
        // The design puts no title above the search field — the window's own
        // titlebar already says "Settings" — so the field is the nav's first
        // row, which is also what keeps the 12 pages inside the 720 px page.
        // The rows come from `layout::nav_rows`, so the geometry the tests pin
        // is the geometry that is painted and hit-tested.
        // Keep the original 100% page geometry while allowing the longer
        // sidebar to scroll independently.
        let shown = layout::filter(self.nav_query.text());
        let nav_rows = layout::nav_rows(&shown);
        let nav_height = nav_rows.last().map_or(page_h, |row| {
            (row.rect.y + row.rect.height + layout::NAV_PAD_Y).max(page_h)
        });
        let mut nav = GpuPainter::new(SIDEBAR, nav_height);
        let search = layout::search_rect();
        // `.search { background:var(--card); border:1px solid var(--hairline-2) }`
        nav.fill_rounded_rect(
            search.x as f32,
            search.y as f32,
            search.width as f32,
            search.height as f32,
            layout::SEARCH_RADIUS,
            card,
        );
        nav.stroke_rounded_rect(
            search.x as f32,
            search.y as f32,
            search.width as f32,
            search.height as f32,
            layout::SEARCH_RADIUS,
            hairline_2,
        );
        draw_search_icon(
            &mut nav,
            search.x + 9,
            search.y + (search.height - 12) / 2,
            secondary,
        );
        let nav_search_rect = InputRect::new(
            // `padding:0 9px; gap:7px`, then the 12 px magnifier.
            search.x + 9 + 12 + 7,
            search.y + 8,
            (search.width - 28 - 9).max(1),
            14,
        );
        if self.nav_focused || !self.nav_query.is_empty() || ime.has_preedit() {
            let style = InputStyle {
                font_size: 10.0,
                line_height: 14.0,
                family: "Inter",
                text,
                placeholder: tertiary,
                background: TextColor::rgba(0, 0, 0, 0),
                border: TextColor::rgba(0, 0, 0, 0),
                accent,
                radius: 0.0,
                padding: 0.0,
            };
            ime.draw_field_gpu(
                &mut nav,
                &self.text,
                &mut self.nav_query,
                nav_search_rect,
                &style,
                self.nav_focused,
                self.nav_focused,
                &tr::t(tr::Key::NavSearch),
            );
        } else {
            nav.draw_text(
                &tr::t(tr::Key::NavSearch),
                nav_search_rect.x,
                nav_search_rect.y,
                nav_search_rect.width as f32,
                10.0,
                14.0,
                "Inter",
                TextWeight::NORMAL,
                tertiary,
            );
        }
        self.regions.push((
            Region::new(search.x, search.y, search.width, search.height),
            Action::NavFocus,
        ));

        if shown.is_empty() {
            nav.draw_text(
                &tr::t(tr::Key::NavNoMatches),
                layout::NAV_PAD_X + 8,
                search.y + search.height + 20,
                layout::NAV_W as f32 - 40.0,
                9.5,
                13.0,
                "Inter",
                TextWeight::NORMAL,
                secondary,
            );
        }
        // UF36: matched-geometry SNAPPY sliding highlight capsule on the 12-page sidebar.
        let mut capsule_sliding = false;
        if let Some(active_row) = nav_rows
            .iter()
            .find(|row| layout::nav_tab(self.tab) == layout::PAGES[row.page].tab)
        {
            let r = active_row.rect;
            let target = aurora_ui::anim::RectSample::new(
                r.x as f32,
                r.y as f32,
                r.width as f32,
                r.height as f32,
                layout::ITEM_RADIUS,
            );
            let (sample, moving) = aurora_ui::widgets::motion::sample_sliding_capsule(
                animator,
                "settings.nav.capsule",
                target,
            );
            capsule_sliding = moving;
            if moving {
                nav.fill_rounded_rect(
                    sample.x,
                    sample.y,
                    sample.width,
                    sample.height,
                    sample.radius,
                    accent_soft,
                );
            }
        }
        for row in nav_rows {
            let page = &layout::PAGES[row.page];
            let active = layout::nav_tab(self.tab) == page.tab;
            if let Some(heading) = row.heading {
                nav.draw_styled(
                    &aurora_i18n::group_label(page.info.group),
                    heading.x + 8,
                    // `padding:9px 8px 4px`, then the 8.5 px line box.
                    heading.y + 9,
                    heading.width as f32 - 16.0,
                    TextStyle::new(8.5, 11.0, "Inter")
                        .weight(WEIGHT_TITLE)
                        .tracking(0.11),
                    tertiary,
                );
            }
            let rect = row.rect;
            if active && !capsule_sliding {
                nav.fill_rounded_rect(
                    rect.x as f32,
                    rect.y as f32,
                    rect.width as f32,
                    rect.height as f32,
                    layout::ITEM_RADIUS,
                    accent_soft,
                );
            }
            let icon_color = if active { accent } else { secondary };
            draw_nav_icon(
                &mut nav,
                page.tab,
                rect.x + layout::ITEM_PAD_X,
                rect.y + (rect.height - layout::ITEM_ICON) / 2,
                icon_color,
            );
            nav.draw_styled(
                &aurora_i18n::page_label(page.info.id),
                rect.x + layout::ITEM_PAD_X + layout::ITEM_ICON + layout::ITEM_GAP,
                rect.y + 8,
                (rect.width - layout::ITEM_PAD_X * 2 - layout::ITEM_ICON - layout::ITEM_GAP) as f32,
                TextStyle::new(10.5, 14.0, "Inter").weight(if active {
                    WEIGHT_LABEL
                } else {
                    WEIGHT_BODY
                }),
                // `.nav-item { color:var(--text-2) }`, `.on { color:var(--accent);
                // font-weight:600 }`.
                if active { accent } else { secondary },
            );
            self.regions.push((
                Region {
                    x: f64::from(rect.x),
                    y: f64::from(rect.y),
                    width: f64::from(rect.width),
                    height: f64::from(rect.height),
                },
                Action::Tab(page.tab),
            ));
        }

        let nav_focus = self.keyboard_focus.as_ref().and_then(|focus| {
            self.regions
                .iter()
                .find(|(_, item)| item == focus)
                .map(|(region, _)| *region)
        });
        let active_page = self.regions.iter().find_map(|(region, item)| {
            (*item == Action::Tab(layout::nav_tab(self.tab))).then_some(*region)
        });
        let reveal_body = self.reflow.reveal;
        let nav_offset =
            self.reflow
                .fit_standard_nav(nav_height, page_h, nav_focus.or(active_page));
        for (region, _) in &mut self.regions {
            region.y -= f64::from(nav_offset);
        }
        canvas.draw_sub_painter(nav, 0, -nav_offset);

        // The page area, from the same layout: 28 px padding inside 880 px of
        // content. The heading is the design's 23 px title at the top of the
        // content column and its 10 px description 4 px below; every page then
        // builds its cards with `layout::card`, which starts below the heading
        // block (`PAGE_HEADING_H`).
        let content = layout::content_rect();
        let content_x = content.x;
        let content_width = content.width;
        let mut permissions_offset = 0;
        if self.tab == Tab::Permissions {
            let [_, apps, audit] =
                layout::permission_cards(self.sandbox.apps.len(), self.launches.len(), 0);
            let target = match &self.keyboard_focus {
                Some(action @ (Action::AppNetwork(_) | Action::AppScreenshot(_)))
                    if reveal_body =>
                {
                    self.sandbox
                        .apps
                        .iter()
                        .position(|app| &app.action() == action)
                        .map(|index| layout::row(apps, index as i32).rect)
                }
                _ => None,
            };
            permissions_offset = self.reflow.fit_standard_body(
                audit.rect.y + audit.rect.height + layout::CONTENT_PAD_Y + 24,
                page_h,
                target,
            );
        }
        // The page identity is shared with the launcher's search, so the
        // heading comes from the same catalogue the nav uses instead of a
        // second match that could fall out of step with the page labels.
        let page_id = layout::page_id_for(self.tab);
        let (title, subtitle) = if page_id == pages::PageId::Language {
            // The delivered language page rewrote its subtitle; the shared
            // catalogue still carries the pre-delivery sentence for the shell.
            (tr::page_title(page_id), tr::t(tr::Key::LanguageSubtitle))
        } else {
            (tr::page_title(page_id), tr::page_subtitle(page_id))
        };
        // The heading sits where `settings.html` puts it: `h1` at the top of
        // the 24 px padded content column in a 34 px line box, its 15 px
        // description 4 px under it. `layout::PAGE_HEADING_H` then places the
        // first card.
        canvas.draw_styled(
            &title,
            content_x,
            content.y - permissions_offset,
            content_width as f32,
            TextStyle::new(
                layout::HEAD_H1,
                f32::from(layout::HEAD_H1_LINE as i16),
                "Inter",
            )
            .weight(WEIGHT_TITLE)
            .tracking(-0.01),
            text,
        );
        canvas.draw_styled(
            &subtitle,
            content_x,
            content.y + layout::HEAD_H1_LINE + layout::HEAD_GAP - permissions_offset,
            content_width as f32,
            TextStyle::new(
                layout::HEAD_SUB,
                f32::from(layout::HEAD_SUB_LINE as i16),
                "Inter",
            ),
            tertiary,
        );
        let sub_tabs = layout::sub_tabs(self.tab);
        if !sub_tabs.is_empty() {
            let (mut bar_node, bar_controls, _) = about_view::build_sub_tabs(
                sub_tabs,
                self.tab,
                &theme,
                &self.text,
                layout::Rect {
                    x: 0,
                    y: content.y + 4 - permissions_offset,
                    width: content_width,
                    height: 0,
                },
                self.settings.text_size,
                self.output_scale,
            );
            let bar_w = bar_controls.last().map_or(0, |(r, _)| r.x + r.width + 4);
            let shift_x = content_x + (content_width - bar_w).max(0);
            bar_node.bounds.left += shift_x;
            bar_node.bounds.right += shift_x;
            canvas.push_node(bar_node);
            for (mut r, act) in bar_controls {
                r.x += shift_x;
                self.regions.push((Region::from(r), act));
            }
        }

        let page = widgets::Painter::new(widgets::Palette {
            card,
            text,
            secondary,
            tertiary,
            accent,
            on_accent,
            hairline: divider,
            danger,
            warning,
            info,
        });

        match self.tab {
            Tab::InputMethod | Tab::Drivers | Tab::Printers | Tab::Startup | Tab::Storage => {
                unreachable!("uses reflow")
            }
            Tab::Accounts => unreachable!("accounts uses the scrollable layout"),
            Tab::Accessibility => {
                let body = accessibility::draw(
                    &mut canvas,
                    &mut self.text,
                    &self.settings,
                    &theme,
                    layout::Rect {
                        y: content.y + layout::PAGE_HEADING_H,
                        ..content
                    },
                );
                body.dump(SIDEBAR, page_h, 0, 0);
                self.regions
                    .extend(body.controls.into_iter().map(|(at, control)| {
                        (
                            Region::new(at.x, at.y, at.width, at.height),
                            Action::Accessibility(control),
                        )
                    }));
            }
            Tab::Appearance => unreachable!("appearance always uses reflow"),
            Tab::Wallpaper => unreachable!("wallpaper always uses reflow"),
            Tab::Lock => {
                // The design's 锁屏 page: what the lock screen shows, then the
                // auto-lock note. The switches write the shared settings file,
                // which the lock client reads when it starts, so the next lock
                // picks them up without a restart.
                let rows: [(&str, &str, bool, Action); 3] = [
                    (
                        &tr::t(tr::Key::ShowMedia),
                        &tr::t(tr::Key::ShowMediaDetail),
                        self.settings.lock.media,
                        Action::LockMedia,
                    ),
                    (
                        &tr::t(tr::Key::ShowNotifications),
                        &tr::t(tr::Key::ShowNotificationsDetail),
                        self.settings.lock.notifications,
                        Action::LockNotifications,
                    ),
                    (
                        &tr::t(tr::Key::MultiUser),
                        &tr::t(tr::Key::MultiUserDetail),
                        self.settings.lock.users,
                        Action::LockUsers,
                    ),
                ];
                let card_box = layout::card(0, 0, layout::card_height(rows.len() as i32));
                canvas.fill_rounded_rect(
                    card_box.rect.x as f32,
                    card_box.rect.y as f32,
                    card_box.rect.width as f32,
                    card_box.rect.height as f32,
                    layout::CARD_RADIUS,
                    card,
                );
                canvas.draw_text(
                    &tr::t(tr::Key::LockContent),
                    card_box.title.x,
                    card_box.title.y,
                    card_box.title.width as f32,
                    11.5,
                    16.0,
                    "Inter",
                    TextWeight::BOLD,
                    text,
                );
                for (index, (label, description, on, action)) in rows.iter().enumerate() {
                    let row = layout::row(card_box, index as i32);
                    canvas.draw_text(
                        label,
                        row.text.x,
                        row.text.y + 8,
                        row.text.width as f32,
                        10.5,
                        14.0,
                        "Inter",
                        TextWeight::MEDIUM,
                        text,
                    );
                    canvas.draw_text(
                        description,
                        row.text.x,
                        row.text.y + 25,
                        row.text.width as f32,
                        8.5,
                        11.0,
                        "Inter",
                        TextWeight::NORMAL,
                        secondary,
                    );
                    draw_toggle(
                        &mut canvas,
                        row.control.x + row.control.width - 44,
                        row.control.y,
                        *on,
                        accent,
                        self.switches.position(action.clone(), *on),
                    );
                    self.regions
                        .push((Region::from(row.control), action.clone()));
                }

                // The auto-lock row has no switch: the timer it follows is the
                // blank timer on the Power page, and a second control for one
                // timer would be a lie. The row links there instead.
                let second = layout::card(
                    0,
                    layout::card_height(rows.len() as i32) + layout::CARD_GAP,
                    layout::card_height(1),
                );
                canvas.fill_rounded_rect(
                    second.rect.x as f32,
                    second.rect.y as f32,
                    second.rect.width as f32,
                    second.rect.height as f32,
                    layout::CARD_RADIUS,
                    card,
                );
                canvas.draw_text(
                    &tr::t(tr::Key::AutoLock),
                    second.title.x,
                    second.title.y,
                    second.title.width as f32,
                    11.5,
                    16.0,
                    "Inter",
                    TextWeight::BOLD,
                    text,
                );
                let row = layout::row(second, 0);
                canvas.draw_text(
                    &tr::t(tr::Key::LockAfterIdle),
                    row.text.x,
                    row.text.y + 8,
                    row.text.width as f32,
                    10.5,
                    14.0,
                    "Inter",
                    TextWeight::MEDIUM,
                    text,
                );
                canvas.draw_text(
                    &tr::t(tr::Key::LockAfterIdleDetail),
                    row.text.x,
                    row.text.y + 25,
                    row.text.width as f32,
                    8.5,
                    11.0,
                    "Inter",
                    TextWeight::NORMAL,
                    secondary,
                );
                let link = self.text.rasterize(
                    &tr::t(tr::Key::PowerPageLink),
                    9.0,
                    12.0,
                    "Inter",
                    accent.as_rgba(),
                    row.control.width as f32,
                );
                canvas.blend_bitmap(
                    &link,
                    row.control.x + row.control.width - link.width as i32,
                    row.control.y + 4,
                );
                self.regions
                    .push((Region::from(row.control), Action::LockAuto));
            }
            Tab::Language => {
                // settings.html?page=language. The delivered page is a `.card`
                // with a `.lang-list` of nine 42 px rows and a `.lhint`; the
                // old .row/dot list was an extrapolation and is gone.
                //
                // Geometry comes from `layout::language_card`, so the 42 px
                // row, 1 px gap, 10 px padding and 8 px radius the tests pin
                // are the ones painted here.
                let card_box = layout::language_card(Language::ALL.len() as i32);
                canvas.fill_rounded_rect(
                    card_box.card.x as f32,
                    card_box.card.y as f32,
                    card_box.card.width as f32,
                    card_box.card.height as f32,
                    layout::LANG_CARD_RADIUS,
                    card,
                );
                canvas.stroke_rounded_rect(
                    card_box.card.x as f32,
                    card_box.card.y as f32,
                    card_box.card.width as f32,
                    card_box.card.height as f32,
                    layout::LANG_CARD_RADIUS,
                    hairline_2,
                );
                // `.card-h h2 { font-size:11.5px; font-weight:650 }` and the
                // 8.5 px summary on the baseline at the right edge.
                canvas.draw_styled(
                    &tr::t(tr::Key::LanguageCardTitle),
                    card_box.title.x,
                    card_box.title.y,
                    card_box.title.width as f32,
                    TextStyle::new(11.5, 16.0, "Inter").weight(WEIGHT_TITLE),
                    text,
                );
                let summary = tr::t(tr::Key::LanguageCardSummary);
                let summary_style = TextStyle::new(8.5, 12.0, "Inter");
                let summary_width = self.text.measure_styled(&summary, summary_style).ceil() as i32;
                canvas.draw_styled_in(
                    &summary,
                    card_box.title.x + card_box.title.width - summary_width,
                    card_box.title.y + 3,
                    summary_width + 2,
                    12,
                    summary_style,
                    tertiary,
                    TextAlign::Left,
                    true,
                    false,
                );

                let selected_background = accent_soft;
                let name_style = TextStyle::new(11.0, 16.0, "Inter").weight(WEIGHT_TITLE);
                let bcp_style = TextStyle::new(8.5, 12.0, "JetBrains Mono");
                let tag_style = TextStyle::new(8.0, 11.0, "Inter");
                for (index, language) in Language::ALL.iter().enumerate() {
                    let rect = layout::language_row(card_box, index as i32);
                    let selected = *language == self.settings.language;
                    let hovered = self.language_hover == Some(index);
                    let focused = self.language_focus == Some(index);
                    // `.lang-row:hover` paints `var(--card)`, which is already
                    // the card behind the list, so only its 1 px border shows;
                    // `.lang-row.on` paints `--accent-soft` and an accent
                    // border. The tick always occupies its 14 px, selected or
                    // not, so choosing a language never shifts the row.
                    if selected {
                        canvas.fill_rounded_rect(
                            rect.x as f32,
                            rect.y as f32,
                            rect.width as f32,
                            rect.height as f32,
                            layout::LANG_ROW_RADIUS,
                            selected_background,
                        );
                        canvas.stroke_rounded_rect(
                            rect.x as f32,
                            rect.y as f32,
                            rect.width as f32,
                            rect.height as f32,
                            layout::LANG_ROW_RADIUS,
                            accent,
                        );
                    } else if hovered {
                        canvas.fill_rounded_rect(
                            rect.x as f32,
                            rect.y as f32,
                            rect.width as f32,
                            rect.height as f32,
                            layout::LANG_ROW_RADIUS,
                            card,
                        );
                        canvas.stroke_rounded_rect(
                            rect.x as f32,
                            rect.y as f32,
                            rect.width as f32,
                            rect.height as f32,
                            layout::LANG_ROW_RADIUS,
                            hairline_2,
                        );
                    }

                    // `.name` keeps its 11/600 size and ellipsizes only when a
                    // narrower container makes that unavoidable; the design
                    // requires `Português (Brasil)` to fit the 1120 baseline.
                    let name_x = rect.x + layout::LANG_ROW_PAD_X;
                    let tag_width = if *language == Language::default() {
                        self.text
                            .measure_styled(&tr::t(tr::Key::DefaultTag), tag_style)
                            .ceil() as i32
                    } else {
                        0
                    };
                    let right_width = if tag_width > 0 {
                        tag_width + layout::LANG_RIGHT_GAP + layout::LANG_TICK
                    } else {
                        layout::LANG_TICK
                    };
                    let bcp = display_tag(*language);
                    let bcp_width = self.text.measure_styled(bcp, bcp_style).ceil() as i32;
                    let name_available = rect.x + rect.width
                        - layout::LANG_ROW_PAD_X
                        - right_width
                        - layout::LANG_ROW_GAP
                        - bcp_width
                        - layout::LANG_ROW_GAP
                        - layout::LANG_BCP_MARGIN
                        - name_x;
                    let name_width = (self
                        .text
                        .measure_styled(language.label(), name_style)
                        .ceil() as i32)
                        .min(name_available.max(1));
                    canvas.draw_styled_in(
                        language.label(),
                        name_x,
                        rect.y + 13,
                        name_width + 1,
                        16,
                        name_style,
                        text,
                        TextAlign::Left,
                        true,
                        false,
                    );

                    let bcp_x =
                        name_x + name_width + layout::LANG_ROW_GAP + layout::LANG_BCP_MARGIN;
                    canvas.draw_styled_in(
                        bcp,
                        bcp_x,
                        rect.y + 15,
                        bcp_width + 1,
                        12,
                        bcp_style,
                        tertiary,
                        TextAlign::Left,
                        true,
                        false,
                    );

                    // `.right` is tag then tick, 8 px apart; the tick is
                    // always laid out and only its opacity changes.
                    let tick_x = rect.x + rect.width - layout::LANG_ROW_PAD_X - layout::LANG_TICK;
                    if selected {
                        draw_check(
                            &mut canvas,
                            tick_x,
                            rect.y + (layout::LANG_ROW_H - layout::LANG_TICK) / 2,
                            layout::LANG_TICK,
                            accent,
                        );
                    }
                    if tag_width > 0 {
                        canvas.draw_styled_in(
                            &tr::t(tr::Key::DefaultTag),
                            tick_x - layout::LANG_RIGHT_GAP - tag_width,
                            rect.y + 16,
                            tag_width + 1,
                            11,
                            tag_style,
                            tertiary,
                            TextAlign::Left,
                            true,
                            false,
                        );
                    }

                    // `.focus { outline:2px solid var(--accent);
                    // outline-offset:2px }`. A row that keeps keyboard focus
                    // paints the ring two pixels outside its border box.
                    if focused {
                        for inset in [3, 4] {
                            canvas.stroke_rounded_rect(
                                (rect.x - inset) as f32,
                                (rect.y - inset) as f32,
                                (rect.width + 2 * inset) as f32,
                                (rect.height + 2 * inset) as f32,
                                layout::LANG_ROW_RADIUS + inset as f32,
                                accent,
                            );
                        }
                    }
                    self.regions
                        .push((Region::from(rect), Action::Language(*language)));
                }

                // The delivered hint replaces the two old `.note` lines. It
                // grows with its wrapped line count; the card's own 440 px and
                // the hint's one line still end far above the 720 px page.
                // `body.light` does not override `--info`; the delivered globe
                // is #6FA8FF in both themes (settings.html:20-30).
                let hint_info = TextColor::rgb(0x6F, 0xA8, 0xFF);
                draw_language_hint(
                    &mut canvas,
                    &mut self.text,
                    card_box.card.x,
                    card_box.hint_top,
                    card_box.card.width,
                    &tr::t(tr::Key::LanguageHint),
                    card,
                    hairline_2,
                    tertiary,
                    hint_info,
                );
            }
            Tab::Display => {
                let outputs = &self.outputs;
                // The design's 显示 page is one card per concern: the monitor
                // itself with its arrangement preview, then the scale selector.
                // The preview shows the mode the compositor is actually
                // running, which is why it is drawn from `self.outputs` rather
                // than from a fixed picture.
                let monitor = layout::card(0, 0, layout::card_height(5) + MONITOR_H + 8);
                page.card(&mut canvas, monitor);
                page.title(
                    &mut canvas,
                    &mut self.text,
                    monitor,
                    &tr::t(tr::Key::Displays),
                );
                let first_name = outputs
                    .first()
                    .map(|output| output.name.clone())
                    .unwrap_or_else(|| tr::t(tr::Key::NoOutputs).to_string());
                page.title_note(&mut canvas, &mut self.text, monitor, &first_name);

                // The preview panel: the design's `.monitor`, a tinted wash with
                // a screen box and a stand. The wash runs from the accent to
                // the info colour, so it follows the chosen accent instead of
                // hardcoding the design's blue.
                let map = layout::Rect {
                    x: monitor.rect.x + layout::CARD_PAD,
                    y: monitor.rows_top,
                    width: monitor.rect.width - 2 * layout::CARD_PAD,
                    height: MONITOR_H,
                };
                let wash = |c: TextColor| {
                    let [r, g, b, _] = c.as_rgba();
                    let channel = |tint: u8, base: u8| {
                        (f32::from(base) * 0.82 + f32::from(tint) * 0.18).round() as u8
                    };
                    TextColor::rgb(channel(r, 12), channel(g, 18), channel(b, 22))
                };
                canvas.fill_linear_gradient_css(
                    map.into(),
                    10.,
                    0.6,
                    [(0., wash(accent)), (1., wash(info))],
                );
                let screen_w = 230.min(map.width - 40);
                let screen_h = 112;
                let screen_x = map.x + (map.width - screen_w) / 2;
                let screen_y = map.y + (map.height - screen_h) / 3;
                canvas.fill_rounded_rect(
                    screen_x as f32,
                    screen_y as f32,
                    screen_w as f32,
                    screen_h as f32,
                    6.0,
                    background,
                );
                canvas.stroke_rounded_rect(
                    screen_x as f32,
                    screen_y as f32,
                    screen_w as f32,
                    screen_h as f32,
                    6.0,
                    divider,
                );
                // A window bar inside the screen, then the mode, then a stand.
                canvas.fill_rounded_rect(
                    (screen_x + 8) as f32,
                    (screen_y + 8) as f32,
                    (screen_w - 16) as f32,
                    6.0,
                    3.0,
                    TextColor::rgba(255, 255, 255, 30),
                );
                if let Some((w, h, _)) = outputs.first().and_then(|output| output.mode) {
                    let label = format!("{w} × {h}");
                    let bitmap = self.text.rasterize(
                        &label,
                        9.0,
                        12.0,
                        "JetBrains Mono",
                        secondary.as_rgba(),
                        120.0,
                    );
                    canvas.blend_bitmap(
                        &bitmap,
                        screen_x + (screen_w - bitmap.width as i32) / 2,
                        screen_y + screen_h / 2 - 6,
                    );
                }
                canvas.fill_rounded_rect(
                    (map.x + map.width / 2 - 35) as f32,
                    (map.y + map.height - 13) as f32,
                    70.0,
                    5.0,
                    3.0,
                    TextColor::rgba(255, 255, 255, 50),
                );

                // The display's own rows, under the preview. The last one is a
                // fact rather than a control, which is why it renders as a
                // badge: there is no HDR toggle to offer.
                let current_mode = outputs.first().and_then(|output| output.mode);
                let modes = outputs
                    .first()
                    .map_or(&[][..], |output| output.available_modes.as_slice());
                let mode_detail = match current_mode {
                    _ if self.resolution.failed => tr::t(tr::Key::ResolutionFailed).to_string(),
                    Some(_) if modes.len() < 2 => tr::t(tr::Key::ResolutionUnavailable).to_string(),
                    Some((w, h, refresh)) => {
                        tr::three(tr::Key::CurrentMode, w, h, format_refresh(refresh))
                    }
                    None => tr::t(tr::Key::NoMode).to_string(),
                };
                let mode_value = match current_mode {
                    Some((w, h, refresh)) => display::mode_label(w, h, refresh),
                    None => tr::t(tr::Key::Unavailable).to_string(),
                };
                let scale_now = outputs.first().map_or(1.0, |output| output.scale);
                let direction = tr::t(tr::Key::Landscape);
                let rows: [(&str, &str, String); 5] = [
                    (&tr::t(tr::Key::Resolution), &mode_detail, mode_value),
                    (
                        &tr::t(tr::Key::Scale),
                        &tr::t(tr::Key::ScaleDetail),
                        format!("{:.0}%", scale_now * 100.0),
                    ),
                    (
                        &tr::t(tr::Key::Orientation),
                        &tr::t(tr::Key::OrientationDetail),
                        direction.to_string(),
                    ),
                    (
                        &tr::t(tr::Key::FullscreenVrr),
                        &tr::t(tr::Key::FullscreenVrrDetail),
                        String::new(),
                    ),
                    (
                        "HDR",
                        &tr::t(tr::Key::HdrDetail),
                        tr::t(tr::Key::Unavailable).to_string(),
                    ),
                ];
                // The rows start below the preview, so they are placed by
                // offsetting the card's own row geometry rather than by a
                // second layout: `layout::row` still owns the columns.
                let rows_top = monitor.rows_top + MONITOR_H + 8;
                let mut resolution_trigger = None;
                for (index, (label, detail, value)) in rows.iter().enumerate() {
                    let base = layout::row(monitor, index as i32);
                    let top = rows_top + index as i32 * layout::ROW_H;
                    let row = layout::Row {
                        rect: layout::Rect {
                            y: top,
                            ..base.rect
                        },
                        text: layout::Rect {
                            y: top,
                            ..base.text
                        },
                        control: layout::Rect {
                            y: top + ROW_MID - 13,
                            ..base.control
                        },
                    };
                    if index > 0 {
                        page.row_rule(&mut canvas, row);
                    }
                    if index == 0 {
                        page.label(&mut canvas, &mut self.text, row, label);
                        canvas.draw_styled(
                            detail,
                            row.text.x,
                            row.text.y + 23,
                            row.text.width as f32,
                            TextStyle::new(8.5, 11.5, "Inter"),
                            if self.resolution.failed {
                                danger
                            } else {
                                tertiary
                            },
                        );
                        let rect = layout::Rect {
                            x: row.control.x + row.control.width - display::TRIGGER_WIDTH,
                            y: row.control.y,
                            width: display::TRIGGER_WIDTH,
                            height: widgets::SELECT_H,
                        };
                        page.select(&mut canvas, &mut self.text, rect, value);
                        if modes.len() > 1 {
                            self.regions
                                .push((Region::from(rect), Action::ToggleResolution));
                            resolution_trigger = Some(rect);
                        } else {
                            canvas.fill_rounded_rect(
                                rect.x as f32,
                                rect.y as f32,
                                rect.width as f32,
                                rect.height as f32,
                                6.0,
                                TextColor::rgba(card.r(), card.g(), card.b(), 128),
                            );
                        }
                        continue;
                    }
                    page.row(&mut canvas, &mut self.text, row, label, detail);
                    if index == 3 {
                        // Approved display addition reuses settings.html .row and .sw.
                        let action = Action::ToggleFullscreenVrr;
                        let on = self.settings.fullscreen_vrr;
                        let right = row.control.x + row.control.width;
                        let mid = row.rect.y + ROW_MID;
                        if env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                            eprintln!(
                                "settings-vrr rows={} row_height={} x={} y={} width={} height={} on={on} dark={} accent={} motion={} transparency={}",
                                rows.len(),
                                row.rect.height,
                                right - widgets::SWITCH_W,
                                mid - widgets::SWITCH_H / 2,
                                widgets::SWITCH_W,
                                widgets::SWITCH_H,
                                self.settings.dark,
                                self.settings.accent,
                                self.settings.reduce_motion,
                                self.settings.reduce_transparency
                            );
                        }
                        page.switch(
                            &mut canvas,
                            right,
                            mid,
                            on,
                            self.switches.position(action.clone(), on),
                        );
                        self.regions.push((
                            Region::from(widgets::Painter::switch_region(right, mid)),
                            action,
                        ));
                    } else if index == rows.len() - 1 {
                        page.badge(
                            &mut canvas,
                            &mut self.text,
                            row.control.x + row.control.width,
                            row.rect.y + ROW_MID,
                            value,
                            Tone::Neutral,
                        );
                    } else {
                        let rect = layout::Rect {
                            x: row.control.x + row.control.width - 96,
                            y: row.control.y,
                            width: 96,
                            height: widgets::SELECT_H,
                        };
                        page.select(&mut canvas, &mut self.text, rect, value);
                    }
                }

                // The scale selector. The compositor owns the actual state;
                // this only sends a request and re-reads the layout, so the
                // panel never shows a value the session is not running at.
                let scale_card = layout::card(
                    0,
                    monitor.rect.height + layout::CARD_GAP,
                    layout::card_height(0) + 40,
                );
                page.card(&mut canvas, scale_card);
                page.title(
                    &mut canvas,
                    &mut self.text,
                    scale_card,
                    &tr::t(tr::Key::Scale),
                );
                let active_scale = self
                    .pending_scale
                    .or_else(|| outputs.first().map(|output| output.scale))
                    .unwrap_or(1.0);
                let presets = [1.0_f64, 1.25, 1.5, 2.0];
                let chip_w = 64;
                let mut chip_x = scale_card.rect.x + layout::CARD_PAD;
                let chip_y = scale_card.rows_top + 4;
                for preset in presets {
                    let selected = (active_scale - preset).abs() < 0.001;
                    let rect = layout::Rect {
                        x: chip_x,
                        y: chip_y,
                        width: chip_w,
                        height: 32,
                    };
                    canvas.fill_rounded_rect(
                        rect.x as f32,
                        rect.y as f32,
                        rect.width as f32,
                        rect.height as f32,
                        8.0,
                        if selected {
                            TextColor::rgba(accent.r(), accent.g(), accent.b(), 70)
                        } else {
                            TextColor::rgba(255, 255, 255, 10)
                        },
                    );
                    let label = format!("{preset}x");
                    canvas.draw_text(
                        &label,
                        rect.x + 12,
                        rect.y + 8,
                        (rect.width - 16) as f32,
                        12.0,
                        16.0,
                        "Inter",
                        TextWeight::MEDIUM,
                        if selected { text } else { secondary },
                    );
                    self.regions
                        .push((Region::from(rect), Action::SelectScale(preset)));
                    chip_x += chip_w + 10;
                }
                let apply = layout::Rect {
                    x: chip_x + 10,
                    y: chip_y,
                    width: 96,
                    height: 32,
                };
                page.primary_button(
                    &mut canvas,
                    &mut self.text,
                    apply,
                    &tr::t(tr::Key::Apply),
                    true,
                );
                self.regions.push((Region::from(apply), Action::ApplyScale));
                let status = if self.display_status.is_empty() {
                    tr::t(tr::Key::ApplyToPrimary).to_string()
                } else {
                    self.display_status.clone()
                };
                canvas.draw_text(
                    &status,
                    scale_card.rect.x + layout::CARD_PAD,
                    chip_y + 38,
                    (scale_card.rect.width - 2 * layout::CARD_PAD) as f32,
                    8.5,
                    12.0,
                    "Inter",
                    TextWeight::NORMAL,
                    if self.display_failed {
                        danger
                    } else {
                        tertiary
                    },
                );
                if let Some(trigger) = resolution_trigger
                    && self.resolution.focus.is_some()
                {
                    let [r, g, b, a] = theme.card_hover();
                    self.resolution.draw(
                        &mut canvas,
                        &mut self.text,
                        display::MenuPaint {
                            trigger,
                            scale: 1.0,
                            focus: accent,
                            modes,
                            current: current_mode,
                            keyboard_focus: self.keyboard_focus == Some(Action::ToggleResolution),
                            background,
                            border: divider,
                            text,
                            hover: TextColor::rgba(r, g, b, a),
                            accent,
                            accent_soft,
                        },
                        &mut self.regions,
                    );
                }
            }
            Tab::Network => {
                // While the tab is open, re-read the devices at most once per
                // second: a link can come up in another window and the page
                // should notice without a D-Bus round trip per frame.
                self.network.refresh_if_due();
                let status = self.network.status.clone();
                let devices: &[aurora_net::DeviceSummary] = status
                    .as_ref()
                    .map(|status| status.devices.as_slice())
                    .unwrap_or(&[]);
                let radio_on = status
                    .as_ref()
                    .is_some_and(|status| status.wireless_enabled);
                let has_wifi = devices
                    .iter()
                    .any(|device| device.kind == aurora_net::DeviceKind::Wifi);

                // The design's 网络 page: one Wi-Fi card whose header carries
                // the radio switch, the devices, then the scan list. One card
                // rather than two, because the list belongs to the radio the
                // header controls.
                //
                // The list is capped so the card fits the reference page: a
                // scan of thirty networks would otherwise run off the bottom
                // and the page is not scrollable. 12 rows is the most that fits
                // under the heading block; the count line says how many were
                // found, so a truncated list is still honest.
                let ap_capacity = (layout::content_rect().height
                    - layout::PAGE_HEADING_H
                    - layout::card_height(0))
                    / layout::ROW_H
                    - 2
                    - devices.len().max(1) as i32
                    - i32::from(has_wifi);
                let ap_capacity = ap_capacity.clamp(0, 12) as usize;
                let shown_aps = self.network.access_points.len().min(ap_capacity);
                if env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                    eprintln!("settings-network access_points={shown_aps}");
                }
                let list_rows = if has_wifi {
                    1 + shown_aps.max(1) as i32
                } else {
                    0
                };
                let rows = 1 + devices.len().max(1) as i32 + list_rows;
                let wifi = layout::card(0, 0, layout::card_height(rows));
                page.card(&mut canvas, wifi);
                page.title(&mut canvas, &mut self.text, wifi, "Wi-Fi");
                if status.is_some() {
                    // The header's status badge, then the switch. The switch is
                    // the design's own control; the badge says what it did.
                    let right = wifi.rect.x + wifi.rect.width - layout::CARD_PAD;
                    let switch_center = wifi.title.y + 8;
                    page.switch(
                        &mut canvas,
                        right,
                        switch_center,
                        radio_on,
                        self.switches.position(Action::NetworkToggleRadio, radio_on),
                    );
                    let badge_right = right - widgets::SWITCH_W - 10;
                    page.badge(
                        &mut canvas,
                        &mut self.text,
                        badge_right,
                        switch_center,
                        &tr::t(if radio_on { tr::Key::On } else { tr::Key::Off }),
                        if radio_on { Tone::Ok } else { Tone::Neutral },
                    );
                    self.regions.push((
                        Region::from(widgets::Painter::switch_region(right, switch_center)),
                        Action::NetworkToggleRadio,
                    ));
                }

                // The radio row explains what the switch does; the device rows
                // follow it.
                let radio_row = layout::row(wifi, 0);
                page.row(
                    &mut canvas,
                    &mut self.text,
                    radio_row,
                    "Wi-Fi",
                    &tr::t(tr::Key::WifiDetail),
                );
                let mut row_index = 1;
                if self.network.status.is_none() && !self.network.error.is_empty() {
                    let row = layout::row(wifi, row_index);
                    page.row_rule(&mut canvas, row);
                    page.row(
                        &mut canvas,
                        &mut self.text,
                        row,
                        &tr::t(tr::Key::NetworkManagerUnavailable),
                        &tr::t(tr::Key::NetworkServiceDetail),
                    );
                    row_index += 1;
                } else if devices.is_empty() {
                    let row = layout::row(wifi, row_index);
                    page.row_rule(&mut canvas, row);
                    page.row(
                        &mut canvas,
                        &mut self.text,
                        row,
                        &tr::t(tr::Key::NoNetworkDevices),
                        &tr::t(tr::Key::NoNetworkDevicesDetail),
                    );
                    row_index += 1;
                }
                for device in devices {
                    let row = layout::row(wifi, row_index);
                    page.row_rule(&mut canvas, row);
                    row_index += 1;
                    let connected = device.state.is_connected();
                    page.row(
                        &mut canvas,
                        &mut self.text,
                        row,
                        &device.name,
                        &net_device_detail(device),
                    );
                    let right = row.control.x + row.control.width;
                    if device.kind == aurora_net::DeviceKind::Wifi {
                        // The device's own action: disconnect a live link, or
                        // ask for a scan when there is none.
                        let (label, action) = if connected {
                            (tr::t(tr::Key::Disconnect), Action::NetworkDisconnect)
                        } else {
                            (tr::t(tr::Key::Scan), Action::NetworkScan)
                        };
                        let width = widgets::button_width(&mut self.text, &label);
                        let rect = layout::Rect {
                            x: right - width,
                            y: row.control.y,
                            width,
                            height: widgets::BUTTON_H,
                        };
                        page.button(&mut canvas, &mut self.text, rect, &label, true);
                        self.regions.push((Region::from(rect), action));
                    } else {
                        page.badge(
                            &mut canvas,
                            &mut self.text,
                            right,
                            row.rect.y + ROW_MID,
                            &tr::t(if connected {
                                tr::Key::Connected
                            } else {
                                tr::Key::NotConnected
                            }),
                            if connected { Tone::Ok } else { Tone::Neutral },
                        );
                    }
                }

                // The scan list, as the design's `.list` inside the same card:
                // a signal meter, the SSID, its security and band, one verb.
                if has_wifi {
                    let header = layout::row(wifi, row_index);
                    page.row_rule(&mut canvas, header);
                    row_index += 1;
                    canvas.draw_text(
                        &tr::t(tr::Key::NearbyNetworks),
                        header.text.x,
                        header.text.y + 9,
                        header.text.width as f32,
                        10.5,
                        14.0,
                        "Inter",
                        TextWeight::BOLD,
                        text,
                    );
                    let scan_label = tr::t(tr::Key::Scan);
                    let scan_width = widgets::button_width(&mut self.text, &scan_label);
                    if !self.network.access_points.is_empty() {
                        let count = if self.network.access_points.len() > shown_aps {
                            tr::two(
                                tr::Key::NetworkCount,
                                self.network.access_points.len(),
                                shown_aps,
                            )
                        } else {
                            tr::one(tr::Key::NetworkCountShort, self.network.access_points.len())
                        };
                        let bitmap = self.text.rasterize(
                            &count,
                            8.0,
                            11.0,
                            "Inter",
                            tertiary.as_rgba(),
                            160.0,
                        );
                        canvas.blend_bitmap(
                            &bitmap,
                            header.control.x + header.control.width
                                - scan_width
                                - 6
                                - bitmap.width as i32,
                            header.text.y + 10,
                        );
                    }
                    let scan_rect = layout::Rect {
                        x: header.control.x + header.control.width - scan_width,
                        y: header.control.y,
                        width: scan_width,
                        height: widgets::BUTTON_H,
                    };
                    page.button(&mut canvas, &mut self.text, scan_rect, &scan_label, true);
                    self.regions
                        .push((Region::from(scan_rect), Action::NetworkScan));

                    if self.network.access_points.is_empty() {
                        page.empty(
                            &mut canvas,
                            &mut self.text,
                            layout::Rect {
                                x: wifi.rect.x + layout::CARD_PAD,
                                y: wifi.rows_top + row_index * layout::ROW_H - 2,
                                width: wifi.rect.width - 2 * layout::CARD_PAD,
                                height: 50,
                            },
                            &tr::t(tr::Key::ScanEmptyTitle),
                            &tr::t(tr::Key::ScanEmptyDetail),
                        );
                    } else {
                        for point in self.network.access_points.iter().take(shown_aps) {
                            let row = layout::row(wifi, row_index);
                            row_index += 1;
                            page.row_rule(&mut canvas, row);
                            // Signal bars, filled for the strength and hollow
                            // after it: five 3 px bars of rising height.
                            let bars = point.bars();
                            let bars_x = row.rect.x + 4;
                            let bars_bottom = row.rect.y + ROW_MID + 6;
                            for bar in 0..5u8 {
                                let height = 4 + i32::from(bar) * 2;
                                canvas.fill_rounded_rect(
                                    (bars_x + i32::from(bar) * 5) as f32,
                                    (bars_bottom - height) as f32,
                                    3.0,
                                    height as f32,
                                    1.0,
                                    if bar < bars {
                                        accent
                                    } else {
                                        TextColor::rgba(140, 150, 165, 70)
                                    },
                                );
                            }
                            let detail = if point.active {
                                format!(
                                    "{} · {} · {}",
                                    security_label(point.security),
                                    point.band(),
                                    tr::t(tr::Key::Connected)
                                )
                            } else {
                                format!("{} · {}", security_label(point.security), point.band())
                            };
                            let text_row = layout::Row {
                                text: layout::Rect {
                                    x: row.text.x + 30,
                                    width: row.text.width - 30,
                                    ..row.text
                                },
                                ..row
                            };
                            page.row(&mut canvas, &mut self.text, text_row, &point.ssid, &detail);
                            let right = row.control.x + row.control.width;
                            let (label, action) = if point.active {
                                (
                                    tr::t(tr::Key::Forget),
                                    Action::NetworkForget(point.ssid.clone()),
                                )
                            } else {
                                (
                                    tr::t(tr::Key::Connect),
                                    Action::NetworkConnect(point.ssid.clone()),
                                )
                            };
                            let width = widgets::button_width(&mut self.text, &label);
                            let rect = layout::Rect {
                                x: right - width,
                                y: row.control.y,
                                width,
                                height: widgets::BUTTON_H,
                            };
                            page.button(&mut canvas, &mut self.text, rect, &label, true);
                            self.regions.push((Region::from(rect), action));
                        }
                    }
                }

                // ---- passphrase prompt --------------------------------
                if let Some(ssid) = self.network.prompt_ssid.clone() {
                    // Drawn as a card pinned to the bottom of the page rather
                    // than as a sheet: it is one field, and the page behind it
                    // stays readable, which is what the user is choosing from.
                    let prompt = layout::Rect {
                        x: content_x,
                        y: content.y + content.height - 44,
                        width: content_width,
                        height: 44,
                    };
                    canvas.fill_rounded_rect(
                        prompt.x as f32,
                        prompt.y as f32,
                        prompt.width as f32,
                        prompt.height as f32,
                        layout::CARD_RADIUS,
                        card,
                    );
                    canvas.draw_text(
                        &tr::one(tr::Key::PasswordFor, ssid),
                        prompt.x + layout::CARD_PAD,
                        prompt.y + 15,
                        160.0,
                        10.5,
                        14.0,
                        "Inter",
                        TextWeight::MEDIUM,
                        text,
                    );
                    let connect_label = tr::t(tr::Key::Connect);
                    let submit_width = widgets::button_width(&mut self.text, &connect_label);
                    let field = InputRect::new(
                        prompt.x + 180,
                        prompt.y + 9,
                        (prompt.width - 180 - submit_width - 6 - 2 * layout::CARD_PAD).max(120),
                        26,
                    );
                    let style = InputStyle {
                        font_size: 11.0,
                        line_height: 16.0,
                        family: "Inter",
                        text,
                        placeholder: secondary,
                        background: TextColor::rgba(255, 255, 255, 12),
                        border: TextColor::rgba(255, 255, 255, 24),
                        accent,
                        radius: 7.0,
                        padding: 10.0,
                    };
                    canvas.draw_text_input(
                        &self.text,
                        &mut self.network.prompt,
                        field,
                        &style,
                        true,
                        &tr::t(tr::Key::PasswordPlaceholder),
                        None,
                    );
                    self.regions.push((
                        Region::new(field.x, field.y, field.width, field.height),
                        Action::NetworkPromptField,
                    ));
                    let submit = layout::Rect {
                        x: prompt.x + prompt.width - layout::CARD_PAD - submit_width,
                        y: prompt.y + 9,
                        width: submit_width,
                        height: widgets::BUTTON_H,
                    };
                    page.primary_button(&mut canvas, &mut self.text, submit, &connect_label, true);
                    self.regions
                        .push((Region::from(submit), Action::NetworkPromptSubmit));
                }

                // The last action's outcome, plus where per-app network
                // permissions live.
                let message = if self.network.message.is_empty() {
                    tr::t(tr::Key::NetworkDeniedNote)
                } else {
                    self.network.message.clone()
                };
                let note_y = if self.network.prompt_ssid.is_some() {
                    content.y + content.height - 58
                } else {
                    (wifi.rect.y + wifi.rect.height + 10).min(content.y + content.height - 14)
                };
                page.note(
                    &mut canvas,
                    &mut self.text,
                    content_x,
                    note_y,
                    content_width,
                    &message,
                );
            }
            Tab::Pointer | Tab::Keyboard => unreachable!(),
            Tab::Power => {
                let power = self.settings.power.clone();
                // The design's 电源 page: the three power modes as preview
                // cards, then the blank/suspend timers and the inhibit switch.
                //
                // The modes are drawn but not clickable: no power-profiles
                // daemon ships in the image, so there is no backend to switch.
                // Rendering them as selected-and-inert would be a lie, so the
                // card says which mode the session is actually in (平衡) and
                // the previews carry no hit region.
                let modes = layout::card(0, 0, layout::card_height(0) + POWER_MODE_H + 14);
                page.card(&mut canvas, modes);
                page.title(
                    &mut canvas,
                    &mut self.text,
                    modes,
                    &tr::t(tr::Key::PowerModes),
                );
                let mode_note = tr::one(
                    if self.power_daemon_connected {
                        tr::Key::PowerModeActive
                    } else {
                        tr::Key::PowerModeOffline
                    },
                    power_profile_label(power.profile),
                );
                page.title_note(&mut canvas, &mut self.text, modes, &mode_note);
                let mode_gap = 8;
                let mode_w = (modes.rect.width - 2 * layout::CARD_PAD - 2 * mode_gap) / 3;
                struct Mode {
                    profile: aurora_common::power::PowerProfile,
                    label: String,
                    from: (u8, u8, u8),
                    to: (u8, u8, u8),
                }
                let modes_rows = [
                    Mode {
                        profile: aurora_common::power::PowerProfile::Balanced,
                        label: tr::t(tr::Key::Balanced),
                        from: (0x3D, 0xDB, 0xA0),
                        to: (0x40, 0x6E, 0xFF),
                    },
                    Mode {
                        profile: aurora_common::power::PowerProfile::Performance,
                        label: tr::t(tr::Key::Performance),
                        from: (0xF5, 0xB9, 0x4C),
                        to: (0xF9, 0x73, 0x16),
                    },
                    Mode {
                        profile: aurora_common::power::PowerProfile::PowerSaver,
                        label: tr::t(tr::Key::Saver),
                        from: (0x3E, 0xE0, 0xA8),
                        to: (0x0E, 0x9B, 0x6C),
                    },
                ];
                for (index, mode) in modes_rows.iter().enumerate() {
                    let selected = power.profile == mode.profile;
                    let (label, from, to) = (mode.label.as_str(), mode.from, mode.to);
                    let x = modes.rect.x + layout::CARD_PAD + index as i32 * (mode_w + mode_gap);
                    let card_rect = layout::Rect {
                        x,
                        y: modes.rows_top,
                        width: mode_w,
                        height: POWER_MODE_H,
                    };
                    let preview = layout::Rect {
                        x: x + 7,
                        y: modes.rows_top + 7,
                        width: mode_w - 14,
                        height: POWER_MODE_H - 30,
                    };
                    canvas.fill_linear_gradient_css(
                        preview.into(),
                        6.,
                        0.4,
                        [
                            (0., TextColor::rgb(from.0, from.1, from.2)),
                            (1., TextColor::rgb(to.0, to.1, to.2)),
                        ],
                    );
                    if selected {
                        canvas.stroke_rounded_rect(
                            (preview.x - 3) as f32,
                            (preview.y - 3) as f32,
                            (preview.width + 6) as f32,
                            (preview.height + 6) as f32,
                            8.0,
                            accent,
                        );
                    }
                    canvas.draw_text(
                        label,
                        x,
                        preview.y + preview.height + 8,
                        mode_w as f32,
                        9.0,
                        13.0,
                        "Inter",
                        TextWeight::MEDIUM,
                        if selected { text } else { secondary },
                    );
                    self.regions
                        .push((Region::from(card_rect), Action::PowerMode(mode.profile)));
                }

                // The timers. Each is a row whose control is a stepper: the
                // arrows stop at the ends of the list instead of wrapping,
                // which is how a stepped choice behaves everywhere else here.
                let timers = layout::card(
                    0,
                    modes.rect.height + layout::CARD_GAP,
                    layout::card_height(3),
                );
                page.card(&mut canvas, timers);
                page.title(
                    &mut canvas,
                    &mut self.text,
                    timers,
                    &tr::t(tr::Key::ScreenAndSleep),
                );
                let rows: [(String, &str, String, Action, Action); 3] = [
                    (
                        tr::t(tr::Key::BlankScreen).to_string(),
                        &tr::t(tr::Key::BlankScreenDetail),
                        timer_label(power.blank_minutes()),
                        Action::PowerBlank(false),
                        Action::PowerBlank(true),
                    ),
                    (
                        tr::t(tr::Key::AutoSuspend).to_string(),
                        &tr::t(tr::Key::AutoSuspendDetail),
                        timer_label(power.suspend_minutes()),
                        Action::PowerSuspend(false),
                        Action::PowerSuspend(true),
                    ),
                    (
                        tr::t(tr::Key::PreventSleep).to_string(),
                        if power.inhibit {
                            &tr::t(tr::Key::PreventSleepOnDetail)
                        } else {
                            &tr::t(tr::Key::PreventSleepOffDetail)
                        },
                        String::new(),
                        Action::PowerInhibit,
                        Action::PowerInhibit,
                    ),
                ];
                for (index, (label, detail, value, back, forward)) in rows.iter().enumerate() {
                    let row = layout::row(timers, index as i32);
                    if index > 0 {
                        page.row_rule(&mut canvas, row);
                    }
                    page.row(&mut canvas, &mut self.text, row, label, detail);
                    let right = row.control.x + row.control.width;
                    if index == rows.len() - 1 {
                        page.switch(
                            &mut canvas,
                            right,
                            row.rect.y + ROW_MID,
                            power.inhibit,
                            self.switches.position(Action::PowerInhibit, power.inhibit),
                        );
                        self.regions.push((
                            Region::from(widgets::Painter::switch_region(
                                right,
                                row.rect.y + ROW_MID,
                            )),
                            back.clone(),
                        ));
                    } else {
                        // A select-looking value with the two step arrows on
                        // its right, which is the design's `.select` plus the
                        // affordance the browser prototype did not have to
                        // draw (its select opened a native menu).
                        let value_rect = layout::Rect {
                            x: row.control.x + row.control.width - 78,
                            y: row.control.y,
                            width: 78,
                            height: widgets::SELECT_H,
                        };
                        page.select(&mut canvas, &mut self.text, value_rect, value);
                        // The arrows sit left of the value, inside the card:
                        // placing them after it put them past the card's inner
                        // edge, where they were clipped to a sliver.
                        for (offset, glyph, action) in
                            [(0, "<", back.clone()), (26, ">", forward.clone())]
                        {
                            let arrow = layout::Rect {
                                x: value_rect.x - 56 + offset,
                                y: value_rect.y,
                                width: 22,
                                height: widgets::SELECT_H,
                            };
                            canvas.fill_rounded_rect(
                                arrow.x as f32,
                                arrow.y as f32,
                                arrow.width as f32,
                                arrow.height as f32,
                                6.0,
                                TextColor::rgba(255, 255, 255, 12),
                            );
                            canvas.draw_text(
                                glyph,
                                arrow.x + 8,
                                arrow.y + 5,
                                12.0,
                                11.0,
                                14.0,
                                "Inter",
                                TextWeight::BOLD,
                                accent,
                            );
                            self.regions.push((Region::from(arrow), action));
                        }
                    }
                }

                // A suspend earlier than the blank is legal but leaves no time
                // with a dark screen; say so instead of silently reordering.
                let note_y = timers.rect.y + timers.rect.height + 10;
                if !self.power_status.is_empty() {
                    page.note(
                        &mut canvas,
                        &mut self.text,
                        content_x,
                        note_y,
                        content_width,
                        &self.power_status,
                    );
                } else if power.suspend_before_blank() {
                    page.note(
                        &mut canvas,
                        &mut self.text,
                        content_x,
                        note_y,
                        content_width,
                        &tr::t(tr::Key::SuspendBeforeBlankNote),
                    );
                } else {
                    page.note(
                        &mut canvas,
                        &mut self.text,
                        content_x,
                        note_y,
                        content_width,
                        &tr::t(tr::Key::PowerPolicyNote),
                    );
                }
            }
            Tab::Defaults => {
                // settings.html:356-365: four-row category table with app
                // icons, expandable handler picker, and a restore-default row.
                self.load_defaults();
                let rows: Vec<aurora_apps::DefaultCategoryRow> = self
                    .defaults
                    .as_ref()
                    .map(|(_, rows)| rows.clone())
                    .unwrap_or_default();
                let open = self.defaults_open;
                let row_h = 44;
                let restore_h = layout::ROW_H + 6;
                let open_extra = open.and_then(|index| rows.get(index)).map_or(0, |row| {
                    ((row.candidates.len().max(1) as i32) * DEFAULTS_CANDIDATE_H).max(0)
                });
                let available = layout::content_rect().height
                    - layout::PAGE_HEADING_H
                    - layout::card_height(0)
                    - DEFAULTS_NOTE_H;
                let body = (rows.len() as i32 * row_h + open_extra + restore_h).min(available);
                let table = layout::Card {
                    rect: layout::Rect {
                        x: content_x,
                        y: layout::content_rect().y + layout::PAGE_HEADING_H,
                        width: content_width,
                        height: layout::card_height(0) + body,
                    },
                    title: layout::Rect {
                        x: content_x + layout::CARD_PAD,
                        y: layout::content_rect().y + layout::PAGE_HEADING_H + layout::CARD_PAD,
                        width: content_width - 2 * layout::CARD_PAD,
                        height: layout::CARD_TITLE_H,
                    },
                    rows_top: layout::content_rect().y
                        + layout::PAGE_HEADING_H
                        + layout::CARD_PAD
                        + layout::CARD_TITLE_H
                        + 8,
                };
                page.card(&mut canvas, table);
                page.title(
                    &mut canvas,
                    &mut self.text,
                    table,
                    &tr::t(tr::Key::FilesAndLinks),
                );
                let configured = rows.iter().filter(|row| row.is_configured()).count();
                let mut top = table.rows_top;
                let limit = table.rect.y + table.rect.height - restore_h;
                let mut skipped = 0;
                for (index, row) in rows.iter().enumerate() {
                    if top + row_h > limit {
                        skipped = rows.len() - index;
                        break;
                    }
                    let expanded = open == Some(index);
                    let base = layout::row(table, 0);
                    let geo = layout::Row {
                        rect: layout::Rect {
                            y: top,
                            height: row_h,
                            ..base.rect
                        },
                        text: layout::Rect {
                            y: top,
                            height: row_h,
                            ..base.text
                        },
                        control: layout::Rect {
                            y: top + (row_h - widgets::BUTTON_H) / 2,
                            ..base.control
                        },
                    };
                    if index > 0 {
                        page.row_rule(&mut canvas, geo);
                    }
                    if expanded {
                        let height = (row_h + open_extra).min(limit - top);
                        canvas.fill_rounded_rect(
                            (geo.rect.x - 6) as f32,
                            (top - 2) as f32,
                            (geo.rect.width + 12) as f32,
                            height as f32,
                            9.0,
                            TextColor::rgba(accent.r(), accent.g(), accent.b(), 26),
                        );
                    }
                    let category_label = default_category_label(row.category);
                    let type_w = 220;
                    canvas.draw_styled(
                        &category_label,
                        geo.text.x,
                        top + 6,
                        type_w as f32,
                        TextStyle::new(10.5, 14.0, "Inter").weight(WEIGHT_LABEL),
                        text,
                    );
                    canvas.draw_styled(
                        row.category.hint,
                        geo.text.x,
                        top + 22,
                        type_w as f32,
                        TextStyle::new(8.5, 12.0, "Inter"),
                        tertiary,
                    );
                    // Column 2: app icon (20x20) + active handler name.
                    let app_x = geo.text.x + type_w + 16;
                    let description = default_category_description(row);
                    draw_app_icon(
                        &mut canvas,
                        &mut self.text,
                        &mut self.icon_cache,
                        row.display_icon(),
                        &description,
                        app_x,
                        top + (row_h - 20) / 2,
                        20,
                        &theme,
                    );
                    let change_label = if expanded {
                        tr::t(tr::Key::Collapse)
                    } else {
                        tr::t(tr::Key::Change)
                    };
                    let change_width = widgets::button_width(&mut self.text, &change_label);
                    let change = layout::Rect {
                        x: geo.control.x + geo.control.width - change_width,
                        y: geo.control.y,
                        width: change_width,
                        height: widgets::BUTTON_H,
                    };
                    let app_text_w = (change.x - (app_x + 28) - 12).max(40);
                    let bitmap = self.text.rasterize(
                        &description,
                        10.0,
                        14.0,
                        "Inter",
                        if row.is_configured() {
                            text.as_rgba()
                        } else {
                            secondary.as_rgba()
                        },
                        app_text_w as f32,
                    );
                    canvas.blend_bitmap(&bitmap, app_x + 28, top + (row_h - 14) / 2);

                    let enabled = !row.candidates.is_empty();
                    page.button(&mut canvas, &mut self.text, change, &change_label, enabled);
                    if enabled {
                        self.regions
                            .push((Region::from(change), Action::DefaultOpen(index)));
                    }
                    top += row_h;

                    if expanded {
                        for (candidate, entry) in row.candidates.iter().enumerate() {
                            if top + DEFAULTS_CANDIDATE_H > limit {
                                break;
                            }
                            let selected = row.current_id.as_deref() == Some(entry.id.as_str());
                            let candidate_rect = layout::Rect {
                                x: geo.text.x + 8,
                                y: top,
                                width: geo.rect.width - 16,
                                height: DEFAULTS_CANDIDATE_H,
                            };
                            if selected {
                                canvas.fill_rounded_rect(
                                    candidate_rect.x as f32,
                                    candidate_rect.y as f32,
                                    candidate_rect.width as f32,
                                    (DEFAULTS_CANDIDATE_H - 2) as f32,
                                    6.0,
                                    TextColor::rgba(accent.r(), accent.g(), accent.b(), 40),
                                );
                            }
                            draw_app_icon(
                                &mut canvas,
                                &mut self.text,
                                &mut self.icon_cache,
                                entry
                                    .icon_path
                                    .as_deref()
                                    .or(row.fallback_icon_path.as_deref()),
                                &entry.name,
                                candidate_rect.x + 8,
                                candidate_rect.y + (DEFAULTS_CANDIDATE_H - 18) / 2,
                                18,
                                &theme,
                            );
                            canvas.draw_text(
                                &entry.name,
                                candidate_rect.x + 34,
                                candidate_rect.y + 5,
                                (candidate_rect.width - 106) as f32,
                                10.5,
                                14.0,
                                "Inter",
                                TextWeight::MEDIUM,
                                if selected { accent } else { text },
                            );
                            if selected {
                                canvas.draw_text(
                                    &tr::t(tr::Key::Current),
                                    candidate_rect.x + candidate_rect.width - 44,
                                    candidate_rect.y + 6,
                                    36.0,
                                    8.0,
                                    11.0,
                                    "Inter",
                                    TextWeight::NORMAL,
                                    accent,
                                );
                            }
                            self.regions.push((
                                Region::from(candidate_rect),
                                Action::DefaultPick(index, candidate),
                            ));
                            top += DEFAULTS_CANDIDATE_H;
                        }
                        if row.candidates.is_empty() && top + DEFAULTS_CANDIDATE_H <= limit {
                            canvas.draw_text(
                                &tr::t(tr::Key::NoAppDeclares),
                                geo.text.x + 8,
                                top + 5,
                                geo.text.width as f32,
                                8.5,
                                12.0,
                                "Inter",
                                TextWeight::NORMAL,
                                tertiary,
                            );
                            top += DEFAULTS_CANDIDATE_H;
                        }
                    }
                }

                // Restore defaults row at the bottom of the card (settings.html:363).
                let base = layout::row(table, 0);
                let restore_y = (top + 6).min(table.rect.y + table.rect.height - layout::ROW_H);
                let restore_row = layout::Row {
                    rect: layout::Rect {
                        y: restore_y,
                        ..base.rect
                    },
                    text: layout::Rect {
                        y: restore_y,
                        ..base.text
                    },
                    control: layout::Rect {
                        y: restore_y + ROW_MID - widgets::BUTTON_H / 2,
                        ..base.control
                    },
                };
                page.row_rule(&mut canvas, restore_row);
                page.row(
                    &mut canvas,
                    &mut self.text,
                    restore_row,
                    &tr::t(tr::Key::RestoreDefaults),
                    &tr::t(tr::Key::RestoreDefaultsDetail),
                );
                let restore_label = tr::t(tr::Key::RestoreDefaults);
                let restore_w = widgets::button_width(&mut self.text, &restore_label);
                let restore_rect = layout::Rect {
                    x: restore_row.control.x + restore_row.control.width - restore_w,
                    y: restore_row.control.y,
                    width: restore_w,
                    height: widgets::BUTTON_H,
                };
                page.button(
                    &mut canvas,
                    &mut self.text,
                    restore_rect,
                    &restore_label,
                    true,
                );
                self.regions
                    .push((Region::from(restore_rect), Action::DefaultsRestore));

                let summary = if skipped > 0 {
                    tr::three(
                        tr::Key::DefaultsConfiguredMore,
                        configured,
                        rows.len(),
                        skipped,
                    )
                } else {
                    tr::two(tr::Key::DefaultsConfigured, configured, rows.len())
                };
                page.title_note(&mut canvas, &mut self.text, table, &summary);

                let status = if self.defaults_status.is_empty() {
                    tr::t(tr::Key::DefaultsNote)
                } else {
                    self.defaults_status.clone()
                };
                page.note(
                    &mut canvas,
                    &mut self.text,
                    content_x,
                    (table.rect.y + table.rect.height + 10).min(content.y + content.height - 14),
                    content_width,
                    &status,
                );
            }
            Tab::Bluetooth => {
                // Same rate limit as the network page: read at most once a
                // second so a paired phone dropping out shows up without a
                // D-Bus poll per frame.
                self.bluetooth.refresh_if_due();
                let status = self.bluetooth.status.clone();
                let powered = status.as_ref().is_some_and(|status| status.powered());
                let adapter = status.as_ref().and_then(|status| status.adapter()).cloned();
                let devices: Vec<aurora_bt::BtDevice> = status
                    .as_ref()
                    .map(|status| status.devices.clone())
                    .unwrap_or_default();
                if env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                    eprintln!(
                        "settings-bluetooth powered={powered} devices={}",
                        devices.len()
                    );
                }

                // The design's 蓝牙 page: an adapter card whose header carries
                // the power switch and a scan button, then one row per device.
                let rows = 1 + (devices.len() as i32).max(1);
                let adapter_card = layout::card(0, 0, layout::card_height(rows));
                page.card(&mut canvas, adapter_card);
                page.title(
                    &mut canvas,
                    &mut self.text,
                    adapter_card,
                    &tr::t(tr::Key::Adapter),
                );
                if let Some(adapter) = &adapter {
                    let right = adapter_card.rect.x + adapter_card.rect.width - layout::CARD_PAD;
                    let switch_center = adapter_card.title.y + 8;
                    page.switch(
                        &mut canvas,
                        right,
                        switch_center,
                        powered,
                        self.switches
                            .position(Action::BluetoothTogglePower, powered),
                    );
                    self.regions.push((
                        Region::from(widgets::Painter::switch_region(right, switch_center)),
                        Action::BluetoothTogglePower,
                    ));
                    // The scan button sits left of the switch, which is the
                    // design's `.card-h` plus a `.button`.
                    let scan_label = tr::t(tr::Key::Scan);
                    let scan_width = widgets::button_width(&mut self.text, &scan_label);
                    let scan = layout::Rect {
                        x: right - widgets::SWITCH_W - 10 - scan_width,
                        y: switch_center - widgets::BUTTON_H / 2,
                        width: scan_width,
                        height: widgets::BUTTON_H,
                    };
                    page.button(&mut canvas, &mut self.text, scan, &scan_label, powered);
                    if powered {
                        self.regions
                            .push((Region::from(scan), Action::BluetoothScan));
                    }
                    // The adapter's own row: what it is, and what it is
                    // discoverable as.
                    let row = layout::row(adapter_card, 0);
                    let detail = tr::one(tr::Key::DiscoverableAs, bt_adapter_detail(adapter));
                    page.row(
                        &mut canvas,
                        &mut self.text,
                        row,
                        &tr::t(tr::Key::BluetoothLabel),
                        &detail,
                    );
                    page.badge(
                        &mut canvas,
                        &mut self.text,
                        row.control.x + row.control.width,
                        row.rect.y + ROW_MID,
                        &tr::t(if powered { tr::Key::On } else { tr::Key::Off }),
                        if powered { Tone::Ok } else { Tone::Neutral },
                    );
                } else {
                    let reason = if self.bluetooth.error.is_empty() {
                        tr::t(tr::Key::NoAdapterFound)
                    } else {
                        tr::t(tr::Key::BluetoothServiceDetail)
                    };
                    let row = layout::row(adapter_card, 0);
                    page.row(
                        &mut canvas,
                        &mut self.text,
                        row,
                        &tr::t(tr::Key::NoAdapterDetected),
                        &reason,
                    );
                }

                // The devices, in the design's `.list` order: name, kind and
                // detail, then one contextual verb plus Forget for a paired
                // device that is not connected.
                // The empty state takes the first device row when there is no
                // adapter at all, so the list below starts at 2 in that case.
                let empty = devices.is_empty() && adapter.is_some();
                let mut row_index = 1;
                if empty {
                    let row = layout::row(adapter_card, row_index);
                    page.row_rule(&mut canvas, row);
                    page.row(
                        &mut canvas,
                        &mut self.text,
                        row,
                        &tr::t(tr::Key::NoDevicesNearby),
                        &tr::t(if powered {
                            tr::Key::PutInPairingMode
                        } else {
                            tr::Key::TurnOnBluetooth
                        }),
                    );
                    row_index += 1;
                }
                for (row_index, device) in (row_index..).zip(devices.iter()) {
                    let row = layout::row(adapter_card, row_index);
                    page.row_rule(&mut canvas, row);
                    // A 28 px kind glyph stands in for an icon theme lookup,
                    // which this window does not do.
                    canvas.fill_rounded_rect(
                        row.rect.x as f32,
                        (row.rect.y + ROW_MID - 14) as f32,
                        28.0,
                        28.0,
                        8.0,
                        if device.connected {
                            accent
                        } else {
                            TextColor::rgba(94, 102, 128, 200)
                        },
                    );
                    canvas.draw_text(
                        device.kind.glyph(),
                        row.rect.x + 9,
                        row.rect.y + ROW_MID - 7,
                        20.0,
                        12.0,
                        16.0,
                        "Inter",
                        TextWeight::BOLD,
                        TextColor::rgb(0xFF, 0xFF, 0xFF),
                    );
                    let detail = format!(
                        "{} · {}",
                        bt_kind_label(device.kind),
                        bt_device_detail(device)
                    );
                    let text_row = layout::Row {
                        text: layout::Rect {
                            x: row.text.x + 36,
                            width: row.text.width - 36,
                            ..row.text
                        },
                        ..row
                    };
                    page.row(&mut canvas, &mut self.text, text_row, &device.name, &detail);
                    // The state badge, then the verb. A connected device needs
                    // only 断开; a paired one needs 连接 and 忘记.
                    let right = row.control.x + row.control.width;
                    let (label, action) = bluetooth_device_action(device);
                    let label = tr::t(label);
                    let verb_width = widgets::button_width(&mut self.text, &label);
                    let verb = layout::Rect {
                        x: right - verb_width,
                        y: row.control.y,
                        width: verb_width,
                        height: widgets::BUTTON_H,
                    };
                    page.button(&mut canvas, &mut self.text, verb, &label, powered);
                    if powered {
                        self.regions.push((Region::from(verb), action));
                    }
                    let badge_right = verb.x - 6;
                    let (state, tone) = if device.connected {
                        (tr::t(tr::Key::Connected), Tone::Ok)
                    } else if device.paired {
                        (tr::t(tr::Key::Paired), Tone::Neutral)
                    } else {
                        (tr::t(tr::Key::NotPaired), Tone::Neutral)
                    };
                    page.badge(
                        &mut canvas,
                        &mut self.text,
                        badge_right,
                        row.rect.y + ROW_MID,
                        &state,
                        tone,
                    );
                }

                let message = if self.bluetooth.message.is_empty() {
                    tr::t(tr::Key::PairedAutoConnectNote)
                } else {
                    self.bluetooth.message.clone()
                };
                page.note(
                    &mut canvas,
                    &mut self.text,
                    content_x,
                    adapter_card.rect.y + adapter_card.rect.height + 10,
                    content_width,
                    &message,
                );
            }
            Tab::Sound => unreachable!("sound always uses reflow"),
            Tab::Permissions => {
                // The design's 权限 page: what the sandbox guarantees, then the
                // app spaces themselves. Count rows separately from apps.
                let summary = tr::two(
                    tr::Key::SandboxSummary,
                    self.sandbox.total,
                    self.sandbox.with_network,
                );
                let [guarantees, second, third] = layout::permission_cards(
                    self.sandbox.apps.len(),
                    self.launches.len(),
                    -permissions_offset,
                );
                page.card(&mut canvas, guarantees);
                page.title(&mut canvas, &mut self.text, guarantees, "App Space");
                page.title_note(
                    &mut canvas,
                    &mut self.text,
                    guarantees,
                    &tr::t(tr::Key::Enabled),
                );
                let rows: [(&str, &str, &str, Tone); 3] = [
                    (
                        &tr::t(tr::Key::SystemReadOnly),
                        &tr::t(tr::Key::SystemReadOnlyDetail),
                        &tr::t(tr::Key::ReadOnly),
                        Tone::Ok,
                    ),
                    (
                        &tr::t(tr::Key::AppWriteScope),
                        &tr::t(tr::Key::AppWriteScopeDetail),
                        &tr::t(tr::Key::Restricted),
                        Tone::Ok,
                    ),
                    (
                        &tr::t(tr::Key::AuditLog),
                        &tr::t(tr::Key::AuditLogDetail),
                        "",
                        Tone::Neutral,
                    ),
                ];
                for (index, (label, detail, badge, tone)) in rows.iter().enumerate() {
                    let row = layout::row(guarantees, index as i32);
                    if index > 0 {
                        page.row_rule(&mut canvas, row);
                    }
                    page.row(&mut canvas, &mut self.text, row, label, detail);
                    let right = row.control.x + row.control.width;
                    if !badge.is_empty() {
                        page.badge(
                            &mut canvas,
                            &mut self.text,
                            right,
                            row.rect.y + ROW_MID,
                            badge,
                            *tone,
                        );
                    }
                }

                // The design's example rows stand in for the user's records.
                let apps = &self.sandbox.apps;
                page.card(&mut canvas, second);
                page.title(&mut canvas, &mut self.text, second, &tr::t(tr::Key::Apps));
                page.title_note(&mut canvas, &mut self.text, second, &summary);
                if apps.is_empty() {
                    let row = layout::row(second, 0);
                    page.row(
                        &mut canvas,
                        &mut self.text,
                        row,
                        &tr::t(tr::Key::NoAppSpaces),
                        &tr::t(tr::Key::NoAppSpacesDetail),
                    );
                } else {
                    for (index, app) in apps.iter().enumerate() {
                        let row = layout::row(second, index as i32);
                        let right = row.control.x + row.control.width;
                        let action = app.action();
                        self.regions.push((
                            Region::from(widgets::Painter::switch_region(
                                right,
                                row.rect.y + ROW_MID,
                            )),
                            action.clone(),
                        ));
                        if row.rect.y + row.rect.height <= 0 || row.rect.y >= page_h {
                            continue;
                        }
                        if index > 0 {
                            page.row_rule(&mut canvas, row);
                        }
                        let policy = app.detail();
                        page.row(&mut canvas, &mut self.text, row, app.id.as_str(), &policy);
                        page.switch(
                            &mut canvas,
                            right,
                            row.rect.y + ROW_MID,
                            app.enabled,
                            self.switches.position(action, app.enabled),
                        );
                    }
                }

                // Recent launches, in the design's note style under the cards.
                let launches = &self.launches;
                page.card(&mut canvas, third);
                page.title(
                    &mut canvas,
                    &mut self.text,
                    third,
                    &tr::t(tr::Key::RecentLaunches),
                );
                page.title_note(
                    &mut canvas,
                    &mut self.text,
                    third,
                    &tr::t(tr::Key::ArgsNotRecorded),
                );
                if launches.is_empty() {
                    let row = layout::row(third, 0);
                    page.row(
                        &mut canvas,
                        &mut self.text,
                        row,
                        &tr::t(tr::Key::NoAuditRecords),
                        &tr::t(tr::Key::NoAuditRecordsDetail),
                    );
                } else {
                    for (index, (id, program)) in launches.iter().enumerate() {
                        let row = layout::row(third, index as i32);
                        if index > 0 {
                            page.row_rule(&mut canvas, row);
                        }
                        page.row(&mut canvas, &mut self.text, row, id, program);
                    }
                }

                // The design's shield note: permissions are per surface.
                let note_y = third.rect.y + third.rect.height + 10;
                page.note(
                    &mut canvas,
                    &mut self.text,
                    content_x,
                    note_y,
                    content_width,
                    &tr::t(tr::Key::PermissionsNote),
                );
                self.reflow
                    .paint_standard_body_scrollbar(&mut canvas, divider);
                if env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                    let visible = apps
                        .iter()
                        .enumerate()
                        .filter(|(index, _)| {
                            let row = layout::row(second, *index as i32).rect;
                            row.y >= 0 && row.y + row.height <= page_h
                        })
                        .map(|(_, app)| format!("{}={}", app.id, app.enabled))
                        .collect::<Vec<_>>()
                        .join(",");
                    eprintln!(
                        "settings-permissions apps={} online={} row_height={} scroll={permissions_offset} visible={visible}",
                        self.sandbox.total,
                        self.sandbox.with_network,
                        layout::ROW_H,
                    );
                }
            }
            Tab::Updates => {
                let update = &self.update;
                // The design's 更新 page: three cards — the current image, the
                // available update with its actions, and the channel. The
                // headline and the detail come from `org.aurora.Update1`, so
                // the page never claims an update that the service did not
                // report.
                let (headline, detail) = update.headline();

                // The current system.
                let current = layout::card(0, 0, layout::card_height(1));
                page.card(&mut canvas, current);
                page.title(
                    &mut canvas,
                    &mut self.text,
                    current,
                    &tr::t(tr::Key::CurrentSystem),
                );
                page.title_note(
                    &mut canvas,
                    &mut self.text,
                    current,
                    update
                        .current
                        .as_deref()
                        .unwrap_or(&tr::t(tr::Key::UnknownImage)),
                );
                let row = layout::row(current, 0);
                page.row(
                    &mut canvas,
                    &mut self.text,
                    row,
                    &tr::one(
                        tr::Key::ImmutableCurrent,
                        update.current.as_deref().unwrap_or("Aurora"),
                    ),
                    &tr::t(tr::Key::SignedBeforeStage),
                );
                let right = row.control.x + row.control.width;
                let check_label = tr::t(tr::Key::CheckUpdates);
                let check_width = widgets::button_width(&mut self.text, &check_label);
                let check = layout::Rect {
                    x: right - check_width,
                    y: row.control.y,
                    width: check_width,
                    height: widgets::BUTTON_H,
                };
                page.primary_button(
                    &mut canvas,
                    &mut self.text,
                    check,
                    &check_label,
                    update.phase != "checking",
                );
                self.regions
                    .push((Region::from(check), Action::UpdateCheck));

                // The available update, with its progress and actions.
                let available_rows = if update.transfer_fraction().is_some() {
                    2
                } else {
                    1
                };
                let available = layout::card(
                    0,
                    current.rect.height + layout::CARD_GAP,
                    layout::card_height(available_rows) + 34,
                );
                page.card(&mut canvas, available);
                page.title(
                    &mut canvas,
                    &mut self.text,
                    available,
                    &tr::t(tr::Key::AvailableUpdate),
                );
                let reboot_note = if update.update_available {
                    tr::t(tr::Key::RebootTonight)
                } else {
                    String::new()
                };
                page.title_note(&mut canvas, &mut self.text, available, &reboot_note);
                let row = layout::row(available, 0);
                page.row(&mut canvas, &mut self.text, row, &headline, &detail);
                let right = row.control.x + row.control.width;
                let install_label = tr::t(tr::Key::Install);
                let install_width = widgets::button_width(&mut self.text, &install_label);
                let install = layout::Rect {
                    x: right - install_width,
                    y: row.control.y,
                    width: install_width,
                    height: widgets::BUTTON_H,
                };
                let install_ready = update.phase == "staged";
                page.primary_button(
                    &mut canvas,
                    &mut self.text,
                    install,
                    &install_label,
                    install_ready,
                );
                if install_ready {
                    self.regions
                        .push((Region::from(install), Action::UpdateApply));
                }
                let download_label = tr::t(tr::Key::Download);
                let download_width = widgets::button_width(&mut self.text, &download_label);
                let download = layout::Rect {
                    x: install.x - 6 - download_width,
                    y: install.y,
                    width: download_width,
                    height: widgets::BUTTON_H,
                };
                page.button(
                    &mut canvas,
                    &mut self.text,
                    download,
                    &download_label,
                    update.update_available && update.phase == "idle",
                );
                if update.update_available && update.phase == "idle" {
                    self.regions
                        .push((Region::from(download), Action::UpdateDownload));
                }

                // The progress bar, only while downloading. It is a row of its
                // own so the card's height accounts for it rather than drawing
                // over the row above.
                if let Some(fraction) = update.transfer_fraction() {
                    let progress = layout::row(available, 1);
                    let track = layout::Rect {
                        x: progress.rect.x,
                        y: progress.rect.y + 16,
                        width: progress.rect.width,
                        height: 6,
                    };
                    canvas.fill_rounded_rect(
                        track.x as f32,
                        track.y as f32,
                        track.width as f32,
                        track.height as f32,
                        3.0,
                        TextColor::rgba(255, 255, 255, 14),
                    );
                    let filled = ((track.width as f64) * fraction) as i32;
                    if filled > 0 {
                        canvas.fill_rounded_rect(
                            track.x as f32,
                            track.y as f32,
                            filled as f32,
                            track.height as f32,
                            3.0,
                            accent,
                        );
                    }
                }

                if let Some(staged) = &update.staged {
                    page.note(
                        &mut canvas,
                        &mut self.text,
                        available.rect.x + layout::CARD_PAD,
                        available.rect.y + available.rect.height - 16,
                        available.rect.width - 2 * layout::CARD_PAD,
                        &tr::one(tr::Key::StagedImage, staged),
                    );
                }

                // The channel, and the rollback that belongs beside it: both
                // are one decision about which image this machine runs.
                let channel = layout::card(
                    0,
                    current.rect.height
                        + layout::CARD_GAP
                        + available.rect.height
                        + layout::CARD_GAP,
                    layout::card_height(2),
                );
                page.card(&mut canvas, channel);
                page.title(
                    &mut canvas,
                    &mut self.text,
                    channel,
                    &tr::t(tr::Key::UpdateChannel),
                );
                let channel_row = layout::row(channel, 0);
                page.row(
                    &mut canvas,
                    &mut self.text,
                    channel_row,
                    &tr::t(tr::Key::ReleaseChannel),
                    &tr::t(tr::Key::StableChannelDetail),
                );
                let options = [tr::t(tr::Key::Stable), tr::t(tr::Key::Testing)];
                // The channel is fixed: the OCI reference is baked into the
                // image, and switching it is a system-state write that only
                // `aurora-updated` may do. The control shows the truth
                // (stable) and offers no false choice.
                let segmented = layout::Rect {
                    x: channel_row.control.x + channel_row.control.width - 108,
                    y: channel_row.control.y + 1,
                    width: 108,
                    height: 24,
                };
                let option_refs = [options[0].as_str(), options[1].as_str()];
                page.segmented(&mut canvas, &mut self.text, segmented, &option_refs, 0);
                page.title_note(
                    &mut canvas,
                    &mut self.text,
                    channel,
                    &tr::t(tr::Key::ReadOnly),
                );

                let rollback_row = layout::row(channel, 1);
                page.row_rule(&mut canvas, rollback_row);
                page.row(
                    &mut canvas,
                    &mut self.text,
                    rollback_row,
                    &tr::t(tr::Key::Rollback),
                    &tr::t(tr::Key::RollbackDetail),
                );
                let rollback_label = tr::t(tr::Key::Rollback);
                let rollback_width = widgets::button_width(&mut self.text, &rollback_label);
                let rollback = layout::Rect {
                    x: rollback_row.control.x + rollback_row.control.width - rollback_width,
                    y: rollback_row.control.y,
                    width: rollback_width,
                    height: widgets::BUTTON_H,
                };
                page.button(&mut canvas, &mut self.text, rollback, &rollback_label, true);
                self.regions
                    .push((Region::from(rollback), Action::UpdateRollback));

                // The policy note: updates need authorization and the old
                // image stays bootable.
                page.note(
                    &mut canvas,
                    &mut self.text,
                    content_x,
                    (channel.rect.y + channel.rect.height + 10)
                        .min(content.y + content.height - 14),
                    content_width,
                    &tr::t(tr::Key::UpdatePolicyNote),
                );
            }
            Tab::About => unreachable!("about always uses reflow"),
        }

        if let Some(action) = &self.keyboard_focus
            && let Some((region, _)) = self.regions.iter().find(|(_, item)| item == action)
        {
            accessibility::focus_ring(
                &mut canvas,
                InputRect::new(
                    region.x as i32,
                    region.y as i32,
                    region.width as i32,
                    region.height as i32,
                ),
                theme.focus,
            );
        }
        self.draw_text_size_menu(&mut canvas, &theme);
        self.commit_page(canvas, zoom, background, page_w, page_h, feedback)
    }

    fn commit_page(
        &mut self,
        mut canvas: GpuPainter,
        zoom: f32,
        background: TextColor,
        _page_w: i32,
        _page_h: i32,
        feedback: &mut aurora_ui::Feedback,
    ) -> SceneNode {
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        // The page and its hit regions are both pre-zoom, including reflow.
        let controls = self.regions.iter().filter_map(|(r, action)| {
            if (self.text_size_menu.is_some() && !matches!(action, Action::SetTextSize(_)))
                || (self.resolution.focus.is_some()
                    && !matches!(action, Action::SetResolution(_) | Action::ToggleResolution))
            {
                return None;
            }
            match action {
                Action::NavFocus
                | Action::NetworkPromptField
                | Action::CloseResolution
                | Action::Range(_)
                | Action::KeyTest => None,
                Action::Language(_) | Action::SetResolution(_) => Some(r.custom()),
                Action::Tab(_) => Some(r.rounded(layout::ITEM_RADIUS)),
                Action::Accent(_) => Some(r.rounded(r.height as f32 / 2.)),
                _ => Some(r.rounded(6.)),
            }
        });
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let fx = feedback.paint_nodes(&mut canvas.ids, &theme, controls);
        canvas.extend(fx);
        if self.switches.animating() {
            feedback.request_frame();
        }
        let origin = if self.uses_reflow() {
            (0, 0)
        } else {
            layout::page_origin(width, height, zoom)
        };
        canvas.into_fitted_node(
            width,
            height,
            origin,
            zoom,
            background,
            self.device_overlay.take().into_iter().collect(),
        )
    }
}

fn draw_toggle(
    canvas: &mut GpuPainter,
    x: i32,
    y: i32,
    on: bool,
    accent: TextColor,
    progress: f32,
) {
    canvas.fill_rounded_rect(
        x as f32,
        y as f32,
        44.0,
        24.0,
        12.0,
        if on {
            accent
        } else {
            TextColor::rgba(0x78, 0x7E, 0x8C, 255)
        },
    );
    let knob_x = aurora_ui::switch_thumb(Region::new(x, y, 44, 24), 18, 3, progress).x;
    canvas.fill_rounded_rect(
        knob_x as f32,
        (y + 3) as f32,
        18.0,
        18.0,
        9.0,
        TextColor::rgb(0xFF, 0xFF, 0xFF),
    );
}

impl App {
    fn handle_pointer(&mut self, event: &PointerInput) -> bool {
        // `.lang-row:hover` is pointer state, not a static class: track the
        // row under the cursor and repaint only when it changes. The
        // screenshot harness sets the same field through
        // AURORA_SETTINGS_HOVER.
        let (x, y) = self.page_pointer((event.x, event.y));
        if self.tab == Tab::Wallpaper {
            if self.paper.confirm.is_some() && matches!(event.kind, PointerEventKind::Axis { .. }) {
                return true;
            }
            if matches!(
                event.kind,
                PointerEventKind::Motion { .. } | PointerEventKind::Leave { .. }
            ) {
                let hover = self.regions.iter().find_map(|(r, a)| match a {
                    Action::Paper(c)
                        if r.contains(x, y)
                            && matches!(event.kind, PointerEventKind::Motion { .. }) =>
                    {
                        Some(c.clone())
                    }
                    _ => None,
                });
                let changed = self.paper.hover != hover;
                self.paper.hover = hover;
                return changed;
            }
        }
        match event.kind {
            PointerEventKind::Release { button: 0x110, .. } => {
                self.drag_range = None;
                self.drag_sound = None;
            }
            PointerEventKind::Motion { .. } if self.drag_range.is_some() => {
                self.adjust_range(x);
                return true;
            }
            PointerEventKind::Motion { .. } if self.drag_sound.is_some() => {
                self.adjust_sound_slider(x);
                return true;
            }
            _ => {}
        }
        match &event.kind {
            PointerEventKind::Motion { .. } => {
                let mut redraw = false;
                if self.tab == Tab::Accounts {
                    let hover = self.regions.iter().find_map(|(region, action)| {
                        if let Action::Account(control) = action
                            && region.contains(x, y)
                        {
                            Some(control.clone())
                        } else {
                            None
                        }
                    });
                    if self.accounts.hover != hover {
                        self.accounts.hover = hover;
                        redraw = true;
                    }
                }
                if self.resolution.focus.is_some() {
                    let hovered = self
                        .regions
                        .iter()
                        .find_map(|(region, action)| match action {
                            Action::SetResolution(mode) if region.contains(x, y) => Some(*mode),
                            _ => None,
                        });
                    if self.resolution.hovered != hovered {
                        self.resolution.hovered = hovered;
                        redraw = true;
                    }
                    return redraw;
                }
                let hovered = if self.tab == Tab::Language {
                    self.regions
                        .iter()
                        .find_map(|(region, action)| match action {
                            Action::Language(language) if region.contains(x, y) => {
                                Some(language.index())
                            }
                            _ => None,
                        })
                } else {
                    None
                };
                if self.language_hover != hovered {
                    self.language_hover = hovered;
                    redraw = true;
                }
                return redraw;
            }
            PointerEventKind::Leave { .. } => {
                return self.language_hover.take().is_some()
                    || self.resolution.hovered.take().is_some();
            }
            PointerEventKind::Axis { vertical, .. } => {
                let over_menu = self.resolution.focus.is_some()
                    && self.regions.iter().any(|(region, action)| {
                        *action == Action::CloseResolution && region.contains(x, y)
                    });
                return if self.text_size_menu.is_some() {
                    false
                } else if over_menu {
                    let delta = self.scroll_steps.rows(*vertical, 1) as isize;
                    let count = self
                        .outputs
                        .first()
                        .map_or(0, |output| output.available_modes.len());
                    self.resolution.scroll(delta, count)
                } else if self.uses_reflow() {
                    let delta = if vertical.absolute == 0.0 {
                        vertical.discrete * 36
                    } else {
                        vertical.absolute.round() as i32
                    };
                    self.reflow
                        .scroll(x, self.width as i32, self.reference_accounts(), delta)
                } else {
                    let (x, _) = self.page_pointer((x, 0.0));
                    let delta = if vertical.absolute == 0.0 {
                        vertical.discrete * 36
                    } else {
                        vertical.absolute.round() as i32
                    };
                    if x < f64::from(SIDEBAR) {
                        self.reflow.scroll_standard_nav(delta)
                    } else {
                        self.tab == Tab::Permissions && self.reflow.scroll_body(delta)
                    }
                };
            }
            _ => {}
        }
        let PointerEventKind::Press { button, .. } = event.kind else {
            return false;
        };
        if button != 0x110 {
            return false;
        }
        let action = self
            .regions
            .iter()
            .find(|(region, action)| {
                region.contains(x, y)
                    && (!matches!(action, Action::AppNetwork(_) | Action::AppScreenshot(_))
                        || self.uses_reflow()
                        || (0.0..f64::from(layout::REFERENCE.1)).contains(&y))
            })
            .map(|(_, action)| action.clone());
        if self.text_size_menu.is_some() && !matches!(action, Some(Action::SetTextSize(_))) {
            self.text_size_menu = None;
            return true;
        }
        if self.resolution.focus.is_some()
            && !matches!(
                action,
                Some(Action::ToggleResolution | Action::SetResolution(_))
            )
        {
            self.resolution.close();
            self.keyboard_focus = None;
            return true;
        }
        let Some(action) = action else {
            if self.keyboard_focus == Some(Action::KeyTest) {
                self.keyboard_focus = None;
                return true;
            }
            return false;
        };
        self.nav_focused = false;
        if let Action::Range(slider) = action {
            self.drag_range = self
                .regions
                .iter()
                .find(|(_, a)| *a == action)
                .map(|(r, _)| (slider, *r));
            self.keyboard_focus = Some(action);
            self.adjust_range(x);
            return true;
        }
        if let Action::Sound(ref ctl) = action {
            let target = match ctl {
                sound::Control::OutputVolumeSlider => Some(sound::SliderTarget::Output),
                sound::Control::MicVolumeSlider => Some(sound::SliderTarget::Mic),
                sound::Control::EffectsVolumeSlider => Some(sound::SliderTarget::Effects),
                sound::Control::StreamVolumeSlider(id) => Some(sound::SliderTarget::Stream(*id)),
                _ => None,
            };
            if let Some(target) = target {
                self.drag_sound = self
                    .regions
                    .iter()
                    .find(|(_, a)| *a == action)
                    .map(|(r, _)| (target, *r));
                self.keyboard_focus = Some(action);
                self.adjust_sound_slider(x);
                return true;
            }
        }
        self.keyboard_focus = matches!(
            action,
            Action::KeyTest
                | Action::NetworkPromptField
                | Action::NetworkPromptSubmit
                | Action::Account(accounts::Control::Field(_) | accounts::Control::ChooseRole)
        )
        .then(|| action.clone());
        self.activate_action(action, false);
        true
    }
}

impl App {
    fn activate_account(&mut self, control: accounts::Control, keyboard: bool) {
        use accounts::{Control, Form, Screen};
        let old = self.accounts.screen;
        self.accounts.activate(control.clone());
        if old != self.accounts.screen {
            self.reflow.reset_body();
            self.keyboard_focus = Some(Action::Account(match self.accounts.screen {
                Screen::Form(Form::Disable | Form::Delete | Form::Terminate | Form::Migrate) => {
                    Control::Cancel
                }
                Screen::List => self
                    .accounts
                    .focus_after_request()
                    .unwrap_or(Control::Form(Form::Create)),
                _ => Control::Back,
            }));
        } else if control == Control::Submit {
            self.keyboard_focus = self.accounts.focus_after_request().map(Action::Account);
        } else if matches!(control, Control::Admin(_)) {
            self.keyboard_focus = Some(Action::Account(Control::ChooseRole));
        } else if keyboard || matches!(control, Control::Field(_) | Control::ChooseRole) {
            self.keyboard_focus = Some(Action::Account(control));
        }
        self.reflow.reveal = true;
    }

    fn account_key(&mut self, event: &KeyInput) -> bool {
        use accounts::{Control, Screen};
        use aurora_text::Movement;
        if self.nav_focused {
            return false;
        }
        match event.keysym {
            Keysym::Escape if self.accounts.role_open => {
                self.accounts.role_open = false;
                self.keyboard_focus = Some(Action::Account(Control::ChooseRole));
            }
            Keysym::Escape if self.accounts.screen != Screen::List => {
                self.activate_account(Control::Back, true);
            }
            Keysym::Up | Keysym::Down
                if matches!(
                    self.keyboard_focus,
                    Some(Action::Account(Control::ChooseRole | Control::Admin(_)))
                ) =>
            {
                self.accounts.role_open = true;
                self.keyboard_focus = Some(Action::Account(Control::Admin(
                    event.keysym == Keysym::Down,
                )));
                self.reflow.reveal = true;
            }
            _ => {
                let Some(Action::Account(Control::Field(field))) = self.keyboard_focus else {
                    return false;
                };
                if self.accounts.busy() {
                    return true;
                }
                match event.keysym {
                    Keysym::Tab | Keysym::ISO_Left_Tab => return false,
                    Keysym::Return | Keysym::KP_Enter => {
                        self.activate_account(Control::Submit, true)
                    }
                    _ => {
                        let input = self.accounts.field(field);
                        match event.keysym {
                            Keysym::BackSpace => {
                                input.backspace();
                            }
                            Keysym::Delete => {
                                input.delete_forward();
                            }
                            Keysym::Left => input.move_caret(Movement::Left, self.modifiers.shift),
                            Keysym::Right => {
                                input.move_caret(Movement::Right, self.modifiers.shift)
                            }
                            Keysym::Home => input.move_caret(Movement::Home, self.modifiers.shift),
                            Keysym::End => input.move_caret(Movement::End, self.modifiers.shift),
                            Keysym::a if self.modifiers.ctrl => input.select_all(),
                            _ if !self.modifiers.ctrl => {
                                if let Some(value) = event.utf8.as_deref() {
                                    input.insert_str(value);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        true
    }

    fn page_pointer(&self, (x, y): (f64, f64)) -> (f64, f64) {
        if self.uses_reflow() {
            return (x, y);
        }
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        let zoom = layout::zoom(width, height);
        let (origin_x, origin_y) = layout::page_origin(width, height, zoom);
        layout::to_page(x - f64::from(origin_x), y - f64::from(origin_y), zoom)
    }

    // GetStatus only reads the caller's snapshot. Never start a network check
    // on focus, or let a slow D-Bus call block pointer and keyboard events.
    fn refresh_flatpak_counts(&mut self) {
        if self.flatpak_refresh.is_none() {
            self.flatpak_refresh = Some(std::thread::spawn(UpdateInfo::request_status));
            self.last_apps_poll = Instant::now();
        }
    }

    fn start_update_request(&mut self, request: UpdateRequest, keyboard: bool) {
        if self.update_request.is_some() {
            return;
        }
        self.update.error.clear();
        if matches!(request, UpdateRequest::Check) {
            self.update.phase = "checking".into();
            self.update.message.clear();
        }
        let worker = std::thread::spawn(move || UpdateInfo::request(request));
        self.update_request = Some((request, keyboard, worker));
    }

    fn finish_update_request(&mut self) -> bool {
        let Some((request, keyboard, worker)) = self
            .update_request
            .take_if(|(_, _, worker)| worker.is_finished())
        else {
            return false;
        };
        self.update.replace_system(
            worker
                .join()
                .unwrap_or_else(|_| UpdateInfo::request_status()),
        );
        self.last_update_poll = Instant::now();
        if keyboard && self.tab == Tab::Updates && reflow::enabled(self.settings.text_size) {
            let focus = match request {
                UpdateRequest::Check if self.update.phase == "checking" => {
                    Some(Action::Tab(Tab::Updates))
                }
                UpdateRequest::Download if self.update.phase == "staged" => {
                    Some(Action::UpdateApply)
                }
                UpdateRequest::Download if self.update.phase != "idle" => Some(Action::UpdateCheck),
                UpdateRequest::Apply if self.update.phase != "staged" => Some(Action::UpdateCheck),
                _ => None,
            };
            if let Some(focus) = focus {
                self.keyboard_focus = Some(focus);
                self.reflow.reveal = true;
            }
        }
        self.tab == Tab::Updates
    }

    fn activate_action(&mut self, action: Action, keyboard: bool) {
        use aurora_common::ipc::{SoundEvent, emit_sound_event};
        let sound_event = match &action {
            Action::Sound(_)
            | Action::Range(_)
            | Action::KeyTest
            | Action::NavFocus
            | Action::NetworkPromptField
            | Action::Hardware(hardware::Control::Field(_))
            | Action::Account(accounts::Control::Field(_)) => None,
            Action::Tab(tab) => (*tab != self.tab).then_some(SoundEvent::TabSwitch),
            Action::Accessibility(accessibility::Control::TextSize) => Some(SoundEvent::MenuOpen),
            Action::ToggleResolution => Some(if self.resolution.focus.is_some() {
                SoundEvent::MenuClose
            } else {
                SoundEvent::MenuOpen
            }),
            Action::Accessibility(accessibility::Control::Contrast) => {
                Some(if !self.settings.high_contrast {
                    SoundEvent::ToggleOn
                } else {
                    SoundEvent::ToggleOff
                })
            }
            Action::Accessibility(accessibility::Control::Motion) | Action::ToggleMotion => {
                Some(if !self.settings.reduce_motion {
                    SoundEvent::ToggleOn
                } else {
                    SoundEvent::ToggleOff
                })
            }
            Action::Accessibility(accessibility::Control::Transparency)
            | Action::ToggleTransparency => Some(if !self.settings.reduce_transparency {
                SoundEvent::ToggleOn
            } else {
                SoundEvent::ToggleOff
            }),
            Action::ToggleFullscreenVrr => Some(if !self.settings.fullscreen_vrr {
                SoundEvent::ToggleOn
            } else {
                SoundEvent::ToggleOff
            }),
            Action::ToggleDockAutoHide => Some(if !self.settings.dock.hide_on_maximize {
                SoundEvent::ToggleOn
            } else {
                SoundEvent::ToggleOff
            }),
            Action::ToggleTopbarAutoHide => Some(if !self.settings.hide_topbar_on_maximize {
                SoundEvent::ToggleOn
            } else {
                SoundEvent::ToggleOff
            }),
            Action::MouseNaturalScroll => Some(if !self.settings.pointer.mouse_natural_scroll {
                SoundEvent::ToggleOn
            } else {
                SoundEvent::ToggleOff
            }),
            Action::PointerNaturalScroll => Some(if !self.settings.pointer.natural_scroll {
                SoundEvent::ToggleOn
            } else {
                SoundEvent::ToggleOff
            }),
            Action::PointerTapToClick => Some(if !self.settings.pointer.tap_to_click {
                SoundEvent::ToggleOn
            } else {
                SoundEvent::ToggleOff
            }),
            Action::PointerTouchpadGestures => Some(if !self.settings.pointer.touchpad_gestures {
                SoundEvent::ToggleOn
            } else {
                SoundEvent::ToggleOff
            }),
            Action::PointerNaturalGestures => Some(if !self.settings.pointer.natural_gestures {
                SoundEvent::ToggleOn
            } else {
                SoundEvent::ToggleOff
            }),
            _ => Some(SoundEvent::ButtonClick),
        };
        if let Some(event) = sound_event {
            emit_sound_event(event, None);
        }
        let previous = self.settings.clone();
        let device_to_refocus =
            if keyboard && self.tab == Tab::Bluetooth && reflow::enabled(self.settings.text_size) {
                match &action {
                    Action::BluetoothPair(name)
                    | Action::BluetoothConnect(name)
                    | Action::BluetoothDisconnect(name)
                    | Action::BluetoothForget(name) => Some(name.clone()),
                    _ => None,
                }
            } else {
                None
            };
        match action {
            Action::Tab(tab) => {
                self.open_tab(tab, keyboard);
                return;
            }
            Action::Account(control) => {
                self.activate_account(control, keyboard);
                return;
            }
            Action::Hardware(control) => {
                let entering_form = (self.tab == Tab::Printers
                    && control == hardware::Control::Add)
                    || matches!(control, hardware::Control::Dictionary(_));
                let return_control = self
                    .hardware
                    .dictionary
                    .map_or(hardware::Control::Add, hardware::Control::Dictionary);
                let leaving_form = control == hardware::Control::Back;
                if matches!(control, hardware::Control::Field(_)) {
                    self.keyboard_focus = Some(Action::Hardware(control));
                } else {
                    self.hardware.activate(self.tab, control);
                }
                if entering_form {
                    self.keyboard_focus = Some(Action::Hardware(hardware::Control::Field(
                        hardware::Field::Name,
                    )));
                    self.reflow.reveal = true;
                }
                if leaving_form {
                    self.keyboard_focus = Some(Action::Hardware(return_control));
                    self.reflow.reveal = true;
                }
                return;
            }
            Action::NavFocus => {
                self.nav_focused = true;
                self.keyboard_focus = Some(Action::NavFocus);
                self.reflow.reveal = true;
                return;
            }
            Action::Accessibility(accessibility::Control::TextSize) => {
                self.text_size_menu = TextSize::ALL
                    .iter()
                    .position(|size| *size == self.settings.text_size);
                self.reflow.reveal |= keyboard;
                return;
            }
            Action::SetTextSize(size) => {
                self.text_size_menu = None;
                if let Err(error) = Settings::set_text_size(size) {
                    eprintln!("could not save text size: {error}");
                } else {
                    self.settings.text_size = size;
                    self.reflow.reveal = true;
                }
                return;
            }
            Action::Accessibility(accessibility::Control::Contrast) => {
                let enabled = !self.settings.high_contrast;
                if let Err(error) = Settings::set_high_contrast(enabled) {
                    eprintln!("could not save high contrast: {error}");
                } else {
                    self.settings.high_contrast = enabled;
                }
                return;
            }
            Action::Accessibility(accessibility::Control::Motion) => {
                self.settings.reduce_motion = !self.settings.reduce_motion;
            }
            Action::Accessibility(accessibility::Control::Transparency) => {
                self.settings.reduce_transparency = !self.settings.reduce_transparency;
            }
            Action::ToggleDarkIf(dark) => self.settings.dark = dark,
            Action::ToggleFullscreenVrr => {
                self.settings.fullscreen_vrr = !self.settings.fullscreen_vrr
            }
            Action::ToggleMotion => {
                self.settings.reduce_motion = !self.settings.reduce_motion;
            }
            Action::ToggleTransparency => {
                self.settings.reduce_transparency = !self.settings.reduce_transparency;
            }
            Action::DockPosition(position) => self.settings.dock.position = position,
            Action::ToggleDockAutoHide => {
                self.settings.dock.hide_on_maximize = !self.settings.dock.hide_on_maximize;
            }
            Action::ToggleTopbarAutoHide => {
                self.settings.hide_topbar_on_maximize = !self.settings.hide_topbar_on_maximize;
            }
            Action::Accent(index) => self.settings.accent = index,
            // The language has to change before the redraw below, or the
            // page would repaint in the old language for one frame. The
            // settings save at the end of this dispatch is what the shell
            // and lock screen poll for.
            Action::Language(language) => {
                // A click selects immediately (the page has no confirm
                // button). The keyboard ring is a keyboard affordance, so
                // a click clears it.
                self.language_focus = None;
                self.set_language(language);
            }
            Action::Paper(control) => {
                self.paper
                    .act(control, &mut self.settings, &mut self.keyboard_focus);
                self.reflow.reveal = true;
            }
            Action::LockMedia => self.settings.lock.media = !self.settings.lock.media,
            Action::LockNotifications => {
                self.settings.lock.notifications = !self.settings.lock.notifications;
            }
            Action::LockUsers => self.settings.lock.users = !self.settings.lock.users,
            // The row says "follows the blank timer"; pressing it goes to
            // the page that owns that timer rather than pretending to edit
            // it here.
            Action::LockAuto => self.open_tab(Tab::Power, keyboard),
            Action::UpdateCheck => {
                self.start_update_request(UpdateRequest::Check, keyboard);
            }
            Action::UpdateDownload => {
                self.start_update_request(UpdateRequest::Download, keyboard);
            }
            Action::UpdateApply => {
                if self.update.phase == "staged" {
                    self.start_update_request(UpdateRequest::Apply, keyboard);
                }
            }
            Action::AboutCheckApps => {
                if !self.update.apps.checking && !self.update.apps.applying {
                    self.update.apps.checking = true;
                    self.flatpak_refresh = Some(std::thread::spawn(|| {
                        UpdateInfo::request(UpdateRequest::CheckApps)
                    }));
                }
            }
            Action::UpdateRollback => {
                self.start_update_request(UpdateRequest::Rollback, keyboard);
            }
            Action::SelectScale(scale) => self.pending_scale = Some(scale),
            Action::ToggleResolution => {
                if self.resolution.focus.is_some() {
                    self.resolution.close();
                } else {
                    self.refresh_display_outputs();
                    if let Some(output) = self.outputs.first()
                        && output.available_modes.len() > 1
                    {
                        let index = output
                            .available_modes
                            .iter()
                            .position(|mode| {
                                Some((mode.width, mode.height, mode.refresh_mhz)) == output.mode
                            })
                            .unwrap_or(0);
                        self.resolution.focus(index);
                    }
                }
                return;
            }
            Action::SetResolution(mode) => {
                self.resolution.close();
                if let Some(output) = self.outputs.first() {
                    let reply = control_request(ControlRequest::DisplayMode {
                        output: output.name.clone(),
                        width: mode.width,
                        height: mode.height,
                    })
                    .and_then(|response| {
                        if !response.ok {
                            anyhow::bail!("{}", response.error);
                        }
                        Ok(())
                    });
                    self.resolution.failed = reply.is_err();
                    if let Err(err) = reply {
                        eprintln!("changing display resolution failed: {err:#}");
                    } else {
                        // The compositor owns display persistence. A later Settings
                        // write must use the new file, including this mode.
                        self.settings = Settings::load();
                    }
                    self.refresh_display_outputs();
                }
                return;
            }
            Action::CloseResolution => return,
            Action::ApplyScale => {
                let scale = self
                    .pending_scale
                    .or_else(|| self.outputs.first().map(|output| output.scale))
                    .unwrap_or(1.0);
                let name = self
                    .outputs
                    .first()
                    .map(|output| output.name.clone())
                    .unwrap_or_default();
                match apply_scale(&name, scale) {
                    Ok(()) => {
                        self.display_status =
                            tr::two(tr::Key::AppliedScale, format!("{scale}"), name);
                        self.display_failed = false;
                        self.refresh_display_outputs();
                        self.settings = Settings::load();
                        self.pending_scale = None;
                    }
                    Err(err) => {
                        self.display_status = tr::one(tr::Key::Failed, format!("{err:#}"));
                        self.display_failed = true;
                    }
                }
                return;
            }
            Action::AppScreenshot(id) => {
                if let Some(row) = self.sandbox.apps.iter().find(|r| {
                    r.id == id && matches!(r.permission, SandboxPermission::Screenshot { .. })
                }) && let SandboxPermission::Screenshot { path, generation } = &row.permission
                    && let Err(err) =
                        aurora_appd::screenshot_grants::set(&id, path, generation, !row.enabled)
                {
                    eprintln!("updating screenshot policy for {id} failed: {err:#}");
                }
                self.sandbox = load_sandbox_summary();
            }
            Action::AppNetwork(id) => {
                let result = (|| -> Result<()> {
                    let mut policy = AppPolicy::resolve(&id, None)?.policy;
                    policy.network = !policy.network;
                    if policy.save_for(&id)?.is_some() {
                        AuditLog::record_policy(&id, &policy)?;
                    }
                    Ok(())
                })();
                if let Err(err) = result {
                    eprintln!("updating network policy for {id} failed: {err:#}");
                }
                self.sandbox = load_sandbox_summary();
            }
            // The power policy has minute granularity, so the compositor's
            // mtime poll is fast enough;  at the end of
            // this dispatch is all that is needed.
            Action::PowerMode(profile) => {
                self.apply_power_mode(profile);
            }
            Action::PowerBlank(forward) => self.settings.power.cycle_blank(forward),
            Action::PowerSuspend(forward) => self.settings.power.cycle_suspend(forward),
            Action::PowerInhibit => {
                self.settings.power.inhibit = !self.settings.power.inhibit;
            }
            Action::DefaultOpen(index) => {
                self.defaults_open = if self.defaults_open == Some(index) {
                    None
                } else {
                    Some(index)
                };
            }
            Action::DefaultPick(index, candidate) => {
                self.pick_default(index, candidate);
                if keyboard
                    && self.defaults_open.is_none()
                    && reflow::enabled(self.settings.text_size)
                {
                    self.keyboard_focus = Some(Action::DefaultOpen(index));
                    self.reflow.reveal = true;
                }
            }
            Action::DefaultsRestore => {
                self.restore_defaults();
            }
            Action::AboutSubpage(subpage) => {
                self.about_subpage = subpage;
                self.about_renaming = false;
                match subpage {
                    AboutSubpage::Drivers => self.hardware.enter(Tab::Drivers),
                    AboutSubpage::Storage => self.hardware.enter(Tab::Storage),
                    AboutSubpage::Overview => {
                        self.about_storage = system_storage::read().unwrap_or_default();
                    }
                    _ => {}
                }
                self.reflow.reset_body();
            }
            Action::AboutRenameStart => {
                let current = about_view::resolve_device_name(self.settings.device_name.as_deref());
                self.about_rename_input.clear();
                self.about_rename_input.insert_str(&current);
                self.about_rename_input.select_all();
                self.about_renaming = true;
                self.nav_focused = false;
                self.keyboard_focus = Some(Action::AboutRenameFocus);
            }
            Action::AboutRenameFocus => {
                self.about_renaming = true;
                self.nav_focused = false;
            }
            Action::AboutRenameSave => {
                let next = self.about_rename_input.text().trim().to_owned();
                if !next.is_empty() {
                    self.settings.device_name = Some(next.clone());
                    let _ = Settings::edit(|s| {
                        s.device_name = Some(next.clone());
                        Ok(())
                    });
                    let _ = Command::new("hostnamectl")
                        .args(["--pretty", "set-hostname", &next])
                        .spawn();
                }
                self.about_renaming = false;
                self.keyboard_focus = Some(Action::AboutRenameStart);
            }
            Action::AboutRenameCancel => {
                self.about_renaming = false;
                self.keyboard_focus = Some(Action::AboutRenameStart);
            }
            Action::AboutToggleAdvanced => {
                self.about_advanced_open = !self.about_advanced_open;
            }
            Action::AboutCopyInfo => {
                let device = about_view::resolve_device_name(self.settings.device_name.as_deref());
                let text = about_view::format_system_info(
                    &device,
                    &self.update,
                    &self.machine,
                    self.outputs.first(),
                    &self.about_storage,
                );
                self.pending_copy = Some(text);
                self.about_copied_until = Some(Instant::now() + Duration::from_secs(2));
            }
            Action::AboutOpenStore => {
                let _ = Command::new("aurora-store").arg("--updates").spawn();
            }
            Action::SetRange(slider, step) => {
                if slider.step(&self.settings) == step {
                    return;
                }
                slider.set(&mut self.settings, step);
                if slider.keyboard() {
                    let k = self.settings.keyboard;
                    match control_request(ControlRequest::KeyboardApply {
                        repeat_delay: Some(k.repeat_delay),
                        repeat_rate: Some(k.repeat_rate),
                    }) {
                        Ok(reply) if !reply.ok => {
                            eprintln!("keyboard apply failed: {}", reply.error)
                        }
                        Err(err) => eprintln!("keyboard apply failed: {err}"),
                        _ => {}
                    }
                } else if slider != input_devices::Slider::Dock {
                    self.apply_pointer();
                }
            }
            Action::MouseNaturalScroll => {
                self.settings.pointer.mouse_natural_scroll ^= true;
                self.apply_pointer();
            }
            Action::Range(_) | Action::KeyTest => return,
            Action::PointerAcceleration(adaptive) => {
                if self.settings.pointer.acceleration == adaptive {
                    return;
                }
                self.settings.pointer.acceleration = adaptive;
                self.apply_pointer();
            }
            Action::PointerNaturalScroll => {
                self.settings.pointer.natural_scroll = !self.settings.pointer.natural_scroll;
                self.apply_pointer();
            }
            Action::PointerTapToClick => {
                self.settings.pointer.tap_to_click = !self.settings.pointer.tap_to_click;
                self.apply_pointer();
            }
            Action::PointerTouchpadGestures => {
                self.settings.pointer.touchpad_gestures = !self.settings.pointer.touchpad_gestures;
                self.apply_pointer();
            }
            Action::PointerNaturalGestures => {
                self.settings.pointer.natural_gestures = !self.settings.pointer.natural_gestures;
                self.apply_pointer();
            }
            Action::NetworkToggleRadio => self.network.toggle_radio(),
            Action::NetworkScan => self.network.scan(),
            Action::NetworkDisconnect => self.network.disconnect(),
            Action::NetworkConnect(ssid) => {
                self.network.connect(&ssid);
                if self.network.prompt_ssid.is_some() && reflow::enabled(self.settings.text_size) {
                    self.keyboard_focus = Some(Action::NetworkPromptField);
                    self.nav_focused = false;
                }
            }
            Action::NetworkForget(ssid) => self.network.forget(&ssid),
            Action::NetworkPromptField => {}
            Action::NetworkPromptSubmit => self.submit_network_prompt(),
            Action::BluetoothTogglePower => self.bluetooth.toggle_power(),
            Action::BluetoothScan => self.bluetooth.scan(),
            Action::BluetoothPair(name) => self.bluetooth.pair(&name),
            Action::BluetoothConnect(name) => self.bluetooth.connect(&name),
            Action::BluetoothDisconnect(name) => self.bluetooth.disconnect(&name),
            Action::BluetoothForget(name) => self.bluetooth.forget(&name),
            Action::Sound(ctl) => self.activate_sound(ctl),
        }
        if let Some(name) = device_to_refocus {
            let action = self
                .bluetooth
                .status
                .as_ref()
                .and_then(|status| status.devices.iter().find(|device| device.name == name))
                .map_or(Action::BluetoothScan, |device| {
                    bluetooth_device_action(device).1
                });
            self.keyboard_focus = Some(action);
            self.reflow.reveal = true;
        }
        if let Err(err) = self.settings.save_changes(&previous) {
            eprintln!("could not save preferences: {err}");
        }
    }
}

impl App {
    fn activate_sound(&mut self, control: sound::Control) {
        use aurora_common::ipc::{SoundEvent, emit_sound_event};
        use sound::Control;
        match control {
            Control::SelectOutput(id) => {
                self.sound.set_output_device(id);
                emit_sound_event(SoundEvent::ButtonClick, None);
            }
            Control::OutputMute => {
                self.sound.toggle_output_mute();
            }
            Control::OutputVolumeStep(delta) => {
                let cur = self.sound.sink().map_or(50, |(_, v, _)| *v) as i16;
                let next = (cur + i16::from(delta)).clamp(0, 100) as u8;
                self.sound.set_output_volume(next);
                emit_sound_event(SoundEvent::VolumeFeedback, Some(next));
            }
            Control::TestOutput => {
                let vol = self.sound.sink().map_or(75, |(_, v, _)| *v);
                emit_sound_event(SoundEvent::VolumeFeedback, Some(vol));
                let theme = self.settings.sound.theme;
                let gain = aurora_audio::evaluate_preview(
                    &self.settings.sound,
                    false,
                    SoundEvent::Notification,
                )
                .unwrap_or(0.6);
                std::thread::spawn(move || {
                    let _ = aurora_audio::play_blocking(
                        SoundEvent::Notification,
                        theme,
                        gain,
                        Duration::from_millis(800),
                    );
                });
            }
            Control::SelectInput(id) => {
                self.sound.set_input_device(id);
                emit_sound_event(SoundEvent::ButtonClick, None);
            }
            Control::MicMute => {
                self.sound.toggle_mic_mute();
                emit_sound_event(SoundEvent::ButtonClick, None);
            }
            Control::MicVolumeStep(delta) => {
                let cur = self.sound.default_source().map_or(70, |s| s.volume) as i16;
                let next = (cur + i16::from(delta)).clamp(0, 100) as u8;
                self.sound.set_mic_volume(next);
            }
            Control::StreamMute(id) => {
                self.sound.toggle_stream_mute(id);
                emit_sound_event(SoundEvent::ButtonClick, None);
            }
            Control::StreamVolumeStep(id, delta) => {
                let cur = self
                    .sound
                    .streams()
                    .iter()
                    .find(|s| s.id == id)
                    .map_or(100, |s| s.volume) as i16;
                let next = (cur + i16::from(delta)).clamp(0, 100) as u8;
                self.sound.set_stream_volume(id, next);
            }
            Control::ToggleEnabled => {
                self.settings.sound.enabled = !self.settings.sound.enabled;
                emit_sound_event(
                    if self.settings.sound.enabled {
                        SoundEvent::ToggleOn
                    } else {
                        SoundEvent::ToggleOff
                    },
                    None,
                );
            }
            Control::SetTheme(theme) => {
                self.settings.sound.theme = theme;
                if theme != aurora_common::settings::SoundTheme::Silent {
                    let preview = self.settings.sound.clone();
                    std::thread::spawn(move || {
                        if let Some(gain) =
                            aurora_audio::evaluate_preview(&preview, false, SoundEvent::ButtonClick)
                        {
                            let _ = aurora_audio::play_blocking(
                                SoundEvent::ButtonClick,
                                theme,
                                gain,
                                Duration::from_millis(500),
                            );
                        }
                    });
                }
            }
            Control::EffectsVolumeStep(delta) => {
                let cur = self.settings.sound.clamped_volume() as i16;
                self.settings.sound.effects_volume = (cur + i16::from(delta)).clamp(0, 100) as u8;
                emit_sound_event(
                    SoundEvent::VolumeFeedback,
                    Some(self.settings.sound.effects_volume),
                );
            }
            Control::ToggleStartup => {
                self.settings.sound.startup = !self.settings.sound.startup;
                emit_sound_event(
                    if self.settings.sound.startup {
                        SoundEvent::ToggleOn
                    } else {
                        SoundEvent::ToggleOff
                    },
                    None,
                );
            }
            Control::ToggleShutdown => {
                self.settings.sound.shutdown = !self.settings.sound.shutdown;
                emit_sound_event(
                    if self.settings.sound.shutdown {
                        SoundEvent::ToggleOn
                    } else {
                        SoundEvent::ToggleOff
                    },
                    None,
                );
            }
            Control::ToggleInteraction => {
                self.settings.sound.interaction = !self.settings.sound.interaction;
                emit_sound_event(
                    if self.settings.sound.interaction {
                        SoundEvent::ToggleOn
                    } else {
                        SoundEvent::ToggleOff
                    },
                    None,
                );
            }
            Control::ToggleNotifications => {
                self.settings.sound.notifications = !self.settings.sound.notifications;
                emit_sound_event(
                    if self.settings.sound.notifications {
                        SoundEvent::ToggleOn
                    } else {
                        SoundEvent::ToggleOff
                    },
                    None,
                );
            }
            Control::ToggleSystemEvents => {
                self.settings.sound.system_events = !self.settings.sound.system_events;
                emit_sound_event(
                    if self.settings.sound.system_events {
                        SoundEvent::ToggleOn
                    } else {
                        SoundEvent::ToggleOff
                    },
                    None,
                );
            }
            Control::ToggleRichAnimations => {
                self.settings.sound.rich_animations = !self.settings.sound.rich_animations;
                emit_sound_event(
                    if self.settings.sound.rich_animations {
                        SoundEvent::ToggleOn
                    } else {
                        SoundEvent::ToggleOff
                    },
                    None,
                );
            }
            Control::Preview(event) => {
                let settings = self.settings.sound.clone();
                std::thread::spawn(move || {
                    if let Some(gain) = aurora_audio::evaluate_preview(&settings, false, event) {
                        let _ = aurora_audio::play_blocking(
                            event,
                            settings.theme,
                            gain,
                            Duration::from_millis(1200),
                        );
                    }
                });
            }
            Control::OutputVolumeSlider
            | Control::MicVolumeSlider
            | Control::EffectsVolumeSlider
            | Control::StreamVolumeSlider(_) => {}
        }
    }

    fn adjust_sound_slider(&mut self, x: f64) {
        let Some((target, r)) = self.drag_sound else {
            return;
        };
        let fraction = ((x - r.x) / r.width.max(1.0)).clamp(0.0, 1.0);
        let pct = (fraction * 100.0).round() as u8;
        match target {
            sound::SliderTarget::Output => {
                self.sound.set_output_volume(pct);
                aurora_common::ipc::emit_sound_event(
                    aurora_common::ipc::SoundEvent::VolumeFeedback,
                    Some(pct),
                );
            }
            sound::SliderTarget::Mic => {
                self.sound.set_mic_volume(pct);
            }
            sound::SliderTarget::Effects => {
                let previous = self.settings.clone();
                self.settings.sound.effects_volume = pct;
                let _ = self.settings.save_changes(&previous);
                aurora_common::ipc::emit_sound_event(
                    aurora_common::ipc::SoundEvent::VolumeFeedback,
                    Some(pct),
                );
            }
            sound::SliderTarget::Stream(id) => {
                self.sound.set_stream_volume(id, pct);
            }
        }
    }

    fn adjust_range(&mut self, x: f64) {
        if let Some((slider, r)) = self.drag_range {
            let inset = if self.uses_reflow() && self.settings.text_size != TextSize::Normal {
                6.0 * f64::from(self.settings.text_size.factor())
            } else {
                0.0
            };
            let fraction = ((x - r.x - inset) / (r.width - 2.0 * inset).max(1.0)).clamp(0., 1.);
            self.activate_action(
                Action::SetRange(slider, (fraction * f64::from(slider.max())).round() as i32),
                false,
            );
        }
    }

    fn handle_key(&mut self, event: KeyInput) -> bool {
        if self.tab == Tab::Wallpaper && self.paper.confirm.is_some() {
            use paper::Control;
            match event.keysym {
                Keysym::Escape => self.activate_action(Action::Paper(Control::Cancel), true),
                Keysym::Tab | Keysym::ISO_Left_Tab | Keysym::Left | Keysym::Right => {
                    self.next_focus(self.modifiers.shift)
                }
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    let confirm = self.keyboard_focus == Some(Action::Paper(Control::Confirm));
                    self.activate_action(
                        Action::Paper(if confirm {
                            Control::Confirm
                        } else {
                            Control::Cancel
                        }),
                        true,
                    );
                }
                _ => {}
            }
            return true;
        }
        if self.keyboard_focus == Some(Action::KeyTest)
            && !matches!(event.keysym, Keysym::Tab | Keysym::ISO_Left_Tab)
        {
            if event.keysym == Keysym::Escape {
                self.keyboard_focus = None;
            } else {
                self.typing.key(event);
            }
            return true;
        }
        if self.tab == Tab::Accounts && self.account_key(&event) {
            return true;
        }
        if let Some(Action::Hardware(hardware::Control::Field(field))) = self.keyboard_focus
            && (self.hardware.add_printer || self.hardware.dictionary.is_some())
            && (event.keysym == Keysym::Escape
                || self
                    .hardware
                    .edit(field, &event, self.modifiers.shift, self.modifiers.ctrl))
        {
            if event.keysym == Keysym::Escape {
                self.activate_action(Action::Hardware(hardware::Control::Back), true);
            }
            return true;
        }
        if let Some(index) = self.resolution.focus {
            let modes = self
                .outputs
                .first()
                .map_or(&[][..], |output| output.available_modes.as_slice());
            self.keyboard_focus = Some(Action::ToggleResolution);
            self.reflow.reveal = true;
            match event.keysym {
                Keysym::Escape => self.resolution.close(),
                Keysym::Tab | Keysym::ISO_Left_Tab => {
                    self.resolution.close();
                    self.next_focus(self.modifiers.shift || event.keysym == Keysym::ISO_Left_Tab);
                }
                Keysym::Up => self.resolution.focus(index.saturating_sub(1)),
                Keysym::Down => self
                    .resolution
                    .focus((index + 1).min(modes.len().saturating_sub(1))),
                Keysym::Home => self.resolution.focus(0),
                Keysym::End => self.resolution.focus(modes.len().saturating_sub(1)),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    if let Some(mode) = modes.get(index).copied() {
                        self.activate_action(Action::SetResolution(mode), true);
                    }
                }
                _ => return false,
            }
            return true;
        }
        if self.keyboard_focus == Some(Action::ToggleResolution)
            && matches!(event.keysym, Keysym::Up | Keysym::Down)
        {
            self.activate_action(Action::ToggleResolution, true);
            return true;
        }
        if let Some(index) = self.text_size_menu {
            let count = TextSize::ALL.len();
            self.keyboard_focus = Some(Action::Accessibility(accessibility::Control::TextSize));
            match event.keysym {
                Keysym::Escape => self.text_size_menu = None,
                Keysym::Up => self.text_size_menu = Some((index + count - 1) % count),
                Keysym::Down => self.text_size_menu = Some((index + 1) % count),
                Keysym::Home => self.text_size_menu = Some(0),
                Keysym::End => self.text_size_menu = Some(count - 1),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    self.activate_action(Action::SetTextSize(TextSize::ALL[index]), true);
                }
                Keysym::Tab | Keysym::ISO_Left_Tab => {
                    self.text_size_menu = None;
                    self.next_focus(self.modifiers.shift || event.keysym == Keysym::ISO_Left_Tab);
                }
                _ => return false,
            }
            return true;
        }
        if self.keyboard_focus == Some(Action::Accessibility(accessibility::Control::TextSize))
            && matches!(event.keysym, Keysym::Up | Keysym::Down)
        {
            self.activate_action(
                Action::Accessibility(accessibility::Control::TextSize),
                true,
            );
            return true;
        }
        if matches!(event.keysym, Keysym::Tab | Keysym::ISO_Left_Tab) {
            self.next_focus(self.modifiers.shift || event.keysym == Keysym::ISO_Left_Tab);
            return true;
        }
        // The passphrase prompt owns the keyboard while it is open: Escape
        // closes the prompt (not the window), Enter submits, and everything
        // else types. A window that quits on Escape mid-password would lose
        // the connection the user was about to make.
        if self.tab == Tab::Network && self.network.prompt_ssid.is_some() {
            match event.keysym {
                Keysym::Escape => {
                    let ssid = self.network.prompt_ssid.take();
                    self.network.prompt.clear();
                    if reflow::enabled(self.settings.text_size) {
                        self.network.message.clear();
                        self.keyboard_focus = ssid.map(Action::NetworkConnect);
                        self.reflow.reveal = true;
                    }
                }
                Keysym::Return | Keysym::KP_Enter => self.submit_network_prompt(),
                Keysym::space if self.keyboard_focus == Some(Action::NetworkPromptSubmit) => {
                    self.submit_network_prompt();
                }
                _ if self.keyboard_focus == Some(Action::NetworkPromptSubmit) => return false,
                Keysym::BackSpace => {
                    self.network.prompt.backspace();
                }
                Keysym::Left => self
                    .network
                    .prompt
                    .move_caret(aurora_text::Movement::Left, self.modifiers.shift),
                Keysym::Right => self
                    .network
                    .prompt
                    .move_caret(aurora_text::Movement::Right, self.modifiers.shift),
                Keysym::Home => self
                    .network
                    .prompt
                    .move_caret(aurora_text::Movement::Home, self.modifiers.shift),
                Keysym::End => self
                    .network
                    .prompt
                    .move_caret(aurora_text::Movement::End, self.modifiers.shift),
                Keysym::a if self.modifiers.ctrl => self.network.prompt.select_all(),
                _ => {
                    if let Some(character) =
                        event.utf8.as_deref().and_then(|text| text.chars().next())
                        && !character.is_control()
                    {
                        self.network.prompt.insert(character);
                    }
                }
            }
            return true;
        }
        if self.tab == Tab::Sound
            && matches!(event.keysym, Keysym::Left | Keysym::Right)
            && let Some(Action::Sound(ref focused)) = self.keyboard_focus.clone()
        {
            let delta = if event.keysym == Keysym::Right { 5 } else { -5 };
            let step = match focused {
                sound::Control::OutputVolumeSlider => Some(sound::Control::OutputVolumeStep(delta)),
                sound::Control::MicVolumeSlider => Some(sound::Control::MicVolumeStep(delta)),
                sound::Control::EffectsVolumeSlider => {
                    Some(sound::Control::EffectsVolumeStep(delta))
                }
                sound::Control::StreamVolumeSlider(id) => {
                    Some(sound::Control::StreamVolumeStep(*id, delta))
                }
                _ => None,
            };
            if let Some(ctl) = step {
                self.activate_action(Action::Sound(ctl), true);
                return true;
            }
        }
        if self.tab == Tab::About && self.about_renaming {
            match event.keysym {
                Keysym::Escape => {
                    self.about_renaming = false;
                    self.keyboard_focus = Some(Action::AboutRenameStart);
                }
                Keysym::Return | Keysym::KP_Enter => {
                    self.activate_action(Action::AboutRenameSave, true);
                }
                Keysym::BackSpace => {
                    self.about_rename_input.backspace();
                }
                Keysym::Delete => {
                    self.about_rename_input.delete_forward();
                }
                Keysym::Left | Keysym::Right | Keysym::Home | Keysym::End => {
                    let movement = match event.keysym {
                        Keysym::Left => aurora_text::Movement::Left,
                        Keysym::Right => aurora_text::Movement::Right,
                        Keysym::Home => aurora_text::Movement::Home,
                        _ => aurora_text::Movement::End,
                    };
                    self.about_rename_input
                        .move_caret(movement, self.modifiers.shift);
                }
                Keysym::a | Keysym::A if self.modifiers.ctrl => {
                    self.about_rename_input.select_all();
                }
                _ => {
                    if let Some(text) = event.utf8.as_deref()
                        && !self.modifiers.ctrl
                        && !self.modifiers.alt
                    {
                        self.about_rename_input.insert_str(text);
                    }
                }
            }
            return true;
        }
        // The nav's search field, when focused. It owns the keyboard until
        // Escape or a click elsewhere, so typing "/" or a Chinese label filters
        // the page list without a modal.
        if self.nav_focused {
            match event.keysym {
                Keysym::Escape => {
                    self.nav_focused = false;
                    self.nav_query.clear();
                }
                Keysym::BackSpace => {
                    self.nav_query.backspace();
                }
                Keysym::Delete => {
                    self.nav_query.delete_forward();
                }
                Keysym::Left | Keysym::Right | Keysym::Home | Keysym::End => {
                    let movement = match event.keysym {
                        Keysym::Left => aurora_text::Movement::Left,
                        Keysym::Right => aurora_text::Movement::Right,
                        Keysym::Home => aurora_text::Movement::Home,
                        _ => aurora_text::Movement::End,
                    };
                    self.nav_query.move_caret(movement, self.modifiers.shift);
                }
                Keysym::a | Keysym::A if self.modifiers.ctrl => {
                    self.nav_query.select_all();
                }
                Keysym::Return | Keysym::KP_Enter => {
                    // Enter opens the first match, which is what makes the
                    // search a keyboard path to any page.
                    if let Some(first) = layout::filter(self.nav_query.text()).first() {
                        self.open_tab(layout::PAGES[*first].tab, true);
                    }
                }
                _ => {
                    if let Some(text) = event.utf8.as_deref()
                        && !self.modifiers.ctrl
                        && !self.modifiers.alt
                    {
                        self.nav_query.insert_str(text);
                    }
                }
            }
            return true;
        }
        // The language list is the page's keyboard surface: Up/Down move the
        // focus ring, Enter/Space selects immediately, Home/End jump.
        if self.tab == Tab::Language {
            if reflow::enabled(self.settings.text_size) {
                if let Some(Action::Language(language)) = self.keyboard_focus {
                    let index = language.index();
                    let last = Language::ALL.len() - 1;
                    let target = match event.keysym {
                        Keysym::Up => Some(index.saturating_sub(1)),
                        Keysym::Down => Some((index + 1).min(last)),
                        Keysym::Home => Some(0),
                        Keysym::End => Some(last),
                        _ => None,
                    };
                    if let Some(target) = target {
                        self.keyboard_focus = Some(Action::Language(Language::ALL[target]));
                        self.reflow.reveal = true;
                        return true;
                    }
                }
            } else {
                let count = Language::ALL.len();
                let selected = self.settings.language.index();
                let mut handled = true;
                match event.keysym {
                    Keysym::Down => {
                        let current = self.language_focus.unwrap_or(selected);
                        self.language_focus = Some((current + 1).min(count - 1));
                    }
                    Keysym::Up => {
                        let current = self.language_focus.unwrap_or(selected);
                        self.language_focus = Some(current.saturating_sub(1));
                    }
                    Keysym::Home => self.language_focus = Some(0),
                    Keysym::End => self.language_focus = Some(count - 1),
                    Keysym::Return | Keysym::KP_Enter | Keysym::space
                        if let Some(index) = self.language_focus =>
                    {
                        let language = Language::ALL[index.min(count - 1)];
                        self.set_language(language);
                        if let Err(err) = Settings::edit(|s| {
                            s.language = language;
                            Ok(())
                        }) {
                            eprintln!("could not save language: {err}");
                        }
                    }
                    _ => handled = false,
                }
                if handled {
                    return true;
                }
            }
        }
        if (self.uses_reflow() || self.tab == Tab::Permissions)
            && matches!(event.keysym, Keysym::Page_Up | Keysym::Page_Down)
        {
            let page = self.height.saturating_sub(32) as i32;
            let delta = if event.keysym == Keysym::Page_Up {
                -page
            } else {
                page
            };
            return self.reflow.scroll_body(delta);
        }
        if self.uses_reflow()
            && let Some(action) =
                reflow::device_key(self.keyboard_focus.as_ref(), event.keysym, &self.settings)
        {
            self.reflow.reveal = true;
            self.activate_action(action, true);
            return true;
        }
        if event.keysym == Keysym::Escape
            && self.tab == Tab::Defaults
            && reflow::enabled(self.settings.text_size)
            && let Some(index) = self.defaults_open.take()
        {
            self.keyboard_focus = Some(Action::DefaultOpen(index));
            self.reflow.reveal = true;
            return true;
        }
        if event.keysym == Keysym::Escape {
            if self.tab == Tab::Accessibility {
                self.open_tab(self.previous_tab, true);
                return true;
            }
            self.exit = true;
            return false;
        }
        // "/" focuses the search, the shortcut every settings app has.
        if event.keysym == Keysym::slash {
            self.nav_focused = true;
            self.keyboard_focus = Some(Action::NavFocus);
            return true;
        } else if matches!(
            event.keysym,
            Keysym::Return | Keysym::KP_Enter | Keysym::space
        ) && let Some(action) = self.keyboard_focus.clone()
            && self.regions.iter().any(|(_, visible)| *visible == action)
        {
            self.activate_action(action, true);
            return true;
        }
        false
    }
}

impl AuroraApp for App {
    fn on_startup(&mut self, ctx: &mut AppContext<'_>) {
        self.advertised_outputs = ctx.outputs();
        self.refresh_display_outputs();
    }

    fn on_outputs_changed(&mut self, ctx: &mut AppContext<'_>) {
        self.advertised_outputs = ctx.outputs();
        if self.refresh_display_outputs() && matches!(self.tab, Tab::Display | Tab::About) {
            ctx.request_redraw();
        }
    }

    fn build(&mut self, ctx: &mut AppContext<'_>) -> SceneNode {
        self.width = ctx.width().max(1) as u32;
        self.height = ctx.height().max(1) as u32;
        self.output_scale = ctx.scale_factor().max(1.0);
        let (feedback, ime, animator) = ctx.feedback_ime_animator();
        let mut root = self.draw(feedback, ime, animator);
        // UF36: in-place content-only cross-fade on tab switch (keeps sidebar
        // and window chrome completely stationary with zero vertical jump) +
        // collapsible About drawer reveal.
        let (page_gen, _) = self.page_transition.observe(self.tab, 0);
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let w = self.width.max(1) as i32;
        let h = self.height.max(1) as i32;
        let nav_x = if self.uses_reflow() {
            layout::NAV_W
        } else {
            let zoom = layout::zoom(w, h);
            let origin = layout::page_origin(w, h, zoom);
            origin.0 + (layout::NAV_W as f32 * zoom).round() as i32
        }
        .clamp(0, w);
        aurora_ui::widgets::motion::apply_content_crossfade(
            &mut root,
            ctx.animator(),
            "settings.page",
            page_gen,
            aurora_ui::scene::SceneRect::xywh(nav_x + 1, 0, (w - nav_x - 1).max(0), h),
            theme.surface,
        );
        if self.about_advanced_open
            && let Some(drawer) =
                aurora_ui::widgets::motion::find_node_mut(&mut root, "about.advanced.drawer")
        {
            aurora_ui::widgets::motion::apply_panel_reveal(
                drawer,
                ctx.animator(),
                "settings.about.advanced",
                0.0,
                -8.0,
                1.0,
            );
        }
        root
    }

    fn feedback_pointer_pos(&self, x: f64, y: f64) -> (f64, f64) {
        self.page_pointer((x, y))
    }

    fn after_present(&mut self, ctx: &mut AppContext<'_>) {
        if std::mem::take(&mut self.title_dirty) {
            ctx.set_title(tr::t(tr::Key::SettingsTitle));
        }
        if let Some(text) = self.pending_copy.take() {
            ctx.copy_text(text, None);
        }
        self.sync_account_ime(ctx);
    }

    fn on_resize(&mut self, _ctx: &mut AppContext<'_>, width: i32, height: i32) {
        self.width = width.max(1) as u32;
        self.height = height.max(1) as u32;
        self.reflow.reveal = true;
    }

    fn on_pointer(&mut self, ctx: &mut AppContext<'_>, event: PointerInput) {
        if self.handle_pointer(&event) {
            if let Some(text) = self.pending_copy.take() {
                ctx.copy_text(text, None);
            }
            ctx.request_redraw();
        }
        if self.exit {
            ctx.request_exit();
        }
    }

    fn on_key(&mut self, ctx: &mut AppContext<'_>, event: KeyInput) {
        if !event.pressed {
            return;
        }
        self.modifiers = event.modifiers;
        if self.handle_key(event) {
            if let Some(text) = self.pending_copy.take() {
                ctx.copy_text(text, None);
            }
            ctx.request_redraw();
        }
        if self.exit {
            ctx.request_exit();
        }
    }

    fn on_focus_gained(&mut self, ctx: &mut AppContext<'_>) {
        if env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!("settings-keyboard entered");
        }
        if matches!(self.tab, Tab::About | Tab::Updates) {
            self.refresh_flatpak_counts();
        }
        if self.tab == Tab::Permissions {
            self.sandbox = load_sandbox_summary();
            self.launches = load_recent_launches();
            ctx.request_redraw();
        }
    }

    fn repeat_space(&self) -> bool {
        self.nav_focused || self.keyboard_focus == Some(Action::KeyTest)
    }

    fn on_focus_lost(&mut self, ctx: &mut AppContext<'_>) {
        self.drag_range = None;
        self.drag_sound = None;
        if self.keyboard_focus == Some(Action::KeyTest) {
            self.keyboard_focus = None;
            ctx.request_redraw();
        }
        if self.tab == Tab::Accessibility {
            let menu = self.text_size_menu.take().is_some();
            let focus = self.keyboard_focus.take().is_some();
            if menu || focus {
                ctx.request_redraw();
            }
        }
    }

    fn on_ime_ready(&mut self, ctx: &mut AppContext<'_>, ime: &mut TextInputSession) {
        self.handle_ime_ready(ctx, ime);
    }

    fn on_settings_changed(&mut self, ctx: &mut AppContext<'_>, disk: &Settings) {
        // The shell and the first-run wizard can write the same settings file.
        // Adopt edits from other clients so a later save does not restore
        // stale values. Repaint only when a value shown here changes.
        let capture_changed = self.tab == Tab::Permissions
            && disk.screenshot_grants != self.settings.screenshot_grants;
        if capture_changed {
            self.sandbox = load_sandbox_summary();
        }
        let redraw = capture_changed
            || disk.language != self.settings.language
            || disk.high_contrast != self.settings.high_contrast
            || disk.text_size != self.settings.text_size
            || disk.dark != self.settings.dark
            || disk.accent != self.settings.accent
            || disk.reduce_motion != self.settings.reduce_motion
            || disk.reduce_transparency != self.settings.reduce_transparency
            || disk.dock != self.settings.dock
            || (self.tab == Tab::Display && disk.fullscreen_vrr != self.settings.fullscreen_vrr)
            || (self.tab == Tab::Wallpaper
                && (disk.wallpaper != self.settings.wallpaper
                    || disk.custom_wallpaper != self.settings.custom_wallpaper
                    || disk.wallpaper_fit != self.settings.wallpaper_fit
                    || disk.lock_wallpaper_sync != self.settings.lock_wallpaper_sync))
            || (self.tab == Tab::Keyboard && disk.keyboard != self.settings.keyboard)
            || (self.tab == Tab::Pointer && disk.pointer != self.settings.pointer)
            || (self.tab == Tab::Power && disk.power != self.settings.power)
            || (self.tab == Tab::Lock && disk.lock != self.settings.lock);
        if redraw {
            if let Some(language) = language_from_disk(self.settings.language, disk) {
                self.set_language(language);
                ctx.set_title(tr::t(tr::Key::SettingsTitle));
            }
            if disk.text_size != self.settings.text_size {
                self.reflow.reveal = true;
                if self.tab == Tab::Language {
                    if reflow::enabled(disk.text_size) {
                        if let Some(index) = self.language_focus.take() {
                            self.keyboard_focus = Some(Action::Language(Language::ALL[index]));
                        }
                    } else if let Some(Action::Language(language)) = self.keyboard_focus {
                        self.language_focus = Some(language.index());
                    }
                }
            }
        }
        self.settings = disk.clone();
        if redraw {
            ctx.request_redraw();
        }
    }

    fn on_tick(&mut self, ctx: &mut AppContext<'_>) {
        if self.paper.poll(&mut self.settings) && self.tab == Tab::Wallpaper {
            ctx.request_redraw();
        }
        if self.sound.poll(self.tab == Tab::Sound) && self.tab == Tab::Sound {
            ctx.request_redraw();
        }
        let hw_tab = if self.tab == Tab::About {
            match self.about_subpage {
                AboutSubpage::Drivers => Tab::Drivers,
                AboutSubpage::Storage => Tab::Storage,
                _ => Tab::About,
            }
        } else {
            self.tab
        };
        if self.hardware.poll(hw_tab) {
            ctx.request_redraw();
        }
        if self.accounts.poll() && self.tab == Tab::Accounts {
            if !matches!(self.keyboard_focus, Some(Action::Tab(_))) {
                self.keyboard_focus = self.accounts.focus_after_request().map(Action::Account);
                self.reflow.reveal = true;
            }
            ctx.request_redraw();
        }
        if let Some(until) = self.about_copied_until
            && Instant::now() >= until
        {
            self.about_copied_until = None;
            if self.tab == Tab::About {
                ctx.request_redraw();
            }
        }
        if let Some(worker) = self.flatpak_refresh.take_if(|worker| worker.is_finished()) {
            let fresh = worker.join().unwrap_or_else(|_| UpdateInfo::empty());
            if fresh.phase != "unknown" && fresh.error.is_empty() {
                if self.update.apps != fresh.apps {
                    self.update.apps = fresh.apps;
                    ctx.request_redraw();
                }
            } else if self.update.apps.checking {
                self.update.apps = AppUpdates {
                    failed: true,
                    ..Default::default()
                };
                ctx.request_redraw();
            }
        }
        if self.finish_update_request() {
            ctx.request_redraw();
        } else if matches!(self.tab, Tab::About | Tab::Updates)
            && (matches!(self.update_request, Some((UpdateRequest::Download, _, _)))
                || (self.update_request.is_none()
                    && matches!(
                        self.update.phase.as_str(),
                        "checking" | "downloading" | "applying"
                    )))
            && self.last_update_poll.elapsed() >= Duration::from_millis(500)
        {
            self.update.replace_system(UpdateInfo::request_status());
            self.last_update_poll = Instant::now();
            ctx.request_redraw();
        }
        if matches!(self.tab, Tab::About | Tab::Updates)
            && (self.update.apps.total > 0 || self.update.apps.applying)
            && self.last_apps_poll.elapsed() >= Duration::from_secs(3)
        {
            self.refresh_flatpak_counts();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The process language is global; the tests that change it take this lock
    /// so they cannot observe each other's language.
    pub(super) static LANGUAGE_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn update_commands_use_the_user_session_and_send_the_reboot_flag() {
        let apply = UpdateRequest::Apply.command(false, true);
        assert_eq!(apply.get_program(), "systemd-run");
        let args: Vec<_> = apply.get_args().collect();
        assert_eq!(args[0], "--user");
        assert!(args.contains(&std::ffi::OsStr::new("--property=NoNewPrivileges=yes")));
        assert!(args.ends_with(&[
            std::ffi::OsStr::new("org.aurora.Update1.Apply"),
            std::ffi::OsStr::new("boolean:true"),
        ]));
        let check = UpdateRequest::Check.command(false, true);
        assert_eq!(check.get_program(), "dbus-send");
        let session_test = UpdateRequest::Download.command(true, true);
        assert_eq!(session_test.get_program(), "dbus-send");
        assert_eq!(session_test.get_args().next().unwrap(), "--session");
    }

    #[test]
    fn large_layer_progress_uses_bytes_and_hides_the_meter_outside_the_pull() {
        let _language = LANGUAGE_LOCK.lock().unwrap();
        let mut update = UpdateInfo::empty();
        update.phase = "downloading".into();
        update.progress = 0.05;
        update.download_stage = Some("pulling".into());
        update.download_bytes = Some(1_250_000_000);
        update.download_total = Some(3_125_000_000);
        assert_eq!(update.transfer_fraction(), Some(0.4));
        assert!(update.headline().1.contains("GB / "));
        update.download_total = Some(0);
        assert_eq!(update.transfer_fraction(), None);
        for stage in ["verifying", "deploying", "preparing"] {
            update.download_stage = Some(stage.into());
            assert!(!update.transfer_badge().contains('%'));
            assert_eq!(update.transfer_fraction(), None);
        }
    }

    #[test]
    fn update_speed_uses_the_download_detail_without_changing_the_progress_label() {
        let _language = LANGUAGE_LOCK.lock().unwrap();
        let mut update = UpdateInfo::empty();
        update.phase = "downloading".into();
        update.progress = 0.62;
        update.message = "Starting download".into();
        let (label, detail) = update.headline();
        assert_eq!(detail, update.message);
        for (bytes, expected) in [
            (0, "0 B/s"),
            (963, "963 B/s"),
            (1_000, "1.0 KB/s"),
            (128_500, "128.5 KB/s"),
            (999_999, "1.0 MB/s"),
            (12_500_000, "12.5 MB/s"),
            (1_500_000_000, "1.5 GB/s"),
        ] {
            update.download_bytes_per_second = Some(bytes);
            assert_eq!(update.headline(), (label.clone(), expected.into()));
        }
        for phase in ["idle", "staged", "checking", "failed", "applying"] {
            update.phase = phase.into();
            assert!(!update.headline().1.contains("GB/s"));
        }
    }

    #[test]
    fn update_authorization_error_is_visible_and_the_update_can_be_retried() {
        let _language = LANGUAGE_LOCK.lock().unwrap();
        let mut update = UpdateInfo::empty();
        update.phase = "idle".into();
        update.update_available = true;
        update.error = "download was not authorized by polkit".into();
        let (headline, detail) = update.headline();
        assert_eq!(headline, tr::t(tr::Key::UpdateFailed));
        assert_eq!(detail, update.error);
        assert!(update.update_available);
    }

    #[test]
    fn a_partial_app_check_preserves_the_localized_system_result() {
        let _language = LANGUAGE_LOCK.lock().unwrap();
        let mut update = UpdateInfo::empty();
        update.phase = "idle".into();
        update.update_available = true;
        let expected = update.headline();
        update.apps.total = 1;
        update.apps.failed = true;
        assert_eq!(update.headline(), expected);
        let mut system = UpdateInfo::empty();
        system.phase = "idle".into();
        update.replace_system(system);
        assert_eq!(update.headline().0, tr::t(tr::Key::SystemUpToDate));
        assert_eq!(update.apps.total, 1);
        assert!(update.apps.failed);
        assert!(update.headline().1.contains(&update.display_version()));
    }

    #[test]
    fn the_picker_shows_zh_hans_but_persists_zh_cn() {
        // The delivered BCP tag for the default row is zh-Hans; the stored
        // value has been "zh-CN" since the first nine-language commit and must
        // keep loading, or every existing settings.json would be stranded.
        assert_eq!(display_tag(Language::ZhCn), "zh-Hans");
        assert_eq!(Language::ZhCn.code(), "zh-CN");
        assert_eq!(
            serde_json::to_string(&Language::ZhCn).expect("serializing ZhCn"),
            "\"zh-CN\""
        );
        assert_eq!(
            serde_json::from_str::<Language>("\"zh-CN\"").expect("reading zh-CN"),
            Language::ZhCn
        );
        let settings: Settings =
            serde_json::from_str(r#"{"language":"zh-CN"}"#).expect("an existing file");
        assert_eq!(settings.language, Language::ZhCn);
        assert_eq!(
            serde_json::to_value(&settings).expect("writing")["language"],
            "zh-CN"
        );
        // A row click resolves through the stored value, not the display tag.
        assert_eq!(language_index("zh-Hans"), Some(0));
        assert_eq!(language_index("zh-CN"), Some(0));
    }

    #[test]
    fn every_language_has_a_distinct_display_tag_and_native_name() {
        assert_eq!(Language::ALL.len(), 9);
        let mut tags = std::collections::HashSet::new();
        for language in Language::ALL {
            assert!(
                tags.insert(display_tag(language)),
                "duplicate display tag for {language:?}"
            );
            assert!(!language.label().is_empty(), "{language:?} has no name");
            assert_eq!(
                language_index(display_tag(language)),
                Some(language.index())
            );
        }
        // The longest delivered tag and name stay within the 788 px row; the
        // page does not translate either.
        assert_eq!(display_tag(Language::ZhCn), "zh-Hans");
        assert_eq!(display_tag(Language::PtBr), "pt-BR");
        assert_eq!(Language::PtBr.label(), "Português (Brasil)");
    }

    #[test]
    fn the_settings_language_drives_the_process_language() {
        let _guard = LANGUAGE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let settings: Settings =
            serde_json::from_str(r#"{"language":"ru"}"#).expect("a Russian settings file");
        // This is the startup path: `Settings::load()` then
        // `i18n::set_language(settings.language)`.
        i18n::set_language(settings.language);
        assert_eq!(i18n::language(), Language::Ru);
        assert_eq!(tr::t(tr::Key::LanguageCardTitle), "Язык интерфейса");
        assert_eq!(
            tr::t(tr::Key::LanguageSubtitle),
            "Язык интерфейса и региональные форматы; изменения применяются сразу и сохраняются после повторного входа."
        );
        i18n::set_language(Language::ZhCn);
    }

    #[test]
    fn the_language_catalogue_formats_dynamic_lines() {
        let _guard = LANGUAGE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        i18n::set_language(Language::ZhCn);
        assert_eq!(tr::one(tr::Key::Minutes, 15), "15 分钟");
        assert_eq!(
            tr::two(tr::Key::NetworkCount, 12, 8),
            "共 12 个 · 显示前 8 个"
        );
        assert_eq!(
            tr::two(tr::Key::ForgotNetwork, "Home", 2),
            "已忘记 Home（2 个配置）"
        );
        i18n::set_language(Language::En);
        assert_eq!(
            tr::two(tr::Key::ForgotNetwork, "Home", 2),
            "Removed Home (2 saved profiles)"
        );
        assert_eq!(
            tr::one(tr::Key::AppliedPointer, 2),
            "Applied to 2 pointer devices."
        );
        i18n::set_language(Language::ZhCn);
    }

    #[test]
    fn a_changed_settings_file_yields_the_new_language() {
        let disk: Settings =
            serde_json::from_str(r#"{"language":"fr"}"#).expect("a French settings file");
        assert_eq!(
            language_from_disk(Language::ZhCn, &disk),
            Some(Language::Fr),
            "the mtime poll must adopt another client's language"
        );
        assert_eq!(
            language_from_disk(Language::Fr, &disk),
            None,
            "an unchanged file must not repaint the window"
        );
    }

    #[test]
    fn the_language_hint_splits_its_inline_markers() {
        // The delivered hint bolds one phrase and sets the policy path in mono.
        let text = "a **b** `c` d";
        let runs = hint_runs(text);
        let plain: String = runs.iter().map(|(range, _)| &text[range.clone()]).collect();
        assert_eq!(plain, "a b c d");
        assert!(runs.iter().any(|(_, run)| *run == HintRun::Bold));
        assert!(runs.iter().any(|(_, run)| *run == HintRun::Mono));
        assert!(runs.iter().any(|(_, run)| *run == HintRun::Body));
        // Marker characters at a multi-byte boundary must not split a scalar.
        let ja = "日本語 **韓国語** `docs`";
        let ja_runs = hint_runs(ja);
        let plain: String = ja_runs
            .iter()
            .map(|(range, _)| &ja[range.clone()])
            .collect();
        assert_eq!(plain, "日本語 韓国語 docs");
        // Words keep the run they came from, so the style survives wrapping.
        let words = hint_words(ja, &ja_runs);
        assert!(
            words
                .iter()
                .any(|word| word.style == HintRun::Bold && word.text == "韓国語")
        );
        assert!(
            words
                .iter()
                .any(|word| word.style == HintRun::Mono && word.text == "docs")
        );
        assert!(
            words
                .iter()
                .any(|word| word.style == HintRun::Body && word.text == "日本語")
        );
    }

    #[test]
    fn the_defaults_table_shows_the_four_design_categories() {
        // settings.html:356-365 defines 4 default-application categories plus
        // the Restore Defaults row inside one card on the 720 px reference page.
        assert_eq!(aurora_apps::DEFAULT_CATEGORIES.len(), 4);
        let available = layout::content_rect().height
            - layout::PAGE_HEADING_H
            - layout::card_height(0)
            - DEFAULTS_NOTE_H;
        let needed = 4 * 44 + layout::ROW_H + 6;
        assert!(
            needed <= available,
            "the 4-row defaults table needs {needed} px but has {available}"
        );
        for category in aurora_apps::DEFAULT_CATEGORIES {
            assert!(
                !default_category_label(&category).is_empty(),
                "no Settings label for {}",
                category.id
            );
            for &mime in category.mimes {
                if matches!(
                    mime,
                    "text/markdown"
                        | "text/plain"
                        | "image/png"
                        | "text/html"
                        | "x-scheme-handler/mailto"
                ) {
                    assert!(
                        default_type_key(mime).is_some(),
                        "no Settings key for {mime}"
                    );
                }
            }
        }
        // Keep verifying every legacy curated type still has a key.
        for (_, mime) in aurora_apps::DEFAULT_TYPES {
            assert!(
                default_type_key(mime).is_some(),
                "no Settings key for {mime}"
            );
        }
        let dummy = aurora_apps::DefaultRow {
            label: "Plain text",
            mime: "text/plain",
            current: None,
            candidates: Vec::new(),
        };
        assert!(!default_description(&dummy).is_empty());
    }

    #[test]
    fn default_application_labels_are_not_chinese_in_other_languages() {
        fn contains_cjk(text: &str) -> bool {
            text.chars().any(|character| {
                matches!(
                    character as u32,
                    0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
                )
            })
        }
        let translated = [
            Language::En,
            Language::De,
            Language::Ru,
            Language::Fr,
            Language::Es,
            Language::It,
            Language::PtBr,
        ];
        for (_, mime) in aurora_apps::DEFAULT_TYPES {
            let key = default_type_key(mime).expect("a key for every curated type");
            let chinese = tr::text(Language::ZhCn, key);
            for language in translated {
                let label = tr::text(language, key);
                assert!(
                    !contains_cjk(&label),
                    "{mime} still shows a CJK label in {language:?}: {label}"
                );
            }
            // The Japanese labels use Japanese script, not the Chinese
            // default; PDF/JSON are the same word in both.
            if !matches!(mime, "application/pdf" | "application/json") {
                assert_ne!(
                    tr::text(Language::Ja, key),
                    chinese,
                    "{mime} still shows the Chinese label in Japanese"
                );
            }
        }
        for key in [tr::Key::NoAppDefault, tr::Key::FirstMatch] {
            for language in translated {
                assert!(
                    !contains_cjk(&tr::text(language, key)),
                    "{key:?} in {language:?}"
                );
            }
        }
    }

    #[test]
    fn processor_threads_and_decimal_separators_follow_the_language() {
        let _guard = LANGUAGE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cpuinfo = "processor\t: 0\nmodel name\t: Intel(R) Core(TM) i7-1165G7\n".repeat(8);
        let processor = || machine::parse_processor(&cpuinfo).unwrap_or_default();
        i18n::set_language(Language::En);
        assert_eq!(processor(), "Intel(R) Core(TM) i7-1165G7 · 8 threads");
        assert_eq!(machine::format_memory_kib(8_064_220), "7.7 GiB");
        i18n::set_language(Language::De);
        assert_eq!(processor(), "Intel(R) Core(TM) i7-1165G7 · 8 Threads");
        assert_eq!(machine::format_memory_kib(8_064_220), "7,7 GiB");
        assert_eq!(machine::format_memory_kib(16_264_916), "16 GiB");
        i18n::set_language(Language::Ru);
        assert_eq!(processor(), "Intel(R) Core(TM) i7-1165G7 · 8 потоков");
        assert_eq!(machine::format_memory_kib(8_064_220), "7,7 GiB");
        i18n::set_language(Language::PtBr);
        assert_eq!(machine::format_memory_kib(8_064_220), "7,7 GiB");
        i18n::set_language(Language::ZhCn);
        assert_eq!(processor(), "Intel(R) Core(TM) i7-1165G7 · 8 线程");
        assert_eq!(machine::format_memory_kib(8_064_220), "7.7 GiB");
    }

    #[test]
    fn network_and_bluetooth_enum_labels_follow_the_language() {
        let _guard = LANGUAGE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        i18n::set_language(Language::De);
        assert_eq!(
            net_state_label(aurora_net::DeviceState::Connecting),
            "Verbinde"
        );
        assert_eq!(
            net_state_label(aurora_net::DeviceState::Disconnected),
            "Nicht verbunden"
        );
        assert_eq!(security_label(aurora_net::Security::Open), "Offen");
        assert_eq!(
            security_label(aurora_net::Security::Enterprise),
            "Unternehmen"
        );
        assert_eq!(default_type_label("text/html"), "Webseiten");
        assert_eq!(
            bt_kind_label(aurora_bt::DeviceKind::Headphones),
            "Kopfhörer"
        );
        let device = aurora_bt::BtDevice {
            path: "/org/bluez/hci0/dev".to_string(),
            address: "AA:BB:CC:DD:EE:FF".to_string(),
            name: "Headphones".to_string(),
            kind: aurora_bt::DeviceKind::Headphones,
            paired: false,
            connected: false,
            trusted: false,
            rssi: Some(-60),
        };
        assert_eq!(bt_device_detail(&device), "Verfügbar · -60 dBm");
        let adapter = aurora_bt::Adapter {
            path: "/org/bluez/hci0".to_string(),
            address: "AA:BB:CC:DD:EE:FF".to_string(),
            name: "hci0".to_string(),
            powered: true,
            discovering: true,
        };
        assert_eq!(bt_adapter_detail(&adapter), "hci0 · Suche läuft");
        i18n::set_language(Language::En);
        assert_eq!(
            net_state_label(aurora_net::DeviceState::Disconnected),
            "Not connected"
        );
        i18n::set_language(Language::ZhCn);
    }

    #[test]
    fn every_nav_icon_paints_pixels() {
        // The nav no longer falls back to letter glyphs; each page's linear
        // icon must actually draw inside its 14 px box.
        let tabs = [
            Tab::Appearance,
            Tab::Wallpaper,
            Tab::Lock,
            Tab::Accounts,
            Tab::Display,
            Tab::Pointer,
            Tab::Keyboard,
            Tab::Sound,
            Tab::Power,
            Tab::Updates,
            Tab::Language,
            Tab::Accessibility,
            Tab::Network,
            Tab::Bluetooth,
            Tab::Permissions,
            Tab::Defaults,
            Tab::About,
        ];
        for tab in tabs {
            let mut canvas = GpuPainter::new(16, 16);
            draw_nav_icon(&mut canvas, tab, 1, 1, TextColor::rgb(0xFF, 0xFF, 0xFF));
            assert!(!canvas.nodes.is_empty(), "{tab:?} painted no icon nodes");
        }
    }

    #[test]
    fn the_light_theme_uses_the_designs_ten_percent_accent_soft() {
        assert_eq!(accent_soft_alpha(true), 36);
        assert_eq!(accent_soft_alpha(false), 26);
    }
}
