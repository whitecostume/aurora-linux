//! Aurora's live installer.
//!
//! When the installation medium boots Aurora directly (`aurora-installer.service`
//! runs the compositor as root with `--spawn-installer`), this is the only
//! thing on screen. It offers the target disks it can see, collects the account
//! the desktop should run as, requires the user to type the disk's name, and
//! then hands the job to `aurora-install` (`bootc install to-disk --wipe` plus
//! the target-side account and session wiring).
//!
//! Three rules drive the design:
//!
//! - **Never show the disk the live system booted from.** Wiping it would
//!   remove the medium the user is installing from. The system disk is
//!   excluded with any other mounted, read-only or busy device.
//! - **Never wipe without an explicit confirmation.** The final step requires
//!   typing the device's base name (`nvme0n1`, `sda`, ...), which no stray
//!   click can produce.
//! - **The password never reaches argv or the environment.** It is written to
//!   a 0600 file, passed to `aurora-install` by path, and removed when the
//!   install process exits.
//!
//! Non-GUI modes exist so the same logic is testable on a machine with no
//! disks: `--list-disks` prints what would be offered and `--dry-run <device>`
//! prints the command that would run. `AURORA_SYSFS_ROOT` and
//! `AURORA_PROC_MOUNTS` and `AURORA_PROC_SWAPS` point the enumeration at fixtures.
//!
//! The window is a kiosk: it asks for fullscreen, requests no decorations, and
//! ignores close requests. There is nothing behind it on the live medium, so a
//! close button would only ever strand the user on a black screen.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use aurora_common::{settings::Settings, theme::Theme};
use aurora_text::{
    CharFilter, InputStyle, MemoryClipboard, Movement, TextColor, TextInput, TextRenderer,
    TextStyle, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_TITLE,
};
use aurora_ui::{
    Region,
    app::{
        AppConfig, AppContext, AppDecorations, AppKeysym as Keysym, AppPointerKind, AuroraApp,
        KeyInput, PointerInput, run_app,
    },
    flex::{Element, LayoutAlignItems, LayoutJustify, layout_at_scale},
    scene::{
        CursorHint, HitInfo, IdGen, PresentBackend, SceneLabel, SceneNode, TextAlign,
    },
    widgets::text_input,
};

mod disks;
mod planning;
mod recovery;
mod restore;

use planning::PartitionLayout;

use disks::{Disk, check_target, system_disks};

impl Disk {
    fn display_size(&self) -> String {
        human_size(self.size)
    }
}

/// Decimal units, matching what disk vendors print on the box.
fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn listed_disks() -> Result<Vec<Disk>> {
    let sysfs = env::var_os("AURORA_SYSFS_ROOT");
    let mounts = env::var_os("AURORA_PROC_MOUNTS");
    if let (Some(sysfs), Some(mounts)) = (sysfs, mounts) {
        let swaps = env::var_os("AURORA_PROC_SWAPS")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/proc/swaps"));
        return disks::disks(Path::new(&sysfs), Path::new(&mounts), None, &swaps);
    }
    system_disks()
}

/// The confirmation rule: the typed text must equal the disk name exactly.
/// Extracted from `App` so it can be tested without a Wayland connection.
fn confirmation_matches(disk: Option<&Disk>, typed: &str) -> bool {
    disk.is_some_and(|disk| !typed.is_empty() && typed == disk.name)
}

/// The install script is the single source of truth for bootc + account
/// creation. The live image installs it as /usr/bin/aurora-install; tests and
/// development builds point AURORA_INSTALL at the repository copy.
fn install_script() -> String {
    env::var_os("AURORA_INSTALL")
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/usr/bin/aurora-install".to_string())
}

/// The dry-run command: the script prints the bootc command it would run.
fn install_argv(device: &str) -> Vec<String> {
    vec![
        install_script(),
        "--target".to_string(),
        device.to_string(),
        "--dry-run".to_string(),
    ]
}

/// The real install command. The password travels in a 0600 file, never in
/// argv or the environment.
fn install_command(
    disk: &Disk,
    account: &str,
    password_file: &Path,
    layout: PartitionLayout,
) -> Result<Vec<String>> {
    let sequence = disk
        .sequence
        .context("cannot confirm the selected disk identity")?;
    let mut argv = vec![
        install_script(),
        "--target".to_string(),
        disk.path.clone(),
        "--disk-sequence".to_string(),
        sequence.to_string(),
        "--account".to_string(),
        account.to_string(),
        "--password-file".to_string(),
        password_file.to_string_lossy().into_owned(),
    ];
    if layout == PartitionLayout::Reserved {
        argv.extend(["--partition-layout".into(), "reserved".into()]);
    }
    Ok(argv)
}

/// Write the password to a private file for the installer process.
fn write_password_file(password: &str) -> Result<PathBuf> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let dir = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let path = dir.join(format!("aurora-install-password-{}", std::process::id()));
    let _ = fs::remove_file(&path);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .with_context(|| format!("creating {}", path.display()))?;
    file.write_all(password.as_bytes())
        .with_context(|| format!("writing {}", path.display()))?;
    file.sync_all().ok();
    Ok(path)
}

fn main() -> Result<()> {
    let arguments: Vec<String> = env::args().collect();
    if arguments.get(1).is_some_and(|arg| arg == "--diagnose-boot") {
        println!("{}", serde_json::to_string_pretty(&recovery::inspect()?)?);
        return Ok(());
    }
    if arguments.get(1).is_some_and(|arg| arg == "--check-target") {
        let target = arguments.get(2).context("--check-target needs a device")?;
        let sequence = arguments
            .get(3)
            .filter(|value| *value != "-")
            .map(|value| value.parse::<u64>().context("invalid disk sequence"))
            .transpose()?;
        let minimum_size = match arguments.get(4).map(String::as_str) {
            None | Some("full") => 0,
            Some("reserved") => planning::RESERVED_MINIMUM,
            Some(_) => bail!("unknown partition layout"),
        };
        println!(
            "{}",
            check_target(Path::new(target), sequence, minimum_size)?
        );
        return Ok(());
    }
    if arguments.iter().any(|a| a == "--list-disks") {
        let disks = listed_disks()?;
        for disk in &disks {
            println!(
                "{} {} {} {}",
                disk.name,
                disk.path,
                disk.size,
                if disk.model.is_empty() {
                    "-"
                } else {
                    &disk.model
                }
            );
        }
        return Ok(());
    }
    if let Some(selected) = arguments.iter().position(|a| a == "--dry-run") {
        let device = arguments
            .get(selected + 1)
            .context("--dry-run needs a device")?;
        let argv = install_argv(device);
        let output = Command::new(&argv[0])
            .args(&argv[1..])
            .output()
            .with_context(|| format!("running {}", argv[0]))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!("{} failed: {}", argv[0], stderr.trim());
        }
        print!("{}", String::from_utf8_lossy(&output.stdout));
        return Ok(());
    }
    if arguments.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "aurora-installer [--list-disks | --dry-run <device> | --check-target <device> [sequence|-] [full|reserved] | --diagnose-boot | --recovery]\n\
             Without arguments, runs the installer on the current Wayland session."
        );
        return Ok(());
    }
    run_installer(arguments.get(1).is_some_and(|arg| arg == "--recovery"))
}

/// Progress reported by the install thread and polled by the UI.
#[derive(Clone, Debug, Default)]
struct InstallState {
    running: bool,
    done: bool,
    failed: bool,
    progress: Option<f32>,
    message: String,
    started: Option<Instant>,
    activity: Option<(PathBuf, u64)>,
}

impl InstallState {
    fn failed(message: impl Into<String>) -> Self {
        Self {
            done: true,
            failed: true,
            message: message.into(),
            ..Self::default()
        }
    }

    fn written_bytes(&self) -> Option<u64> {
        let (stat, initial) = self.activity.as_ref()?;
        Some(
            disk_sectors_written(stat)?
                .saturating_sub(*initial)
                .saturating_mul(512),
        )
    }
}

fn disk_sectors_written(stat: &Path) -> Option<u64> {
    // Linux block stats count 512-byte sectors regardless of physical block size.
    fs::read_to_string(stat)
        .ok()?
        .split_whitespace()
        .nth(6)?
        .parse()
        .ok()
}

fn disk_activity(device: &str) -> Option<(PathBuf, u64)> {
    let path = fs::canonicalize(device).ok()?;
    let stat = Path::new("/sys/class/block")
        .join(path.file_name()?)
        .join("stat");
    let initial = disk_sectors_written(&stat)?;
    Some((stat, initial))
}

/// Start the install script in a thread and stream its output into `state`.
fn start_install(
    disk: Disk,
    account: String,
    password: zeroize::Zeroizing<String>,
    layout: PartitionLayout,
    reset: Option<restore::Target>,
    state: Arc<Mutex<InstallState>>,
) {
    std::thread::spawn(move || {
        if let Some(target) = reset
            && let Err(error) = restore::recheck(&target)
        {
            *state.lock().unwrap() =
                InstallState::failed(format!("Checking the reset disk: {error:#}"));
            return;
        }
        let password_file = match write_password_file(&password) {
            Ok(path) => path,
            Err(err) => {
                *state.lock().unwrap() =
                    InstallState::failed(format!("writing the password file: {err}"));
                return;
            }
        };
        let argv = match install_command(&disk, &account, &password_file, layout) {
            Ok(argv) => argv,
            Err(err) => {
                let _ = fs::remove_file(&password_file);
                *state.lock().unwrap() = InstallState::failed(err.to_string());
                return;
            }
        };
        let mut command = Command::new(&argv[0]);
        command
            .args(&argv[1..])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(err) => {
                let _ = fs::remove_file(&password_file);
                *state.lock().unwrap() =
                    InstallState::failed(format!("{argv0} failed: {err}", argv0 = argv[0]));
                return;
            }
        };
        // Drain stderr on its own thread: a full pipe would block the child.
        let stderr = child.stderr.take().map(|mut stderr| {
            std::thread::spawn(move || {
                use std::io::Read as _;
                let mut buffer = Vec::new();
                let _ = stderr.read_to_end(&mut buffer);
                String::from_utf8_lossy(&buffer).into_owned()
            })
        });
        if let Some(stdout) = child.stdout.take() {
            use std::io::BufRead as _;
            for line in std::io::BufReader::new(stdout)
                .lines()
                .map_while(Result::ok)
            {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let stage = match trimmed {
                    "aurora-install-stage: image" => Some("Writing the system image"),
                    "aurora-install-stage: finalize" => Some("Finishing the installation"),
                    _ => None,
                };
                if let Some(stage) = stage {
                    let mut guard = state.lock().unwrap();
                    guard.message = stage.to_string();
                    guard.progress = None;
                } else if let Some(progress) = parse_progress(trimmed) {
                    let mut guard = state.lock().unwrap();
                    guard.progress = Some(guard.progress.unwrap_or(0.0).max(progress));
                }
            }
        }
        let status = child.wait();
        let _ = fs::remove_file(&password_file);
        let stderr_text = stderr
            .and_then(|thread| thread.join().ok())
            .unwrap_or_default();
        let mut guard = state.lock().unwrap();
        match status {
            Ok(status) if status.success() => {
                guard.running = false;
                guard.done = true;
                guard.progress = Some(1.0);
                guard.message = "Installation complete".to_string();
            }
            Ok(status) => {
                let tail = stderr_text
                    .lines()
                    .last()
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("installer exited with {status}"));
                *guard = InstallState::failed(tail);
            }
            Err(err) => *guard = InstallState::failed(format!("waiting for the installer: {err}")),
        }
    });
}

fn parse_progress(line: &str) -> Option<f32> {
    if !["Writing ", "Fetching ", "Progress "]
        .iter()
        .any(|prefix| line.starts_with(prefix))
    {
        return None;
    }
    let (before, _) = line.split_once('%')?;
    let number = before
        .rsplit(|character: char| !character.is_ascii_digit())
        .next()?;
    let value: u32 = number.parse().ok()?;
    (value <= 100).then_some(value as f32 / 100.0)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Disk,
    Partition,
    Account,
    Confirm,
    Installing,
    Done,
    Recovery,
}

impl Step {
    fn index(self) -> Option<usize> {
        Some(match self {
            Self::Disk => 0,
            Self::Partition => 1,
            Self::Account => 2,
            Self::Confirm => 3,
            Self::Installing => 4,
            Self::Done => 5,
            Self::Recovery => return None,
        })
    }

    fn from_index(index: usize) -> Self {
        match index {
            0 => Self::Disk,
            1 => Self::Account,
            2 => Self::Confirm,
            3 => Self::Installing,
            5 => Self::Partition,
            6 => Self::Recovery,
            _ => Self::Done,
        }
    }
}

const STEPS: [&str; 6] = [
    "Destination",
    "Partitioning",
    "Account",
    "Confirm",
    "Install",
    "Finished",
];

/// Which account field has keyboard focus on the account step.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    Account,
    Password,
    Confirm,
    /// The disk-name confirmation on the final step. It is a field like the
    /// others so the same widget (and the same pointer/selection handling)
    /// applies, but Tab never cycles to it.
    Typed,
}

impl Field {
    fn next(self, backwards: bool) -> Self {
        if backwards {
            match self {
                Self::Account => Self::Confirm,
                Self::Password => Self::Account,
                Self::Confirm => Self::Password,
                Self::Typed => Self::Account,
            }
        } else {
            match self {
                Self::Account => Self::Password,
                Self::Password => Self::Confirm,
                Self::Confirm => Self::Account,
                Self::Typed => Self::Account,
            }
        }
    }
}

/// The account name rules match `image/install-to-disk.sh` and useradd(8).
fn valid_account_name(value: &str) -> bool {
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    if !(first.is_ascii_lowercase() || first == '_') {
        return false;
    }
    value.len() <= 32
        && characters.all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || character == '_'
                || character == '-'
        })
        && !matches!(value, "root" | "daemon" | "bin" | "sys" | "sync" | "nobody")
        && !value.starts_with("systemd-")
}

/// Passwords are passed to the installer through a 0600 file and hashed by
/// useradd; a colon or newline would corrupt the passwd/shadow record.
fn valid_password(value: &str) -> bool {
    (8..=128).contains(&value.len())
        && !value.contains(':')
        && !value.contains('\n')
        && !value.contains('\r')
}

fn account_ready(account: &str, password: &str, confirmation: &str) -> bool {
    valid_account_name(account) && valid_password(password) && password == confirmation
}

fn account_error(account: &str, password: &str, confirmation: &str) -> Option<&'static str> {
    if account.is_empty() {
        return Some("Enter the name of the account Aurora should create.");
    }
    if !valid_account_name(account) {
        return Some("Use lowercase letters, digits, '-' or '_' (max 32, no leading digit).");
    }
    if !valid_password(password) {
        return Some("Use at least 8 characters; ':' and line breaks are not allowed.");
    }
    if password != confirmation {
        return Some("The two passwords do not match.");
    }
    None
}

fn run_installer(recovery_requested: bool) -> Result<()> {
    let mut disks = system_disks().unwrap_or_else(|err| {
        eprintln!("reading install targets: {err:#}");
        Vec::new()
    });
    // The test renders each step on a machine with no disks, so a fixture is
    // substituted when AURORA_INSTALLER_DISKS is set.
    if let Ok(value) = env::var("AURORA_INSTALLER_DISKS")
        && !value.is_empty()
    {
        disks = value
            .split(',')
            .filter_map(|entry| {
                let mut parts = entry.split(':');
                let name = parts.next()?;
                let size = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let model = parts.next().unwrap_or("Fixture disk");
                Some(Disk {
                    name: name.to_string(),
                    path: format!("/dev/{name}"),
                    size,
                    model: model.to_string(),
                    removable: false,
                    sequence: None,
                })
            })
            .collect();
    }
    let start_step = if recovery_requested {
        Step::Recovery
    } else {
        env::var("AURORA_INSTALLER_STEP")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .map(Step::from_index)
            .unwrap_or(Step::Disk)
    };
    let mut recovery = recovery::Scan::default();
    if start_step == Step::Recovery {
        recovery.start();
    }

    let app = App {
        width: 920,
        height: 640,
        text: TextRenderer::new(),
        disks,
        selected: 0,
        step: start_step,
        layout: PartitionLayout::Full,
        recovery,
        recovery_disk: 0,
        recovery_return: Step::Disk,
        recovery_page: restore::Page::Scan,
        reset: None,
        typed: TextInput::new()
            .with_filter(CharFilter::Alphanumeric)
            .with_max_chars(64),
        // The last two fields mask their value; `TextInput` wipes a masked
        // buffer on drop, so the plaintext does not outlive the dialog.
        account: TextInput::new()
            .with_filter(CharFilter::Account)
            .with_lowercase(true)
            .with_max_chars(32),
        password: password_field(),
        password_confirm: password_field(),
        focus: Field::Account,
        state: Arc::new(Mutex::new(if start_step == Step::Installing {
            InstallState {
                running: true,
                message: "Writing the system image".to_string(),
                started: Some(Instant::now()),
                ..InstallState::default()
            }
        } else {
            InstallState::default()
        })),
        regions: Vec::new(),
        fields: Vec::new(),
        drag: None,
        frame_clock: Instant::now(),
        appearance: Settings::mtime().map(|_| Settings::load()),
        clipboard: MemoryClipboard::new(),
        status: String::new(),
    };

    // The installer is the only window on the live medium: fullscreen kiosk
    // with no decorations and no close affordance (N3).
    let mut config = AppConfig::new("org.aurora.Installer", "Install Aurora", 920, 640);
    config.min_size = Some((880, 580));
    config.decorations = AppDecorations::None;
    config.fullscreen = true;
    config.backend = PresentBackend::Auto;
    config.tick_interval = Duration::from_millis(50);
    config.watch_settings = false;

    run_app(config, app)?;
    Ok(())
}

/// A password field: any printable character except `:`, 128 characters at
/// most, displayed as dots. A colon is rejected because the value travels to
/// `useradd` through a colon-separated passwd record.
fn password_field() -> TextInput {
    TextInput::new()
        .with_filter(CharFilter::Any)
        .with_masked(true)
        .with_max_chars(128)
        .reject_char(':')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Select(usize),
    Next,
    Back,
    Type(char),
    Focus(Field),
    Install,
    Reboot,
    Layout(PartitionLayout),
    OpenRecovery,
    ScanRecovery,
    ShiftRecovery(bool),
    RecoveryOptions,
    ConfirmRepair,
    ConfirmReset,
    ApplyRepair,
    PrepareReset,
}

struct App {
    width: u32,
    height: u32,
    text: TextRenderer,
    disks: Vec<Disk>,
    selected: usize,
    step: Step,
    layout: PartitionLayout,
    recovery: recovery::Scan,
    recovery_disk: usize,
    recovery_return: Step,
    recovery_page: restore::Page,
    reset: Option<restore::Target>,
    /// The three typed values are the shared `TextInput` widget, so the
    /// installer gets a caret, selection and clipboard editing instead of a
    /// hand-rolled `String`. The password fields are masked and wipe their
    /// buffers on drop.
    typed: TextInput,
    account: TextInput,
    password: TextInput,
    password_confirm: TextInput,
    focus: Field,
    state: Arc<Mutex<InstallState>>,
    regions: Vec<(Region, Action)>,
    /// Clickable text-field rectangles, in window coordinates: the widget
    /// needs to turn a pointer position into a character index.
    fields: Vec<(Region, Field)>,
    /// Drag anchor while the pointer is down over a field.
    drag: Option<Field>,
    /// Caret blink and layout metrics since the last frame.
    frame_clock: Instant,
    appearance: Option<Settings>,
    clipboard: MemoryClipboard,
    status: String,
}

impl App {
    fn selected_disk(&self) -> Option<&Disk> {
        self.disks.get(self.selected)
    }

    fn confirmation_matches(&self) -> bool {
        confirmation_matches(self.selected_disk(), self.typed.text())
    }

    fn account_ready(&self) -> bool {
        account_ready(
            self.account.text(),
            self.password.text(),
            self.password_confirm.text(),
        )
    }

    /// The field the keyboard edits on the current step, if any.
    fn active_input(&mut self) -> Option<&mut TextInput> {
        match self.step {
            Step::Account => Some(match self.focus {
                Field::Account => &mut self.account,
                Field::Password => &mut self.password,
                Field::Confirm => &mut self.password_confirm,
                Field::Typed => &mut self.typed,
            }),
            Step::Confirm => Some(&mut self.typed),
            _ => None,
        }
    }

    fn active_input_ref(&self) -> Option<&TextInput> {
        match self.step {
            Step::Account => Some(match self.focus {
                Field::Account => &self.account,
                Field::Password => &self.password,
                Field::Confirm => &self.password_confirm,
                Field::Typed => &self.typed,
            }),
            Step::Confirm => Some(&self.typed),
            _ => None,
        }
    }

    fn push_character(&mut self, character: char) {
        let Some(input) = self.active_input() else {
            return;
        };
        if input.insert(character) {
            self.status.clear();
        }
    }

    /// The editing keys the shared widget understands, applied to the active
    /// field. Returns true when the key was consumed.
    fn edit_input(&mut self, keysym: Keysym, ctrl: bool, shift: bool) -> bool {
        // Take the clipboard out for the duration: `TextInput` and the
        // clipboard live in different fields of `self`, and the borrow
        // checker cannot split them through `active_input`.
        let mut clipboard = std::mem::replace(&mut self.clipboard, MemoryClipboard::new());
        let changed = {
            let Some(input) = self.active_input() else {
                self.clipboard = clipboard;
                return false;
            };
            if ctrl {
                match keysym {
                    Keysym::a => {
                        input.select_all();
                        true
                    }
                    Keysym::c => input.copy(&mut clipboard).is_some(),
                    Keysym::x => input.cut(&mut clipboard).is_some(),
                    Keysym::v => input.paste(&mut clipboard),
                    _ => false,
                }
            } else {
                match keysym {
                    Keysym::BackSpace => input.backspace(),
                    Keysym::Delete => input.delete_forward(),
                    Keysym::Left => {
                        input.move_caret(Movement::Left, shift);
                        true
                    }
                    Keysym::Right => {
                        input.move_caret(Movement::Right, shift);
                        true
                    }
                    Keysym::Home => {
                        input.move_caret(Movement::Home, shift);
                        true
                    }
                    Keysym::End => {
                        input.move_caret(Movement::End, shift);
                        true
                    }
                    _ => false,
                }
            }
        };
        self.clipboard = clipboard;
        if changed {
            self.status.clear();
        }
        changed
    }

    fn activate(&mut self, action: Action) {
        match action {
            Action::Select(index) => {
                if index < self.disks.len() {
                    if index != self.selected {
                        self.layout = PartitionLayout::Full;
                    }
                    self.selected = index;
                    self.typed.clear();
                }
            }
            Action::Type(character) => self.push_character(character),
            Action::Focus(field) => {
                self.focus = field;
                self.status.clear();
            }
            Action::Back => {
                if self.step == Step::Recovery && self.recovery_page.back() {
                    return;
                }
                if self.step == Step::Account && self.reset.take().is_some() {
                    self.step = Step::Recovery;
                    self.password.clear();
                    self.password_confirm.clear();
                    return;
                }
                self.step = match self.step {
                    Step::Partition => Step::Disk,
                    Step::Account => Step::Partition,
                    Step::Confirm => Step::Account,
                    Step::Recovery => self.recovery_return,
                    _ => self.step,
                };
                self.typed.clear();
                self.status.clear();
            }
            Action::Next => match self.step {
                Step::Disk if self.selected_disk().is_some() => {
                    self.step = Step::Partition;
                    self.status.clear();
                }
                Step::Partition if self.selected_disk().is_some() => {
                    self.step = Step::Account;
                    self.focus = Field::Account;
                    self.status.clear();
                }
                Step::Account => {
                    if let Some(error) = account_error(
                        self.account.text(),
                        self.password.text(),
                        self.password_confirm.text(),
                    ) {
                        self.status = error.to_string();
                    } else {
                        self.step = Step::Confirm;
                        self.typed.clear();
                        self.status.clear();
                    }
                }
                _ => {}
            },
            Action::Install => {
                if let Some(error) = account_error(
                    self.account.text(),
                    self.password.text(),
                    self.password_confirm.text(),
                ) {
                    self.status = error.to_string();
                    return;
                }
                if self.step != Step::Confirm || !self.confirmation_matches() {
                    self.status = format!(
                        "Type {} exactly to confirm.",
                        self.selected_disk()
                            .map(|disk| disk.name.clone())
                            .unwrap_or_default()
                    );
                    return;
                }
                let Some(disk) = self.selected_disk().cloned() else {
                    return;
                };
                if !self.layout.available(&disk) {
                    self.status = "Choose a partition layout supported by this disk.".into();
                    return;
                }
                let account = self.account.text().to_string();
                self.status.clear();
                {
                    let mut state = self.state.lock().unwrap();
                    *state = InstallState {
                        running: true,
                        message: "Starting the installation".to_string(),
                        started: Some(Instant::now()),
                        activity: disk_activity(&disk.path),
                        ..InstallState::default()
                    };
                }
                self.step = Step::Installing;
                // The widget keeps the value for the dialog's lifetime, so the
                // thread gets its own copy; clearing below drops the UI's.
                let password = zeroize::Zeroizing::new(self.password.text().to_string());
                start_install(
                    disk,
                    account,
                    password,
                    self.layout,
                    self.reset.take(),
                    Arc::clone(&self.state),
                );
                // Do not keep the plaintext around for the rest of the UI's
                // lifetime. `TextInput` is masked, so its drop also wipes the
                // buffer.
                self.password.clear();
                self.password_confirm.clear();
            }
            Action::Reboot => {
                let _ = Command::new("reboot").spawn();
            }
            Action::Layout(layout) => {
                if self.step == Step::Partition
                    && self
                        .selected_disk()
                        .is_some_and(|disk| layout.available(disk))
                {
                    self.layout = layout;
                }
            }
            Action::OpenRecovery => {
                if self.reset.is_some() {
                    return;
                }
                if !matches!(self.step, Step::Installing | Step::Recovery) {
                    self.recovery_return = self.step;
                    self.step = Step::Recovery;
                    self.recovery_disk = 0;
                    self.recovery_page = restore::Page::Scan;
                    self.recovery.start();
                }
            }
            Action::ScanRecovery => {
                if matches!(self.recovery_page, restore::Page::Scan) {
                    self.recovery_disk = 0;
                    self.recovery.start();
                }
            }
            Action::ShiftRecovery(next) => {
                if matches!(self.recovery_page, restore::Page::Scan)
                    && let recovery::Scan::Ready(report) = &self.recovery
                    && !report.disks.is_empty()
                {
                    let count = report.disks.len();
                    let increment = if next { 1 } else { count - 1 };
                    self.recovery_disk = (self.recovery_disk + increment) % count;
                }
            }
            Action::RecoveryOptions => {
                if restore::live_media()
                    && matches!(self.recovery_page, restore::Page::Scan)
                    && let recovery::Scan::Ready(report) = &self.recovery
                    && let Some(disk) = report.disks.get(self.recovery_disk)
                {
                    let path = disk.path.clone();
                    self.recovery_page = restore::Page::Probing(restore::worker(move || {
                        let disk = restore::current_disk(&path)?;
                        restore::probe(
                            Path::new(&disk.path),
                            disk.sequence.context("missing disk sequence")?,
                        )
                    }));
                }
            }
            Action::ConfirmRepair => {
                if let restore::Page::Options(Some(target)) = &self.recovery_page
                    && target.loader_ready
                    && restore::uefi()
                {
                    self.recovery_page = restore::Page::ConfirmRepair(target.clone());
                }
            }
            Action::ConfirmReset => {
                if let restore::Page::Options(Some(target)) = &self.recovery_page
                    && target.reset_supported
                {
                    self.recovery_page = restore::Page::ConfirmReset(target.clone());
                }
            }
            Action::ApplyRepair => {
                if let restore::Page::ConfirmRepair(target) = &self.recovery_page {
                    let target = target.clone();
                    self.recovery_page =
                        restore::Page::Repairing(restore::worker(move || restore::repair(&target)));
                }
            }
            Action::PrepareReset => {
                if let restore::Page::ConfirmReset(target) = &self.recovery_page
                    && target.reset_supported
                    && self.step == Step::Recovery
                {
                    let target = target.clone();
                    self.selected = if let Some(index) = self
                        .disks
                        .iter()
                        .position(|disk| disk.path == target.disk.path)
                    {
                        self.disks[index] = target.disk.clone();
                        index
                    } else {
                        self.disks.push(target.disk.clone());
                        self.disks.len() - 1
                    };
                    self.layout = target.layout();
                    self.recovery_page = restore::Page::Options(Some(target.clone()));
                    self.reset = Some(target);
                    self.account.clear();
                    self.password.clear();
                    self.password_confirm.clear();
                    self.typed.clear();
                    self.focus = Field::Account;
                    self.status.clear();
                    self.step = Step::Account;
                }
            }
        }
    }
}

/// The input styling every installer field shares.
fn input_style(accent: TextColor, text: TextColor, secondary: TextColor) -> InputStyle<'static> {
    InputStyle {
        font_size: 13.0,
        line_height: 18.0,
        family: "Inter",
        text,
        placeholder: secondary,
        background: TextColor::rgba(255, 255, 255, 12),
        border: TextColor::rgba(255, 255, 255, 24),
        accent,
        radius: 10.0,
        padding: 14.0,
    }
}

/// Map a click at `x` inside `region` to a character index in `input`.
///
/// A free function (rather than a method) so the pointer handler can hold a
/// borrow of one field input while still shaping with the renderer.
fn char_index_at(
    renderer: &mut TextRenderer,
    input: &TextInput,
    style: &InputStyle,
    region: Region,
    x: f64,
) -> usize {
    let local = (x - region.x) as f32 - style.padding + input.scroll();
    let display = input.display_text().into_owned();
    let metrics = renderer.measure_input(
        &display,
        style.font_size,
        style.line_height,
        style.family,
        (region.width as f32 - style.padding * 2.0).max(1.0),
    );
    let mut index = 0;
    for (candidate, caret_x) in metrics.caret_x.iter().enumerate() {
        if *caret_x <= local {
            index = candidate;
        } else {
            break;
        }
    }
    index
}

fn draw(app: &mut App, output_scale: f32) -> SceneNode {
    let width = app.width.max(1) as i32;
    let height = app.height.max(1) as i32;
    app.regions.clear();
    app.fields.clear();

    let installer_state = app.state.lock().unwrap().clone();
    let mut accent = [0x40, 0x6E, 0xFF, 255];
    let (mut background, mut card, mut text, mut secondary, mut danger) = (
        [0x0D, 0x0F, 0x14, 255],
        [0x18, 0x1B, 0x23, 255],
        [0xF2, 0xF4, 0xFA, 255],
        [0x9A, 0xA1, 0xB2, 255],
        [0xF0, 0x7A, 0x7A, 255],
    );
    let mut progress_panel = [0x17, 0x1A, 0x1F, 255];
    let mut progress_track = [0x24, 0x27, 0x2C, 255];
    if let Some(settings) = &app.appearance {
        let theme = Theme::from(settings);
        accent = theme.accent;
        if !theme.dark {
            background = theme.ink;
            card = theme.sidebar;
            text = theme.text;
            secondary = theme.text_2;
            danger = theme.danger;
            progress_panel = theme.surface;
            progress_track = theme.card();
        }
    }

    let theme = Theme::from(app.appearance.as_ref().unwrap_or(&Settings::default()));
    let planning_step = matches!(app.step, Step::Partition | Step::Recovery);
    if planning_step {
        [background, card, text, secondary, danger] = [
            theme.ink,
            theme.sidebar,
            theme.text,
            theme.text_2,
            theme.danger,
        ];
        if app.appearance.is_none() {
            let [r, g, b] = aurora_common::theme::ACCENTS[0];
            accent = [r, g, b, 255];
        }
    }

    let mut action_names: Vec<(String, Action)> = Vec::new();
    let mut field_names: Vec<(String, Field)> = Vec::new();

    let accent_soft = [accent[0], accent[1], accent[2], 40];
    let accent_row = [accent[0], accent[1], accent[2], 46];
    let on_accent_ink = [0x10, 0x12, 0x18, 255];

    let mut steps_col = Element::column().w_full().gap(8.0);
    for (index, label) in STEPS.iter().enumerate() {
        let active = app.step.index() == Some(index);
        let done = app.step.index().is_some_and(|step| index < step);
        let badge = Element::row()
            .size(20.0, 20.0)
            .radius(10.0)
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .bg(if active || done {
                accent
            } else {
                [255, 255, 255, 14]
            })
            .maybe_child(done.then(|| {
                Element::label(
                    SceneLabel::new(
                        "✓",
                        TextStyle::new(11.0, 14.0, "Inter").weight(WEIGHT_TITLE),
                    )
                    .color(on_accent_ink)
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
                )
            }));
        steps_col = steps_col.child(
            Element::row()
                .w_full()
                .h(38.0)
                .px(14.0)
                .gap(12.0)
                .radius(10.0)
                .align_items(LayoutAlignItems::CENTER)
                .bg(if active { accent_soft } else { [0, 0, 0, 0] })
                .child(badge)
                .child(
                    Element::text(
                        *label,
                        TextStyle::new(13.0, 20.0, "Inter").weight(if active {
                            WEIGHT_LABEL
                        } else {
                            WEIGHT_BODY
                        }),
                    )
                    .text_color(if active { text } else { secondary })
                    .single_line(),
                ),
        );
    }

    let recovery_btn = (app.step != Step::Installing && app.reset.is_none()).then(|| {
        planning::recovery_entry(
            app.step == Step::Recovery,
            &theme,
            accent,
            &mut action_names,
        )
    });

    let rail = Element::column()
        .w(260.0)
        .h_full()
        .flex_shrink(0.0)
        .bg(card)
        .padding(36.0, 20.0, 28.0, 20.0)
        .child(
            Element::column()
                .px(12.0)
                .gap(2.0)
                .margin(0.0, 0.0, 42.0, 0.0)
                .child(
                    Element::text(
                        "Install Aurora",
                        TextStyle::new(20.0, 26.0, "Inter").weight(WEIGHT_TITLE),
                    )
                    .text_color(text)
                    .single_line(),
                )
                .child(
                    Element::text("This erases a disk", TextStyle::new(12.0, 17.0, "Inter"))
                        .text_color(danger)
                        .single_line(),
                ),
        )
        .child(steps_col)
        .child(Element::spacer())
        .maybe_child(recovery_btn);

    let main_content = if planning_step {
        planning::build(app, &theme, accent, &mut action_names)
    } else {
        let (title, subtitle) = match app.step {
            Step::Partition | Step::Recovery => ("", ""),
            Step::Disk => (
                "Choose where to install",
                "Every disk here will be wiped. The medium you booted from is not listed.",
            ),
            Step::Account => (
                "Create your account",
                "The session runs as this account. Use it to sign in and unlock the desktop.",
            ),
            Step::Confirm => (
                "Confirm the disk",
                "This cannot be undone. Type the disk name exactly as shown.",
            ),
            Step::Installing => ("Installing", "Do not power off. The disk is being written."),
            Step::Done if installer_state.failed => (
                "Installation failed",
                "The disk may be partially written. Check the message below.",
            ),
            Step::Done => (
                "Installation complete",
                "Remove the installation medium, then restart into Aurora.",
            ),
        };

        let to_tc = |[r, g, b, a]: [u8; 4]| TextColor::rgba(r, g, b, a);
        let body = match app.step {
            Step::Partition | Step::Recovery => Element::box_(),
            Step::Disk => {
                let mut col = Element::column().w_full().flex_1().gap(8.0);
                if app.disks.is_empty() {
                    col = col.child(
                        Element::column()
                            .w_full()
                            .p(20.0)
                            .gap(6.0)
                            .radius(12.0)
                            .bg([255, 255, 255, 8])
                            .child(
                                Element::text(
                                    "No installable disk found.",
                                    TextStyle::new(14.0, 20.0, "Inter").weight(WEIGHT_LABEL),
                                )
                                .text_color(text)
                                .single_line(),
                            )
                            .child(
                                Element::text(
                                    "Attach a disk and reopen the installer.",
                                    TextStyle::new(12.0, 17.0, "Inter"),
                                )
                                .text_color(secondary)
                                .single_line(),
                            ),
                    );
                }
                for (index, disk) in app.disks.iter().enumerate() {
                    let selected = index == app.selected;
                    let name = format!("inst.disk.{index}");
                    action_names.push((name.clone(), Action::Select(index)));
                    col = col.child(
                        Element::row()
                            .name(name)
                            .w_full()
                            .h(56.0)
                            .px(16.0)
                            .gap(16.0)
                            .radius(10.0)
                            .align_items(LayoutAlignItems::CENTER)
                            .bg(if selected {
                                accent_row
                            } else {
                                [255, 255, 255, 8]
                            })
                            .interactive()
                            .cursor(CursorHint::Pointer)
                            .child(
                                Element::column()
                                    .flex_1()
                                    .gap(3.0)
                                    .child(
                                        Element::text(
                                            disk.path.clone(),
                                            TextStyle::new(14.0, 19.0, "Inter")
                                                .weight(WEIGHT_LABEL),
                                        )
                                        .text_color(if selected { text } else { secondary })
                                        .single_line(),
                                    )
                                    .child(
                                        Element::text(
                                            disk.display_size(),
                                            TextStyle::new(11.0, 15.0, "Inter"),
                                        )
                                        .text_color(secondary)
                                        .single_line(),
                                    ),
                            )
                            .maybe_child((!disk.model.is_empty()).then(|| {
                                Element::text(
                                    disk.model.clone(),
                                    TextStyle::new(11.0, 15.0, "Inter"),
                                )
                                .text_color(secondary)
                                .single_line()
                                .flex_1()
                            })),
                    );
                }
                col
            }
            Step::Account => {
                let style = input_style(to_tc(accent), to_tc(text), to_tc(secondary));
                let mut col = Element::column().w_full().flex_1().gap(10.0);
                let fields = [
                    ("Account name", Field::Account, "Your name", &app.account),
                    (
                        "Password",
                        Field::Password,
                        "At least 8 characters",
                        &app.password,
                    ),
                    (
                        "Confirm password",
                        Field::Confirm,
                        "Type it again",
                        &app.password_confirm,
                    ),
                ];
                for (label, field, placeholder, input) in fields {
                    let name = format!("inst.field.{field:?}");
                    action_names.push((name.clone(), Action::Focus(field)));
                    field_names.push((name.clone(), field));
                    col = col.child(
                        Element::column()
                            .w_full()
                            .gap(5.0)
                            .child(
                                Element::text(
                                    label,
                                    TextStyle::new(12.0, 17.0, "Inter").weight(WEIGHT_LABEL),
                                )
                                .text_color(secondary)
                                .single_line(),
                            )
                            .child(text_input(
                                input,
                                style,
                                app.focus == field,
                                placeholder,
                                None,
                                42.0,
                                Some(name),
                            )),
                    );
                }
                col.child(
                    Element::text(
                        "Tab moves between fields. This is the account you sign in with.",
                        TextStyle::new(11.0, 16.0, "Inter"),
                    )
                    .text_color(secondary)
                    .single_line()
                    .margin(2.0, 0.0, 0.0, 0.0),
                )
            }
            Step::Confirm => {
                let mut col = Element::column().w_full().flex_1().gap(16.0);
                if let Some(disk) = app.selected_disk().cloned() {
                    let warn_card = Element::column()
                        .w_full()
                        .p(20.0)
                        .gap(6.0)
                        .radius(12.0)
                        .bg([0xF0, 0x7A, 0x7A, 26])
                        .child(
                            Element::text(
                                "Every partition on this disk will be destroyed",
                                TextStyle::new(14.0, 20.0, "Inter").weight(WEIGHT_LABEL),
                            )
                            .text_color(danger)
                            .single_line(),
                        )
                        .child(
                            Element::text(
                                format!("{}  ·  {}", disk.path, disk.display_size()),
                                TextStyle::new(13.0, 18.0, "Inter"),
                            )
                            .text_color(text)
                            .single_line(),
                        )
                        .maybe_child((!disk.model.is_empty()).then(|| {
                            Element::text(disk.model.clone(), TextStyle::new(11.0, 15.0, "Inter"))
                                .text_color(secondary)
                                .single_line()
                        }))
                        .child(
                            Element::text(
                                self::planning::layout_summary(app.layout),
                                TextStyle::new(12.0, 17.0, "Inter").weight(WEIGHT_LABEL),
                            )
                            .text_color(text)
                            .single_line(),
                        );

                    let style = input_style(to_tc(accent), to_tc(text), to_tc(secondary));
                    let typed_name = "inst.field.Typed".to_string();
                    field_names.push((typed_name.clone(), Field::Typed));
                    let enabled = app.typed.text() == disk.name;
                    let mut erase_btn = Element::row()
                        .size(128.0, 40.0)
                        .radius(10.0)
                        .align_items(LayoutAlignItems::CENTER)
                        .justify_content(LayoutJustify::CENTER)
                        .bg(if enabled {
                            [0xD6, 0x45, 0x45, 255]
                        } else {
                            [255, 255, 255, 10]
                        })
                        .cursor(if enabled {
                            CursorHint::Pointer
                        } else {
                            CursorHint::Default
                        })
                        .child(
                            Element::label(
                                SceneLabel::new(
                                    "Erase disk",
                                    TextStyle::new(13.0, 18.0, "Inter").weight(WEIGHT_TITLE),
                                )
                                .color(if enabled { text } else { secondary })
                                .align(TextAlign::Center)
                                .single_line()
                                .vertical_center(),
                            )
                            .h_full(),
                        );
                    if enabled {
                        action_names.push(("inst.erase".into(), Action::Install));
                        erase_btn = erase_btn.name("inst.erase").interactive();
                    }
                    col = col
                        .child(warn_card)
                        .child(
                            Element::text(
                                format!("Type {} to continue", disk.name),
                                TextStyle::new(13.0, 18.0, "Inter"),
                            )
                            .text_color(secondary)
                            .single_line(),
                        )
                        .child(
                            Element::row()
                                .w_full()
                                .gap(12.0)
                                .align_items(LayoutAlignItems::CENTER)
                                .child(
                                    Element::box_()
                                        .flex_1()
                                        .child(text_input(
                                            &app.typed,
                                            style,
                                            true,
                                            &disk.name,
                                            None,
                                            40.0,
                                            Some(typed_name),
                                        )),
                                )
                                .child(erase_btn),
                        );
                }
                col
            }
            Step::Installing | Step::Done => {
                let ok = !installer_state.failed;
                let status = if installer_state.message.is_empty() {
                    "Waiting for bootc"
                } else {
                    &installer_state.message
                };
                let elapsed = installer_state
                    .started
                    .map(|start| start.elapsed())
                    .unwrap_or_default();
                let reduce_motion = app
                    .appearance
                    .as_ref()
                    .is_some_and(|settings| settings.reduce_motion);
                let (offset_frac, filled_frac) = if let Some(progress) = installer_state.progress {
                    (0.0, progress.clamp(0.0, 1.0))
                } else if app.step == Step::Installing {
                    let phase = elapsed.as_secs_f32() / 1.8 % 2.0;
                    let position = if reduce_motion {
                        0.29
                    } else {
                        0.38 * (1.0 - (phase * std::f32::consts::PI).cos())
                    };
                    (position, 0.24)
                } else {
                    (0.0, 0.0)
                };
                let facts = if let Some(progress) = installer_state.progress {
                    format!("{:.0}%", progress * 100.0)
                } else if let Some(bytes) = installer_state.written_bytes() {
                    format!(
                        "{} written · {} s elapsed",
                        human_size(bytes),
                        elapsed.as_secs()
                    )
                } else if app.step == Step::Installing {
                    format!("{} s elapsed", elapsed.as_secs())
                } else {
                    String::new()
                };
                let bar = Element::row()
                    .w_full()
                    .h(8.0)
                    .radius(4.0)
                    .bg(progress_track)
                    .clip()
                    .maybe_child((offset_frac > 0.0).then(|| {
                        Element::box_().width_fraction(offset_frac).h_full()
                    }))
                    .maybe_child((filled_frac > 0.0).then(|| {
                        Element::box_()
                            .width_fraction(filled_frac)
                            .h_full()
                            .radius(4.0)
                            .bg(if ok { accent } else { danger })
                    }));

                Element::column().w_full().flex_1().child(
                    Element::column()
                        .w_full()
                        .p(20.0)
                        .gap(16.0)
                        .radius(12.0)
                        .bg(progress_panel)
                        .child(
                            Element::text(
                                status,
                                TextStyle::new(13.0, 18.0, "Inter").weight(WEIGHT_LABEL),
                            )
                            .text_color(if ok { text } else { danger })
                            .single_line(),
                        )
                        .child(bar)
                        .child(
                            Element::text(facts, TextStyle::new(12.0, 17.0, "Inter"))
                                .text_color(secondary)
                                .single_line(),
                        ),
                )
            }
        };

        let back_btn = matches!(app.step, Step::Account | Step::Confirm).then(|| {
            action_names.push(("inst.back".into(), Action::Back));
            Element::row()
                .name("inst.back")
                .size(96.0, 40.0)
                .radius(10.0)
                .bg([255, 255, 255, 12])
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .interactive()
                .cursor(CursorHint::Pointer)
                .child(
                    Element::label(
                        SceneLabel::new(
                            "Back",
                            TextStyle::new(13.0, 18.0, "Inter").weight(WEIGHT_LABEL),
                        )
                        .color(text)
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                    )
                    .h_full(),
                )
        });

        let right_btn = if matches!(app.step, Step::Disk | Step::Account) {
            let enabled = match app.step {
                Step::Disk => !app.disks.is_empty(),
                Step::Account => app.account_ready(),
                _ => false,
            };
            let mut btn = Element::row()
                .size(132.0, 40.0)
                .radius(10.0)
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .bg(if enabled { accent } else { [255, 255, 255, 10] })
                .cursor(if enabled {
                    CursorHint::Pointer
                } else {
                    CursorHint::Default
                })
                .child(
                    Element::label(
                        SceneLabel::new(
                            "Continue",
                            TextStyle::new(13.0, 18.0, "Inter").weight(WEIGHT_TITLE),
                        )
                        .color(if enabled { on_accent_ink } else { secondary })
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                    )
                    .h_full(),
                );
            if enabled {
                action_names.push(("inst.next".into(), Action::Next));
                btn = btn.name("inst.next").interactive();
            }
            Some(btn)
        } else if app.step == Step::Done && !installer_state.failed {
            action_names.push(("inst.reboot".into(), Action::Reboot));
            Some(
                Element::row()
                    .name("inst.reboot")
                    .size(132.0, 40.0)
                    .radius(10.0)
                    .bg(accent)
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(LayoutJustify::CENTER)
                    .interactive()
                    .cursor(CursorHint::Pointer)
                    .child(
                        Element::label(
                            SceneLabel::new(
                                "Restart",
                                TextStyle::new(13.0, 18.0, "Inter").weight(WEIGHT_TITLE),
                            )
                            .color(on_accent_ink)
                            .align(TextAlign::Center)
                            .single_line()
                            .vertical_center(),
                        )
                        .h_full(),
                    ),
            )
        } else {
            None
        };

        Element::column()
            .w_full()
            .h_full()
            .child(
                Element::text(
                    title,
                    TextStyle::new(25.0, 33.0, "Inter").weight(WEIGHT_TITLE),
                )
                .h(33.0)
                .text_color(text)
                .single_line(),
            )
            .child(
                Element::text(subtitle, TextStyle::new(13.0, 18.0, "Inter"))
                    .h(18.0)
                    .margin(5.0, 0.0, 24.0, 0.0)
                    .text_color(secondary)
                    .single_line(),
            )
            .child(body)
            .maybe_child((!app.status.is_empty()).then(|| {
                Element::text(app.status.clone(), TextStyle::new(12.0, 16.0, "Inter"))
                    .text_color(danger)
                    .single_line()
                    .margin(8.0, 0.0, 4.0, 0.0)
            }))
            .child(
                Element::row()
                    .w_full()
                    .h(40.0)
                    .margin(12.0, 0.0, 0.0, 0.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .maybe_child(back_btn)
                    .child(Element::spacer())
                    .maybe_child(right_btn),
            )
    };

    let root = Element::row()
        .size(width as f32, height as f32)
        .bg(background)
        .child(rail)
        .child(Element::box_().w(1.0).h_full().bg([255, 255, 255, 16]))
        .child(
            Element::column()
                .flex_1()
                .h_full()
                .padding(44.0, 40.0, 28.0, 40.0)
                .child(main_content),
        );

    let out = layout_at_scale(
        root,
        width,
        height,
        Some(&app.text),
        &mut IdGen::new(1),
        output_scale,
    );
    for (name, action) in action_names {
        if let Some(r) = out.rect(&name) {
            app.regions.push((
                Region::new(r.left, r.top, r.width(), r.height()),
                action,
            ));
        }
    }
    for (name, field) in field_names {
        if let Some(r) = out.rect(&name) {
            app.fields.push((
                Region::new(r.left, r.top, r.width(), r.height()),
                field,
            ));
        }
    }
    out.root
}

impl AuroraApp for App {
    fn build(&mut self, ctx: &mut AppContext<'_>) -> SceneNode {
        self.width = ctx.width().max(1) as u32;
        self.height = ctx.height().max(1) as u32;
        draw(self, ctx.scale_factor())
    }

    fn on_tick(&mut self, ctx: &mut AppContext<'_>) {
        let installing = {
            let state = self.state.lock().unwrap();
            state.running || state.done
        };
        let edits = self.active_input_ref().is_some();
        let elapsed = self.frame_clock.elapsed().as_millis() as u64;
        self.frame_clock = Instant::now();
        if let Some(input) = self.active_input() {
            input.tick(elapsed);
        }
        let blink_due = edits && elapsed >= 120;
        let scan_finished = self.recovery.poll();
        let recovery_finished =
            (self.recovery_page.update() || scan_finished) && self.step == Step::Recovery;
        if (installing && self.step == Step::Installing) || blink_due || recovery_finished {
            if self.step == Step::Installing && self.state.lock().unwrap().done {
                self.step = Step::Done;
            }
            ctx.request_redraw();
        }
    }

    fn on_close_requested(&mut self, _ctx: &mut AppContext<'_>) -> bool {
        // Kiosk: there is no desktop behind the installer, so honouring a
        // close request would leave the user on a black screen with no way
        // back. The only exit is the Reboot button on the final page.
        eprintln!("ignoring close request: the installer is a kiosk");
        false
    }

    fn on_pointer(&mut self, ctx: &mut AppContext<'_>, event: PointerInput) {
        const BTN_LEFT: u32 = 0x110;
        let (x, y) = (event.x, event.y);
        match event.kind {
            AppPointerKind::Press { button, .. } if button == BTN_LEFT => {
                if let Some((region, field)) = self
                    .fields
                    .iter()
                    .find(|(region, _)| region.contains(x, y))
                    .copied()
                {
                    self.focus = field;
                    let shift = event.modifiers.shift;
                    let style = input_style(
                        TextColor::rgb(0x40, 0x6E, 0xFF),
                        TextColor::rgb(0xF2, 0xF4, 0xFA),
                        TextColor::rgb(0x9A, 0xA1, 0xB2),
                    );
                    let field_input = match field {
                        Field::Account => &self.account,
                        Field::Password => &self.password,
                        Field::Confirm => &self.password_confirm,
                        Field::Typed => &self.typed,
                    };
                    let index = char_index_at(&mut self.text, field_input, &style, region, x);
                    if let Some(input) = self.active_input() {
                        input.pointer_press(index, shift);
                    }
                    self.drag = Some(field);
                    self.status.clear();
                } else {
                    let action = self
                        .regions
                        .iter()
                        .find(|(region, _)| region.contains(x, y))
                        .map(|(_, action)| *action);
                    if let Some(action) = action {
                        self.activate(action);
                    }
                }
                ctx.request_redraw();
            }
            AppPointerKind::Motion { .. } => {
                let Some(field) = self.drag else {
                    return;
                };
                let Some((region, _)) = self
                    .fields
                    .iter()
                    .find(|(_, candidate)| *candidate == field)
                    .copied()
                else {
                    return;
                };
                let style = input_style(
                    TextColor::rgb(0x40, 0x6E, 0xFF),
                    TextColor::rgb(0xF2, 0xF4, 0xFA),
                    TextColor::rgb(0x9A, 0xA1, 0xB2),
                );
                let field_input = match field {
                    Field::Account => &self.account,
                    Field::Password => &self.password,
                    Field::Confirm => &self.password_confirm,
                    Field::Typed => &self.typed,
                };
                let index = char_index_at(&mut self.text, field_input, &style, region, x);
                if let Some(input) = self.active_input() {
                    input.pointer_drag(index);
                }
                ctx.request_redraw();
            }
            AppPointerKind::Release { button, .. } if button == BTN_LEFT => {
                self.drag = None;
            }
            _ => {}
        }
    }

    fn on_key(&mut self, ctx: &mut AppContext<'_>, event: KeyInput) {
        if !event.pressed {
            return;
        }
        let raw = u32::from(event.keysym);
        let is_tab = raw == 0xff09 || raw == 0xfe20;
        let backwards = event.modifiers.shift || raw == 0xfe20;
        if is_tab && self.step == Step::Account {
            self.activate(Action::Focus(self.focus.next(backwards)));
        } else if !self.edit_input(event.keysym, event.modifiers.ctrl, event.modifiers.shift)
            && let Some(character) = event.utf8.as_deref().and_then(|text| text.chars().next())
            && !character.is_control()
        {
            self.activate(Action::Type(character));
        }
        match event.keysym {
            Keysym::F8 => self.activate(Action::OpenRecovery),
            Keysym::Up | Keysym::Left if self.step == Step::Partition => {
                self.activate(Action::Layout(PartitionLayout::Full));
            }
            Keysym::Down | Keysym::Right if self.step == Step::Partition => {
                self.activate(Action::Layout(PartitionLayout::Reserved));
            }
            Keysym::Left | Keysym::Up if self.step == Step::Recovery => {
                self.activate(Action::ShiftRecovery(false));
            }
            Keysym::Right | Keysym::Down if self.step == Step::Recovery => {
                self.activate(Action::ShiftRecovery(true));
            }
            Keysym::Return | Keysym::KP_Enter => {
                self.activate(match self.step {
                    Step::Confirm => Action::Install,
                    Step::Recovery => Action::ScanRecovery,
                    _ => Action::Next,
                });
            }
            Keysym::Escape => self.activate(Action::Back),
            _ => {}
        }
        ctx.request_redraw();
    }

    fn cursor_hint_at(&self, _hit: Option<&HitInfo>, x: f64, y: f64) -> CursorHint {
        if self.fields.iter().any(|(region, _)| region.contains(x, y)) {
            CursorHint::Text
        } else if self.regions.iter().any(|(region, _)| region.contains(x, y)) {
            CursorHint::Pointer
        } else {
            CursorHint::Default
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dry_run_uses_the_install_script() {
        let argv = install_argv("/dev/sdb");
        assert!(argv[0].ends_with("aurora-install"), "{}", argv[0]);
        assert_eq!(&argv[1..], ["--target", "/dev/sdb", "--dry-run"]);
    }

    #[test]
    fn the_install_command_passes_the_password_by_file() {
        let disk = Disk {
            name: "sdb".into(),
            path: "/dev/sdb".into(),
            size: 512,
            model: String::new(),
            removable: false,
            sequence: Some(5),
        };
        let argv =
            install_command(&disk, "alice", Path::new("/run/pw"), PartitionLayout::Full).unwrap();
        assert!(argv[0].ends_with("aurora-install"), "{}", argv[0]);
        assert_eq!(
            &argv[1..],
            [
                "--target",
                "/dev/sdb",
                "--disk-sequence",
                "5",
                "--account",
                "alice",
                "--password-file",
                "/run/pw"
            ]
        );
        assert!(!argv.iter().any(|argument| argument.contains("secret")));
    }

    #[test]
    fn account_rules_are_shared_with_the_installer_script() {
        assert!(valid_account_name("alice"));
        assert!(valid_account_name("jan_doe-1"));
        assert!(!valid_account_name("Alice"));
        assert!(!valid_account_name("1alice"));
        assert!(!valid_account_name("root"));
        assert!(!valid_account_name("systemd-resolve"));
        assert!(!valid_account_name(""));
        assert!(!valid_account_name("a".repeat(33).as_str()));

        assert!(valid_password("correct horse"));
        assert!(!valid_password("short"));
        assert!(!valid_password("has:colon"));
        assert!(!valid_password("has\nnewline"));

        assert!(account_ready("alice", "correct horse", "correct horse"));
        assert!(!account_ready("alice", "correct horse", "wrong horse"));
        assert!(account_error("alice", "short", "short").is_some());
        assert!(account_error("alice", "correct horse", "correct horse").is_none());
    }

    #[test]
    fn focus_cycles_through_the_account_fields() {
        assert_eq!(Field::Account.next(false), Field::Password);
        assert_eq!(Field::Password.next(false), Field::Confirm);
        assert_eq!(Field::Confirm.next(false), Field::Account);
        assert_eq!(Field::Account.next(true), Field::Confirm);
        assert_eq!(Field::Confirm.next(true), Field::Password);
    }

    #[test]
    fn progress_is_read_from_bootc_output() {
        assert_eq!(parse_progress("Writing 42%"), Some(0.42));
        assert_eq!(parse_progress("Writing layer 7 of 107: 42%"), Some(0.42));
        assert_eq!(
            parse_progress("layers already present: 0; layers needed: 107 (3.7 GB)"),
            None
        );
        assert_eq!(parse_progress("done"), None);
        assert_eq!(parse_progress("500%"), None);
    }

    #[test]
    fn sizes_use_decimal_units() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1000), "1.0 kB");
        assert_eq!(human_size(500_000_000_000), "500 GB");
        assert_eq!(human_size(1_000_000_000_000), "1.0 TB");
    }

    #[test]
    fn a_typed_name_must_match_exactly() {
        let disk = Disk {
            name: "sdb".to_string(),
            path: "/dev/sdb".to_string(),
            size: 100,
            model: String::new(),
            removable: false,
            sequence: Some(5),
        };
        assert!(confirmation_matches(Some(&disk), "sdb"));
        assert!(!confirmation_matches(Some(&disk), "sdbx"));
        assert!(!confirmation_matches(Some(&disk), "SDB"));
        assert!(!confirmation_matches(Some(&disk), ""));
        assert!(!confirmation_matches(None, "sdb"));
    }

    #[test]
    fn the_disk_field_accepts_only_a_device_name() {
        // The confirmation field is the shared widget with an alphanumeric
        // filter, so a name like `nvme0n1` is typeable and nothing else is.
        let mut field = TextInput::new()
            .with_filter(CharFilter::Alphanumeric)
            .with_max_chars(64);
        for character in "nvme0n1".chars() {
            assert!(field.insert(character));
        }
        assert!(!field.insert(' '));
        assert!(!field.insert('/'));
        assert_eq!(field.text(), "nvme0n1");
    }
}
