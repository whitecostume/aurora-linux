//! Shell IPC snapshots, commands, notifications and fullscreen publishing.

use super::*;

/// What the shell was last told about fullscreen, so the compositor can
/// re-announce it when a client's app id arrives late.
#[derive(Debug, PartialEq)]
pub(super) struct FullscreenPublished {
    pub(super) id: u64,
    pub(super) output_name: String,
    pub(super) app_id: String,
    pub(super) title: String,
}

impl FullscreenPublished {
    pub(super) fn event(&self, output: usize, active: bool) -> ShellEvent {
        ShellEvent::FullscreenChanged {
            output_name: self.output_name.clone(),
            output: output as u32,
            id: self.id,
            active,
            app_id: self.app_id.clone(),
            title: self.title.clone(),
        }
    }
}

impl App {
    pub(super) fn shell_snapshot(&self) -> ShellEvent {
        let focus_ranks: HashMap<_, _> = self
            .switcher_mru
            .iter()
            .enumerate()
            .map(|(rank, &id)| (id, rank))
            .collect();
        let active_id = self.active_id();
        let windows = self
            .windows
            .iter()
            .filter(|w| w.listed())
            .map(|w| {
                let frame = w.frame_rect();
                let out_pos = self
                    .layout
                    .outputs
                    .get(w.output)
                    .map_or(Point::from((0, 0)), |o| o.position);
                WindowInfo {
                    id: w.id,
                    title: w.title.clone(),
                    app_id: w.app_id.clone(),
                    workspace: w.workspace,
                    output: w.output as u32,
                    active: Some(w.id) == active_id,
                    minimized: w.minimized(),
                    mru_rank: focus_ranks.get(&w.id).copied(),
                    x: frame.loc.x - out_pos.x,
                    y: frame.loc.y - out_pos.y,
                    width: frame.size.w,
                    height: frame.size.h,
                }
            })
            .collect();

        ShellEvent::Snapshot {
            windows,
            active: active_id,
            workspace: self.active_workspace(self.workspace_input_output()),
            workspace_count: self.workspace_count,
            output_workspaces: self
                .layout
                .outputs
                .iter()
                .map(|output| output.workspace)
                .collect(),
            maximized_outputs: (0..self.layout.outputs.len())
                .filter(|output| {
                    self.top_window(*output)
                        .is_some_and(|w| w.maximized && !w.fullscreen())
                })
                .map(|output| output as u32)
                .collect(),
            workspace_names: self.workspace_names().to_vec(),
        }
    }

    pub(super) fn apply_shell_command(&mut self, command: ShellCommand) {
        self.note_scene_change();
        info!(?command, "shell command");
        match command {
            ShellCommand::Activate { id } => {
                if let Some(w) = self.windows.iter().find(|w| w.id == id) {
                    self.switch_workspace_on(w.output, w.workspace);
                    if let Some(index) = self.windows.iter().position(|w| w.id == id) {
                        self.activate_window(index);
                    }
                }
            }
            ShellCommand::Close { id } => {
                if let Some(w) = self.windows.iter().find(|w| w.id == id) {
                    w.request_close();
                }
            }
            ShellCommand::ForceClose { ids } => self.force_close_windows(&ids),
            ShellCommand::SwitchWorkspace { index, output } => {
                self.switch_workspace_on(
                    output.map_or_else(|| self.workspace_input_output(), |output| output as usize),
                    index,
                );
            }
            ShellCommand::SetDockPreviews {
                output,
                app_id,
                previews,
            } => {
                // The trusted shell resolves desktop aliases and owns MRU order.
                self.dock_previews = (!previews.is_empty()).then_some(render::DockPreviews {
                    output: output as usize,
                    app_id,
                    previews,
                    expose: false,
                });
            }
            ShellCommand::AppExpose { app_id } => {
                if let Some(panel) = &mut self.dock_previews
                    && panel.app_id == app_id
                {
                    panel.expose = true;
                }
            }
            ShellCommand::SetDockTargets { targets } => {
                self.dock_targets = targets;
            }
            ShellCommand::SetWorkArea(area) => {
                // Grow the vector to the output index; anything between is
                // "no published area" and the accessor derives a default.
                let output = area.output as usize;
                if self.work_areas.len() <= output {
                    self.work_areas.resize(output + 1, WorkArea::default());
                }
                self.work_areas[output] = area;
                debug!(?area, "shell published a work area");
                // A published area changes where a maximised window belongs on
                // *that* output. Recompute those, and only those: the restore
                // point is untouched, so un-maximising still returns to the
                // pre-maximise geometry.
                for index in 0..self.windows.len() {
                    // Compare the window's output against the command's, not
                    // the loop index.
                    if !published_area_applies(self.windows[index].output, area) {
                        continue;
                    }
                    let work = self.maximized_area(output);
                    if let ManagedWindow::Xdg(w) = &mut self.windows[index] {
                        w.work_top = work.loc.y;
                    }
                    if !self.windows[index].maximized {
                        continue;
                    }
                    // A published work area means the output or the chrome
                    // geometry changed; re-fitting is part of that change, so
                    // the window jumps to the new bounds rather than sliding.
                    self.fit_maximized(index, work, true);
                }
            }
            ShellCommand::ToggleOverview { output } => {
                self.toggle_overview_on(
                    output.map_or_else(|| self.workspace_input_output(), |output| output as usize),
                );
            }
            ShellCommand::LockSession => self.request_session_lock(),
            ShellCommand::SessionPower { action } => {
                // A process in the active logind session has different power
                // permissions from the shell's separate system service.
                let trusted = self
                    .shell_stream
                    .as_ref()
                    .and_then(peer_pid)
                    .and_then(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).ok())
                    .is_some_and(|exe| sibling_binary("aurora-shell").as_ref() == Some(&exe));
                if trusted && !self.locked && self.power_client.is_none() {
                    if action == aurora_common::power::SessionPowerAction::Sleep
                        && !self.can_suspend()
                    {
                        warn!("ignoring sleep request because suspend is unavailable");
                        self.report_power_failure();
                    } else {
                        match action.command() {
                            Ok(child) => self.power_client = Some(child),
                            Err(err) => {
                                warn!(?action, %err, "could not run the power helper");
                                self.report_power_failure();
                            }
                        }
                    }
                } else if !trusted {
                    warn!("ignoring a power request from outside the installed shell");
                }
            }
            ShellCommand::SetFullscreen { id, fullscreen } => {
                if let Some(index) = self.windows.iter().position(|w| w.id == id) {
                    self.set_fullscreen(index, fullscreen);
                }
            }
            ShellCommand::SetMaximized { id, maximized } => {
                if let Some(index) = self
                    .windows
                    .iter()
                    .position(|w| w.id == id && w.maximized != maximized)
                {
                    self.toggle_maximize(index);
                }
            }
            ShellCommand::SnapWindow { id, zone } => {
                if let Some(index) = self.windows.iter().position(|window| window.id == id) {
                    self.apply_snap(index, zone.into());
                }
            }
            cmd @ (ShellCommand::MoveWindowToWorkspace { .. }
            | ShellCommand::AddWorkspace
            | ShellCommand::RemoveWorkspace { .. }
            | ShellCommand::RenameWorkspace { .. }) => self.apply_workspace_shell_command(cmd),
            ShellCommand::FocusWindow { id } => {
                self.apply_shell_command(ShellCommand::Activate { id });
            }
            ShellCommand::InvokeNotificationAction {
                app_id,
                notification_id,
                action_id,
            } => {
                self.invoke_notification_action(&app_id, &notification_id, &action_id);
            }
        }
    }

    pub(super) fn force_close_windows(&self, ids: &[u64]) {
        if self.locked {
            return;
        }
        let mut scopes: HashMap<String, Vec<OwnedFd>> = HashMap::new();
        let mut seen = HashSet::new();
        for id in ids {
            let process = if let Some(window) = self
                .windows
                .iter()
                .filter_map(ManagedWindow::as_xdg)
                .find(|window| window.id == *id)
            {
                window.surface().client().and_then(|client| {
                    let state = client.get_data::<ClientState>()?;
                    Some((state.pid?, state.pidfd.as_ref()?.try_clone().ok()?))
                })
            } else {
                // XRes obtains the local PID from the server. _NET_WM_PID
                // is a client property and cannot authorize signalling it.
                self.windows
                    .iter()
                    .filter_map(ManagedWindow::as_x11)
                    .find(|window| window.id == *id)
                    .and_then(|window| window.x11.get_client_pid().ok())
                    .and_then(|pid| i32::try_from(pid).ok())
                    .and_then(|pid| open_pidfd(pid).map(|fd| (pid, fd)))
            };
            let Some((pid, pidfd)) = process else {
                continue;
            };
            if !seen.insert(pid) || !signal_pidfd(&pidfd, 0) {
                continue;
            }
            if let Some(scope) = app_scope_for_pid(pid) {
                scopes.entry(scope).or_default().push(pidfd);
            } else {
                signal_pidfd(&pidfd, libc::SIGKILL);
            }
        }
        if !scopes.is_empty() {
            // The user manager is outside the compositor's event loop. If
            // a window's process is unscoped, the pidfd still targets it
            // even when the numeric PID has since been recycled.
            std::thread::spawn(move || {
                for (scope, processes) in scopes {
                    let killed = Command::new("systemctl")
                        .args([
                            "--user",
                            "kill",
                            "--signal=SIGKILL",
                            "--kill-whom=all",
                            "--",
                            &scope,
                        ])
                        .status()
                        .is_ok_and(|status| status.success());
                    if !killed {
                        for pidfd in processes {
                            signal_pidfd(&pidfd, libc::SIGKILL);
                        }
                    }
                }
            });
        }
    }

    pub(super) fn poll_shell(&mut self) {
        if self.shell_stream.is_none() {
            match self.shell_listener.accept() {
                Ok((stream, _)) => {
                    if let Some(scope) = sandboxed_peer(&stream) {
                        warn!(scope, "refusing a sandboxed client on the shell socket");
                    } else {
                        let _ = stream.set_nonblocking(true);
                        if let Some(peers) = &self.ipc_wake
                            && let Err(err) = peers.register(&stream)
                        {
                            warn!(%err,"registering IPC peer");
                            return;
                        }
                        self.shell_stream = Some(stream);
                        self.shell_dirty = true;
                        info!("shell connected");
                        self.send_shell_event(if self.locked {
                            ShellEvent::Lock
                        } else {
                            ShellEvent::Unlock
                        });
                        self.fullscreen_published.clear();
                        self.fullscreen_edge = None;
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(err) => warn!(%err, "shell accept failed"),
            }
        }

        if let Some(stream) = self.shell_stream.as_mut() {
            let mut buffer = [0u8; 4096];
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) => {
                        self.shell_stream = None;
                        self.dock_previews = None;
                        break;
                    }
                    Ok(n) => self.shell_rx.extend_from_slice(&buffer[..n]),
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(err) => {
                        warn!(%err, "shell read failed");
                        self.shell_stream = None;
                        self.dock_previews = None;
                        break;
                    }
                }
            }
        }

        let mut commands = Vec::new();
        while let Some(position) = self.shell_rx.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.shell_rx.drain(..=position).collect();
            if let Ok(command) = serde_json::from_slice::<ShellCommand>(&line[..line.len() - 1]) {
                commands.push(command);
            }
        }
        for command in commands {
            self.apply_shell_command(command);
        }
        if let Some(result) = self.power_client.as_mut().map(Child::try_wait) {
            match result {
                Ok(None) => {}
                Ok(Some(status)) if status.success() => self.power_client = None,
                _ => {
                    self.power_client = None;
                    self.report_power_failure();
                }
            }
        }
        if let Some(child) = self.lock_client.as_mut()
            && child.try_wait().is_ok_and(|status| status.is_some())
        {
            self.lock_client = None;
        }

        if self
            .lock_owner
            .as_ref()
            .is_some_and(|owner| !owner.is_alive())
        {
            if self.pending_lock_confirmation.is_some() {
                // The client disconnected before the lock could be confirmed.
                self.unlock_session();
            } else {
                self.lock_owner = None;
                warn!("the lock client disappeared; keeping the session locked");
            }
        }
        let previous = self.lock_surfaces.len();
        self.lock_surfaces.retain(|entry| entry.surface.alive());
        if self.lock_surfaces.len() != previous {
            self.update_locked_focus(self.now_ms());
            self.note_scene_change();
        }

        if self.shell_dirty {
            self.shell_dirty = false;
            self.sync_fullscreen_outputs();
            if let Ok(mut bytes) = serde_json::to_vec(&self.shell_snapshot()) {
                bytes.push(b'\n');
                self.shell_tx.extend_from_slice(&bytes);
            }
        }

        if let Some(stream) = self.shell_stream.as_mut() {
            while !self.shell_tx.is_empty() {
                match stream.write(&self.shell_tx) {
                    Ok(n) => {
                        self.shell_tx.drain(..n);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(err) => {
                        warn!(%err, "shell write failed");
                        self.shell_stream = None;
                        self.dock_previews = None;
                        self.shell_tx.clear();
                        break;
                    }
                }
            }
        }
    }

    pub(super) fn poll_notifications(&mut self) {
        loop {
            match self.notify_listener.accept() {
                Ok((stream, _)) => {
                    if let Some(scope) = sandboxed_peer(&stream) {
                        warn!(scope, "refusing a sandboxed client on the notify socket");
                        continue;
                    }
                    let _ = stream.set_nonblocking(true);
                    info!("notify client connected");
                    if let Some(peers) = &self.ipc_wake
                        && let Err(err) = peers.register(&stream)
                    {
                        warn!(%err,"registering IPC peer");
                        return;
                    }
                    self.notify_streams.push((stream, Vec::new()));
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(err) => {
                    warn!(%err, "notify accept failed");
                    break;
                }
            }
        }

        let mut events = Vec::new();
        self.notify_streams.retain_mut(|(stream, buffer)| {
            let mut chunk = [0u8; 4096];
            let mut keep = true;
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => {
                        keep = false;
                        break;
                    }
                    Ok(n) => {
                        // JSON may encode a single trace byte as a six-byte escape.
                        const MAX_NOTIFY_BUFFER: usize =
                            6 * aurora_common::ipc::MAX_CRASH_TRACE_BYTES + 4096;
                        if buffer.len() + n > MAX_NOTIFY_BUFFER {
                            warn!("notification buffer exceeds the size limit");
                            return false;
                        }
                        buffer.extend_from_slice(&chunk[..n]);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(err) => {
                        warn!(%err, "notify read failed");
                        keep = false;
                        break;
                    }
                }
            }
            while let Some(position) = buffer.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = buffer.drain(..=position).collect();
                match serde_json::from_slice::<NotifyMessage>(&line) {
                    Ok(message) => {
                        if let Some(ev) = message.sound
                            && !crate::compat::sound_peer_trusted(stream, ev)
                        {
                            warn!(?ev, "refusing untrusted sound event");
                            continue;
                        }
                        info!(title = %message.title, "notification received");
                        events.push(crate::compat::notify_message_to_shell_event(message));
                    }
                    Err(err) => warn!(%err, "invalid notification message"),
                }
            }
            keep
        });

        for event in events {
            self.send_shell_event(event);
        }
    }

    pub(super) fn send_shell_event(&mut self, event: ShellEvent) {
        if let Ok(mut bytes) = serde_json::to_vec(&event) {
            bytes.push(b'\n');
            self.shell_tx.extend_from_slice(&bytes);
        }
    }

    pub(super) fn fullscreen_target(&self, output: usize) -> Option<FullscreenPublished> {
        let w = self.top_window(output).filter(|w| w.fullscreen())?;
        Some(FullscreenPublished {
            id: w.id,
            output_name: self.layout.outputs[output].name.clone(),
            app_id: w.app_id.clone(),
            title: w.title.clone(),
        })
    }

    pub(super) fn sync_fullscreen_outputs(&mut self) {
        // Recompute beside the window snapshot so workspace switches,
        // restacking, unmaps, and late app metadata share one authority.
        self.fullscreen_published
            .resize_with(self.layout.outputs.len(), || None);
        for output in 0..self.layout.outputs.len() {
            let next = self.fullscreen_target(output);
            let slot = &mut self.fullscreen_published[output];
            if *slot == next {
                continue;
            }
            let previous = std::mem::replace(slot, next);
            if previous.as_ref().map(|target| target.id) != slot.as_ref().map(|target| target.id)
                && self.fullscreen_edge == Some(output)
            {
                self.fullscreen_edge = None;
            }
            let event = if let Some(target) = slot.as_ref() {
                Some(target.event(output, true))
            } else {
                previous.map(|target| target.event(output, false))
            };
            if let Some(event) = event {
                self.send_shell_event(event);
            }
        }
    }
}
