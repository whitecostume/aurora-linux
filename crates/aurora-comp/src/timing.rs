//! Wayland frame pacing and presentation. A queued KMS frame owns its
//! callbacks until the corresponding page flip, even across a mode change.
use super::*;
use smithay::{
    backend::drm::{DrmDeviceFd, DrmEventMetadata, DrmEventTime},
    input::pointer::{CursorIcon, CursorImageStatus, CursorImageSurfaceData},
    utils::{Clock, Monotonic},
    wayland::{
        commit_timing::{CommitTimerBarrierStateUserData, CommitTimingManagerState},
        compositor::{add_blocker, add_pre_commit_hook},
        cursor_shape::CursorShapeManagerState,
        drm_syncobj::{
            DrmSyncobjCachedState, DrmSyncobjHandler, DrmSyncobjState, supports_syncobj_eventfd,
        },
        fifo::{FifoBarrierCachedState, FifoManagerState},
        presentation::{
            PresentationFeedbackCachedState, PresentationFeedbackCallback, PresentationState,
            Refresh,
        },
        tablet_manager::TabletSeatHandler,
    },
};
use wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind as Flags;
use wayland_server::backend::ObjectId;

pub(super) struct Timing {
    _presentation: PresentationState,
    _fifo: FifoManagerState,
    _commit: CommitTimingManagerState,
    _cursor: CursorShapeManagerState,
    sync: Option<DrmSyncobjState>,
    handle: Option<calloop::LoopHandle<'static, App>>,
    pending: HashMap<ObjectId, WlSurface>,
    pub(super) cursor: Option<CursorIcon>,
    pub(super) cursor_status: CursorImageStatus,
}

impl Timing {
    pub(super) fn new(dh: &DisplayHandle) -> Self {
        Self {
            _presentation: PresentationState::new::<App>(dh, libc::CLOCK_MONOTONIC as u32),
            _fifo: FifoManagerState::new::<App>(dh),
            _commit: CommitTimingManagerState::new::<App>(dh),
            _cursor: CursorShapeManagerState::new::<App>(dh),
            sync: None,
            handle: None,
            pending: HashMap::new(),
            cursor: Some(CursorIcon::Default),
            cursor_status: CursorImageStatus::Named(CursorIcon::Default),
        }
    }

    pub(super) fn enable_sync(
        &mut self,
        dh: &DisplayHandle,
        fd: &DrmDeviceFd,
        handle: &calloop::LoopHandle<'static, App>,
    ) {
        if supports_syncobj_eventfd(fd) {
            self.sync = Some(DrmSyncobjState::new::<App>(dh, fd.clone()));
            self.handle = Some(handle.clone());
        }
    }

    pub(super) fn cursor_shape(&self) -> CursorShape {
        use CursorIcon::*;
        match self.cursor {
            Some(Pointer) => CursorShape::Pointer,
            Some(Text | VerticalText) => CursorShape::Text,
            Some(Grab) => CursorShape::Grab,
            Some(Grabbing | Move | AllScroll) => CursorShape::Grabbing,
            Some(EwResize | EResize | WResize | ColResize) => CursorShape::Horizontal,
            Some(NsResize | NResize | SResize | RowResize) => CursorShape::Vertical,
            Some(NwseResize | NwResize | SeResize) => CursorShape::NorthWestSouthEast,
            Some(NeswResize | NeResize | SwResize) => CursorShape::NorthEastSouthWest,
            _ => CursorShape::Arrow,
        }
    }

    pub(super) fn cursor_hidden(&self) -> bool {
        matches!(self.cursor_status, CursorImageStatus::Hidden)
    }

    pub(super) fn is_cursor_surface(&self, surface: &WlSurface) -> bool {
        matches!(&self.cursor_status, CursorImageStatus::Surface(cur) if cur == surface)
    }

    /// Return the client's custom `wl_surface` cursor image and its hotspot
    /// when `wl_pointer.set_cursor` supplied a live surface (UF4: Chrome /
    /// XWayland / Wayland custom cursors).
    pub(super) fn cursor_surface(&self) -> Option<(WlSurface, Point<i32, Logical>)> {
        let CursorImageStatus::Surface(surface) = &self.cursor_status else {
            return None;
        };
        if !surface.is_alive() {
            return None;
        }
        let hotspot = with_states(surface, |states| {
            states
                .data_map
                .get::<CursorImageSurfaceData>()
                .and_then(|data| data.lock().ok().map(|attrs| attrs.hotspot))
                .unwrap_or_default()
        });
        Some((surface.clone(), hotspot))
    }

    pub(super) fn set_cursor(&mut self, image: CursorImageStatus) {
        self.cursor = match &image {
            CursorImageStatus::Named(shape) => Some(*shape),
            CursorImageStatus::Hidden => None,
            CursorImageStatus::Surface(_) => Some(CursorIcon::Default),
        };
        if std::env::var_os("AURORA_CURSOR_LOG").is_some() {
            let desc = match &image {
                CursorImageStatus::Named(shape) => format!("named:{shape:?}"),
                CursorImageStatus::Hidden => "hidden".to_string(),
                CursorImageStatus::Surface(_) => "surface".to_string(),
            };
            info!(cursor = %desc, "cursor status changed");
        }
        self.cursor_status = image;
    }
}

impl App {
    pub(super) fn track_applied(&mut self, surface: &WlSurface) {
        // FIFO state becomes current only after any acquire fence or
        // preceding commit barrier has cleared.
        self.timing.pending.insert(surface.id(), surface.clone());
    }

    pub(super) fn commit_deadline(&self) -> Option<Instant> {
        let now: Duration = Clock::<Monotonic>::new().now().into();
        let instant = Instant::now();
        self.timing
            .pending
            .values()
            .filter_map(|surface| {
                with_states(surface, |states| {
                    let timer = states.data_map.get::<CommitTimerBarrierStateUserData>()?;
                    let deadline: Duration = smithay::utils::Time::<Monotonic>::from(
                        timer.lock().unwrap().next_deadline()?,
                    )
                    .into();
                    instant.checked_add(deadline.saturating_sub(now))
                })
            })
            .min()
    }

    pub(super) fn track_commits(surface: &WlSurface) {
        add_pre_commit_hook::<Self, _>(surface, |app, _, surface| {
            app.timing.pending.insert(surface.id(), surface.clone());
            let Some(handle) = app.timing.handle.as_ref() else {
                return;
            };
            let point = with_states(surface, |s| {
                s.cached_state
                    .get::<DrmSyncobjCachedState>()
                    .pending()
                    .acquire_point
                    .clone()
            });
            if let Some(point) = point
                && let Some(client) = surface.client()
            {
                let Ok((blocker, source)) = point.generate_blocker() else {
                    surface.post_error(0u32, "invalid DRM acquire fence");
                    return;
                };
                if handle
                    .insert_source(source, move |_, _, app| {
                        app.unblock(&client);
                        Ok(())
                    })
                    .is_err()
                {
                    surface.post_error(0u32, "cannot watch DRM acquire fence");
                    return;
                }
                add_blocker(surface, blocker);
            }
        });
    }

    fn unblock(&mut self, client: &Client) {
        let dh = self.display_handle.clone();
        self.client_compositor_state(client)
            .blocker_cleared(self, &dh);
        self.note_scene_change();
    }

    // Never apply a transaction while holding a surface's cached-state lock.
    pub(super) fn advance_barriers(&mut self, refresh: bool) {
        if self.timing.pending.is_empty() {
            return;
        }
        let now = Clock::<Monotonic>::new().now();
        let mut ready = Vec::new();
        self.timing.pending.retain(|_, surface| {
            if !surface.is_alive() {
                return false;
            }
            let (signal, pending) = with_states(surface, |states| {
                let mut signal = false;
                let mut pending = false;
                if let Some(timer) = states.data_map.get::<CommitTimerBarrierStateUserData>() {
                    let mut timer = timer.lock().unwrap();
                    signal = timer.signal_until(now);
                    pending = timer.next_deadline().is_some();
                }
                let mut fifo = states.cached_state.get::<FifoBarrierCachedState>();
                let barrier = &mut fifo.current().barrier;
                if refresh && let Some(barrier) = barrier.take() {
                    barrier.signal();
                    signal = true;
                }
                (signal, pending || barrier.is_some())
            });
            if signal && let Some(client) = surface.client() {
                ready.push(client);
            }
            pending
        });
        for client in ready {
            self.unblock(&client);
        }
    }

    pub(super) fn feedback(&self, index: usize) -> Feedback {
        let output = &self.layout.outputs[index];
        let mut feedback = Feedback {
            output: output.output.clone(),
            refresh: output.refresh_mhz,
            callbacks: Vec::new(),
        };
        self.frame_roots(|surface, owner| {
            if index == owner {
                with_surface_tree_downward(
                    surface,
                    (),
                    |_, _, _| TraversalAction::DoChildren(()),
                    |_, states, _| {
                        feedback.callbacks.append(
                            &mut states
                                .cached_state
                                .get::<PresentationFeedbackCachedState>()
                                .current()
                                .callbacks,
                        )
                    },
                    |_, _, _| true,
                );
            }
        });
        feedback
    }

    pub(super) fn finish_virtual_frame(&mut self) {
        for index in 0..self.layout.outputs.len() {
            self.feedback(index).present(None, false);
        }
        self.advance_barriers(true);
    }
}

pub(super) struct Feedback {
    output: Output,
    refresh: i32,
    callbacks: Vec<PresentationFeedbackCallback>,
}

impl Feedback {
    pub(super) fn present(mut self, metadata: Option<DrmEventMetadata>, variable: bool) {
        let mut flags = Flags::empty();
        let mut seq = 0;
        let mut time: Duration = Clock::<Monotonic>::new().now().into();
        if let Some(metadata) = metadata {
            seq = u64::from(metadata.sequence);
            flags |= Flags::Vsync | Flags::HwCompletion;
            if let DrmEventTime::Monotonic(stamp) = metadata.time {
                flags |= Flags::HwClock;
                time = stamp;
            }
        }
        let interval = if self.refresh > 0 {
            Duration::from_secs_f64(1000. / f64::from(self.refresh))
        } else {
            Duration::ZERO
        };
        for callback in self.callbacks.drain(..) {
            callback.presented(
                &self.output,
                time,
                if variable {
                    Refresh::variable(interval)
                } else {
                    Refresh::fixed(interval)
                },
                seq,
                flags,
            );
        }
    }
}

impl Drop for Feedback {
    fn drop(&mut self) {
        for callback in self.callbacks.drain(..) {
            callback.discarded();
        }
    }
}

impl TabletSeatHandler for App {}
impl DrmSyncobjHandler for App {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.timing.sync.as_mut()
    }
}
smithay::delegate_presentation!(App);
smithay::delegate_fifo!(App);
smithay::delegate_commit_timing!(App);
smithay::delegate_drm_syncobj!(App);
smithay::delegate_cursor_shape!(App);
