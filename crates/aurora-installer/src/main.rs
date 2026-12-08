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
//!   resolved from `/` in `/proc/mounts` and omitted from the list.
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
//! `AURORA_PROC_MOUNTS` point the enumeration at a fixture tree.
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
    Canvas, CharFilter, InputRect, InputStyle, MemoryClipboard, Movement, TextColor, TextInput,
    TextRenderer, TextWeight, draw_text_input,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::EventLoop,
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, QueueHandle,
            globals::registry_queue_init,
            protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};

/// One whole-disk candidate. Partitions, loop devices, optical drives and the
/// live system's own disk never appear here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    /// Kernel name, e.g. `nvme0n1`.
    pub name: String,
    /// Device node, e.g. `/dev/nvme0n1`.
    pub path: String,
    /// Capacity in bytes.
    pub size: u64,
    pub model: String,
    pub removable: bool,
}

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

fn sysfs_root() -> PathBuf {
    env::var_os("AURORA_SYSFS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/sys"))
}

fn mounts_path() -> PathBuf {
    env::var_os("AURORA_PROC_MOUNTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/proc/mounts"))
}

/// Kernel names that are never install targets. `sr` is an optical drive,
/// `loop`/`ram`/`zram` are virtual, `dm-` is a mapper device (its backing disk
/// is the real target) and `md` is a RAID array whose members are the disks.
fn ignored_block_name(name: &str) -> bool {
    ["loop", "ram", "zram", "dm-", "sr", "md", "fd"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// Strip a partition suffix from a device name.
///
/// `nvme0n1p2` -> `nvme0n1`, `mmcblk0p1` -> `mmcblk0`, `sda1` -> `sda`.
/// Names ending in a digit only take a partition number when a `p` separates
/// it, which is exactly the kernel's convention for `nvme`/`mmcblk`.
fn base_disk_name(name: &str) -> &str {
    // Kernel naming rules, in order of specificity:
    //   nvme0n1p2, mmcblk0p1, loop0p1  -> a `p` separates the partition, and
    //                                    the part after it is all digits;
    //   sda1, vda2, hdb3               -> letter(s) followed by a number, no `p`.
    // A name with no partition suffix is returned unchanged: `nvme0n1` and
    // `mmcblk0` legitimately end in a digit.
    if let Some(index) = name.rfind('p')
        && index + 1 < name.len()
        && !name[index + 1..].is_empty()
        && name[index + 1..].chars().all(|c| c.is_ascii_digit())
        && name[..index]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_digit())
    {
        return &name[..index];
    }
    // `sda1`: strip trailing digits only when what remains ends in a letter.
    let trimmed = name.trim_end_matches(|c: char| c.is_ascii_digit());
    if trimmed.len() < name.len()
        && !trimmed.is_empty()
        && trimmed.chars().all(|c| c.is_ascii_alphabetic())
    {
        return trimmed;
    }
    name
}

/// The device backing `/`, from `/proc/mounts`.
fn root_device(mounts: &Path) -> Option<String> {
    let text = fs::read_to_string(mounts).ok()?;
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let device = fields.next()?;
        let mount = fields.next()?;
        if mount == "/" && device.starts_with("/dev/") {
            return Some(device.to_string());
        }
    }
    None
}

/// Every installable disk under a sysfs root.
///
/// `system` is the base name of the disk hosting `/`, if one could be
/// resolved; it is excluded from the result because wiping it would remove the
/// running system.
pub fn disks(sysfs: &Path, mounts: &Path) -> Result<Vec<Disk>> {
    let block = sysfs.join("block");
    let entries = fs::read_dir(&block)
        .with_context(|| format!("reading {}", block.display()))?
        .filter_map(|entry| entry.ok());
    let system = root_device(mounts).map(|device| {
        let name = device.rsplit('/').next().unwrap_or(&device).to_string();
        base_disk_name(&name).to_string()
    });
    let mut disks = Vec::new();
    for entry in entries {
        let name = entry.file_name().to_string_lossy().to_string();
        if ignored_block_name(&name) {
            continue;
        }
        let path = entry.path();
        // `size` is in 512-byte sectors for every block device.
        let size = fs::read_to_string(path.join("size"))
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .map(|sectors| sectors * 512)
            .unwrap_or(0);
        if size == 0 {
            continue;
        }
        if system.as_deref() == Some(name.as_str()) {
            continue;
        }
        let removable = fs::read_to_string(path.join("removable"))
            .map(|value| value.trim() == "1")
            .unwrap_or(false);
        let model = fs::read_to_string(path.join("device/model"))
            .map(|value| value.trim().to_string())
            .unwrap_or_default();
        disks.push(Disk {
            path: format!("/dev/{name}"),
            name,
            size,
            model,
            removable,
        });
    }
    // Removable media sorts last: a USB stick is a valid target but rarely the
    // intended one, so the internal disk should be the default.
    disks.sort_by(|a, b| {
        a.removable
            .cmp(&b.removable)
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(disks)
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
fn install_command(device: &str, account: &str, password_file: &Path) -> Vec<String> {
    vec![
        install_script(),
        "--target".to_string(),
        device.to_string(),
        "--account".to_string(),
        account.to_string(),
        "--password-file".to_string(),
        password_file.to_string_lossy().into_owned(),
    ]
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
    if arguments.iter().any(|a| a == "--list-disks") {
        let disks = disks(&sysfs_root(), &mounts_path())?;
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
            "aurora-installer [--list-disks | --dry-run <device>]\n\
             Without arguments, runs the installer on the current Wayland session."
        );
        return Ok(());
    }
    run_installer()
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
    device: String,
    account: String,
    password: zeroize::Zeroizing<String>,
    state: Arc<Mutex<InstallState>>,
) {
    std::thread::spawn(move || {
        let password_file = match write_password_file(&password) {
            Ok(path) => path,
            Err(err) => {
                *state.lock().unwrap() =
                    InstallState::failed(format!("writing the password file: {err}"));
                return;
            }
        };
        let argv = install_command(&device, &account, &password_file);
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
    Account,
    Confirm,
    Installing,
    Done,
}

impl Step {
    fn index(self) -> usize {
        match self {
            Self::Disk => 0,
            Self::Account => 1,
            Self::Confirm => 2,
            Self::Installing => 3,
            Self::Done => 4,
        }
    }

    fn from_index(index: usize) -> Self {
        match index {
            0 => Self::Disk,
            1 => Self::Account,
            2 => Self::Confirm,
            3 => Self::Installing,
            _ => Self::Done,
        }
    }
}

const STEPS: [&str; 5] = ["Destination", "Account", "Confirm", "Install", "Finished"];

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

fn run_installer() -> Result<()> {
    let mut disks = disks(&sysfs_root(), &mounts_path()).unwrap_or_default();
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
                })
            })
            .collect();
    }
    let start_step = env::var("AURORA_INSTALLER_STEP")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .map(Step::from_index)
        .unwrap_or(Step::Disk);

    let conn = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();

    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(conn.clone(), event_queue).insert(loop_handle)?;

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let xdg_shell = XdgShell::bind(&globals, &qh).context("xdg-shell")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;

    let surface = compositor.create_surface(&qh);
    // The installer is the only window on the live medium: fullscreen kiosk
    // with no decorations and no close affordance (N3).
    let window = xdg_shell.create_window(surface, WindowDecorations::None, &qh);
    window.set_title("Install Aurora");
    window.set_app_id("org.aurora.Installer");
    window.set_min_size(Some((880, 580)));
    window.set_fullscreen(None);
    window.commit();

    let pool = SlotPool::new(1000 * 720 * 4, &shm).context("creating shm pool")?;
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);

    let mut app = App {
        registry_state: RegistryState::new(&globals),
        compositor_state: compositor,
        output_state,
        seat_state,
        shm,
        window,
        pool,
        width: 920,
        height: 640,
        configured: false,
        exit: false,
        text: TextRenderer::new(),
        disks,
        selected: 0,
        step: start_step,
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
        pointer: None,
        keyboard: None,
        modifiers: Modifiers::default(),
        status: String::new(),
    };

    while !app.exit {
        event_loop.dispatch(Duration::from_millis(50), &mut app)?;
        let installing = {
            let state = app.state.lock().unwrap();
            state.running || state.done
        };
        // Keep the caret blinking while an editable field is on screen. The
        // redraw is cheap (the field and the labels only) but this also keeps
        // a running install's progress bar moving.
        let edits = app.active_input_ref().is_some();
        let elapsed = app.frame_clock.elapsed().as_millis() as u64;
        app.frame_clock = Instant::now();
        if let Some(input) = app.active_input() {
            input.tick(elapsed);
        }
        let blink_due = edits && elapsed >= 120;
        if (installing && app.step == Step::Installing) || blink_due {
            let done = installing && app.state.lock().unwrap().done;
            if done {
                app.step = Step::Done;
            }
            if let Err(err) = draw(&mut app) {
                eprintln!("installer redraw failed: {err:?}");
            }
        }
    }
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Select(usize),
    Next,
    Back,
    Type(char),
    Focus(Field),
    Install,
    Reboot,
}

#[derive(Clone, Copy)]
struct Region {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Region {
    fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x: x as f64,
            y: y as f64,
            width: width as f64,
            height: height as f64,
        }
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }
}

struct App {
    registry_state: RegistryState,
    /// Kept alive for the surface.
    #[allow(dead_code)]
    compositor_state: CompositorState,
    output_state: OutputState,
    seat_state: SeatState,
    shm: Shm,
    window: Window,
    pool: SlotPool,
    width: u32,
    height: u32,
    configured: bool,
    exit: bool,
    text: TextRenderer,
    disks: Vec<Disk>,
    selected: usize,
    step: Step,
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
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    modifiers: Modifiers,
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
                self.step = match self.step {
                    Step::Account => Step::Disk,
                    Step::Confirm => Step::Account,
                    _ => self.step,
                };
                self.typed.clear();
                self.status.clear();
            }
            Action::Next => match self.step {
                Step::Disk if self.selected_disk().is_some() => {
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
                let device = self
                    .selected_disk()
                    .map(|disk| disk.path.clone())
                    .unwrap_or_default();
                let account = self.account.text().to_string();
                self.status.clear();
                {
                    let mut state = self.state.lock().unwrap();
                    *state = InstallState {
                        running: true,
                        message: "Starting the installation".to_string(),
                        started: Some(Instant::now()),
                        activity: disk_activity(&device),
                        ..InstallState::default()
                    };
                }
                self.step = Step::Installing;
                // The widget keeps the value for the dialog's lifetime, so the
                // thread gets its own copy; clearing below drops the UI's.
                let password = zeroize::Zeroizing::new(self.password.text().to_string());
                start_install(device, account, password, Arc::clone(&self.state));
                // Do not keep the plaintext around for the rest of the UI's
                // lifetime. `TextInput` is masked, so its drop also wipes the
                // buffer.
                self.password.clear();
                self.password_confirm.clear();
            }
            Action::Reboot => {
                let _ = Command::new("reboot").spawn();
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

fn draw(app: &mut App) -> Result<()> {
    let width = app.width.max(1) as i32;
    let height = app.height.max(1) as i32;
    app.regions.clear();
    app.fields.clear();

    let installer_state = app.state.lock().unwrap().clone();
    let mut accent = TextColor::rgb(0x40, 0x6E, 0xFF);
    let (mut background, mut card, mut text, mut secondary, mut danger) = (
        TextColor::rgb(0x0D, 0x0F, 0x14),
        TextColor::rgb(0x18, 0x1B, 0x23),
        TextColor::rgb(0xF2, 0xF4, 0xFA),
        TextColor::rgb(0x9A, 0xA1, 0xB2),
        TextColor::rgb(0xF0, 0x7A, 0x7A),
    );
    let mut progress_panel = TextColor::rgb(0x17, 0x1A, 0x1F);
    let mut progress_track = TextColor::rgb(0x24, 0x27, 0x2C);
    if let Some(settings) = &app.appearance {
        let theme = Theme::from(settings);
        let color = |[r, g, b, a]: [u8; 4]| TextColor::rgba(r, g, b, a);
        accent = color(theme.accent);
        if !theme.dark {
            background = color(theme.ink);
            card = color(theme.sidebar);
            text = color(theme.text);
            secondary = color(theme.text_2);
            danger = color(theme.danger);
            progress_panel = color(theme.surface);
            progress_track = color(theme.card());
        }
    }

    let mut canvas = Canvas::new_transparent(width, height);
    canvas.fill_rect(0, 0, width, height, background);

    let rail = 260;
    canvas.fill_rect(0, 0, rail, height, card);
    canvas.fill_rect(rail, 0, 1, height, TextColor::rgba(255, 255, 255, 16));
    app.text.draw(
        &mut canvas,
        "Install Aurora",
        32,
        36,
        210.0,
        20.0,
        26.0,
        "Inter",
        TextWeight::BOLD,
        text,
    );
    app.text.draw(
        &mut canvas,
        "This erases a disk",
        32,
        64,
        210.0,
        12.0,
        17.0,
        "Inter",
        TextWeight::NORMAL,
        danger,
    );
    for (index, label) in STEPS.iter().enumerate() {
        let y = 124 + index as i32 * 46;
        let active = index == app.step.index();
        let done = index < app.step.index();
        if active {
            canvas.fill_rounded_rect(
                20.0,
                y as f32,
                216.0,
                38.0,
                10.0,
                TextColor::rgba(accent.r(), accent.g(), accent.b(), 40),
            );
        }
        canvas.fill_rounded_rect(
            34.0,
            (y + 9) as f32,
            20.0,
            20.0,
            10.0,
            if active || done {
                accent
            } else {
                TextColor::rgba(255, 255, 255, 14)
            },
        );
        if done {
            for (from, to) in [
                ((41.0, y as f32 + 19.0), (43.5, y as f32 + 22.0)),
                ((43.5, y as f32 + 22.0), (48.0, y as f32 + 15.5)),
            ] {
                let steps = 6;
                for step in 0..=steps {
                    let t = step as f32 / steps as f32;
                    let x = from.0 + (to.0 - from.0) * t;
                    let py = from.1 + (to.1 - from.1) * t;
                    canvas.fill_rect(x as i32, py as i32, 2, 2, TextColor::rgb(0x10, 0x12, 0x18));
                }
            }
        }
        app.text.draw(
            &mut canvas,
            label,
            66,
            y + 9,
            160.0,
            13.0,
            20.0,
            "Inter",
            if active {
                TextWeight::MEDIUM
            } else {
                TextWeight::NORMAL
            },
            if active { text } else { secondary },
        );
    }

    let content_x = rail + 40;
    let content_w = width - content_x - 40;
    let (title, subtitle) = match app.step {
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
    app.text.draw(
        &mut canvas,
        title,
        content_x,
        44,
        content_w as f32,
        25.0,
        33.0,
        "Inter",
        TextWeight::BOLD,
        text,
    );
    app.text.draw(
        &mut canvas,
        subtitle,
        content_x,
        82,
        content_w as f32,
        13.0,
        18.0,
        "Inter",
        TextWeight::NORMAL,
        secondary,
    );

    let mut y = 124;
    match app.step {
        Step::Disk => {
            if app.disks.is_empty() {
                canvas.fill_rounded_rect(
                    content_x as f32,
                    y as f32,
                    content_w as f32,
                    96.0,
                    12.0,
                    TextColor::rgba(255, 255, 255, 8),
                );
                app.text.draw(
                    &mut canvas,
                    "No installable disk found.",
                    content_x + 20,
                    y + 20,
                    (content_w - 40) as f32,
                    14.0,
                    20.0,
                    "Inter",
                    TextWeight::MEDIUM,
                    text,
                );
                app.text.draw(
                    &mut canvas,
                    "Attach a disk and reopen the installer.",
                    content_x + 20,
                    y + 46,
                    (content_w - 40) as f32,
                    12.0,
                    17.0,
                    "Inter",
                    TextWeight::NORMAL,
                    secondary,
                );
            }
            for (index, disk) in app.disks.iter().enumerate() {
                let selected = index == app.selected;
                let row = 56;
                canvas.fill_rounded_rect(
                    content_x as f32,
                    y as f32,
                    content_w as f32,
                    row as f32,
                    10.0,
                    if selected {
                        TextColor::rgba(accent.r(), accent.g(), accent.b(), 46)
                    } else {
                        TextColor::rgba(255, 255, 255, 8)
                    },
                );
                app.text.draw(
                    &mut canvas,
                    &disk.path,
                    content_x + 16,
                    y + 8,
                    (content_w / 2) as f32,
                    14.0,
                    19.0,
                    "Inter",
                    TextWeight::MEDIUM,
                    if selected { text } else { secondary },
                );
                app.text.draw(
                    &mut canvas,
                    &disk.display_size(),
                    content_x + 16,
                    y + 30,
                    (content_w / 2) as f32,
                    11.0,
                    15.0,
                    "Inter",
                    TextWeight::NORMAL,
                    secondary,
                );
                if !disk.model.is_empty() {
                    app.text.draw(
                        &mut canvas,
                        &disk.model,
                        content_x + content_w / 2 + 16,
                        y + 18,
                        (content_w / 2 - 32) as f32,
                        11.0,
                        15.0,
                        "Inter",
                        TextWeight::NORMAL,
                        secondary,
                    );
                }
                app.regions.push((
                    Region::new(content_x, y, content_w, row),
                    Action::Select(index),
                ));
                y += row + 8;
            }
        }
        Step::Account => {
            let fields = [
                ("Account name", Field::Account, "Your name"),
                ("Password", Field::Password, "At least 8 characters"),
                ("Confirm password", Field::Confirm, "Type it again"),
            ];
            for (label, field, placeholder) in fields {
                app.text.draw(
                    &mut canvas,
                    label,
                    content_x,
                    y,
                    content_w as f32,
                    12.0,
                    17.0,
                    "Inter",
                    TextWeight::MEDIUM,
                    secondary,
                );
                y += 22;
                let focused = app.focus == field;
                let style = input_style(accent, text, secondary);
                let input = match field {
                    Field::Account => &mut app.account,
                    Field::Password => &mut app.password,
                    Field::Confirm => &mut app.password_confirm,
                    Field::Typed => &mut app.typed,
                };
                draw_text_input(
                    &mut canvas,
                    &mut app.text,
                    input,
                    InputRect::new(content_x, y, content_w, 42),
                    &style,
                    focused,
                    placeholder,
                );
                app.regions.push((
                    Region::new(content_x, y, content_w, 42),
                    Action::Focus(field),
                ));
                app.fields
                    .push((Region::new(content_x, y, content_w, 42), field));
                y += 52;
            }
            app.text.draw(
                &mut canvas,
                "Tab moves between fields. This is the account you sign in with.",
                content_x,
                y + 2,
                content_w as f32,
                11.0,
                16.0,
                "Inter",
                TextWeight::NORMAL,
                secondary,
            );
        }
        Step::Confirm => {
            // Clone first: drawing needs `app.text` mutably while the disk is
            // read, and `Disk` is a handful of strings.
            if let Some(disk) = app.selected_disk().cloned() {
                canvas.fill_rounded_rect(
                    content_x as f32,
                    y as f32,
                    content_w as f32,
                    104.0,
                    12.0,
                    TextColor::rgba(0xF0, 0x7A, 0x7A, 26),
                );
                app.text.draw(
                    &mut canvas,
                    "Every partition on this disk will be destroyed",
                    content_x + 20,
                    y + 16,
                    (content_w - 40) as f32,
                    14.0,
                    20.0,
                    "Inter",
                    TextWeight::MEDIUM,
                    danger,
                );
                app.text.draw(
                    &mut canvas,
                    &format!("{}  ·  {}", disk.path, disk.display_size()),
                    content_x + 20,
                    y + 42,
                    (content_w - 40) as f32,
                    13.0,
                    18.0,
                    "Inter",
                    TextWeight::NORMAL,
                    text,
                );
                if !disk.model.is_empty() {
                    app.text.draw(
                        &mut canvas,
                        &disk.model,
                        content_x + 20,
                        y + 64,
                        (content_w - 40) as f32,
                        11.0,
                        15.0,
                        "Inter",
                        TextWeight::NORMAL,
                        secondary,
                    );
                }
                y += 124;
                app.text.draw(
                    &mut canvas,
                    &format!("Type {} to continue", disk.name),
                    content_x,
                    y,
                    content_w as f32,
                    13.0,
                    18.0,
                    "Inter",
                    TextWeight::NORMAL,
                    secondary,
                );
                y += 26;
                let style = input_style(accent, text, secondary);
                draw_text_input(
                    &mut canvas,
                    &mut app.text,
                    &mut app.typed,
                    InputRect::new(content_x, y, content_w - 140, 40),
                    &style,
                    true,
                    &disk.name,
                );
                app.fields
                    .push((Region::new(content_x, y, content_w - 140, 40), Field::Typed));
                let erase_x = content_x + content_w - 128;
                let enabled = app.typed.text() == disk.name;
                canvas.fill_rounded_rect(
                    erase_x as f32,
                    y as f32,
                    128.0,
                    40.0,
                    10.0,
                    if enabled {
                        TextColor::rgb(0xD6, 0x45, 0x45)
                    } else {
                        TextColor::rgba(0xFF, 0xFF, 0xFF, 10)
                    },
                );
                app.text.draw(
                    &mut canvas,
                    "Erase disk",
                    erase_x + 20,
                    y + 11,
                    100.0,
                    13.0,
                    18.0,
                    "Inter",
                    TextWeight::BOLD,
                    if enabled { text } else { secondary },
                );
                if enabled {
                    app.regions
                        .push((Region::new(erase_x, y, 128, 40), Action::Install));
                }
            }
        }
        Step::Installing | Step::Done => {
            let ok = !installer_state.failed;
            canvas.fill_rounded_rect(
                content_x as f32,
                y as f32,
                content_w as f32,
                116.0,
                12.0,
                progress_panel,
            );
            let status = if installer_state.message.is_empty() {
                "Waiting for bootc"
            } else {
                &installer_state.message
            };
            app.text.draw(
                &mut canvas,
                status,
                content_x + 20,
                y + 18,
                (content_w - 40) as f32,
                13.0,
                18.0,
                "Inter",
                TextWeight::MEDIUM,
                if ok { text } else { danger },
            );
            let track_x = content_x + 20;
            let track_y = y + 52;
            let track_w = content_w - 40;
            canvas.fill_rounded_rect(
                track_x as f32,
                track_y as f32,
                track_w as f32,
                8.0,
                4.0,
                progress_track,
            );
            let elapsed = installer_state
                .started
                .map(|start| start.elapsed())
                .unwrap_or_default();
            let reduce_motion = app
                .appearance
                .as_ref()
                .is_some_and(|settings| settings.reduce_motion);
            // installer.html .install-track i uses a 24% segment and a 1.8 s travel time.
            let (offset, filled) = if let Some(progress) = installer_state.progress {
                (0.0, track_w as f32 * progress)
            } else if app.step == Step::Installing {
                let phase = elapsed.as_secs_f32() / 1.8 % 2.0;
                let position = if reduce_motion {
                    0.29
                } else {
                    0.38 * (1.0 - (phase * std::f32::consts::PI).cos())
                };
                (track_w as f32 * position, track_w as f32 * 0.24)
            } else {
                (0.0, 0.0)
            };
            if filled > 0.0 {
                canvas.fill_rounded_rect(
                    track_x as f32 + offset,
                    track_y as f32,
                    filled,
                    8.0,
                    4.0,
                    if ok { accent } else { danger },
                );
            }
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
            app.text.draw(
                &mut canvas,
                &facts,
                content_x + 20,
                y + 72,
                (content_w - 40) as f32,
                12.0,
                17.0,
                "Inter",
                TextWeight::NORMAL,
                secondary,
            );
        }
    }

    if !app.status.is_empty() {
        app.text.draw(
            &mut canvas,
            &app.status,
            content_x,
            height - 96,
            content_w as f32,
            12.0,
            16.0,
            "Inter",
            TextWeight::NORMAL,
            danger,
        );
    }

    let footer_y = height - 68;
    if matches!(app.step, Step::Account | Step::Confirm) {
        let width_back = 96;
        canvas.fill_rounded_rect(
            content_x as f32,
            footer_y as f32,
            width_back as f32,
            40.0,
            10.0,
            TextColor::rgba(255, 255, 255, 12),
        );
        app.text.draw(
            &mut canvas,
            "Back",
            content_x + 28,
            footer_y + 11,
            60.0,
            13.0,
            18.0,
            "Inter",
            TextWeight::MEDIUM,
            text,
        );
        app.regions.push((
            Region::new(content_x, footer_y, width_back, 40),
            Action::Back,
        ));
    }
    if matches!(app.step, Step::Disk | Step::Account) {
        let w = 132;
        let x = content_x + content_w - w;
        let enabled = match app.step {
            Step::Disk => !app.disks.is_empty(),
            Step::Account => app.account_ready(),
            _ => false,
        };
        canvas.fill_rounded_rect(
            x as f32,
            footer_y as f32,
            w as f32,
            40.0,
            10.0,
            if enabled {
                accent
            } else {
                TextColor::rgba(255, 255, 255, 10)
            },
        );
        app.text.draw(
            &mut canvas,
            "Continue",
            x + 22,
            footer_y + 11,
            (w - 32) as f32,
            13.0,
            18.0,
            "Inter",
            TextWeight::BOLD,
            if enabled {
                TextColor::rgb(0x10, 0x12, 0x18)
            } else {
                secondary
            },
        );
        if enabled {
            app.regions
                .push((Region::new(x, footer_y, w, 40), Action::Next));
        }
    }
    if app.step == Step::Done && !installer_state.failed {
        let w = 132;
        let x = content_x + content_w - w;
        canvas.fill_rounded_rect(x as f32, footer_y as f32, w as f32, 40.0, 10.0, accent);
        app.text.draw(
            &mut canvas,
            "Restart",
            x + 30,
            footer_y + 11,
            (w - 32) as f32,
            13.0,
            18.0,
            "Inter",
            TextWeight::BOLD,
            TextColor::rgb(0x10, 0x12, 0x18),
        );
        app.regions
            .push((Region::new(x, footer_y, w, 40), Action::Reboot));
    }

    let pixels = canvas.into_pixels();
    let stride = width * 4;
    let (buffer, shm_canvas) = app
        .pool
        .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
        .context("creating installer buffer")?;
    let dst = shm_canvas.as_chunks_mut::<4>().0;
    let src = pixels.as_chunks::<4>().0;
    for (dst, src) in dst.iter_mut().zip(src.iter()) {
        let alpha = src[3] as u32;
        dst[0] = (src[2] as u32 * alpha / 255) as u8;
        dst[1] = (src[1] as u32 * alpha / 255) as u8;
        dst[2] = (src[0] as u32 * alpha / 255) as u8;
        dst[3] = src[3];
    }
    app.window.wl_surface().damage_buffer(0, 0, width, height);
    buffer
        .attach_to(app.window.wl_surface())
        .context("attaching installer buffer")?;
    app.window.commit();
    Ok(())
}

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        const BTN_LEFT: u32 = 0x110;
        for event in events {
            if &event.surface != self.window.wl_surface() {
                continue;
            }
            let (x, y) = event.position;
            match event.kind {
                PointerEventKind::Press { button, .. } if button == BTN_LEFT => {
                    // A click inside a text field places the caret and starts
                    // a potential drag-selection; anything else uses the
                    // region map.
                    if let Some((region, field)) = self
                        .fields
                        .iter()
                        .find(|(region, _)| region.contains(x, y))
                        .copied()
                    {
                        self.focus = field;
                        let shift = self.modifiers.shift;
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
                    if let Err(err) = draw(self) {
                        eprintln!("installer redraw failed: {err:?}");
                    }
                }
                PointerEventKind::Motion { .. } => {
                    let Some(field) = self.drag else {
                        continue;
                    };
                    let Some((region, _)) = self
                        .fields
                        .iter()
                        .find(|(_, candidate)| *candidate == field)
                        .copied()
                    else {
                        continue;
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
                    if let Err(err) = draw(self) {
                        eprintln!("installer redraw failed: {err:?}");
                    }
                }
                PointerEventKind::Release { button, .. } if button == BTN_LEFT => {
                    // A completed drag becomes a persistent selection; a click
                    // without movement is just a caret placement.
                    self.drag = None;
                }
                _ => {}
            }
        }
    }
}

impl KeyboardHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        // The account fields and the disk confirmation are typed by the
        // shared `TextInput` widget: Backspace/Delete, arrows, Home/End,
        // Shift-selection and Ctrl+A/C/X/V all go through `edit_input`. Tab
        // cycles account fields; Enter advances and Escape goes back.
        let raw = u32::from(event.keysym);
        let is_tab = raw == 0xff09 || raw == 0xfe20;
        let backwards = self.modifiers.shift || raw == 0xfe20;
        if is_tab && self.step == Step::Account {
            self.activate(Action::Focus(self.focus.next(backwards)));
        } else if !self.edit_input(event.keysym, self.modifiers.ctrl, self.modifiers.shift)
            && let Some(character) = event.utf8.as_deref().and_then(|text| text.chars().next())
            && !character.is_control()
        {
            self.activate(Action::Type(character));
        }
        match event.keysym {
            Keysym::Return | Keysym::KP_Enter => {
                self.activate(if self.step == Step::Confirm {
                    Action::Install
                } else {
                    Action::Next
                });
            }
            Keysym::Escape => self.activate(Action::Back),
            _ => {}
        }
        if let Err(err) = draw(self) {
            eprintln!("installer redraw failed: {err:?}");
        }
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        // Kiosk: there is no desktop behind the installer, so honouring a
        // close request would leave the user on a black screen with no way
        // back. The only exit is the Reboot button on the final page.
        eprintln!("ignoring close request: the installer is a kiosk");
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &Window,
        configure: WindowConfigure,
        _: u32,
    ) {
        if let (Some(width), Some(height)) = (configure.new_size.0, configure.new_size.1) {
            self.width = u32::from(width).max(1);
            self.height = u32::from(height).max(1);
        }
        self.configured = true;
        if let Err(err) = draw(self) {
            eprintln!("installer draw failed: {err:?}");
        }
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard
            && let Some(keyboard) = self.keyboard.take()
        {
            keyboard.release();
        }
        if capability == Capability::Pointer
            && let Some(pointer) = self.pointer.take()
        {
            pointer.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(App);
delegate_output!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_shm!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);
delegate_registry!(App);

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        let root = env::temp_dir().join(format!("aurora-installer-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn add_disk(root: &Path, name: &str, sectors: u64, model: &str, removable: bool) {
        let dir = root.join("sys/block").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("size"), format!("{sectors}\n")).unwrap();
        fs::write(dir.join("removable"), if removable { "1\n" } else { "0\n" }).unwrap();
        if !model.is_empty() {
            fs::create_dir_all(dir.join("device")).unwrap();
            fs::write(dir.join("device/model"), format!("{model}\n")).unwrap();
        }
    }

    fn write_mounts(root: &Path, root_device: &str) -> PathBuf {
        let path = root.join("mounts");
        fs::write(
            &path,
            format!("{root_device} / ext4 rw,relatime 0 0\ntmpfs /run tmpfs rw 0 0\n"),
        )
        .unwrap();
        path
    }

    #[test]
    fn partition_suffixes_are_stripped() {
        assert_eq!(base_disk_name("nvme0n1p2"), "nvme0n1");
        assert_eq!(base_disk_name("nvme0n1"), "nvme0n1");
        assert_eq!(base_disk_name("mmcblk0p1"), "mmcblk0");
        assert_eq!(base_disk_name("sda1"), "sda");
        assert_eq!(base_disk_name("vda"), "vda");
        assert_eq!(base_disk_name("sda"), "sda");
    }

    #[test]
    fn virtual_devices_are_never_targets() {
        for name in ["loop0", "ram0", "zram0", "dm-0", "sr0", "md0", "fd0"] {
            assert!(ignored_block_name(name), "{name} should be ignored");
        }
        for name in ["sda", "nvme0n1", "vda", "mmcblk0"] {
            assert!(!ignored_block_name(name), "{name} should be offered");
        }
    }

    #[test]
    fn the_system_disk_is_excluded_and_removable_sort_last() {
        let root = fixture("disks");
        add_disk(&root, "nvme0n1", 1_000_000_000, "System SSD", false);
        add_disk(&root, "sdb", 2_000_000_000, "Backup HDD", false);
        add_disk(&root, "sdc", 4_000_000_000, "USB stick", true);
        add_disk(&root, "loop0", 1000, "", false);
        let mounts = write_mounts(&root, "/dev/nvme0n1p2");
        let disks = disks(&root.join("sys"), &mounts).unwrap();
        let names: Vec<&str> = disks.iter().map(|disk| disk.name.as_str()).collect();
        assert_eq!(names, ["sdb", "sdc"]);
        // Internal disks come before removable media.
        assert!(!disks[0].removable);
        assert!(disks[1].removable);
        assert_eq!(disks[0].size, 2_000_000_000 * 512);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_disk_with_no_size_is_skipped() {
        let root = fixture("no-size");
        add_disk(&root, "sda", 0, "Empty", false);
        add_disk(&root, "sdb", 100, "Real", false);
        let mounts = write_mounts(&root, "/dev/nvme0n1p1");
        let disks = disks(&root.join("sys"), &mounts).unwrap();
        assert_eq!(disks.len(), 1);
        assert_eq!(disks[0].name, "sdb");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_dry_run_uses_the_install_script() {
        let argv = install_argv("/dev/sdb");
        assert!(argv[0].ends_with("aurora-install"), "{}", argv[0]);
        assert_eq!(&argv[1..], ["--target", "/dev/sdb", "--dry-run"]);
    }

    #[test]
    fn the_install_command_passes_the_password_by_file() {
        let argv = install_command("/dev/sdb", "alice", Path::new("/run/pw"));
        assert!(argv[0].ends_with("aurora-install"), "{}", argv[0]);
        assert_eq!(
            &argv[1..],
            [
                "--target",
                "/dev/sdb",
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
