//! Wayland request dispatch and buffer import on the DRM event loop.

use super::*;

impl App {
    /// Dispatch every pending Wayland request and flush the replies.
    ///
    /// The display is held in `App` because the DRM loop owns the event loop;
    /// it is taken out for the call so the request handlers can still borrow
    /// `self`.
    pub(super) fn dispatch_wayland(&mut self) -> Result<()> {
        let Some(mut display) = self.display.take() else {
            return Ok(());
        };
        let dispatched = display.dispatch_clients(self);
        if matches!(dispatched, Ok(count) if count > 0) {
            self.sync_deferred_pointer_focus();
        }
        if !self.pending_imports.is_empty() {
            let drm = self.drm.clone();
            if let Some(runtime) = drm.borrow_mut().as_mut() {
                self.complete_imports(&mut runtime.renderer);
            } else {
                for (_, notifier) in self.pending_imports.drain(..) {
                    notifier.failed();
                }
            }
        }
        let flushed = display.flush_clients();
        self.display = Some(display);
        let dispatched = dispatched?;
        flushed?;
        self.client_requests_since_frame =
            self.client_requests_since_frame.saturating_add(dispatched);
        Ok(())
    }

    /// Deliver queued events (input, frame callbacks) to their clients.
    ///
    /// Flush before sleeping, including when no client request arrived.
    pub(super) fn flush_wayland(&mut self) {
        if let Some(display) = self.display.as_mut() {
            let _ = display.flush_clients();
        }
    }
}
