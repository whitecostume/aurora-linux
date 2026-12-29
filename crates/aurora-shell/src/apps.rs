use super::*;

static LAUNCHED_APPS: std::sync::OnceLock<std::sync::Mutex<Vec<(String, u32)>>> =
    std::sync::OnceLock::new();
pub(super) static PROCESS_CHANGE_TX: std::sync::OnceLock<
    smithay_client_toolkit::reexports::calloop::channel::Sender<()>,
> = std::sync::OnceLock::new();

fn launched_apps() -> &'static std::sync::Mutex<Vec<(String, u32)>> {
    LAUNCHED_APPS.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

fn register_launched_child(app_id: &str, pid: u32) {
    launched_apps()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((app_id.to_owned(), pid));
    if let Some(tx) = PROCESS_CHANGE_TX.get() {
        let _ = tx.send(());
    }
}

fn unregister_launched_child(pid: u32) {
    launched_apps()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(_, tracked)| *tracked != pid);
    if let Some(tx) = PROCESS_CHANGE_TX.get() {
        let _ = tx.send(());
    }
}

pub(super) fn session_app_command(path: &Path) -> Command {
    if path != Path::new("/usr/bin/aurora-term") {
        // The manager cleans the entire shell service cgroup on a crash.
        // Move appd itself too: bwrap deliberately dies with its supervisor.
        // Keep inherited environment, stdio and NoNewPrivileges in the scope.
        let managed = path.parent() == Some(Path::new("/usr/bin"))
            || (cfg!(debug_assertions)
                && env::var("AURORA_TEST_USER_MANAGER").as_deref() == Ok("1"));
        if managed
            && matches!(
                path.file_name().and_then(|s| s.to_str()),
                Some(
                    "aurora-files"
                        | "aurora-settings"
                        | "aurora-calendar"
                        | "aurora-store"
                        | "aurora-appd"
                )
            )
        {
            let mut command = Command::new("/usr/bin/systemd-run");
            command
                .args([
                    "--user",
                    "--scope",
                    "--quiet",
                    "--collect",
                    "--property=PartOf=aurora-session.target",
                    "--",
                ])
                .arg(path);
            return command;
        }
        return Command::new(path);
    }

    // The desktop shell runs with NoNewPrivileges. Starting the packaged
    // Terminal as a user-manager service gives its interactive PTY the same
    // privilege rules as a login shell, including password-gated sudo.
    let mut command = Command::new("/usr/bin/systemd-run");
    command.args([
        "--user",
        "--quiet",
        "--wait",
        "--collect",
        "--property=PartOf=aurora-session.target",
        "--property=NoNewPrivileges=no",
        "--property=OOMScoreAdjust=500",
    ]);
    if let Some(display) = env::var_os("WAYLAND_DISPLAY") {
        command.arg("--setenv").arg({
            let mut assignment = std::ffi::OsString::from("WAYLAND_DISPLAY=");
            assignment.push(display);
            assignment
        });
    }
    command.arg("--").arg(path);
    command
}

#[cfg(test)]
#[test]
fn packaged_apps_use_scopes_and_terminal_uses_a_service() {
    let terminal = session_app_command(Path::new("/usr/bin/aurora-term"));
    assert_eq!(terminal.get_program(), "/usr/bin/systemd-run");
    let args: Vec<_> = terminal
        .get_args()
        .map(|arg| arg.to_str().unwrap())
        .collect();
    assert!(args.contains(&"--user"));
    assert!(!args.contains(&"--scope"));
    assert!(args.contains(&"--property=NoNewPrivileges=no"));
    assert!(args.contains(&"--property=PartOf=aurora-session.target"));
    assert!(args.ends_with(&["--", "/usr/bin/aurora-term"]));

    for app in [
        "aurora-files",
        "aurora-settings",
        "aurora-calendar",
        "aurora-store",
        "aurora-appd",
    ] {
        let path = Path::new("/usr/bin").join(app);
        let command = session_app_command(&path);
        assert_eq!(command.get_program(), "/usr/bin/systemd-run");
        assert!(command.get_args().any(|arg| arg == "--scope"));
        assert!(
            command
                .get_args()
                .any(|arg| arg == "--property=PartOf=aurora-session.target")
        );
        assert_eq!(command.get_args().last(), Some(path.as_os_str()));
    }
    for app in ["/usr/bin/other", "/tmp/development/aurora-term"] {
        let command = session_app_command(Path::new(app));
        assert_eq!(command.get_program(), app);
        assert_eq!(command.get_args().len(), 0);
    }
}

impl Shell {
    /// Open a path with whatever claims its MIME type, the same way the file
    /// manager does: `aurora-open` resolves the default handler.
    pub(super) fn open_path(&mut self, path: &std::path::Path) {
        let program = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("aurora-open")))
            .filter(|candidate| candidate.is_file())
            .unwrap_or_else(|| PathBuf::from("aurora-open"));
        match Command::new(program).arg(path).spawn() {
            Ok(child) => eprintln!("launcher opened {} pid={}", path.display(), child.id()),
            Err(err) => eprintln!("could not open {}: {err}", path.display()),
        }
    }

    /// Open files dropped onto a specific Dock application icon.
    ///
    /// First-party apps launch with their sibling binary when present so test
    /// harnesses without system desktop entries work identically; third-party
    /// and desktop apps go through `aurora-open --with <id>` so sandbox rules
    /// and Flatpak/AppImage wrappers are always enforced.
    pub(super) fn open_paths_with_app(&mut self, app_id: &str, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let canonical = chrome::canonical_app_id(app_id);
        match canonical {
            "org.aurora.Editor" => {
                Self::spawn_session_app(canonical, "aurora-editor", |command| {
                    for path in paths {
                        command.arg(path);
                    }
                });
                return;
            }
            "org.aurora.Files" => {
                let target = paths
                    .first()
                    .map(|p| {
                        if p.is_dir() {
                            p.clone()
                        } else {
                            p.parent().unwrap_or(p).to_path_buf()
                        }
                    })
                    .unwrap_or_default();
                Self::spawn_session_app(canonical, "aurora-files", |command| {
                    if !target.as_os_str().is_empty() {
                        command.env("AURORA_FILES_START", &target);
                    }
                });
                return;
            }
            "org.aurora.Terminal" => {
                let dir = paths
                    .first()
                    .map(|p| {
                        if p.is_dir() {
                            p.clone()
                        } else {
                            p.parent().unwrap_or(p).to_path_buf()
                        }
                    })
                    .filter(|d| d.is_dir());
                Self::spawn_session_app(canonical, "aurora-term", |command| {
                    if let Some(dir) = &dir {
                        command.current_dir(dir);
                    }
                });
                return;
            }
            _ => {}
        }
        let resolved_id = self
            .app_index(app_id)
            .map(|idx| self.apps.entries()[idx].id.clone())
            .unwrap_or_else(|| app_id.to_owned());
        let program = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("aurora-open")))
            .filter(|candidate| candidate.is_file())
            .unwrap_or_else(|| PathBuf::from("aurora-open"));
        for path in paths {
            match Command::new(&program)
                .args(["--with", &resolved_id])
                .arg(path)
                .spawn()
            {
                Ok(child) => eprintln!(
                    "dock opened {} with {} pid={}",
                    path.display(),
                    resolved_id,
                    child.id()
                ),
                Err(err) => {
                    eprintln!("dock open --with {resolved_id} failed ({err}); falling back");
                    self.open_path(path);
                }
            }
        }
    }

    pub(super) fn launch_desktop(&mut self, index: usize) {
        let Some(app) = self.apps.entries().get(index) else {
            return;
        };
        if let Some(id) = self.running_app(&app.id).map(|window| window.id) {
            self.queue_command(ShellCommand::Activate { id });
            return;
        }
        Self::spawn_desktop(app, false);
    }

    pub(super) fn app_index(&self, id: &str) -> Option<usize> {
        let id = chrome::canonical_app_id(id);
        let entries = self.apps.entries();
        entries
            .iter()
            .position(|entry| chrome::canonical_app_id(&entry.id).eq_ignore_ascii_case(id))
            .or_else(|| entries.iter().position(|entry| entry.matches_window_id(id)))
    }

    pub(super) fn app_windows(&self, id: &str) -> impl Iterator<Item = &WindowInfo> {
        let id = chrome::canonical_app_id(id);
        let index = self.app_index(id);
        self.windows.iter().rev().filter(move |window| {
            chrome::canonical_app_id(&window.app_id).eq_ignore_ascii_case(id)
                || index.is_some_and(|index| self.app_index(&window.app_id) == Some(index))
        })
    }

    pub(super) fn running_app(&self, id: &str) -> Option<&WindowInfo> {
        self.app_windows(id).min_by_key(|window| {
            (
                !window.active,
                window.workspace != self.workspace_on(window.output),
                window.minimized,
            )
        })
    }

    pub(super) fn spawn_desktop(app: &aurora_apps::AppEntry, developer: bool) {
        if app.id == quick_settings::MIRACAST_APP_ID
            && matches!(&app.source, aurora_apps::AppSource::System { desktop_file }
                if desktop_file == std::path::Path::new("/usr/share/applications/org.gnome.NetworkDisplays.desktop"))
        {
            let result = if developer {
                Self::spawn_logged_app(&mut Self::miracast_command(), &app.name)
                    .map(|child| Self::watch_desktop_child(&app.id, child))
            } else {
                Self::spawn_miracast()
            };
            if let Err(err) = result {
                eprintln!("wireless displays could not start: {err}");
            }
            return;
        }
        // These session components use the same launch path as the Dock.
        // Only the image's desktop files may select the trusted path.
        let session_program = match app.id.as_str() {
            "aurora-store" | "aurora-settings" | "aurora-files" | "aurora-term" => {
                Some(app.id.as_str())
            }
            aurora_common::calendar::APP_ID => Some("aurora-calendar"),
            _ => None,
        };
        if let Some(program) = session_program
            && matches!(
                &app.source,
                aurora_apps::AppSource::System { desktop_file }
                    if desktop_file == &PathBuf::from(format!("/usr/share/applications/{}.desktop", app.id))
            )
        {
            let program = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|directory| directory.join(program)))
                .filter(|path| path.is_file())
                .unwrap_or_else(|| PathBuf::from("/usr/bin").join(program));
            let mut command = session_app_command(&program);
            let child = if developer {
                Self::spawn_logged_app(&mut command, &app.name)
            } else {
                command.spawn()
            };
            match child {
                Ok(child) => {
                    eprintln!(
                        "launching trusted app {} id={} pid={}",
                        app.name,
                        app.id,
                        child.id()
                    );
                    Self::watch_desktop_child(&app.id, child);
                }
                Err(err) => eprintln!("could not launch {}: {err}", app.name),
            }
            return;
        }
        let appd = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|directory| directory.join("aurora-appd")))
            .unwrap_or_else(|| PathBuf::from("aurora-appd"));
        let mut command = session_app_command(&appd);
        match &app.source {
            aurora_apps::AppSource::SteamGame { game } => {
                command.args(aurora_apps::steam::appd_args(*game));
            }
            aurora_apps::AppSource::Flatpak { app_id } => {
                command.arg("flatpak").arg("--id").arg(app_id);
            }
            aurora_apps::AppSource::AppImage { .. } => {
                command.arg("app-image").arg("--id").arg(&app.id);
            }
            aurora_apps::AppSource::System { .. } => {
                command.arg("run").arg("--id").arg(&app.id).arg("--");
                command.args(app.launch_parts());
            }
        }
        let child = if developer {
            Self::spawn_logged_app(&mut command, &app.name)
        } else {
            command.spawn()
        };
        match child {
            Ok(mut child) => {
                eprintln!(
                    "launching desktop app {} id={} pid={}",
                    app.name,
                    app.id,
                    child.id()
                );
                // appd owns crash reports on this path.
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(err) => eprintln!("could not launch {}: {err}", app.name),
        }
    }

    pub(super) fn spawn_miracast() -> std::io::Result<()> {
        // The packaged desktop component needs the live P2P interface and
        // NetworkManager, just like Settings. Capture goes through the
        // consented portal. Keep the upstream X11 fallback off the display.
        let mut child = Self::miracast_command().spawn()?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    fn miracast_command() -> Command {
        let mut command = Command::new(quick_settings::MIRACAST_PROGRAM);
        command.env("GDK_BACKEND", "wayland").env_remove("DISPLAY");
        command
    }

    fn spawn_logged_app(command: &mut Command, name: &str) -> std::io::Result<std::process::Child> {
        use std::{io, process::Stdio};

        let (mut reader, writer) = io::pipe()?;
        let stdout = writer.try_clone()?;
        let terminal = std::env::current_exe()?.with_file_name("aurora-term");
        let mut viewer = Command::new(terminal)
            .args(["--app-log", name])
            .stdin(Stdio::piped())
            .spawn()?;
        let child = command
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(writer)
            .spawn();
        // Command retains the pipe writers for possible later spawns.
        command.stdout(Stdio::null()).stderr(Stdio::null());
        let launch_error = child.as_ref().err().map(|err| format!("{err}\n"));
        std::thread::spawn(move || {
            if let Some(mut input) = viewer.stdin.take() {
                if let Some(error) = launch_error {
                    let _ = input.write_all(error.as_bytes());
                } else if io::copy(&mut reader, &mut input).is_err() {
                    // Closing the viewer must not break the application's stdout.
                    let _ = io::copy(&mut reader, &mut io::sink());
                }
            }
            let _ = viewer.wait();
        });
        child
    }

    /// Start `aurora-settings`, optionally straight to one page.
    ///
    /// The page flag is logged before the spawn so a scene test can assert
    /// which result Return chose without depending on the settings window
    /// mapping on a headless compositor.
    pub(super) fn open_settings(&mut self, page: Option<&str>) {
        if let Some(flag) = page {
            eprintln!("launcher: opening settings page {flag}");
        }
        Self::spawn_session_app("org.aurora.Settings", "aurora-settings", |command| {
            if let Some(flag) = page {
                command.arg(format!("--{flag}"));
            }
        });
    }

    pub(super) fn launch_action(&mut self, action: LauncherAction) {
        self.play_sound(
            match &action {
                LauncherAction::Category(_) => aurora_common::ipc::SoundEvent::TabSwitch,
                _ => aurora_common::ipc::SoundEvent::ButtonClick,
            },
            None,
        );
        match action {
            LauncherAction::Settings => self.launch_app_id("org.aurora.Settings"),
            LauncherAction::SettingPage(index) => {
                let flag = aurora_common::pages::PAGES.get(index).map(|page| page.flag);
                self.open_settings(flag);
            }
            LauncherAction::OpenFile(path) => self.open_path(&path),
            LauncherAction::Desktop(index) => self.launch_desktop(index),
            LauncherAction::Window(id) => {
                self.queue_command(ShellCommand::Activate { id });
            }
            LauncherAction::Page(direction) => {
                let Some(launcher) = self.launcher.as_ref().filter(|launcher| {
                    launcher.mode == OverlayMode::Apps && launcher.search.text().trim().is_empty()
                }) else {
                    return;
                };
                let recent = if launcher.category == Category::All {
                    self.recent_items.len().min(4)
                } else {
                    0
                };
                let per_page = self.launcher_layout(recent, 0, 0).page_size;
                let count = self.launcher_result_count();
                let last = count.saturating_sub(1) / per_page;
                let launcher = self.launcher.as_mut().expect("checked above");
                let current = (launcher.selected / per_page).min(last);
                let next = current.saturating_add_signed(direction as isize).min(last);
                if next != current {
                    launcher.selected = next * per_page;
                    if let Err(err) = self.draw_launcher() {
                        eprintln!("app grid redraw failed: {err:?}");
                    }
                }
            }
            LauncherAction::Category(index) => {
                // A chip narrows the list, so the cursor goes back to the top;
                // keeping a row-9 selection on a three-result list would leave
                // the highlight nowhere.
                if let Some(category) = Category::CHOICES.get(index).copied() {
                    if let Some(launcher) = self.launcher.as_mut() {
                        launcher.category = category;
                        launcher.selected = 0;
                        launcher.offset = 0;
                    }
                    // A chip narrows the application section; the search list
                    // must be rebuilt because `hits_category` is now stale.
                    self.refresh_search();
                    if let Err(err) = self.draw_launcher() {
                        eprintln!("app grid redraw failed: {err:?}");
                    }
                }
            }
            LauncherAction::Recent(index) => {
                // Open the file with whatever the registry says handles its
                // MIME type; the launcher does not guess a program.
                if let Some(item) = self.recent_items.get(index).cloned() {
                    self.open_path(&item.path);
                }
                self.close_launcher();
            }
            LauncherAction::AskAi => {
                if let Some(launcher) = self.launcher.as_ref() {
                    self.ai.input.set_text(launcher.search.text().trim());
                }
                self.drawer_request = Some(chrome::DrawerTab::Ai);
            }
        }
    }

    pub(super) fn request_power(&mut self, action: aurora_common::power::SessionPowerAction) {
        self.queue_command(ShellCommand::SessionPower { action });
    }

    pub(super) fn launch_app_id(&mut self, app_id: &str) {
        if let Some(id) = self.running_app(app_id).map(|window| window.id) {
            self.queue_command(ShellCommand::Activate { id });
            return;
        }
        self.spawn_app_id(app_id);
    }

    pub(super) fn spawn_app_id(&self, app_id: &str) {
        let program = match app_id {
            "org.aurora.Files" => Some("aurora-files"),
            "org.aurora.Terminal" => Some("aurora-term"),
            "org.aurora.Editor" => Some("aurora-editor"),
            "org.aurora.Store" => Some("aurora-store"),
            "org.aurora.Settings" => Some("aurora-settings"),
            aurora_common::calendar::APP_ID => Some("aurora-calendar"),
            _ => None,
        };
        if let Some(program) = program {
            Self::spawn_session_app(app_id, program, |_| {});
        } else if let Some(index) = self.app_index(app_id) {
            Self::spawn_desktop(&self.apps.entries()[index], false);
        } else {
            eprintln!("{app_id} is not installed");
        }
    }

    /// Spawn a first-party program, preferring the one beside the shell so a
    /// test build runs the test build.
    pub(super) fn spawn_session_app(app_id: &str, program: &str, configure: impl Fn(&mut Command)) {
        let spawn = |path: &Path| {
            let mut command = session_app_command(path);
            configure(&mut command);
            command.spawn()
        };
        let local = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join(program)))
            .filter(|path| path.is_file());
        let fallback = if program == "aurora-term" && Path::new("/usr/bin/aurora-term").is_file() {
            Path::new("/usr/bin/aurora-term")
        } else {
            Path::new(program)
        };
        match local
            .filter(|path| path != fallback)
            .and_then(|path| spawn(&path).ok())
            .map_or_else(|| spawn(fallback), Ok)
        {
            Ok(child) => Self::watch_desktop_child(app_id, child),
            Err(err) => eprintln!("could not launch {program}: {err}"),
        }
    }

    fn watch_desktop_child(app_id: &str, mut child: std::process::Child) {
        let app_id = app_id.to_owned();
        let pid = child.id();
        let field = format!("COREDUMP_PID={pid}");
        register_launched_child(&app_id, pid);
        std::thread::spawn(move || {
            if let Ok(status) = child.wait() {
                aurora_common::ipc::report_app_crash(&app_id, status, false, Some(&field));
            }
            unregister_launched_child(pid);
        });
    }

    pub(super) fn tracked_pids_for_app(&self, app_id: &str) -> Vec<u32> {
        let target = chrome::canonical_app_id(app_id);
        let guard = launched_apps().lock().unwrap_or_else(|e| e.into_inner());
        guard
            .iter()
            .filter(|(id, _)| {
                let canonical = chrome::canonical_app_id(id);
                canonical.eq_ignore_ascii_case(target)
                    || self.app_index(canonical).is_some()
                        && self.app_index(canonical) == self.app_index(target)
            })
            .map(|(_, pid)| *pid)
            .collect()
    }

    pub(super) fn background_app_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = launched_apps()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(id, _)| id.clone())
            .collect();
        // Also surface any installed app that registered an SNI tray item even
        // if it was launched outside the shell (e.g. autostart or terminal).
        for item in &self.tray.items {
            if !item.id.is_empty()
                && let Some(index) = self.app_index(&item.id)
            {
                let id = self.apps.entries()[index].id.clone();
                if !ids
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(&id))
                {
                    ids.push(id);
                }
            }
        }
        ids
    }

    pub(super) fn is_background_app(&self, app_id: &str) -> bool {
        !self.tracked_pids_for_app(app_id).is_empty()
            || self.matching_sni_item_for_app(app_id).is_some()
    }

    /// Terminate an app's background processes / windows from the Dock "Quit" menu.
    pub(super) fn quit_app(&mut self, app_id: &str) {
        let window_ids: Vec<u64> = self.app_windows(app_id).map(|w| w.id).collect();
        let pids = self.tracked_pids_for_app(app_id);
        let sni_pid = self
            .matching_sni_item_for_app(app_id)
            .and_then(|item| item.pid);
        eprintln!(
            "dock quit app_id={app_id} windows={} tracked_pids={:?} sni_pid={:?}",
            window_ids.len(),
            pids,
            sni_pid
        );
        for pid in pids {
            if let Ok(pid) = i32::try_from(pid)
                && pid > 1
            {
                // SAFETY: `pid` is a child process spawned by this shell user.
                // `aurora-appd` runs `bwrap`/`flatpak` with `--die-with-parent`,
                // so SIGTERM tears down the entire sandboxed app tree cleanly.
                unsafe {
                    libc::kill(pid, libc::SIGTERM);
                }
            }
        }
        if let Some(pid) = sni_pid
            && let Ok(pid) = i32::try_from(pid)
            && pid > 1
        {
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
        if !window_ids.is_empty() {
            self.queue_command(ShellCommand::ForceClose { ids: window_ids });
        }
    }

    /// Open the file manager, optionally straight into the trash.
    ///
    /// The trash is a view of the same app, not a second one: `AURORA_FILES_TRASH`
    /// is the file manager's own startup hook for it.
    pub(super) fn launch_files(&mut self, trash: bool) {
        Self::spawn_session_app("org.aurora.Files", "aurora-files", |command| {
            if trash {
                command.env("AURORA_FILES_TRASH", "1");
            }
        });
    }
}
