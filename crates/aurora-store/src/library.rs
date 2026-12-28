use std::{
    collections::{BTreeSet, HashMap},
    env,
    process::Command,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, SystemTime},
};

use aurora_apps::store::{self, InstalledApp, Scope};

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(super) struct Target {
    pub scope: Scope,
    pub reference: String,
}

impl Target {
    pub fn runtime(&self) -> bool {
        self.reference.starts_with("runtime/")
    }
}

impl From<&InstalledApp> for Target {
    fn from(app: &InstalledApp) -> Self {
        Self {
            scope: app.scope,
            reference: app.reference.clone(),
        }
    }
}

struct Snapshot {
    installed: Vec<InstalledApp>,
    runtimes: Vec<InstalledApp>,
    updates: Vec<Target>,
    errors: Vec<(Scope, String, String)>,
}

fn snapshot(online: bool) -> Snapshot {
    let installed = store::installed_scopes();
    let mut runtimes = Vec::new();
    let mut updates = Vec::new();
    let mut errors = Vec::new();
    for scope in [Scope::User, Scope::System] {
        // Query runtime-only origins too, without putting components in Installed.
        let output = Command::new("flatpak")
            .args([scope.flag(), "list", "--runtime", "--columns=ref,origin"])
            .env("LC_ALL", "C")
            .output();
        match output {
            Ok(output) if output.status.success() => {
                for line in String::from_utf8_lossy(&output.stdout).lines() {
                    let Some((raw, origin)) = line.split_once('\t') else {
                        continue;
                    };
                    let raw = raw.strip_prefix("runtime/").unwrap_or(raw);
                    let Some(reference) = store::runtime_ref(&format!("runtime/{raw}")) else {
                        continue;
                    };
                    let id = raw.split('/').next().unwrap().to_owned();
                    runtimes.push(InstalledApp {
                        name: id.clone(),
                        id,
                        scope,
                        reference,
                        origin: origin.into(),
                        version: String::new(),
                    });
                }
            }
            Ok(output) => errors.push((
                scope,
                "Flatpak".into(),
                String::from_utf8_lossy(&output.stderr).trim().into(),
            )),
            Err(err) => errors.push((scope, "Flatpak".into(), err.to_string())),
        }
        // Flatpak lists every enabled remote when no origin is named. A
        // broken remote can fail that entire listing even if no app uses it.
        let origins: BTreeSet<_> = installed
            .iter()
            .chain(&runtimes)
            .filter(|app| app.scope == scope && !app.origin.is_empty())
            .map(|app| app.origin.as_str())
            .collect();
        for origin in origins {
            match updates_from(scope, origin, online) {
                Ok(refs) => updates.extend(
                    installed
                        .iter()
                        .chain(&runtimes)
                        .filter(|app| {
                            app.scope == scope
                                && app.origin == origin
                                && refs.contains(&app.reference)
                        })
                        .map(Target::from),
                ),
                Err(err) => errors.push((scope, origin.to_owned(), err)),
            }
        }
    }
    Snapshot {
        installed,
        runtimes,
        updates,
        errors,
    }
}

fn updates_from(scope: Scope, origin: &str, online: bool) -> Result<BTreeSet<String>, String> {
    let mut command = Command::new("timeout");
    command.args([
        "--kill-after=2s",
        "20s",
        "flatpak",
        scope.flag(),
        "remote-ls",
        "--updates",
        "--columns=ref",
    ]);
    if !online {
        command.arg("--cached");
    }
    let output = command
        .args(["--", origin])
        .env("LC_ALL", "C")
        .output()
        .map_err(|err| err.to_string())?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        return Err(error
            .lines()
            .find(|line| !line.trim().is_empty())
            .map_or_else(|| output.status.to_string(), str::to_owned));
    }
    Ok(store::pending_refs(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

enum Event {
    Progress(Target, Option<u8>),
    Finished(Target, Result<(), String>),
}

fn apply(target: &Target, progress: impl Fn(Option<u8>)) -> anyhow::Result<()> {
    let connection = if cfg!(debug_assertions)
        && env::var_os("AURORA_UPDATE_BUS").as_deref() == Some("session".as_ref())
    {
        zbus::blocking::Connection::session()?
    } else {
        zbus::blocking::Connection::system()?
    };
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        "org.aurora.Update1",
        "/org/aurora/Update1",
        "org.aurora.Update1",
    )?;
    let serial: u64 = proxy.call(
        if target.runtime() {
            "ApplyRuntime"
        } else {
            "ApplyApp"
        },
        &(target.scope == Scope::User, &target.reference),
    )?;
    loop {
        let (running, percent, error): (bool, i16, String) =
            proxy.call("GetAppUpdate", &(serial,))?;
        if !running {
            anyhow::ensure!(error.is_empty(), "{error}");
            return Ok(());
        }
        progress(u8::try_from(percent).ok());
        thread::sleep(Duration::from_millis(150));
    }
}

#[derive(Default)]
pub(super) struct Library {
    pub installed: Vec<InstalledApp>,
    appimages_mtime: Option<Option<SystemTime>>,
    pub updates: Vec<Target>,
    pub failures: HashMap<Target, String>,
    pub active: HashMap<Target, Option<u8>>,
    pub check_error: Option<String>,
    pub checked: bool,
    pub loaded: bool,
    check: Option<(bool, Receiver<Snapshot>)>,
    events: Option<Receiver<Event>>,
    recheck: Option<bool>,
}

impl Library {
    pub fn runtime_count(&self) -> usize {
        self.updates
            .iter()
            .filter(|target| target.runtime())
            .count()
    }

    pub fn checking(&self) -> bool {
        self.check.is_some()
    }

    pub fn updating(&self) -> bool {
        self.events.is_some()
    }

    pub fn check(&mut self, online: bool) {
        if self.events.is_some() || self.check.is_some() {
            self.recheck = Some(self.recheck.unwrap_or(false) || online);
            return;
        }
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(snapshot(online));
        });
        if online {
            self.checked = false;
            self.check_error = None;
        }
        self.check = Some((online, rx));
    }

    pub fn update(&mut self, mut targets: Vec<Target>) {
        if self.events.is_some() || self.check.is_some() {
            return;
        }
        targets.retain(|target| self.updates.contains(target));
        if targets.is_empty() {
            return;
        }
        for target in &targets {
            self.failures.remove(target);
        }
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for target in targets {
                if tx.send(Event::Progress(target.clone(), None)).is_err() {
                    break;
                }
                let result = apply(&target, |percent| {
                    let _ = tx.send(Event::Progress(target.clone(), percent));
                });
                let denied = result.as_ref().is_err_and(|error| {
                    matches!(error.downcast_ref::<zbus::Error>(), Some(zbus::Error::MethodError(name,..)) if name.as_str()=="org.freedesktop.DBus.Error.AccessDenied")
                });
                if tx
                    .send(Event::Finished(
                        target,
                        result.map_err(|err| err.to_string()),
                    ))
                    .is_err()
                    || denied
                {
                    break;
                }
            }
        });
        self.events = Some(rx);
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some((online, rx)) = &self.check {
            match rx.try_recv() {
                Ok(snapshot) => {
                    let mut updates = snapshot.updates;
                    for target in &self.updates {
                        if !updates.contains(target)
                            && snapshot
                                .installed
                                .iter()
                                .chain(&snapshot.runtimes)
                                .any(|app| {
                                    Target::from(app) == *target
                                        && snapshot.errors.iter().any(|(scope, origin, _)| {
                                            *scope == app.scope && *origin == app.origin
                                        })
                                })
                        {
                            updates.push(target.clone());
                        }
                    }
                    self.failures.retain(|target, _| updates.contains(target));
                    self.installed = snapshot.installed;
                    self.appimages_mtime = None;
                    self.updates = updates;
                    if *online {
                        self.checked = snapshot.errors.is_empty();
                        self.check_error = (!snapshot.errors.is_empty()).then(|| {
                            snapshot
                                .errors
                                .into_iter()
                                .map(|(scope, origin, error)| {
                                    format!("{origin} ({}): {error}", scope.flag())
                                })
                                .collect::<Vec<_>>()
                                .join(" · ")
                        });
                    }
                    self.loaded = true;
                    self.check = None;
                    changed = true;
                }
                Err(TryRecvError::Disconnected) => {
                    self.check = None;
                    changed = true;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.loaded {
            let stamp = aurora_apps::appimage_dir()
                .and_then(|path| path.metadata().ok())
                .and_then(|metadata| metadata.modified().ok());
            if self.appimages_mtime != Some(stamp) {
                self.appimages_mtime = Some(stamp);
                let appimages = store::installed_appimages();
                self.installed
                    .retain(|app| !app.reference.starts_with("appimage/"));
                self.installed.extend(appimages);
                changed = true;
            }
        }
        if let Some(rx) = &self.events {
            loop {
                match rx.try_recv() {
                    Ok(Event::Progress(target, percent)) => {
                        changed |= self.active.insert(target, percent) != Some(percent);
                    }
                    Ok(Event::Finished(target, result)) => {
                        self.active.remove(&target);
                        match result {
                            Ok(()) => self.updates.retain(|pending| pending != &target),
                            Err(error) => {
                                self.failures.insert(target, error);
                            }
                        }
                        changed = true;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.events = None;
                        self.active.clear();
                        self.recheck.get_or_insert(false);
                        changed = true;
                        break;
                    }
                }
            }
        }
        if self.check.is_none()
            && self.events.is_none()
            && let Some(online) = self.recheck.take()
        {
            self.check(online);
        }
        changed
    }
}
