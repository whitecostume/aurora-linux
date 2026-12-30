//! Aurora's single update interface.
//!
//! `org.aurora.Update1` is the only path that may change the operating system
//! or stage application updates. Updates use `org.aurora.update.apply`.
//! Local account administration lives in the separate `aurora-accountsd`
//! service (`org.aurora.Accounts1`).
//!
//! The OS backend is `bootc` (overridable with `AURORA_BOOTC` for the test
//! harness). Progress is kept in a small JSON state file so a service restart
//! does not lose the staged/rolled-back information.

use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    env, fs,
    io::{BufRead, BufReader},
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use zbus::{
    Connection, fdo,
    message::Header,
    object_server::SignalEmitter,
    zvariant::{Structure, Value},
};

mod cleanup;
mod download_progress;
pub use download_progress::Download;
mod download_rate;
use download_rate::DownloadRate;

pub const SERVICE_NAME: &str = "org.aurora.Update1";
pub const OBJECT_PATH: &str = "/org/aurora/Update1";
pub const INTERFACE: &str = "org.aurora.Update1";
pub const ACTION_ID: &str = "org.aurora.update.apply";

/// The image a session updates from. Overridable for mirrors and for the test
/// harness; a release build bakes this into the image.
pub const DEFAULT_IMAGE_REF: &str = "ghcr.io/whitecostume/aurora:latest";
/// Pinned public key for `cosign verify --key`. Baked into the image; an
/// unprivileged user cannot replace it because /usr is read-only.
pub const DEFAULT_COSIGN_KEY: &str = "/usr/share/aurora/cosign.pub";
const RELEASE_UPDATE_REF: &str = "/usr/share/aurora/update-ref";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Downloading,
    /// Flatpak applications and runtimes are being updated in place; no
    /// reboot is involved.
    Applying,
    Staged,
    Rebooting,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateStatus {
    pub phase: Phase,
    pub current: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available: Option<String>,
    pub staged: Option<String>,
    pub update_available: bool,
    /// Pending Flatpak application/runtime updates, across the system and the
    /// caller's installation.
    pub flatpak_updates: u32,
    /// Subset of flatpak_updates; old clients still receive the total.
    pub flatpak_runtime_updates: u32,
    pub flatpak_checked: bool,
    pub apps_phase: Option<Phase>,
    pub apps_message: String,
    pub flatpak_check_failed: bool,
    /// Detail for the Flatpak half: how many updates, or why the query failed.
    pub flatpak_message: String,
    pub progress: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download: Option<Download>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_bytes_per_second: Option<u64>,
    pub message: String,
    pub last_checked: Option<u64>,
}

impl Default for UpdateStatus {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            current: None,
            available: None,
            staged: None,
            update_available: false,
            flatpak_updates: 0,
            flatpak_runtime_updates: 0,
            flatpak_checked: false,
            apps_phase: None,
            apps_message: String::new(),
            flatpak_check_failed: false,
            flatpak_message: String::new(),
            progress: 0.0,
            download: None,
            download_bytes_per_second: None,
            message: "Idle".to_string(),
            last_checked: None,
        }
    }
}

impl UpdateStatus {
    pub fn json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusKind {
    System,
    Session,
}

impl BusKind {
    pub fn from_env() -> Self {
        match env::var("AURORA_UPDATE_BUS").as_deref() {
            Ok("session") => Self::Session,
            _ => Self::System,
        }
    }

    pub async fn connect(self) -> Result<Connection> {
        match self {
            Self::System => Connection::system()
                .await
                .context("connecting to the system bus"),
            Self::Session => Connection::session()
                .await
                .context("connecting to the session bus"),
        }
    }
}

/// `AURORA_UPDATE_STATE`, or /var/lib/aurora/update-status.json for root and
/// the XDG state directory for a development session.
pub fn default_state_path() -> PathBuf {
    if let Some(path) = env::var_os("AURORA_UPDATE_STATE") {
        return PathBuf::from(path);
    }
    if unsafe { libc::geteuid() } == 0 {
        return PathBuf::from("/var/lib/aurora/update-status.json");
    }
    env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("aurora")
        .join("update-status.json")
}

fn bootc_command() -> PathBuf {
    env::var_os("AURORA_BOOTC")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("bootc"))
}

fn flatpak_command() -> PathBuf {
    env::var_os("AURORA_FLATPAK")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("flatpak"))
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Start the service on `bus` and export the interface. Returns the running
/// connection plus a handle that keeps the shared state.
pub async fn start(bus: BusKind) -> Result<(Connection, UpdateService)> {
    let service = UpdateService::new(bus);
    let builder = match bus {
        BusKind::System => zbus::connection::Builder::system(),
        BusKind::Session => zbus::connection::Builder::session(),
    }
    .context("connecting to the bus")?;
    let connection = builder
        .name(SERVICE_NAME)
        .context("claiming the update service name")?
        .serve_at(OBJECT_PATH, service.clone())
        .context("exporting the update interface")?
        .build()
        .await
        .context("building the D-Bus connection")?;
    service.attach(connection.clone());
    if bus == BusKind::System {
        cleanup::schedule(service.inner.clone());
    }
    Ok((connection, service))
}

#[derive(Clone)]
pub struct UpdateService {
    inner: Arc<Inner>,
}

struct Inner {
    bus: BusKind,
    state_path: PathBuf,
    bootc: PathBuf,
    flatpak: PathBuf,
    status: Mutex<UpdateStatus>,
    flatpak_checks: Mutex<FlatpakChecks>,
    /// One mutating operation at a time.
    busy: AtomicBool,
    system_busy: AtomicBool,
    apps_checking: AtomicBool,
    /// Set by `Cancel` so the worker reports a cancellation, not a failure.
    cancelled: AtomicBool,
    child: Mutex<Option<UpdateChild>>,
    connection: Mutex<Option<Connection>>,
    app_serial: AtomicU64,
    app_results: Mutex<VecDeque<AppUpdate>>,
}

struct UpdateChild {
    process: Child,
    own_group: bool,
    download_rate: Option<DownloadRate>,
}

impl UpdateChild {
    fn kill(&mut self) {
        self.download_rate = None;
        if self.own_group {
            // bootc can run skopeo or a Podman API server. Stop those
            // descendants as well while the leader's PID is still reserved.
            let pid = self.process.id() as libc::pid_t;
            // SAFETY: The leader is unreaped here, and started its own group.
            if unsafe { libc::kill(-pid, libc::SIGKILL) } == 0 {
                return;
            }
        }
        let _ = self.process.kill();
    }
}

struct AppUpdate {
    serial: u64,
    uid: u32,
    running: bool,
    percent: i16,
    error: String,
}

#[derive(Default)]
struct FlatpakChecks {
    bulk: Option<(u32, Phase, String)>,
    revision: u64,
    system: Option<Result<BTreeSet<String>, String>>,
    users: HashMap<u32, Result<BTreeSet<String>, String>>,
}

impl FlatpakChecks {
    fn add_to_status(&self, status: &mut UpdateStatus, uid: u32) {
        let entries = [
            ("system", self.system.as_ref()),
            ("user", self.users.get(&uid)),
        ];
        let mut notes = Vec::new();
        let mut total = 0u32;
        let mut runtimes = 0u32;
        for (label, result) in entries {
            match result {
                Some(Ok(refs)) => {
                    total += refs.len() as u32;
                    runtimes += refs.iter().filter(|r| r.starts_with("runtime/")).count() as u32;
                }
                Some(Err(error)) => notes.push(format!("{label}: {error}")),
                None => {}
            }
        }
        status.flatpak_checked = self.system.is_some() && self.users.contains_key(&uid);
        if let Some((owner, phase, message)) = &self.bulk
            && *owner == uid
        {
            status.apps_phase = Some(*phase);
            status.apps_message.clone_from(message);
        }
        status.flatpak_updates = total;
        status.flatpak_runtime_updates = runtimes;
        status.flatpak_check_failed = !notes.is_empty();
        status.flatpak_message = if status.flatpak_check_failed {
            notes.join("; ")
        } else if total > 0 {
            format!(
                "{total} Flatpak update{}",
                if total == 1 { "" } else { "s" }
            )
        } else {
            String::new()
        };
    }
}

impl UpdateService {
    pub fn new(bus: BusKind) -> Self {
        let state_path = default_state_path();
        let bootc = bootc_command();
        let mut status = load_status(&state_path).unwrap_or_default();
        if let Some(host) = read_bootc_status(&bootc) {
            if bus == BusKind::System {
                cleanup::record_target(&state_path, &status, &host);
            }
            if refresh_deployment(&mut status, &host) {
                persist(&state_path, &status);
            }
        }
        Self {
            inner: Arc::new(Inner {
                bus,
                state_path,
                bootc,
                flatpak: flatpak_command(),
                status: Mutex::new(status),
                flatpak_checks: Mutex::new(FlatpakChecks::default()),
                busy: AtomicBool::new(false),
                system_busy: AtomicBool::new(false),
                apps_checking: AtomicBool::new(false),
                cancelled: AtomicBool::new(false),
                child: Mutex::new(None),
                connection: Mutex::new(None),
                app_serial: AtomicU64::new(now_seconds() << 24),
                app_results: Mutex::new(VecDeque::new()),
            }),
        }
    }

    pub fn attach(&self, connection: Connection) {
        *self.inner.connection.lock().unwrap() = Some(connection);
    }

    pub fn status(&self) -> UpdateStatus {
        self.inner.status_snapshot()
    }

    pub fn status_json(&self) -> String {
        self.status().json()
    }
}

/// The caller whose per-user Flatpak installation should be updated.
/// The system service runs as root and switches to this user for
/// `flatpak --user`; a development instance runs as the user already.
#[derive(Clone, Debug)]
struct SessionUser {
    name: String,
    uid: u32,
    home: PathBuf,
}

fn effective_uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn local_account(requested_uid: u32) -> Option<SessionUser> {
    fs::read_to_string("/etc/passwd")
        .ok()?
        .lines()
        .find_map(|line| {
            let mut fields = line.split(':');
            let user = fields.next()?;
            let _password = fields.next()?;
            let uid = fields.next()?.parse().ok()?;
            let _gid = fields.next()?;
            let _gecos = fields.next()?;
            let home = fields.next()?;
            (uid == requested_uid).then(|| SessionUser {
                name: user.to_string(),
                uid,
                home: PathBuf::from(home),
            })
        })
}

fn flatpak_user(uid: u32) -> fdo::Result<Option<SessionUser>> {
    let service_uid = effective_uid();
    if service_uid == 0 {
        local_account(uid)
            .map(Some)
            .ok_or_else(|| fdo::Error::AccessDenied("no local account for caller".into()))
    } else if service_uid == uid {
        // Development services already have the caller's identity and home.
        Ok(None)
    } else {
        Err(fdo::Error::AccessDenied(
            "cannot access a different user's Flatpak installation".into(),
        ))
    }
}

impl Inner {
    /// Build a Flatpak invocation. The system installation is updated
    /// directly; a per-user installation is updated as that user, because
    /// `flatpak --user` resolves `$HOME` and would otherwise target root's
    /// (nonexistent) user installation.
    fn flatpak_invocation(
        &self,
        operation: &[&str],
        user_install: bool,
        user: Option<&SessionUser>,
    ) -> Option<(PathBuf, Vec<std::ffi::OsString>)> {
        let mut flatpak_args = vec![std::ffi::OsString::from(if user_install {
            "--user"
        } else {
            "--system"
        })];
        flatpak_args.extend(operation.iter().map(std::ffi::OsString::from));
        if user_install && effective_uid() == 0 {
            let user = user?;
            let mut args = vec![
                std::ffi::OsString::from("-u"),
                std::ffi::OsString::from(&user.name),
                std::ffi::OsString::from("--"),
                std::ffi::OsString::from("env"),
                // Never inherit the service's user-installation paths.
                std::ffi::OsString::from("--unset=FLATPAK_USER_DIR"),
                std::ffi::OsString::from("--unset=XDG_CACHE_HOME"),
                std::ffi::OsString::from("--unset=XDG_CONFIG_HOME"),
                std::ffi::OsString::from("--unset=XDG_DATA_HOME"),
                std::ffi::OsString::from("--unset=XDG_STATE_HOME"),
                std::ffi::OsString::from(format!("HOME={}", user.home.display())),
                std::ffi::OsString::from(format!("XDG_RUNTIME_DIR=/run/user/{}", user.uid)),
                std::ffi::OsString::from(format!(
                    "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/{}/bus",
                    user.uid
                )),
                self.flatpak.clone().into_os_string(),
            ];
            args.extend(flatpak_args);
            Some((PathBuf::from("runuser"), args))
        } else {
            Some((self.flatpak.clone(), flatpak_args))
        }
    }

    /// Run a read-only Flatpak listing and count the refs it reports. Async so a
    /// slow remote cannot stall `GetStatus` while a check is in flight.
    async fn flatpak_pending_refs(
        &self,
        user_install: bool,
        user: Option<&SessionUser>,
    ) -> Result<BTreeSet<String>> {
        let (program, args) = self
            .flatpak_invocation(
                &["remote-ls", "--updates", "--columns=ref"],
                user_install,
                user,
            )
            .context("no Flatpak user installation to query")?;
        // Drain both pipes during the query. Waiting for exit first can block
        // a process with more refs or diagnostics than fit in a pipe. Bound
        // the whole invocation, including the child started by runuser.
        let output = async_process::Command::new("/usr/bin/timeout")
            .args(["--kill-after=5s", "60s"])
            .arg(&program)
            .args(&args)
            .kill_on_drop(true)
            .output()
            .await
            .with_context(|| format!("running {}", program.display()))?;
        if matches!(output.status.code(), Some(124 | 137)) {
            bail!("Flatpak metadata check timed out after 60 seconds");
        }
        if !output.status.success() {
            bail!(
                "{}",
                first_line(&output.stderr)
                    .unwrap_or_else(|| format!("flatpak exited with {}", output.status))
            );
        }
        Ok(aurora_apps::store::pending_refs(&String::from_utf8_lossy(
            &output.stdout,
        )))
    }

    /// Probe both installations, keeping the caller's result off the public
    /// status record and signal. A failure in either probe leaves the OS
    /// check and the other installation's count available.
    async fn check_flatpak_updates(&self, uid: u32) -> fdo::Result<()> {
        if self.apps_checking.swap(true, Ordering::SeqCst) {
            return Err(fdo::Error::Failed("application check in progress".into()));
        }
        let revision = self.flatpak_checks.lock().unwrap().revision;
        let (system, user) =
            futures_lite::future::zip(self.flatpak_pending_refs(false, None), async {
                let user = flatpak_user(uid)?;
                self.flatpak_pending_refs(true, user.as_ref()).await
            })
            .await;
        let report_error = |label, error: anyhow::Error| {
            eprintln!("Flatpak update check ({label}): {error:#}");
            error.to_string()
        };
        let mut checks = self.flatpak_checks.lock().unwrap();
        // A Store transaction may have installed a ref during the probe.
        self.apps_checking.store(false, Ordering::SeqCst);
        if checks.revision != revision {
            return Ok(());
        }
        checks.system = Some(system.map_err(|error| report_error("system", error)));
        checks
            .users
            .insert(uid, user.map_err(|error| report_error("user", error)));
        Ok(())
    }

    fn start_apps(self: &Arc<Self>, uid: u32) -> fdo::Result<()> {
        let user = flatpak_user(uid)?;
        if self
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(fdo::Error::Failed(
                "another update operation is running".to_string(),
            ));
        }
        self.cancelled.store(false, Ordering::SeqCst);
        self.flatpak_checks.lock().unwrap().bulk =
            Some((uid, Phase::Applying, "Updating applications".into()));
        let inner = Arc::clone(self);
        std::thread::spawn(move || inner.apps_worker(uid, user.as_ref()));
        Ok(())
    }

    fn start_app(
        self: &Arc<Self>,
        uid: u32,
        user_install: bool,
        reference: String,
    ) -> fdo::Result<u64> {
        let user = if user_install {
            flatpak_user(uid)?
        } else {
            None
        };
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err(fdo::Error::Failed(
                "another update operation is running".into(),
            ));
        }
        self.cancelled.store(false, Ordering::SeqCst);
        let serial = self.app_serial.fetch_add(1, Ordering::Relaxed);
        {
            let mut results = self.app_results.lock().unwrap();
            results.push_back(AppUpdate {
                serial,
                uid,
                running: true,
                percent: -1,
                error: String::new(),
            });
            if results.len() > 32 {
                results.pop_front();
            }
        }
        let inner = Arc::clone(self);
        std::thread::spawn(move || {
            let result = inner.run_app_update(serial, user_install, user.as_ref(), &reference);
            if result.is_ok() {
                // Invalidate only the completed ref in the right installation.
                // The caller's update list must never leak to other sessions.
                let mut checks = inner.flatpak_checks.lock().unwrap();
                checks.revision += 1;
                let scope = if user_install {
                    checks.users.get_mut(&uid)
                } else {
                    checks.system.as_mut()
                };
                if let Some(Ok(refs)) = scope {
                    refs.remove(&reference);
                }
            }
            // Finish the child and free the shared gate before exposing completion
            // so an immediately queued Store update can acquire it.
            inner.busy.store(false, Ordering::SeqCst);
            if let Some(state) = inner
                .app_results
                .lock()
                .unwrap()
                .iter_mut()
                .find(|state| state.serial == serial)
            {
                state.running = false;
                if let Err(err) = result {
                    state.error = err.to_string();
                }
            }
        });
        Ok(serial)
    }

    fn run_app_update(
        &self,
        serial: u64,
        user_install: bool,
        user: Option<&SessionUser>,
        reference: &str,
    ) -> Result<()> {
        let kind = if reference.starts_with("runtime/") {
            "--runtime"
        } else {
            "--app"
        };
        let (program, args) = self
            .flatpak_invocation(
                &["update", "-y", "--noninteractive", kind, "--", reference],
                user_install,
                user,
            )
            .context("no Flatpak installation for caller")?;
        let mut child = Command::new(program)
            .args(args)
            .env("LC_ALL", "C")
            .env_remove("FLATPAK_FANCY_OUTPUT")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("starting flatpak")?;
        let stdout = child.stdout.take().context("reading flatpak progress")?;
        *self.child.lock().unwrap() = Some(UpdateChild {
            process: child,
            own_group: false,
            download_rate: None,
        });
        std::thread::scope(|threads| {
            threads.spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut line = Vec::new();
                while reader
                    .read_until(b'\n', &mut line)
                    .is_ok_and(|size| size != 0)
                {
                    if let Some(percent) = flatpak_percent(&String::from_utf8_lossy(&line))
                        && let Some(state) = self
                            .app_results
                            .lock()
                            .unwrap()
                            .iter_mut()
                            .find(|state| state.serial == serial)
                    {
                        state.percent = percent;
                    }
                    line.clear();
                }
            });
            self.wait_flatpak()
        })
    }

    fn apps_worker(self: Arc<Self>, uid: u32, user: Option<&SessionUser>) {
        let result = self.run_flatpak_updates(uid, user);
        let (phase, message) = if self.cancelled.load(Ordering::SeqCst) {
            (Phase::Idle, "Application update cancelled".into())
        } else {
            match result {
                Ok(()) => (Phase::Idle, "Applications updated".into()),
                Err(err) => (Phase::Failed, err.to_string()),
            }
        };
        *self.child.lock().unwrap() = None;
        let mut checks = self.flatpak_checks.lock().unwrap();
        checks.revision += 1;
        checks.bulk = Some((uid, phase, message));
        self.busy.store(false, Ordering::SeqCst);
    }

    fn run_flatpak_updates(&self, uid: u32, user: Option<&SessionUser>) -> Result<()> {
        if effective_uid() == 0 {
            self.run_flatpak_update(false, None)?;
            self.flatpak_checks.lock().unwrap().system = Some(Ok(BTreeSet::new()));
            if self.cancelled.load(Ordering::SeqCst) {
                bail!("flatpak update cancelled");
            }
        }
        self.run_flatpak_update(true, user)?;
        self.flatpak_checks
            .lock()
            .unwrap()
            .users
            .insert(uid, Ok(BTreeSet::new()));
        Ok(())
    }

    /// Update one installation, keeping the child in the shared slot so
    /// `Cancel` can stop it. Output goes to the journal (stdout discarded)
    /// rather than a pipe that could fill while we poll.
    fn run_flatpak_update(&self, user_install: bool, user: Option<&SessionUser>) -> Result<()> {
        let (program, args) = self
            .flatpak_invocation(&["update", "-y", "--noninteractive"], user_install, user)
            .context("no Flatpak user installation to update")?;
        let child = Command::new(&program)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .with_context(|| format!("starting {}", program.display()))?;
        *self.child.lock().unwrap() = Some(UpdateChild {
            process: child,
            own_group: false,
            download_rate: None,
        });
        self.wait_flatpak()
    }

    fn wait_flatpak(&self) -> Result<()> {
        loop {
            {
                let mut guard = self.child.lock().unwrap();
                let Some(child) = guard.as_mut() else {
                    bail!("flatpak update cancelled");
                };
                match child.process.try_wait() {
                    Ok(Some(status)) => {
                        guard.take();
                        if !status.success() {
                            bail!("flatpak update failed: {status}");
                        }
                        return Ok(());
                    }
                    Ok(None) => {}
                    Err(err) => {
                        guard.take();
                        return Err(err).context("waiting for flatpak");
                    }
                }
            }
            if self.cancelled.load(Ordering::SeqCst) {
                if let Some(mut child) = self.child.lock().unwrap().take() {
                    child.kill();
                    let _ = child.process.wait();
                }
                bail!("flatpak update cancelled");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn set_status(&self, update: impl FnOnce(&mut UpdateStatus)) {
        let mut status = self.status.lock().unwrap();
        update(&mut status);
        let snapshot = status.clone();
        drop(status);
        persist(&self.state_path, &snapshot);
    }

    fn status_json(&self) -> String {
        self.status_snapshot().json()
    }

    fn status_snapshot(&self) -> UpdateStatus {
        let mut status = self.status.lock().unwrap().clone();
        if status.phase == Phase::Downloading {
            status.download_bytes_per_second = self
                .child
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|child| child.download_rate.as_ref())
                .and_then(DownloadRate::bytes_per_second);
        }
        status
    }

    fn status_json_for(&self, uid: u32) -> String {
        let mut status = self.status_snapshot();
        self.flatpak_checks
            .lock()
            .unwrap()
            .add_to_status(&mut status, uid);
        if self
            .app_results
            .lock()
            .unwrap()
            .iter()
            .any(|job| job.uid == uid && job.running)
        {
            status.apps_phase = Some(Phase::Applying);
        }
        status.json()
    }

    fn emit_state(&self) {
        let Some(connection) = self.connection.lock().unwrap().clone() else {
            return;
        };
        let status = self.status_json();
        emit_state_signal(&connection, &status);
    }

    fn emit_progress(&self, progress: f64, message: &str) {
        let Some(connection) = self.connection.lock().unwrap().clone() else {
            return;
        };
        emit_progress_signal(&connection, progress, message);
    }

    /// Ask polkit for permission to change the system. Development builds can
    /// bypass this with `AURORA_UPDATE_ALLOW_DEV=1` so the session-bus tests
    /// can exercise the success path; release builds never honor it.
    async fn authorize(
        &self,
        connection: &Connection,
        header: &Header<'_>,
        method: &str,
    ) -> fdo::Result<()> {
        if cfg!(debug_assertions) && env::var_os("AURORA_UPDATE_ALLOW_DEV").is_some() {
            return Ok(());
        }
        if self.bus != BusKind::System {
            return Err(fdo::Error::AccessDenied(
                "update changes require the system bus and polkit".to_string(),
            ));
        }
        Self::check_policy(connection, header, ACTION_ID, method).await
    }

    async fn check_policy(
        connection: &Connection,
        header: &Header<'_>,
        action: &str,
        method: &str,
    ) -> fdo::Result<()> {
        let sender = header
            .sender()
            .ok_or_else(|| fdo::Error::AccessDenied("no caller identity".to_string()))?;
        // The bus assigns this unique name. Let polkit resolve its credentials
        // and session from the live connection, avoiding a PID lookup race.
        let subject = HashMap::from([("name", Value::from(sender.as_str()))]);
        let details: HashMap<&str, &str> = HashMap::new();
        let reply = connection
            .call_method(
                Some("org.freedesktop.PolicyKit1"),
                "/org/freedesktop/PolicyKit1/Authority",
                Some("org.freedesktop.PolicyKit1.Authority"),
                "CheckAuthorization",
                &(("system-bus-name", subject), action, details, 1u32, ""),
            )
            .await
            .map_err(|err| fdo::Error::AccessDenied(format!("polkit is not available: {err}")))?;
        // polkit 126 returns `(bta{ss})` here: a result struct whose first
        // field is the authorization boolean. Read the first field instead of
        // pinning the whole tuple, which changed from the old `(bba{ss})`
        // between polkit releases.
        let body = reply.body();
        let result: Structure<'_> = body
            .deserialize()
            .map_err(|err| fdo::Error::AccessDenied(format!("invalid polkit reply: {err}")))?;
        let authorized = result
            .fields()
            .first()
            .and_then(|field| field.downcast_ref::<bool>().ok())
            .unwrap_or(false);
        if authorized {
            Ok(())
        } else {
            Err(fdo::Error::AccessDenied(format!(
                "{method} was not authorized by polkit"
            )))
        }
    }

    // Image probes can run alongside Store transactions. Writes still share
    // the child slot and cancellation gate across both kinds of updates.
    fn begin_system(&self, write: bool) -> fdo::Result<()> {
        let busy = || fdo::Error::Failed("another update operation is running".into());
        if self.system_busy.swap(true, Ordering::SeqCst) {
            return Err(busy());
        }
        if write && self.busy.swap(true, Ordering::SeqCst) {
            self.system_busy.store(false, Ordering::SeqCst);
            return Err(busy());
        }
        Ok(())
    }

    async fn check_system(&self) -> fdo::Result<()> {
        self.begin_system(false)?;
        if matches!(
            self.status.lock().unwrap().phase,
            Phase::Staged | Phase::Rebooting
        ) {
            self.system_busy.store(false, Ordering::SeqCst);
            return Ok(());
        }
        self.set_status(|status| {
            status.phase = Phase::Checking;
            status.message = "Checking for updates".to_string();
        });
        self.emit_state();
        let output = async {
            if let Some(update) = ReleaseUpdate::load(Path::new(RELEASE_UPDATE_REF))? {
                let status = async_process::Command::new(&self.bootc)
                    .args(["status", "--json"])
                    .output()
                    .await?;
                update.check_origin(&status)?;
            }
            Ok::<_, anyhow::Error>(
                async_process::Command::new(&self.bootc)
                    .args(["upgrade", "--check"])
                    .output()
                    .await?,
            )
        };
        let output = output.await;
        let result = output
            .map_err(|err| format!("cannot check for updates: {err}"))
            .and_then(|output| {
                let available = check_verdict(&output).ok_or_else(|| {
                    first_line(&output.stderr)
                        .unwrap_or_else(|| format!("bootc exited with {}", output.status))
                })?;
                let available_version = available.then(|| check_version(&output)).flatten();
                let message = first_line(&output.stdout).unwrap_or_else(|| {
                    if available {
                        "Update available".into()
                    } else {
                        "System is up to date".into()
                    }
                });
                Ok((available, available_version, message))
            });
        self.set_status(|status| match &result {
            Ok((available, available_version, message)) => {
                status.phase = Phase::Idle;
                status.update_available = *available;
                status.available = available_version.clone();
                status.last_checked = Some(now_seconds());
                status.message = message.clone();
            }
            Err(message) => {
                status.phase = Phase::Failed;
                status.message = message.clone();
            }
        });
        self.system_busy.store(false, Ordering::SeqCst);
        self.emit_state();
        result.map(|_| ()).map_err(fdo::Error::Failed)
    }

    fn start_download(self: &Arc<Self>) -> fdo::Result<()> {
        {
            let _guard = self.child.lock().unwrap();
            self.begin_system(true)?;
            self.cancelled.store(false, Ordering::SeqCst);
        }
        self.set_status(|status| {
            status.phase = Phase::Downloading;
            status.progress = 0.0;
            status.download = Some(Download::Verifying);
            status.message = "Verifying image signature".into();
        });
        self.emit_state();
        let update = match verify_image_signature(&self.bootc) {
            Ok(update) => update,
            Err(err) => {
                self.finish_download(|status| {
                    status.phase = Phase::Failed;
                    status.progress = 0.0;
                    status.message = format!("signature verification failed: {err}");
                });
                return Err(fdo::Error::Failed(format!(
                    "signature verification failed: {err}"
                )));
            }
        };
        self.report_download(Download::Preparing);
        let inner = Arc::clone(self);
        let parallel = env::var_os("AURORA_UPDATE_PARALLEL").is_some_and(|value| value == "1");
        std::thread::spawn(move || inner.download_worker(update, parallel));
        Ok(())
    }

    fn finish_download(&self, update: impl FnOnce(&mut UpdateStatus)) {
        {
            // Serialize with Cancel. A poll must not see "staged" or "idle"
            // until an immediate Apply or retry can acquire the gate.
            let _child = self.child.lock().unwrap();
            let mut status = self.status.lock().unwrap();
            update(&mut status);
            status.download = None;
            persist(&self.state_path, &status);
            self.busy.store(false, Ordering::SeqCst);
            self.system_busy.store(false, Ordering::SeqCst);
        }
        self.emit_state();
    }

    fn download_worker(self: Arc<Self>, update: Option<ReleaseUpdate>, parallel: bool) {
        let result = self
            .download_image(update.as_ref(), parallel)
            .and_then(|()| {
                if let Some(update) = update {
                    if self.cancelled.load(Ordering::SeqCst) {
                        return Ok(false);
                    }
                    self.report_download(Download::Verifying);
                    return update.unlock_verified_deployment(&self.bootc, &self.cancelled, || {
                        self.report_download(Download::Deploying)
                    });
                }
                Ok(true)
            });
        if !matches!(result, Ok(true)) && self.cancelled.load(Ordering::SeqCst) {
            self.finish_download(|status| {
                status.phase = Phase::Idle;
                status.progress = 0.0;
                status.message = "Update cancelled".to_string();
            });
        } else {
            match result {
                Ok(true) => {
                    let (current, staged) = bootc_identity(&self.bootc);
                    self.finish_download(|status| {
                        status.phase = Phase::Staged;
                        status.progress = 1.0;
                        status.staged = staged
                            .or(status.staged.clone())
                            .or(status.available.clone());
                        status.current = current.or(status.current.clone());
                        status.message = "Update staged; reboot to apply".to_string();
                    });
                }
                Ok(false) => self.finish_download(|status| {
                    status.phase = Phase::Idle;
                    status.update_available = false;
                    status.available = None;
                    status.staged = None;
                    status.progress = 0.0;
                    status.message = "System is up to date".to_string();
                }),
                Err(err) => {
                    self.finish_download(|status| {
                        status.phase = Phase::Failed;
                        status.message = format!("{err:#}");
                    });
                }
            }
        }
    }

    fn download_image(&self, update: Option<&ReleaseUpdate>, parallel: bool) -> Result<()> {
        if let Some(update) = update.filter(|_| parallel) {
            let mut present = false;
            self.run_download_command(
                &[
                    "image",
                    "cmd",
                    "list",
                    "--format",
                    "{{.Repository}}:{{.Tag}}",
                    &update.reference,
                ],
                "checking bootc image storage",
                false,
                |line| present |= line == update.reference,
            )?;
            if !present {
                // bootc auto-detects images in its own container store.
                // Seed the update reference even on an offline ISO install,
                // where the booted image can still refer to the ISO payload.
                self.report_download(Download::Pulling { bytes: 0, total: 0 });
                self.run_download_command(
                    &["image", "cmd", "pull", &update.reference],
                    "pulling image into bootc storage",
                    true,
                    |_| {},
                )?;
            }
        }
        let args: &[_] = if update.is_some() {
            &["upgrade", "--download-only"]
        } else {
            &["upgrade"]
        };
        self.run_download_command(args, "running bootc upgrade", true, |_| {})
    }

    fn report_download(&self, download: Download) {
        // Progress is ephemeral. Writing the state file for every chunk would
        // put disk I/O on the same path as bootc's progress pipe.
        let progress = download.fraction();
        let message = download.message();
        {
            let mut status = self.status.lock().unwrap();
            if status.download == Some(download) || self.cancelled.load(Ordering::SeqCst) {
                return;
            }
            status.download = Some(download);
            status.progress = progress;
            status.message = message.into();
        }
        self.emit_progress(progress, message);
        self.emit_state();
    }

    fn run_download_command(
        &self,
        args: &[&str],
        operation: &str,
        measure_rate: bool,
        mut on_stdout: impl FnMut(&str),
    ) -> Result<()> {
        let (stdout, stderr, progress_pipe) = {
            let mut slot = self.child.lock().unwrap();
            // Hold the slot across the check and spawn so Cancel either
            // prevents this stage or finds its process group to kill.
            if self.cancelled.load(Ordering::SeqCst) {
                bail!("update cancelled");
            }
            let mut command = Command::new(&self.bootc);
            command.args(args);
            let pipe = if args.first() == Some(&"upgrade") {
                let (read, write) = std::io::pipe()?;
                let fd = write.as_raw_fd();
                command.arg("--progress-fd").arg(fd.to_string());
                // SAFETY: fcntl is async-signal-safe. Clear CLOEXEC solely on
                // this child's pipe writer, never on the daemon's descriptor.
                unsafe {
                    command.pre_exec(move || {
                        if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                            return Err(std::io::Error::last_os_error());
                        }
                        Ok(())
                    });
                }
                Some((read, write))
            } else {
                None
            };
            let mut child = command
                .process_group(0)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .with_context(|| operation.to_string())?;
            let stdout = child.stdout.take().expect("piped stdout");
            let stderr = child.stderr.take().expect("piped stderr");
            *slot = Some(UpdateChild {
                process: child,
                own_group: true,
                download_rate: if measure_rate {
                    self.connection
                        .lock()
                        .unwrap()
                        .clone()
                        .map(DownloadRate::start)
                } else {
                    None
                },
            });
            (stdout, stderr, pipe.map(|(read, _)| read))
        };
        let (stdout_result, last_error) = std::thread::scope(|threads| {
            if let Some(pipe) = progress_pipe {
                threads.spawn(move || {
                    for line in BufReader::new(pipe).split(b'\n').map_while(Result::ok) {
                        if let Some(event) = Download::parse(&line) {
                            self.report_download(event);
                        }
                    }
                });
            }
            // Drain stderr while reading stdout. A full stderr pipe would
            // otherwise block bootc, even if it is still producing progress.
            let stderr_thread = threads.spawn(move || {
                BufReader::new(stderr)
                    .split(b'\n')
                    .map_while(Result::ok)
                    .filter(|line| !line.trim_ascii().is_empty())
                    .last()
                    .map(|line| String::from_utf8_lossy(&line).into_owned())
            });
            let stdout_result = BufReader::new(stdout).split(b'\n').try_for_each(|line| {
                let line = line?;
                let line = String::from_utf8_lossy(&line);
                let line = line.trim();
                if !line.is_empty() && !self.cancelled.load(Ordering::SeqCst) {
                    on_stdout(line);
                }
                Ok::<(), std::io::Error>(())
            });
            if stdout_result.is_err()
                && let Some(child) = self.child.lock().unwrap().as_mut()
            {
                child.kill();
            }
            (stdout_result, stderr_thread.join().unwrap_or(None))
        });
        let status = loop {
            {
                let mut slot = self.child.lock().unwrap();
                let child = slot.as_mut().context("bootc process disappeared")?;
                match child.process.try_wait() {
                    Ok(Some(status)) => {
                        slot.take();
                        break status;
                    }
                    Ok(None) => {}
                    Err(err) => {
                        child.kill();
                        let _ = child.process.wait();
                        slot.take();
                        return Err(err).with_context(|| operation.to_string());
                    }
                }
            }
            // Some subprocesses close both output streams before exiting.
            // Keep the child available to Cancel while waiting for exit.
            std::thread::sleep(Duration::from_millis(25));
        };
        stdout_result.with_context(|| operation.to_string())?;
        if !status.success() {
            let detail = last_error.unwrap_or_else(|| format!("bootc exited with {status}"));
            bail!("{operation}: {detail}");
        }
        Ok(())
    }

    fn cancel(&self) -> fdo::Result<()> {
        let mut child = self.child.lock().unwrap();
        if !self.busy.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(child) = child.as_mut() {
            child.kill();
        }
        Ok(())
    }

    fn apply(&self, reboot: bool) -> fdo::Result<()> {
        if self.busy.load(Ordering::SeqCst) {
            return Err(fdo::Error::Failed(
                "another update operation is running".to_string(),
            ));
        }
        if self.status.lock().unwrap().phase != Phase::Staged {
            return Err(fdo::Error::Failed(
                "no staged update; download an update first".to_string(),
            ));
        }
        if reboot {
            // Finalize while /boot is still writable. `ostree-finalize-staged`
            // normally runs at shutdown, but on an install whose /boot is a
            // bind mount from the root it fails to remount /boot read-write
            // and the staged deployment is discarded. Doing it here makes the
            // bootloader switch deterministic; the shutdown unit then finds
            // nothing staged.
            if let Err(err) = finalize_staged() {
                let message = format!("finalizing the staged deployment: {err:#}");
                self.set_status(|status| {
                    status.phase = Phase::Failed;
                    status.message = message.clone();
                });
                self.emit_state();
                return Err(fdo::Error::Failed(message));
            }
            self.set_status(|status| {
                status.phase = Phase::Rebooting;
                status.message = "Restarting to apply the update".to_string();
            });
            self.emit_state();
            spawn_reboot();
        } else {
            self.set_status(|status| {
                status.message = "Update staged; restart to apply".to_string();
            });
        }
        self.emit_state();
        Ok(())
    }

    fn rollback(&self) -> fdo::Result<()> {
        self.begin_system(true)?;
        let failure = match Command::new(&self.bootc).arg("rollback").output() {
            Err(err) => Some(format!("cannot run bootc rollback: {err}")),
            Ok(output) if !output.status.success() => {
                Some(first_line(&output.stderr).unwrap_or_else(|| "rollback failed".into()))
            }
            Ok(_) => None,
        };
        if let Some(message) = failure {
            self.set_status(|status| {
                status.phase = Phase::Failed;
                status.message = message.clone();
            });
            self.busy.store(false, Ordering::SeqCst);
            self.system_busy.store(false, Ordering::SeqCst);
            self.emit_state();
            return Err(fdo::Error::Failed(message));
        }
        let (current, staged) = bootc_identity(&self.bootc);
        self.set_status(|status| {
            status.phase = Phase::Rebooting;
            status.progress = 1.0;
            status.update_available = false;
            status.available = None;
            status.staged = staged;
            status.current = current.or(status.current.clone());
            status.message = "Rollback staged; restarting".to_string();
        });
        self.busy.store(false, Ordering::SeqCst);
        self.system_busy.store(false, Ordering::SeqCst);
        self.emit_state();
        spawn_reboot();
        Ok(())
    }
}

fn emit_state_signal(connection: &Connection, status: &str) {
    let Ok(emitter) = SignalEmitter::new(connection, OBJECT_PATH) else {
        return;
    };
    let _ = async_io::block_on(UpdateService::state_changed(&emitter, status));
}

fn emit_progress_signal(connection: &Connection, progress: f64, message: &str) {
    let Ok(emitter) = SignalEmitter::new(connection, OBJECT_PATH) else {
        return;
    };
    let _ = async_io::block_on(UpdateService::progress(&emitter, progress, message));
}

fn flatpak_percent(line: &str) -> Option<i16> {
    let (before, _) = line.rsplit_once('%')?;
    let percent = before
        .rsplit(|ch: char| !ch.is_ascii_digit())
        .next()?
        .parse()
        .ok()?;
    (0..=100).contains(&percent).then_some(percent)
}

fn read_bootc_status(bootc: &Path) -> Option<serde_json::Value> {
    let output = Command::new(bootc)
        .args(["status", "--json"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

fn deployment_version(entry: &serde_json::Value) -> Option<String> {
    ["/image/version", "/version"]
        .into_iter()
        .filter_map(|path| entry.pointer(path)?.as_str())
        .map(str::trim)
        .find(|value| !value.is_empty())
        .map(str::to_owned)
}

// A fresh installation has no state file, and an external deployment can
// change the booted image while the persisted state still says idle.
fn refresh_deployment(status: &mut UpdateStatus, host: &serde_json::Value) -> bool {
    if matches!(status.phase, Phase::Staged | Phase::Rebooting)
        && reconcile_deployment(status, host)
    {
        return true;
    }
    if let Some(current) = deployment_version(&host["status"]["booted"])
        && status.current.as_ref() != Some(&current)
    {
        status.current = Some(current);
        return true;
    }
    false
}

fn bootc_identity(bootc: &Path) -> (Option<String>, Option<String>) {
    let Some(host) = read_bootc_status(bootc) else {
        return (None, None);
    };
    (
        deployment_version(&host["status"]["booted"]),
        deployment_version(&host["status"]["staged"]),
    )
}

// /var survives deployment changes. A service restart alone does not mean the
// machine rebooted: bootc may still have a staged image or a queued rollback.
fn reconcile_deployment(status: &mut UpdateStatus, host: &serde_json::Value) -> bool {
    let deployments = &host["status"];
    if !deployments["booted"].is_object()
        || !deployments
            .get("staged")
            .is_some_and(serde_json::Value::is_null)
        || deployments["rollbackQueued"] == true
        || host["spec"]["bootOrder"] == "rollback"
    {
        return false;
    }
    let current = deployment_version(&deployments["booted"]);
    let missed_target =
        matches!((&status.staged, &current), (Some(want), Some(got)) if want != got);
    *status = UpdateStatus {
        current,
        last_checked: status.last_checked,
        ..UpdateStatus::default()
    };
    if missed_target {
        status.phase = Phase::Failed;
        status.message = "The staged system version did not boot".into();
    }
    true
}

/// Verify that the update image is signed by Aurora's release key.
///
/// `cosign verify --key <pinned key> <image>` is the same check the project's
/// release pipeline performs; doing it inside the service means a compromised
/// mirror cannot serve a replacement image. Development builds can bypass it
/// with `AURORA_SKIP_SIGNATURE=1` so the session-bus tests do not need cosign;
/// a release build never honors that flag.
#[derive(Debug)]
pub struct SignatureCheck {
    pub image: String,
    pub key: PathBuf,
    pub cosign: PathBuf,
    /// Test-only HTTP/self-signed registry support, set with
    /// `AURORA_COSIGN_INSECURE`. A release image points at HTTPS.
    pub insecure: bool,
}

struct ReleaseUpdate {
    reference: String,
    repository: String,
    channel: String,
}

impl ReleaseUpdate {
    fn load(path: &Path) -> Result<Option<Self>> {
        let reference = match fs::read_to_string(path) {
            Ok(reference) => reference,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err).context("reading the installed release update source"),
        };
        Self::from_reference(reference.trim()).map(Some)
    }

    fn from_reference(reference: &str) -> Result<Self> {
        let (repository, channel) = reference
            .rsplit_once(':')
            .context("installed release update source is missing a channel")?;
        if repository.is_empty()
            || !matches!(
                channel,
                "latest"
                    | "beta"
                    | "latest-nvidia-580"
                    | "beta-nvidia-580"
                    | "latest-nvidia-open"
                    | "beta-nvidia-open"
                    | "latest-virtualbox"
                    | "beta-virtualbox"
            )
        {
            bail!("unsupported installed release update source: {reference}");
        }
        Ok(Self {
            reference: reference.to_string(),
            repository: repository.to_string(),
            channel: channel.to_string(),
        })
    }

    fn check_origin(&self, output: &std::process::Output) -> Result<serde_json::Value> {
        if !output.status.success() {
            bail!(
                "bootc status failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        let status: serde_json::Value =
            serde_json::from_slice(&output.stdout).context("reading bootc status")?;
        // bootc upgrade reads the host spec. status.booted.image can point
        // at the ISO's embedded OCI payload after an offline install.
        let image = status.pointer("/spec/image/image").and_then(|v| v.as_str());
        let transport = status
            .pointer("/spec/image/transport")
            .and_then(|v| v.as_str());
        if image != Some(self.reference.as_str()) || transport != Some("registry") {
            bail!(
                "this release requires the update source {}; bootc reports {}",
                self.reference,
                image.unwrap_or("no registry image")
            );
        }
        Ok(status)
    }

    fn staged_image(&self, status: &serde_json::Value) -> Result<Option<String>> {
        if status
            .pointer("/status/staged")
            .is_some_and(|staged| staged.is_null())
        {
            return Ok(None);
        }
        let digest = status
            .pointer("/status/staged/image/imageDigest")
            .and_then(|v| v.as_str())
            .and_then(|digest| digest.strip_prefix("sha256:"))
            .filter(|hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .context("no valid digest for the staged system update")?;
        Ok(Some(format!("{}@sha256:{digest}", self.repository)))
    }

    fn unlock_verified_deployment(
        &self,
        bootc: &Path,
        cancelled: &AtomicBool,
        deploying: impl FnOnce(),
    ) -> Result<bool> {
        let output = Command::new(bootc).args(["status", "--json"]).output()?;
        let status = self.check_origin(&output)?;
        let Some(image) = self.staged_image(&status)? else {
            return Ok(false);
        };
        // A mutable registry tag can change between verification and download.
        // Verify the actual staged digest before it becomes bootable.
        SignatureCheck::for_image(image).run_with_channel(Some(&self.channel))?;
        if cancelled.load(Ordering::SeqCst) {
            return Ok(false);
        }
        deploying();
        let output = Command::new(bootc)
            .args(["upgrade", "--from-downloaded"])
            .output()?;
        if !output.status.success() {
            bail!(
                "could not unlock the verified update: {}",
                first_line(&output.stderr).unwrap_or_else(|| output.status.to_string())
            );
        }
        Ok(true)
    }
}

/// The image reference the booted deployment was installed from. `bootc
/// upgrade` follows this reference, so signature verification must use it too;
/// otherwise a mirror or a local registry could be verified against the wrong
/// image.
fn image_ref_from_status(json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    [
        "/status/booted/image/image",
        "/status/booted/image/reference",
    ]
    .into_iter()
    .find_map(|pointer| value.pointer(pointer).and_then(|value| value.as_str()))
    .map(str::to_string)
    .filter(|reference| !reference.is_empty())
}

/// The origin file of the booted deployment. Its name is the **deployment**
/// checksum plus the deploy serial, which is not the commit checksum in the
/// kernel `ostree=` argument; `bootc status --json` reports both under
/// `status.booted.ostree`. The serial is not always 0: every switch or update
/// that creates another deployment of the same commit increments it, and a
/// hardcoded `.0` would silently fall back to the default image reference.
fn booted_origin_path(json: &str) -> Option<PathBuf> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let stateroot = value
        .pointer("/status/booted/ostree/stateroot")
        .and_then(|value| value.as_str())?;
    let checksum = value
        .pointer("/status/booted/ostree/checksum")
        .and_then(|value| value.as_str())?;
    if stateroot.is_empty() || checksum.is_empty() {
        return None;
    }
    let serial = value
        .pointer("/status/booted/ostree/deploySerial")
        .and_then(|value| value.as_u64())
        .unwrap_or(0);
    Some(PathBuf::from(format!(
        "/ostree/deploy/{stateroot}/deploy/{checksum}.{serial}.origin"
    )))
}

/// The `container-image-reference` in an ostree origin is exactly what
/// `bootc upgrade` follows. `bootc status --json`'s `image` field is not: an
/// OCI-installed deployment reports a synthetic `ghcr.io/<machine-id>/...`
/// reference there, while the origin keeps the target the system upgrades
/// from.
fn image_ref_from_origin(text: &str) -> Option<String> {
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix("container-image-reference="))?
        .trim();
    let value = [
        "ostree-unverified-registry:",
        "ostree-image-signed:",
        "unverified-registry:",
        "registry:",
    ]
    .into_iter()
    .find_map(|prefix| value.strip_prefix(prefix))
    .unwrap_or(value);
    (!value.is_empty()).then(|| value.to_string())
}

fn booted_origin_image_ref() -> Option<String> {
    let output = Command::new(bootc_command())
        .args(["status", "--json"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let json = String::from_utf8_lossy(&output.stdout);
    let origin = booted_origin_path(&json)?;
    image_ref_from_origin(&fs::read_to_string(origin).ok()?)
}

/// An OCI install reports `ghcr.io/<machine-id>/<name>:<tag>` in the status
/// image field. That is this host's identity, not an image anyone signed, so
/// it must never become the verification target.
fn is_synthetic_reference_for(reference: &str, machine_id: &str) -> bool {
    let machine_id = machine_id.trim();
    !machine_id.is_empty() && reference.contains(machine_id)
}

/// The status fallback, with the synthetic reference removed.
fn image_ref_from_status_for(json: &str, machine_id: &str) -> Option<String> {
    image_ref_from_status(json)
        .filter(|reference| !is_synthetic_reference_for(reference, machine_id))
}

fn deployed_image_ref() -> Option<String> {
    booted_origin_image_ref().or_else(|| {
        let output = Command::new(bootc_command())
            .args(["status", "--json"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let machine_id = fs::read_to_string("/etc/machine-id").unwrap_or_default();
        image_ref_from_status_for(&String::from_utf8_lossy(&output.stdout), &machine_id)
    })
}

impl SignatureCheck {
    /// Build the check from the environment, applying the defaults baked into
    /// a release image. `AURORA_IMAGE_REF` remains the mirror/test override;
    /// otherwise the deployment's own image reference wins over the baked-in
    /// default so a locally installed or mirrored system verifies what bootc
    /// will actually download.
    pub fn from_env() -> Self {
        let image = env::var("AURORA_IMAGE_REF")
            .ok()
            .or_else(deployed_image_ref)
            .unwrap_or_else(|| DEFAULT_IMAGE_REF.to_string());
        Self::for_image(image)
    }

    fn for_image(image: String) -> Self {
        Self {
            image,
            key: env::var_os("AURORA_COSIGN_KEY")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(DEFAULT_COSIGN_KEY)),
            cosign: env::var_os("AURORA_COSIGN")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("cosign")),
            insecure: env::var_os("AURORA_COSIGN_INSECURE").is_some(),
        }
    }

    /// Run the verification. The pinned key must exist: a missing key is a
    /// configuration error, not a reason to trust the image.
    pub fn run(&self) -> Result<()> {
        self.run_with_channel(None)
    }

    fn run_with_channel(&self, channel: Option<&str>) -> Result<()> {
        if !self.key.is_file() {
            bail!(
                "no signature key at {} (set AURORA_COSIGN_KEY for a development image)",
                self.key.display()
            );
        }
        let mut command = Command::new(&self.cosign);
        command.arg("verify").arg("--key").arg(&self.key);
        if let Some(channel) = channel {
            command
                .arg("-a")
                .arg(format!("org.aurora.update-channel={channel}"));
        }
        if self.insecure {
            command.arg("--allow-http-registry");
            command.arg("--allow-insecure-registry");
        }
        let output = command
            .arg(&self.image)
            .output()
            .with_context(|| format!("running {}", self.cosign.display()))?;
        if output.status.success() {
            return Ok(());
        }
        let message = first_line(&output.stderr)
            .or_else(|| first_line(&output.stdout))
            .unwrap_or_else(|| format!("cosign exited with {}", output.status));
        bail!("{message}");
    }
}

fn verify_image_signature(bootc: &Path) -> Result<Option<ReleaseUpdate>> {
    if let Some(update) = ReleaseUpdate::load(Path::new(RELEASE_UPDATE_REF))? {
        let status = Command::new(bootc).args(["status", "--json"]).output()?;
        update.check_origin(&status)?;
        SignatureCheck::for_image(update.reference.clone())
            .run_with_channel(Some(&update.channel))?;
        return Ok(Some(update));
    }
    if cfg!(debug_assertions) && env::var_os("AURORA_SKIP_SIGNATURE").is_some() {
        return Ok(None);
    }
    SignatureCheck::from_env().run()?;
    Ok(None)
}

fn spawn_reboot() {
    if let Some(program) = env::var_os("AURORA_REBOOT") {
        let _ = Command::new(program).spawn();
    } else {
        let _ = Command::new("systemctl").arg("reboot").spawn();
    }
}

/// Write the staged deployment into the bootloader before rebooting.
///
/// `ostree-finalize-staged.service` normally does this at shutdown, but it
/// remounts `/boot` read-write and that fails when `/boot` is a bind mount
/// from the root filesystem (the layout `bootc install to-disk` produced on
/// this image). The shutdown unit then leaves the staged deployment
/// unbootable and the machine comes back on the old image. Finalizing here,
/// while `/boot` is writable, makes `Apply` actually switch deployments.
fn finalize_staged() -> Result<()> {
    let output = Command::new("ostree")
        .args(["admin", "finalize-staged"])
        .output()
        .context("running ostree admin finalize-staged")?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let message = stderr.lines().last().unwrap_or("ostree failed");
    bail!("{message}");
}

async fn caller_uid(connection: &Connection, header: &Header<'_>) -> fdo::Result<u32> {
    let sender = header
        .sender()
        .ok_or_else(|| fdo::Error::AccessDenied("no caller identity".into()))?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetConnectionUnixUser",
            &(sender.as_str(),),
        )
        .await
        .map_err(|err| fdo::Error::AccessDenied(format!("cannot resolve caller uid: {err}")))?;
    reply
        .body()
        .deserialize()
        .map_err(|err| fdo::Error::AccessDenied(format!("invalid uid reply: {err}")))
}

fn first_line(bytes: &[u8]) -> Option<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

/// Interpret `bootc upgrade --check`.
///
/// The image pins bootc 1.17.6. That version exits 0 for both outcomes and
/// prints the verdict on stdout ("Update available for: …" or "No changes
/// in: …"); older versions used exit 0 for available and 1 for up to date.
/// Parse the text first and fall back to the exit code, so both contracts
/// work. Exit 77 is `EXIT_UNAVAILABLE` (a feature-gated subcommand on this
/// host) and must not be read as "up to date".
fn check_verdict(output: &std::process::Output) -> Option<bool> {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    if text.contains("Update available for:") {
        return Some(true);
    }
    if text.contains("No changes in:") {
        return Some(false);
    }
    match output.status.code() {
        Some(0) => Some(true),
        Some(1) => Some(false),
        _ => None,
    }
}

/// Extract the available image version from `bootc upgrade --check`.
///
/// bootc 1.17.6 prints an indented `Version: <value>` line after
/// `Update available for: …` whenever the remote image carries an OCI version
/// label.
fn check_version(output: &std::process::Output) -> Option<String> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| {
            let value = line.trim().strip_prefix("Version:")?.trim();
            value
                .split_whitespace()
                .next()
                .filter(|version| !version.is_empty())
                .map(str::to_owned)
        })
}

fn load_status(path: &Path) -> Option<UpdateStatus> {
    let text = fs::read_to_string(path).ok()?;
    let mut status: UpdateStatus = serde_json::from_str(&text).ok()?;
    // Earlier releases stored a merged Flatpak result from whichever user
    // logind selected. Its owner is unknown, so keep only the OS state.
    status.flatpak_updates = 0;
    status.flatpak_runtime_updates = 0;
    status.flatpak_checked = false;
    status.apps_phase = None;
    status.apps_message.clear();
    status.flatpak_check_failed = false;
    status.flatpak_message.clear();
    status.download = None;
    status.download_bytes_per_second = None;
    Some(status)
}

fn persist(path: &Path, status: &UpdateStatus) {
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    // StateDirectory is shared with the public Flatpak fonts repository.
    // Keep the file private from creation without changing directory access.
    let Ok(mut temporary) = tempfile::NamedTempFile::new_in(parent) else {
        return;
    };
    if serde_json::to_writer_pretty(&mut temporary, status).is_ok() {
        let _ = temporary.persist(path);
    }
}

/// Wait until the service has no operation in flight (used by the CLI after
/// starting a background download).
pub async fn wait_for_completion(
    connection: &Connection,
    timeout: Duration,
) -> Result<UpdateStatus> {
    wait_for_operation(connection, timeout, false).await
}

pub async fn wait_for_operation(
    connection: &Connection,
    timeout: Duration,
    apps: bool,
) -> Result<UpdateStatus> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let reply = connection
            .call_method(
                Some(SERVICE_NAME),
                OBJECT_PATH,
                Some(INTERFACE),
                "GetStatus",
                &(),
            )
            .await
            .context("querying update status")?;
        let json: String = reply.body().deserialize().context("decoding status")?;
        let status: UpdateStatus = serde_json::from_str(&json).context("parsing status")?;
        let done = if apps {
            status.apps_phase != Some(Phase::Applying)
        } else {
            !matches!(status.phase, Phase::Downloading | Phase::Checking)
        };
        if done {
            return Ok(status);
        }
        if std::time::Instant::now() >= deadline {
            bail!("timed out waiting for the update operation");
        }
        async_io::Timer::after(Duration::from_millis(200)).await;
    }
}

#[zbus::interface(name = "org.aurora.Update1")]
impl UpdateService {
    /// Read-only snapshot as JSON.
    async fn get_status(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<String> {
        let uid = caller_uid(connection, &header).await?;
        Ok(self.inner.status_json_for(uid))
    }

    async fn check_system(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<String> {
        let uid = caller_uid(connection, &header).await?;
        self.inner.check_system().await?;
        Ok(self.inner.status_json_for(uid))
    }

    async fn check_apps(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<String> {
        let uid = caller_uid(connection, &header).await?;
        self.inner.check_flatpak_updates(uid).await?;
        Ok(self.inner.status_json_for(uid))
    }

    /// Combined check for existing command-line clients.
    async fn check(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<String> {
        let uid = caller_uid(connection, &header).await?;
        let (result, apps) = futures_lite::future::zip(
            self.inner.check_system(),
            self.inner.check_flatpak_updates(uid),
        )
        .await;
        result?;
        apps?;
        Ok(self.inner.status_json_for(uid))
    }

    async fn download(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<String> {
        self.inner
            .authorize(connection, &header, "download")
            .await?;
        let uid = caller_uid(connection, &header).await?;
        // Keep GetStatus responsive while cosign checks the channel. Preserve
        // Download's existing error response on a rejected signature.
        let inner = self.inner.clone();
        let (send, recv) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = send.send_blocking(inner.start_download());
        });
        recv.recv()
            .await
            .map_err(|_| fdo::Error::Failed("download worker stopped".into()))??;
        Ok(self.inner.status_json_for(uid))
    }

    async fn stage(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<String> {
        self.inner.authorize(connection, &header, "stage").await?;
        let uid = caller_uid(connection, &header).await?;
        let phase = self.inner.status.lock().unwrap().phase;
        match phase {
            Phase::Staged => Ok(self.inner.status_json_for(uid)),
            Phase::Downloading => Err(fdo::Error::Failed("download is still running".to_string())),
            _ => Err(fdo::Error::Failed(
                "no downloaded update to stage".to_string(),
            )),
        }
    }

    async fn apply(
        &self,
        reboot: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<String> {
        self.inner.authorize(connection, &header, "apply").await?;
        let uid = caller_uid(connection, &header).await?;
        self.inner.apply(reboot)?;
        Ok(self.inner.status_json_for(uid))
    }

    /// Update Flatpak applications and runtimes in place. This is separate from
    /// `Apply`, which reboots into a staged OS image; app updates never reboot.
    async fn apply_apps(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<String> {
        self.inner
            .authorize(connection, &header, "apply-apps")
            .await?;
        let uid = caller_uid(connection, &header).await?;
        self.inner.start_apps(uid)?;
        Ok(self.inner.status_json_for(uid))
    }

    /// Start a transaction for one exact app ref. A user ref belongs to the
    /// D-Bus caller, even when a different account owns the active seat.
    async fn apply_app(
        &self,
        user_install: bool,
        reference: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<u64> {
        let reference = aurora_apps::store::app_ref(reference)
            .ok_or_else(|| fdo::Error::InvalidArgs("expected an application ref".into()))?;
        self.inner
            .authorize(connection, &header, "apply-app")
            .await?;
        let uid = caller_uid(connection, &header).await?;
        self.inner.start_app(uid, user_install, reference)
    }

    /// Keep the app-only protocol strict. Components use the same authorization,
    /// user identity, transaction gate and per-caller result queue.
    async fn apply_runtime(
        &self,
        user_install: bool,
        reference: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<u64> {
        let reference = aurora_apps::store::runtime_ref(reference)
            .ok_or_else(|| fdo::Error::InvalidArgs("expected a runtime ref".into()))?;
        self.inner
            .authorize(connection, &header, "apply-runtime")
            .await?;
        let uid = caller_uid(connection, &header).await?;
        self.inner.start_app(uid, user_install, reference)
    }

    /// `(running, percent or -1, error)`, scoped to the requesting account.
    async fn get_app_update(
        &self,
        serial: u64,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<(bool, i16, String)> {
        let uid = caller_uid(connection, &header).await?;
        self.inner
            .app_results
            .lock()
            .unwrap()
            .iter()
            .find(|state| state.serial == serial && state.uid == uid)
            .map(|state| (state.running, state.percent, state.error.clone()))
            .ok_or_else(|| fdo::Error::Failed("application update is no longer available".into()))
    }

    async fn rollback(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<String> {
        self.inner
            .authorize(connection, &header, "rollback")
            .await?;
        let uid = caller_uid(connection, &header).await?;
        self.inner.rollback()?;
        Ok(self.inner.status_json_for(uid))
    }

    async fn cancel(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<String> {
        self.inner.authorize(connection, &header, "cancel").await?;
        let uid = caller_uid(connection, &header).await?;
        self.inner.cancel()?;
        Ok(self.inner.status_json_for(uid))
    }

    #[zbus(signal)]
    async fn state_changed(signal_emitter: &SignalEmitter<'_>, status: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn progress(
        signal_emitter: &SignalEmitter<'_>,
        progress: f64,
        message: &str,
    ) -> zbus::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::OnceLock;

    #[test]
    fn update_state_is_private_but_keeps_the_flatpak_repo_accessible() {
        let root = tempfile::tempdir().unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let path = root.path().join("update-status.json");
        persist(&path, &UpdateStatus::default());
        assert_eq!(
            root.path().metadata().unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn startup_refreshes_the_booted_version_without_consuming_pending_updates() {
        let mut status = UpdateStatus::default();
        let mut host =
            serde_json::json!({"status":{"booted":{"image":{"version":"44.20261227.0"}}}});
        assert!(refresh_deployment(&mut status, &host));
        assert_eq!(status.current.as_deref(), Some("44.20261227.0"));
        assert!(!refresh_deployment(&mut status, &host));
        status.phase = Phase::Staged;
        status.staged = Some("v3".into());
        host["status"]["staged"] = serde_json::json!({"image":{"version":"v3"}});
        host["status"]["booted"] = serde_json::json!({"image":{"version":null},"version":"v2"});
        assert!(refresh_deployment(&mut status, &host));
        assert!(!refresh_deployment(&mut status, &serde_json::json!({})));
        assert_eq!(status.current.as_deref(), Some("v2"));
        assert_eq!(status.staged.as_deref(), Some("v3"));
        assert_eq!(status.phase, Phase::Staged);
    }

    #[test]
    fn restart_waits_for_bootc_and_reports_a_missed_deployment() {
        let mut status = UpdateStatus {
            phase: Phase::Rebooting,
            current: Some("v1".into()),
            staged: Some("v2".into()),
            progress: 1.0,
            ..UpdateStatus::default()
        };
        let mut host = serde_json::json!({"status":{"booted":{"version":"v1"}}});
        assert!(!reconcile_deployment(&mut status, &host));
        host["status"]["staged"] = serde_json::Value::Null;
        host["status"]["rollbackQueued"] = true.into();
        assert!(!reconcile_deployment(&mut status, &host));
        host["status"]["rollbackQueued"] = false.into();
        host["spec"]["bootOrder"] = "rollback".into();
        assert!(!reconcile_deployment(&mut status, &host));
        assert_eq!(status.phase, Phase::Rebooting);
        host["spec"]["bootOrder"] = "default".into();
        assert!(reconcile_deployment(&mut status, &host));
        assert_eq!(status.phase, Phase::Failed);
        assert_eq!(status.current.as_deref(), Some("v1"));
        assert!(status.staged.is_none());
        assert_eq!(status.progress, 0.0);
    }

    #[test]
    fn release_updates_require_the_installed_channel_and_a_staged_digest() {
        use std::os::unix::process::ExitStatusExt;

        let repository = "ghcr.io/whitecostume/aurora";
        let channels = [
            "latest",
            "beta",
            "latest-nvidia-580",
            "beta-nvidia-580",
            "latest-nvidia-open",
            "beta-nvidia-open",
            "latest-virtualbox",
            "beta-virtualbox",
        ];
        for channel in channels {
            let update = ReleaseUpdate::from_reference(&format!("{repository}:{channel}")).unwrap();
            assert_eq!(update.channel, channel);
            let digest = format!("sha256:{}", "a".repeat(64));
            let mut status = serde_json::json!({
                "spec": { "image": { "image": update.reference, "transport": "registry" } },
                "status": {
                    "booted": { "image": { "image": { "image": "ghcr.io/machine-id/aurora:build-1" } } },
                    "staged": { "image": { "imageDigest": digest } }
                }
            });
            let output = |status: &serde_json::Value| std::process::Output {
                status: std::process::ExitStatus::from_raw(0),
                stdout: serde_json::to_vec(status).unwrap(),
                stderr: Vec::new(),
            };

            let data = update.check_origin(&output(&status)).unwrap();
            assert_eq!(
                update.staged_image(&data).unwrap(),
                Some(format!("{repository}@{digest}"))
            );
            for other in channels.into_iter().filter(|other| *other != channel) {
                status["spec"]["image"]["image"] = format!("{repository}:{other}").into();
                assert!(update.check_origin(&output(&status)).is_err());
            }
            status["spec"]["image"]["image"] = update.reference.clone().into();
            status["spec"]["image"]["transport"] = "oci".into();
            assert!(update.check_origin(&output(&status)).is_err());
            status["status"]["staged"]["image"]["imageDigest"] = "sha256:invalid".into();
            assert!(update.staged_image(&status).is_err());
            status["status"]["staged"] = serde_json::Value::Null;
            assert_eq!(update.staged_image(&status).unwrap(), None);
        }
        assert!(
            ReleaseUpdate::from_reference(&format!("{repository}:latest-nvidia-unknown")).is_err()
        );
    }

    #[test]
    fn status_round_trips_through_json() {
        let status = UpdateStatus {
            phase: Phase::Staged,
            current: Some("v1".to_string()),
            available: Some("v2".to_string()),
            staged: Some("v2".to_string()),
            update_available: true,
            flatpak_updates: 2,
            flatpak_runtime_updates: 0,
            flatpak_checked: true,
            apps_phase: None,
            apps_message: String::new(),
            flatpak_check_failed: true,
            flatpak_message: "2 application updates".to_string(),
            progress: 1.0,
            download: None,
            download_bytes_per_second: None,
            message: "Update staged".to_string(),
            last_checked: Some(42),
        };
        let json = status.json();
        assert!(json.contains("\"phase\":\"staged\""));
        let parsed: UpdateStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.phase, Phase::Staged);
        assert_eq!(parsed.available.as_deref(), Some("v2"));
        assert_eq!(parsed.staged.as_deref(), Some("v2"));
        assert_eq!(parsed.last_checked, Some(42));
        assert_eq!(parsed.flatpak_updates, 2);
        assert!(parsed.flatpak_check_failed);
    }

    #[test]
    fn older_status_json_defaults_the_flatpak_fields() {
        let parsed: UpdateStatus = serde_json::from_str(r#"{"phase":"idle"}"#).unwrap();
        assert_eq!(parsed.flatpak_updates, 0);
        assert!(!parsed.flatpak_check_failed);
        assert_eq!(parsed.flatpak_message, "");
    }

    #[test]
    fn flatpak_check_counts_and_errors_belong_to_the_authenticated_uid() {
        let service = UpdateService::new(BusKind::Session);
        *service.inner.status.lock().unwrap() = UpdateStatus {
            current: Some("v1".into()),
            ..UpdateStatus::default()
        };
        let mut checks = service.inner.flatpak_checks.lock().unwrap();
        checks.system = Some(Ok([
            "app/org.example.Test/x86_64/stable".into(),
            "runtime/org.example.Platform/x86_64/25.08".into(),
        ]
        .into()));
        checks.users.insert(
            1000,
            Ok((0..4)
                .map(|i| format!("app/org.example.Test{i}/x86_64/stable"))
                .collect()),
        );
        checks.users.insert(1001, Err("private remote name".into()));
        drop(checks);

        let status_for = |uid| -> UpdateStatus {
            serde_json::from_str(&service.inner.status_json_for(uid)).unwrap()
        };
        assert_eq!(status_for(1000).flatpak_updates, 6);
        assert_eq!(status_for(1000).flatpak_runtime_updates, 1);
        let failed = status_for(1001);
        assert_eq!(failed.flatpak_updates, 2);
        assert!(failed.flatpak_check_failed);
        assert_eq!(failed.flatpak_message, "user: private remote name");
        let unfamiliar = status_for(1002);
        assert_eq!(unfamiliar.current.as_deref(), Some("v1"));
        assert_eq!(unfamiliar.flatpak_updates, 2);
        assert!(!unfamiliar.flatpak_check_failed);

        let broadcast = service.inner.status_json();
        let public: UpdateStatus = serde_json::from_str(&broadcast).unwrap();
        assert_eq!(public.current.as_deref(), Some("v1"));
        assert_eq!(public.flatpak_updates, 0);
        assert!(!public.flatpak_check_failed);
        assert!(public.flatpak_message.is_empty());
    }

    #[test]
    fn a_legacy_status_keeps_os_state_and_drops_unattributed_flatpak_results() {
        let directory =
            std::env::temp_dir().join(format!("aurora-update-state-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("status.json");
        let legacy = UpdateStatus {
            staged: Some("v2".into()),
            phase: Phase::Staged,
            flatpak_updates: 2,
            flatpak_runtime_updates: 0,
            flatpak_checked: true,
            apps_phase: None,
            apps_message: String::new(),
            flatpak_check_failed: true,
            flatpak_message: "previous user diagnostics".into(),
            ..UpdateStatus::default()
        };
        persist(&path, &legacy);
        let status = load_status(&path).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(directory).unwrap();
        assert_eq!(status.phase, Phase::Staged);
        assert_eq!(status.staged.as_deref(), Some("v2"));
        assert_eq!(status.flatpak_updates, 0);
        assert!(!status.flatpak_check_failed);
        assert!(status.flatpak_message.is_empty());
    }

    #[test]
    fn the_deployed_image_reference_is_read_from_bootc_status() {
        let json = r#"{
            "apiVersion": "v1",
            "status": {
                "booted": {
                    "image": {
                        "image": "localhost:5000/aurora:latest",
                        "version": "v1"
                    }
                },
                "staged": null
            }
        }"#;
        assert_eq!(
            image_ref_from_status(json).as_deref(),
            Some("localhost:5000/aurora:latest")
        );
        // Other bootc versions name the field `reference`.
        assert_eq!(
            image_ref_from_status(
                r#"{"status":{"booted":{"image":{"reference":"quay.io/example/os:1"}}}}"#
            )
            .as_deref(),
            Some("quay.io/example/os:1")
        );
        assert_eq!(image_ref_from_status("{}"), None);
    }

    #[test]
    fn the_booted_origin_is_named_by_the_deployment_checksum_and_serial() {
        let json = r#"{
            "status": {
                "booted": {
                    "ostree": {
                        "checksum": "68790656aba65d8a717ce7520c2ad7",
                        "stateroot": "default"
                    }
                }
            }
        }"#;
        assert_eq!(
            booted_origin_path(json),
            Some(PathBuf::from(
                "/ostree/deploy/default/deploy/68790656aba65d8a717ce7520c2ad7.0.origin"
            ))
        );
        // A switch that deploys the same commit again bumps the serial; the
        // origin file follows it.
        let serial_one = r#"{
            "status": {
                "booted": {
                    "ostree": {
                        "checksum": "881d78f8ff2fb8270f504f476bbc99a6c259f894821f93c076e4b004103f1b85",
                        "stateroot": "default",
                        "deploySerial": 1
                    }
                }
            }
        }"#;
        assert_eq!(
            booted_origin_path(serial_one),
            Some(PathBuf::from(
                "/ostree/deploy/default/deploy/881d78f8ff2fb8270f504f476bbc99a6c259f894821f93c076e4b004103f1b85.1.origin"
            ))
        );
        assert_eq!(booted_origin_path("{}"), None);
    }

    /// The origin is authoritative: a synthetic `bootc status` reference must
    /// not replace the registry the system actually upgrades from.
    #[test]
    fn the_origin_container_image_reference_wins() {
        let origin = "[origin]\nref=10.0.2.2:5000/aurora:latest\ncontainer-image-reference=ostree-unverified-registry:10.0.2.2:5000/aurora:latest\n";
        assert_eq!(
            image_ref_from_origin(origin).as_deref(),
            Some("10.0.2.2:5000/aurora:latest")
        );
        assert_eq!(
            image_ref_from_origin(
                "[origin]\ncontainer-image-reference=unverified-registry:10.0.2.2:5000/aurora:latest\n"
            )
            .as_deref(),
            Some("10.0.2.2:5000/aurora:latest")
        );
        assert_eq!(
            image_ref_from_origin(
                "[origin]\ncontainer-image-reference=registry:quay.io/example/os:1\n"
            )
            .as_deref(),
            Some("quay.io/example/os:1")
        );
        assert_eq!(image_ref_from_origin("[origin]\nref=foo\n"), None);
    }

    #[test]
    fn the_synthetic_status_reference_is_rejected() {
        let machine_id = "0123456789abcdef0123456789abcdef";
        let synthetic = format!(
            r#"{{"status":{{"booted":{{"image":{{"image":"ghcr.io/{machine_id}/aurora:latest"}}}}}}}}"#
        );
        assert_eq!(image_ref_from_status_for(&synthetic, machine_id), None);
        assert!(image_ref_from_status_for(&synthetic, "other-host").is_some());

        let real =
            r#"{"status":{"booted":{"image":{"image":"ghcr.io/whitecostume/aurora:latest"}}}}"#;
        assert_eq!(
            image_ref_from_status_for(real, machine_id).as_deref(),
            Some("ghcr.io/whitecostume/aurora:latest")
        );
    }

    #[test]
    fn an_empty_machine_id_does_not_hide_every_reference() {
        assert!(!is_synthetic_reference_for("ghcr.io/x/aurora:latest", ""));
        assert!(!is_synthetic_reference_for(
            "ghcr.io/x/aurora:latest",
            "   "
        ));
    }

    #[test]
    fn the_applying_phase_serializes_lowercase() {
        let status = UpdateStatus {
            phase: Phase::Applying,
            message: "Updating applications".to_string(),
            ..UpdateStatus::default()
        };
        assert!(status.json().contains("\"phase\":\"applying\""));
    }

    #[test]
    fn installs_are_updated_with_the_matching_installation_flag() {
        if effective_uid() == 0 {
            // As root the user path is wrapped in runuser; that shape is
            // covered by the integration test.
            return;
        }
        let service = UpdateService::new(BusKind::Session);
        let user = SessionUser {
            name: "aurora".to_string(),
            uid: 1000,
            home: PathBuf::from("/home/aurora"),
        };
        let (program, args) = service
            .inner
            .flatpak_invocation(&["update", "-y", "--noninteractive"], true, Some(&user))
            .unwrap();
        assert_eq!(program, flatpak_command());
        let args: Vec<String> = args
            .into_iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args.first().map(String::as_str), Some("--user"));
        assert!(args.iter().any(|argument| argument == "update"));

        let (_, system_args) = service
            .inner
            .flatpak_invocation(&["update", "-y"], false, None)
            .unwrap();
        assert_eq!(
            system_args
                .first()
                .map(|argument| argument.to_string_lossy().into_owned())
                .as_deref(),
            Some("--system")
        );
    }

    #[test]
    fn flatpak_user_installation_is_resolved_from_the_supplied_uid() {
        assert!(flatpak_user(u32::MAX).is_err());
        match flatpak_user(effective_uid()).unwrap() {
            Some(user) => {
                assert_eq!(user.uid, effective_uid());
                assert!(!user.name.is_empty());
                assert!(user.home.is_absolute());
            }
            None => assert_ne!(effective_uid(), 0),
        }
    }

    /// The fake `cosign` programs the signature tests execute.
    ///
    /// Writing a script and then running it is racy in a process whose other
    /// test threads spawn: `fork` copies the script's open write descriptor
    /// into another test's child, and our `exec` then fails with `ETXTBSY`
    /// ("Text file busy"). CI hit exactly that. Every script is therefore
    /// written once, before any of these tests spawn anything, and never
    /// rewritten; `OnceLock` blocks the other test threads until the files
    /// are closed.
    struct CosignFixture {
        key: PathBuf,
        accept: PathBuf,
        reject: PathBuf,
        record_args: PathBuf,
        args: PathBuf,
        bootc: PathBuf,
    }

    fn cosign_fixture() -> &'static CosignFixture {
        static FIXTURE: OnceLock<CosignFixture> = OnceLock::new();
        FIXTURE.get_or_init(|| {
            let directory =
                std::env::temp_dir().join(format!("aurora-cosign-{}", std::process::id()));
            fs::create_dir_all(&directory).unwrap();
            let key = directory.join("cosign.pub");
            fs::write(&key, "not a real key").unwrap();
            let accept = directory.join("cosign-accept");
            fs::write(&accept, "#!/bin/sh\necho 'Verified OK'\nexit 0\n").unwrap();
            let reject = directory.join("cosign-reject");
            fs::write(
                &reject,
                "#!/bin/sh\necho 'no matching signatures' >&2\nexit 1\n",
            )
            .unwrap();
            let args = directory.join("args");
            let record_args = directory.join("cosign-record-args");
            fs::write(
                &record_args,
                format!(
                    "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nexit 0\n",
                    args.display()
                ),
            )
            .unwrap();
            let bootc = directory.join("bootc");
            fs::write(
                &bootc,
                r#"#!/bin/sh
set -eu
dir=${0%/*}
if [ "$1" = upgrade ]; then
    case "$2" in
        --download-only) printf '%s\n' "upgrade --download-only" >> "$dir/calls";;
        *) printf '%s\n' "upgrade" >> "$dir/calls";;
    esac
    for fd do :; done
    printf '%s\n' '{"type":"ProgressBytes","task":"pulling","bytes":80,"bytesTotal":100}' > "/proc/self/fd/$fd"
else
    printf '%s\n' "$*" >> "$dir/calls"
fi
case "$1 ${2:-} ${3:-}" in
    'image cmd list')
        case "$(cat "$dir/mode")" in
            present) printf '%s\n' "$6";;
            other-tag) printf '%s\n' "ghcr.io/whitecostume/aurora:latest";;
            list-fails) echo 'cannot open storage' >&2; exit 1;;
        esac
        ;;
    'image cmd pull')
        case "$(cat "$dir/mode")" in
            pull-fails)
                # Invalid bytes in an earlier diagnostic must not close stderr.
                printf '\377\nregistry unavailable\n' >&2
                exit 1
                ;;
            block)
                sleep 10 &
                touch "$dir/blocked"
                wait
                ;;
            closed-pipes)
                exec 1>&- 2>&-
                touch "$dir/blocked"
                exec sleep 10
                ;;
        esac
        ;;
    upgrade\ *)
        printf '%s\n' 'Downloading 80%' 'Downloading 20%'
        ;;
    *) exit 2;;
esac
"#,
            )
            .unwrap();
            for script in [&accept, &reject, &record_args, &bootc] {
                fs::set_permissions(script, fs::Permissions::from_mode(0o755)).unwrap();
            }
            CosignFixture {
                key,
                accept,
                reject,
                record_args,
                args,
                bootc,
            }
        })
    }

    fn download_fixture(name: &str) -> (Arc<Inner>, PathBuf) {
        let fixture = cosign_fixture();
        let directory = fixture
            .bootc
            .parent()
            .unwrap()
            .join(format!("{name}-{}", now_seconds()));
        fs::create_dir(&directory).unwrap();
        let bootc = directory.join("bootc");
        fs::hard_link(&fixture.bootc, &bootc).unwrap();
        let state_path = directory.join("status.json");
        fs::write(directory.join("mode"), name).unwrap();
        let mut service = UpdateService::new(BusKind::Session);
        let inner = Arc::get_mut(&mut service.inner).unwrap();
        inner.bootc = bootc;
        inner.state_path = state_path;
        *inner.status.get_mut().unwrap() = UpdateStatus {
            phase: Phase::Downloading,
            ..UpdateStatus::default()
        };
        inner.busy.store(true, Ordering::SeqCst);
        (service.inner, directory)
    }

    const PARALLEL_TEST_REF: &str = "ghcr.io/whitecostume/aurora:beta-nvidia-580";
    const LIST_PARALLEL_TEST_REF: &str = "image cmd list --format {{.Repository}}:{{.Tag}} ghcr.io/whitecostume/aurora:beta-nvidia-580";
    const PULL_PARALLEL_TEST_REF: &str =
        "image cmd pull ghcr.io/whitecostume/aurora:beta-nvidia-580";

    #[test]
    fn release_download_seeds_only_the_selected_tag_and_reuses_it_on_the_next_run() {
        let update = ReleaseUpdate::from_reference(PARALLEL_TEST_REF).unwrap();
        for (mode, expected) in [
            (
                "other-tag",
                vec![
                    LIST_PARALLEL_TEST_REF,
                    PULL_PARALLEL_TEST_REF,
                    "upgrade --download-only",
                ],
            ),
            (
                "present",
                vec![LIST_PARALLEL_TEST_REF, "upgrade --download-only"],
            ),
        ] {
            let (inner, directory) = download_fixture(mode);
            inner.download_image(Some(&update), true).unwrap();
            let calls = fs::read_to_string(directory.join("calls")).unwrap();
            assert_eq!(calls.lines().collect::<Vec<_>>(), expected);
            assert_eq!(inner.status.lock().unwrap().progress, 0.8);
        }
    }

    #[test]
    fn concurrent_layer_download_requires_both_an_opt_in_and_a_release_update() {
        let update = ReleaseUpdate::from_reference(PARALLEL_TEST_REF).unwrap();
        for (mode, update, parallel, expected) in [
            (
                "disabled",
                Some(&update),
                false,
                "upgrade --download-only\n",
            ),
            ("unmanaged", None, true, "upgrade\n"),
        ] {
            let (inner, directory) = download_fixture(mode);
            inner.download_image(update, parallel).unwrap();
            assert_eq!(
                fs::read_to_string(directory.join("calls")).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn failed_storage_query_or_parallel_pull_does_not_upgrade() {
        let update = ReleaseUpdate::from_reference(PARALLEL_TEST_REF).unwrap();
        for (mode, message, expected) in [
            (
                "list-fails",
                "cannot open storage",
                vec![LIST_PARALLEL_TEST_REF],
            ),
            (
                "pull-fails",
                "registry unavailable",
                vec![LIST_PARALLEL_TEST_REF, PULL_PARALLEL_TEST_REF],
            ),
        ] {
            let (inner, directory) = download_fixture(mode);
            let error = inner.download_image(Some(&update), true).unwrap_err();
            assert!(error.to_string().contains(message), "{error}");
            let calls = fs::read_to_string(directory.join("calls")).unwrap();
            assert_eq!(calls.lines().collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn cancellation_stops_the_parallel_pull_and_prevents_staging() {
        for mode in ["block", "closed-pipes"] {
            let (inner, directory) = download_fixture(mode);
            let worker = Arc::clone(&inner);
            let thread = std::thread::spawn(move || {
                let update = ReleaseUpdate::from_reference(PARALLEL_TEST_REF).unwrap();
                worker.download_worker(Some(update), true);
            });
            let blocked = directory.join("blocked");
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while !blocked.exists() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(blocked.exists(), "{mode}: pull did not start");
            inner.cancel().unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !thread.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(thread.is_finished(), "{mode}: cancelled pull did not exit");
            thread.join().unwrap();
            assert_eq!(inner.status.lock().unwrap().phase, Phase::Idle);
            assert!(!inner.busy.load(Ordering::SeqCst));
            let calls = fs::read_to_string(directory.join("calls")).unwrap();
            assert_eq!(
                calls.lines().collect::<Vec<_>>(),
                [LIST_PARALLEL_TEST_REF, PULL_PARALLEL_TEST_REF]
            );
        }
    }

    /// A verification without the pinned key must fail rather than trust
    /// the image, and the error must name the missing file.
    #[test]
    fn a_missing_key_is_a_configuration_error() {
        // Initialize the shared scripts before this test forks: a child forked
        // while they are being written would hold the descriptor open and make
        // a concurrent exec fail with ETXTBSY.
        cosign_fixture();
        let check = SignatureCheck {
            image: "example.invalid/aurora:test".to_string(),
            key: PathBuf::from("/nonexistent/aurora-cosign.pub"),
            cosign: PathBuf::from("/bin/true"),
            insecure: false,
        };
        let error = check.run().unwrap_err().to_string();
        assert!(error.contains("no signature key"), "{error}");
    }

    /// A failing cosign must surface its own message, not a generic status.
    #[test]
    fn a_rejected_signature_reports_cosign_output() {
        let fixture = cosign_fixture();
        let check = SignatureCheck {
            image: "example.invalid/aurora:test".to_string(),
            key: fixture.key.clone(),
            cosign: fixture.reject.clone(),
            insecure: false,
        };
        let error = check.run().unwrap_err().to_string();
        assert!(error.contains("no matching signatures"), "{error}");
    }

    /// The success path is exactly "cosign exit 0".
    #[test]
    fn an_accepted_signature_is_ok() {
        let fixture = cosign_fixture();
        let check = SignatureCheck {
            image: "example.invalid/aurora:test".to_string(),
            key: fixture.key.clone(),
            cosign: fixture.accept.clone(),
            insecure: false,
        };
        check.run().unwrap();
    }

    /// A local test registry is reached over HTTP, so cosign needs its
    /// explicit insecure flags; a normal release must not send them.
    #[test]
    fn insecure_registries_pass_the_cosign_flags() {
        let fixture = cosign_fixture();
        let mut check = SignatureCheck {
            image: "example.invalid/aurora:test".to_string(),
            key: fixture.key.clone(),
            cosign: fixture.record_args.clone(),
            insecure: true,
        };
        check.run_with_channel(Some("latest-nvidia-580")).unwrap();
        let args = fs::read_to_string(&fixture.args).unwrap();
        assert!(args.contains("--allow-http-registry"), "{args}");
        assert!(args.contains("--allow-insecure-registry"), "{args}");
        assert!(args.contains("org.aurora.update-channel=latest-nvidia-580"));
        assert!(args.contains("example.invalid/aurora:test"), "{args}");

        check.insecure = false;
        check.run().unwrap();
        let args = fs::read_to_string(&fixture.args).unwrap();
        assert!(!args.contains("--allow-http-registry"), "{args}");
        assert!(!args.contains("--allow-insecure-registry"), "{args}");
        assert!(!args.contains("org.aurora.update-channel="));
    }

    #[test]
    fn missing_fields_load_with_defaults() {
        let parsed: UpdateStatus = serde_json::from_str("{\"phase\":\"failed\"}").unwrap();
        assert_eq!(parsed.phase, Phase::Failed);
        assert_eq!(parsed.progress, 0.0);
        assert!(parsed.current.is_none());
    }

    #[test]
    fn the_bootc_check_contract_is_pinned_to_the_image_version() {
        use std::os::unix::process::ExitStatusExt;

        let output = |code: i32, stdout: &str, stderr: &str| std::process::Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
        };
        // bootc 1.17.6 (the pinned image version) exits 0 for both outcomes.
        assert_eq!(
            check_verdict(&output(0, "Update available for: ghcr.io/x\n", "")),
            Some(true)
        );
        assert_eq!(
            check_verdict(&output(0, "No changes in: ghcr.io/x\n", "")),
            Some(false)
        );
        // Older bootc: the exit code alone carries the verdict.
        assert_eq!(check_verdict(&output(0, "", "")), Some(true));
        assert_eq!(check_verdict(&output(1, "", "")), Some(false));
        // 77 is EXIT_UNAVAILABLE (feature-gated subcommand), and a usage
        // error is a failure — neither may be read as "up to date".
        assert_eq!(check_verdict(&output(77, "", "")), None);
        assert_eq!(check_verdict(&output(2, "", "usage error")), None);

        assert_eq!(
            check_version(&output(
                0,
                "Update available for: ghcr.io/x\n  Version: v0.0.5-beta.12\n  Digest: sha256:abc\n",
                ""
            )),
            Some("v0.0.5-beta.12".to_string())
        );
        assert_eq!(
            check_version(&output(
                0,
                "Update available for: ghcr.io/x\n  Version: v0.0.5-beta.12 (2026-12-29T00:00:00Z)\n",
                ""
            )),
            Some("v0.0.5-beta.12".to_string())
        );
        assert_eq!(
            check_version(&output(
                0,
                "Update available for: ghcr.io/x\n  Version:   \n",
                ""
            )),
            None
        );
        assert_eq!(
            check_version(&output(0, "Update available for: ghcr.io/x\n", "")),
            None
        );
    }
}
