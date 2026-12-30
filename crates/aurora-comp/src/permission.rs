//! Parent-relative stacking across the appd / picker process boundary.
//! Wayland app_id and window titles are client-controlled and never confer
//! stacking privileges. Only the host picker can name a launch scope.
use super::*;

pub(super) fn owner_scope(surface: &WlSurface) -> Option<String> {
    let client = surface.client()?;
    let peer = client.get_data::<ClientState>()?;
    if peer.app_scope.is_some()
        || peer.security_context.is_some()
        || peer.executable.as_ref()? != &trust::sibling_binary("aurora-picker")?
    {
        return None;
    }
    let pid = peer.pid?;
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let parent = status
        .lines()
        .find_map(|s| s.strip_prefix("PPid:"))?
        .trim()
        .parse::<u32>()
        .ok()?;
    let exe = std::fs::read_link(format!("/proc/{parent}/exe")).ok()?;
    if !["aurora-portal", "aurora-appd"]
        .iter()
        .any(|name| trust::sibling_binary(name).as_ref() == Some(&exe))
    {
        return None;
    }
    let env = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let bytes = env
        .split(|&b| b == 0)
        .find_map(|v| v.strip_prefix(b"AURORA_PERMISSION_SCOPE="))?;
    let scope = std::str::from_utf8(bytes).ok()?;
    trust::is_app_scope(scope).then(|| scope.to_owned())
}

fn belongs_to(surface: &WlSurface, scope: &str) -> bool {
    let Some(client) = surface.client() else {
        return false;
    };
    let Some(peer) = client.get_data::<ClientState>() else {
        return false;
    };
    if let Some(actual) = peer.app_scope.as_deref() {
        return actual == scope;
    }
    // Without a systemd user manager the launch pid in app_scope_name
    // still identifies this appd instance, even without a FUSE binding.
    let Some(launch) = scope
        .strip_suffix(".scope")
        .and_then(|v| v.rsplit_once('-'))
        .and_then(|(_, p)| p.parse::<i32>().ok())
        .filter(|&pid| pid > 1)
    else {
        return false;
    };
    let mut next = peer.pid;
    for _ in 0..16 {
        let Some(pid) = next.filter(|&pid| pid > 1) else {
            break;
        };
        if pid == launch {
            return true;
        }
        next = std::fs::read_to_string(format!("/proc/{pid}/status"))
            .ok()
            .and_then(|s| {
                s.lines()
                    .find_map(|line| line.strip_prefix("PPid:"))?
                    .trim()
                    .parse()
                    .ok()
            });
    }
    false
}

impl App {
    fn permission_indices<'a>(
        &'a self,
        surface: &'a WlSurface,
    ) -> impl DoubleEndedIterator<Item = usize> + 'a {
        self.windows
            .iter()
            .enumerate()
            .filter_map(move |(index, w)| {
                let scope = w.as_xdg()?.permission_scope.as_deref()?;
                belongs_to(surface, scope).then_some(index)
            })
    }

    pub(super) fn permission_for(&self, surface: &WlSurface) -> Option<usize> {
        self.permission_indices(surface).next_back()
    }

    pub(super) fn insert_toplevel(&mut self, mut window: XdgWindow) -> usize {
        window.permission_scope = owner_scope(window.surface());
        if let Some(parent) = window
            .permission_scope
            .as_deref()
            .and_then(|s| self.permission_parent(s))
        {
            window.output = self.windows[parent].output;
            window.workspace = self.windows[parent].workspace;
        }
        let output = window.output;
        let insert = self
            .permission_indices(window.surface())
            .next()
            .unwrap_or(self.windows.len());
        self.windows
            .insert(insert, ManagedWindow::Xdg(Box::new(window)));
        output
    }

    fn permission_parent(&self, scope: &str) -> Option<usize> {
        self.windows
            .iter()
            .rposition(|w| belongs_to(w.surface(), scope))
    }
    pub(super) fn focus(&mut self, surface: &WlSurface) {
        if self.locked {
            return;
        }
        let prompt = self
            .permission_for(surface)
            .filter(|&i| self.window_on_active_workspace(&self.windows[i]))
            .map(|i| self.windows[i].surface().clone());
        let surface = prompt.as_ref().unwrap_or(surface);
        self.layer_keyboard_focus = None;
        for window in &self.windows {
            window.set_activated(window.surface() == surface);
        }
        let serial = self.next_serial();
        let keyboard = self.keyboard.clone();
        keyboard.set_focus(self, Some(surface.clone()), serial);
        set_data_device_focus(&self.display_handle, &self.seat, surface.client());
        self.active = Some(surface.clone());
        if let Some(id) = self.active_id() {
            self.remember_switcher_focus(id);
        }
        self.shell_dirty = true;
    }

    pub(super) fn raise_window(&mut self, index: usize) -> usize {
        let dialogs: Vec<_> = self
            .permission_indices(self.windows[index].surface())
            .collect();
        self.windows[index..].rotate_left(1);
        // Preserve the order of concurrent prompts and return the owner's
        // new index: callers still use it for move/resize and pointer grabs.
        for (offset, dialog) in dialogs.iter().copied().enumerate() {
            let shifted = dialog - offset - usize::from(dialog > index);
            self.windows[shifted..].rotate_left(1);
        }
        self.windows.len() - 1 - dialogs.len()
    }

    pub(super) fn focus_window_at(&mut self, index: usize) -> usize {
        let index = self.raise_window(index);
        if let Some(window) = self.windows.get(index).and_then(ManagedWindow::as_xdg) {
            let surface = window.surface().clone();
            self.focus(&surface);
        }
        index
    }
}
