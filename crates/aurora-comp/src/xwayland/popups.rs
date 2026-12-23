//! Tracking, visibility, and stacking for override-redirect X11 windows.

use smithay::{
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point},
    xwayland::X11Surface,
};

use crate::{App, ManagedWindow, X11Popup};

impl App {
    pub(super) fn x11_popup_index(&self, window: u32) -> Option<usize> {
        self.x11_popups
            .iter()
            .position(|popup| popup.window == window)
    }

    /// Topmost mapped override-redirect X11 window under `location`.
    ///
    /// Popups draw above the X11 toplevels and the Wayland windows, so the
    /// pointer resolves them first. `layer_hit` is consulted before this in
    /// `update_pointer_focus`, so the shell's panel and drag icon still win.
    pub(crate) fn x11_popup_hit_test(&self, location: Point<f64, Logical>) -> Option<usize> {
        let point = Point::from((location.x.floor() as i32, location.y.floor() as i32));
        self.x11_popups
            .iter()
            .enumerate()
            .rev()
            .find(|(_, popup)| {
                self.x11_popup_visible(popup)
                    && popup.geometry.contains(point)
                    && popup
                        .surface
                        .as_ref()
                        .is_some_and(|surface| surface.is_alive())
            })
            .map(|(index, _)| index)
    }

    pub(crate) fn x11_popup_visible(&self, popup: &X11Popup) -> bool {
        if !popup.mapped {
            return false;
        }
        if let Some(id) = popup.owner {
            return self
                .windows
                .iter()
                .filter_map(ManagedWindow::as_x11)
                .any(|window| {
                    window.id == id
                        && self.window_on_active_workspace(window)
                        && !window.x11.is_minimized()
                        && !self.overview_on_output(window.output)
                });
        }
        let output = self.layout.output_for_position(popup.geometry.loc);
        popup.workspace == self.active_workspace(output) && !self.overview_on_output(output)
    }

    /// Create or refresh the popup record for an override-redirect X11
    /// window.
    ///
    /// The `xwayland-shell` association and the X11 MapNotify can arrive in
    /// either order, so `mapped` is only passed by the map/unmap callbacks:
    /// a late association must not undo a map that was already reported.
    pub(super) fn sync_x11_popup(
        &mut self,
        x11: &X11Surface,
        surface: Option<WlSurface>,
        mapped: Option<bool>,
    ) -> usize {
        let window = x11.window_id();
        let geometry = x11.geometry();
        let output = self.layout.output_for_position(geometry.loc);
        let workspace = self.active_workspace(output);
        // Many override-redirect menus omit WM_TRANSIENT_FOR. Capture an
        // owner from the same X11 client on map, before a workspace switch
        // changes the active window.
        let owner = x11
            .is_transient_for()
            .and_then(|parent| {
                self.windows
                    .iter()
                    .filter_map(ManagedWindow::as_x11)
                    .find(|w| w.x11.window_id() == parent)
            })
            .map(|window| window.id)
            .or_else(|| {
                let pid = x11.get_client_pid().ok()?;
                self.windows
                    .iter()
                    .filter_map(ManagedWindow::as_x11)
                    .rev()
                    .find(|window| window.x11.get_client_pid().ok() == Some(pid))
                    .map(|window| window.id)
            });
        let index = match self.x11_popup_index(window) {
            Some(index) => {
                let popup = &mut self.x11_popups[index];
                popup.x11 = x11.clone();
                popup.geometry = geometry;
                if let Some(surface) = surface {
                    popup.surface = Some(surface);
                }
                if let Some(mapped) = mapped {
                    popup.mapped = mapped;
                    if mapped {
                        popup.owner = owner;
                        popup.workspace = workspace;
                    }
                }
                index
            }
            None => {
                self.x11_popups.push(X11Popup {
                    window,
                    x11: x11.clone(),
                    surface,
                    geometry,
                    mapped: mapped.unwrap_or(false),
                    owner,
                    workspace,
                });
                self.x11_popups.len() - 1
            }
        };
        let surface = self.x11_popups[index]
            .surface
            .as_ref()
            .filter(|surface| surface.is_alive())
            .cloned();
        if let Some(surface) = surface {
            self.announce_surface_output(&surface, output);
        }
        // An unmapped popup is invisible: creating or re-associating it must
        // not schedule a frame. The map callback notes the change that shows it.
        if self.x11_popups[index].mapped {
            self.note_scene_change();
        }
        index
    }

    /// Move a popup to the top of the popup stack. X11 menus map a submenu
    /// after its parent, so mapping order is the stacking order users expect;
    /// shell layer surfaces and the cursor stay outside this list and remain
    /// above every popup.
    pub(super) fn raise_x11_popup(&mut self, index: usize) {
        if index + 1 < self.x11_popups.len() {
            let popup = self.x11_popups.remove(index);
            self.x11_popups.push(popup);
        }
    }

    /// Follow an X11 restack report among popups.
    ///
    /// `above` is X11's `above_sibling`: the window directly *above* this one
    /// in stacking order, so the popup is inserted immediately before it in
    /// the bottom-to-top draw list. `None` means this window is topmost. A
    /// sibling that names a toplevel (or an untracked OR window) puts the
    /// popup above every tracked popup, which the flat list already
    /// guarantees because all popups draw above all toplevels.
    pub(super) fn stack_x11_popup(&mut self, window: u32, above: Option<u32>) {
        let Some(index) = self.x11_popup_index(window) else {
            return;
        };
        let above_index = above.and_then(|above| self.x11_popup_index(above));
        let popup = self.x11_popups.remove(index);
        // Removing `index` shifts a later sibling down by one; the popup goes
        // directly below that sibling, i.e. at its post-removal index.
        let target = match above_index {
            Some(above) if above > index => above - 1,
            Some(above) => above,
            None => self.x11_popups.len(),
        };
        let target = target.min(self.x11_popups.len());
        self.x11_popups.insert(target, popup);
    }
}
