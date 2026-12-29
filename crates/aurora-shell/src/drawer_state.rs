use super::*;

/// A compact relative timestamp for an AI history row.
pub(super) fn ai_age_label(time: u64) -> String {
    aurora_i18n::relative_time(aurora_ai_proto::now().saturating_sub(time))
}

/// The app tile a notification row shows. The protocol carries an app name,
/// not an icon, so this maps the first-party names and falls back to a bell.
pub(super) fn notice_icon(app: &str) -> &'static str {
    let app = app.to_lowercase();
    if app.contains("store") {
        "store"
    } else if app.contains("file") {
        "files"
    } else if app.contains("calendar") {
        "calendar"
    } else if app.contains("photos") || app.contains("image") {
        "photos"
    } else if app.contains("terminal") || app.contains("term") {
        "terminal"
    } else {
        "bell"
    }
}

/// The right-hand drawer from design-spec §7.5.
pub(super) struct SmartCentre {
    pub(super) feedback: aurora_ui::Feedback,
    pub(super) surface: LayerSurface,
    pub(super) pool: SlotPool,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) tab: chrome::DrawerTab,
    /// Click targets on the drawer's fixed chrome (tabs, close).
    pub(super) chrome_regions: Vec<(Region, DrawerAction)>,
    /// Click targets inside the active pane.
    pub(super) pane_regions: Vec<(Region, DrawerAction)>,
    pub(super) focus: Option<DrawerAction>,
    pub(super) scrollable: DrawerScroll,
    pub(super) pointer: Option<(f64, f64)>,
    pub(super) acrylic: Option<OrgAuroraAcrylicV1>,
    pub(super) anim: Option<OrgAuroraSurfaceAnimV1>,
    /// 0 -> hidden, 1 -> open. The drawer slides in 28 px while it fades.
    pub(super) appear: Spring,
    /// Matched-geometry sliding capsule for the top 3 tabs (`SNAPPY` `SpringRect`).
    pub(super) tab_capsule: Option<aurora_motion::SpringRect>,
    pub(super) closing: bool,
    /// The compositor has sent its size; see `Veil::configured`.
    pub(super) configured: bool,
}

#[derive(Default)]
pub(super) struct DrawerScroll {
    pub(super) data: Option<DrawerScrollContent>,
    pub(super) scroll: i32,
}

pub(super) struct DrawerScrollContent {
    pub(super) viewport: Region,
    pub(super) max_scroll: i32,
    pub(super) tracks: Option<[Region; 2]>,
    /// Keep off-screen targets in tab order. Pointer hits also check the viewport.
    pub(super) controls: Vec<(Region, DrawerAction)>,
}

#[derive(Clone, Copy)]
pub(super) struct NotificationPaint {
    pub(super) scale: f32,
    pub(super) now: u64,
    pub(super) focus: Option<DrawerAction>,
    pub(super) pointer: Option<(f64, f64)>,
}

pub(super) fn notification_dismiss_region(row: Region, scale: f32) -> Region {
    // `prototype.html .notif .x`: reserve this column even when hidden.
    let side = chrome::drawer_px(26, scale);
    Region::new(
        (row.x + row.width) as i32 - 5 - side,
        row.y as i32 + (row.height as i32 - side) / 2,
        side,
        side,
    )
}

pub(super) fn notification_controls(
    layout: &chrome::NotificationLayout,
    groups: &[Vec<usize>; 2],
    scale: f32,
) -> Vec<(Region, DrawerAction)> {
    let mut controls = vec![(layout.dnd, DrawerAction::Dnd)];
    for (rows, indices) in layout.rows.iter().zip(groups) {
        for (&row, &index) in rows.iter().zip(indices) {
            controls.push((row, DrawerAction::Notice(index)));
            controls.push((
                notification_dismiss_region(row, scale),
                DrawerAction::DismissNotice(index),
            ));
        }
    }
    controls
}

pub(super) fn drawer_reveal(region: Region, viewport: Region, scroll: i32, max_scroll: i32) -> i32 {
    if region.height > viewport.height {
        return scroll;
    }
    let delta = if region.y < viewport.y {
        (region.y - viewport.y).floor()
    } else {
        (region.y + region.height - viewport.y - viewport.height)
            .max(0.0)
            .ceil()
    };
    (scroll + delta as i32).clamp(0, max_scroll)
}

/// The dimming layer behind the drawer.
pub(super) struct Veil {
    pub(super) surface: LayerSurface,
    pub(super) pool: SlotPool,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) anim: Option<OrgAuroraSurfaceAnimV1>,
    pub(super) appear: Spring,
    pub(super) closing: bool,
    /// The compositor has sent its size. A buffer must not be attached before
    /// that, or the connection is dropped for a protocol error.
    pub(super) configured: bool,
}

// prototype.html .q-tile uses the same outline for the card and its feedback.
pub(super) const QUICK_TILE_RADIUS: f32 = 11.0;

/// A click in the smart centre or on its veil.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DrawerAction {
    Close,
    Tab(usize),
    /// Toggle do-not-disturb.
    Dnd,
    /// Toggle the dark theme from the quick-settings tile.
    Dark,
    Switch(quick_settings::Control),
    Miracast,
    /// Open the full Settings window.
    OpenSettings,
    /// The two quick-settings links to Settings occupy distinct focus stops.
    QuickConnection(usize),
    /// Lock the session.
    Lock,
    /// Clear the notification history.
    ClearAll,
    /// Mark a notification as read, using its index in the stored history.
    Notice(usize),
    DismissNotice(usize),
    /// A press on a quick-settings slider: begins a drag at that position.
    Slider(SliderKind),
    /// The AI tab's send button.
    AiSend,
    /// A suggestion chip, by index into the tab's prompt list.
    AiPrompt(usize),
    /// The AI prompt field (keyboard focus is already exclusive).
    AiFocus,
    /// Toggle between the three latest AI rows and the fuller history.
    AiShowHistory,
    /// The progress card's rollback button: cancel the running plan.
    AiCancelRun,
    /// The progress card's 后台运行 button.
    AiBackgroundRun,
    /// The newest history row's 撤销 text button.
    AiUndo,
    /// A transport button on the quick-settings media card.
    Media(MediaControl),
    /// Clicking the cover/title area of the quick-settings media card raises
    /// the MPRIS player when it advertises `CanRaise`.
    MediaRaise,
}

/// The AI tab's three prompt chips, in the design's order.
pub(super) fn ai_suggestions() -> [aurora_i18n::common::Key; 3] {
    [
        aurora_i18n::common::Key::AiSuggestionArchive,
        aurora_i18n::common::Key::AiSuggestionDisplay,
        aurora_i18n::common::Key::AiSuggestionScreenshot,
    ]
}

/// The context card's three prompts, in the design's order.
pub(super) fn ai_context_prompts() -> [aurora_i18n::common::Key; 3] {
    [
        aurora_i18n::common::Key::AiSuggestionSummarize,
        aurora_i18n::common::Key::AiSuggestionDuplicates,
        aurora_i18n::common::Key::AiSuggestionOrganize,
    ]
}

#[derive(Clone, Copy)]
pub(super) enum AiChipStyle {
    Suggestion,
    Context,
}

impl AiChipStyle {
    // `.ai-chips button` and `.ctx-card .ai-chips button`.
    pub(super) fn metrics(self) -> (i32, i32, f32, f32) {
        match self {
            Self::Suggestion => (22, 7, 8.5, 6.0),
            Self::Context => (20, 6, 8.0, 5.0),
        }
    }
}

/// Which footer promise the permission modal makes.
///
/// The delivery's own ai-plan screen shows `~/下载 → ~/文稿/项目` while its
/// footer says the plan only touches the App Space. A plan that moves or
/// renames real files must say where those files actually go; only
/// settings-only plans keep the delivered App Space line.
pub(super) fn ai_modal_scope_key(plan: &AiPlan) -> l10n::Key {
    if plan.actions.iter().any(|action| {
        matches!(
            action,
            AiAction::MoveFiles { .. } | AiAction::RenameFile { .. }
        )
    }) {
        l10n::Key::AiModalScopeFiles
    } else {
        l10n::Key::AiModalScope
    }
}

/// Debug-only barrier between a progress repaint and a scene-test screenshot.
///
/// The compositor dispatches clients before it polls the control socket, so a
/// completed `snapshot` round-trip after the drawer commit proves the commit is
/// in the compositor's scene; the request it sends next will capture the new
/// count rather than the previous frame. Production never calls this.
#[cfg(debug_assertions)]
pub(super) fn debug_sync_drawer() {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let path = PathBuf::from(runtime).join(aurora_common::ipc::CONTROL_SOCKET_NAME);
    let _ = aurora_common::ipc::control_call(
        &path,
        &aurora_common::ipc::ControlRequest::Snapshot,
        Duration::from_secs(2),
    );
}

/// One slider's identity in the quick-settings pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SliderKind {
    Brightness,
    Volume,
}

/// A slider drag in progress.
pub(super) struct SliderDrag {
    pub(super) kind: SliderKind,
    /// The track the drag started on, in drawer-surface coordinates.
    pub(super) track: Region,
    /// The level most recently committed, so a motion event that does not
    /// change the whole percent does not spawn another process.
    pub(super) last: u8,
}

impl Shell {
    /// Open the drawer on `tab`, closing the launcher and any other overlay.
    ///
    /// The design says "opening the drawer closes the other popups"; the
    /// launcher and the drawer are both full-screen overlays and cannot share
    /// the screen, so opening one closes the other.
    pub(super) fn open_drawer(
        &mut self,
        tab: chrome::DrawerTab,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        self.close_app_menu();
        self.close_launcher();
        self.close_calendar();
        // The design says "opening the drawer closes the other popups". The
        // stack is the one that matters: it floats over the right-hand side,
        // exactly where the drawer goes, so leaving it up would paint
        // notifications on top of their own list.
        if !self.toasts.is_empty() {
            self.clear_toasts();
            eprintln!("notifications hidden for the drawer");
        }
        if let Some(drawer) = self.drawer.as_mut() {
            // Already open: switch tabs rather than rebuilding the surface,
            // so the slide-in does not replay.
            if drawer.tab != tab || drawer.closing {
                drawer.scrollable = DrawerScroll::default();
                drawer.pointer = None;
                drawer.focus = (tab == chrome::DrawerTab::Ai).then_some(DrawerAction::AiFocus);
            }
            drawer.tab = tab;
            drawer.closing = false;
            if let Some(anim) = drawer.anim.as_ref() {
                anim.animate_transform(0.0, 0.0, 1.0, 1.0, 1.0, 0.5, AnimCurve::SpringSmooth, 0);
                anim.animate_opacity(1.0, AnimCurve::EaseStandard, 200);
                if anim.version() >= 2 {
                    anim.animate_blur_strength(1.0, AnimCurve::EaseStandard, 200);
                }
            } else {
                drawer.appear.set_target(1.0);
            }
            drawer
                .surface
                .set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            if let Some(veil) = self.veil.as_mut() {
                veil.closing = false;
                if let Some(anim) = veil.anim.as_ref() {
                    anim.animate_opacity(1.0, AnimCurve::EaseStandard, 240);
                } else {
                    veil.appear.set_target(1.0);
                }
            }
            if tab == chrome::DrawerTab::Ai {
                self.ai.history_requested = false;
                self.request_ai_history();
            }
            return self.draw_drawer();
        }

        let (width, height) = self.drawer_size();
        let veil_layer = self.create_layer_surface(qh, Layer::Overlay, Some("aurora-veil"), None);
        // Anchored on all four sides, so the compositor assigns the whole
        // output: layer-shell requires a 0x0 requested size in that case, and
        // asking for the output size here is a protocol error that kills the
        // connection.
        veil_layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        veil_layer.set_size(0, 0);
        veil_layer.set_exclusive_zone(0);
        veil_layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        veil_layer.commit();
        let veil_pool = SlotPool::new((width as usize * height as usize * 4).max(1), &self.shm)
            .context("creating the veil pool")?;
        let veil_anim = self.create_surface_anim(veil_layer.wl_surface(), AnimTarget::Veil, qh);
        if let Some(anim) = veil_anim.as_ref() {
            anim.set_from_opacity(0.0);
            anim.animate_opacity(1.0, AnimCurve::EaseStandard, 240);
        }
        let mut veil_appear = Spring::new(SpringConfig::SNAPPY, 0.0);
        veil_appear.set_target(1.0);
        if self.settings.reduce_motion || veil_anim.is_some() {
            veil_appear.snap_to(1.0);
        }
        self.veil = Some(Veil {
            surface: veil_layer,
            pool: veil_pool,
            width,
            height,
            anim: veil_anim,
            appear: veil_appear,
            closing: false,
            configured: false,
        });

        let layer =
            self.create_layer_surface(qh, Layer::Overlay, Some("aurora-smart-centre"), None);
        // Anchored TOP|RIGHT|BOTTOM with height 0 asks the compositor to fill
        // the vertical space, which is what "full height" means for a layer
        // surface. A zero height is legal only when both vertical edges are
        // anchored; without `set_anchor` the compositor drops the connection
        // with "height 0 requested without setting top and bottom anchors".
        layer.set_anchor(Anchor::TOP | Anchor::RIGHT | Anchor::BOTTOM);
        layer.set_size(chrome::DRAWER_W as u32, 0);
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.commit();
        let pool = SlotPool::new(
            (chrome::DRAWER_W as usize * height as usize * 4).max(1),
            &self.shm,
        )
        .context("creating the drawer pool")?;
        let acrylic = self.create_acrylic(
            layer.wl_surface(),
            qh,
            0.0,
            0.0,
            chrome::DRAWER_W as f64,
            height as f64,
            0.0,
        );
        let drawer_anim = self.create_surface_anim(layer.wl_surface(), AnimTarget::Drawer, qh);
        if let Some(anim) = drawer_anim.as_ref() {
            anim.set_from_transform(28.0, 0.0, 1.0, 1.0, 1.0, 0.5);
            anim.set_from_opacity(0.0);
            anim.animate_transform(0.0, 0.0, 1.0, 1.0, 1.0, 0.5, AnimCurve::SpringSmooth, 0);
            anim.animate_opacity(1.0, AnimCurve::EaseStandard, 200);
            if anim.version() >= 2 {
                anim.set_from_blur_strength(0.0);
                anim.animate_blur_strength(1.0, AnimCurve::EaseStandard, 200);
            }
        }
        let mut appear = Spring::new(SpringConfig::SMOOTH, 0.0);
        appear.set_target(1.0);
        if self.settings.reduce_motion || drawer_anim.is_some() {
            appear.snap_to(1.0);
        }
        self.drawer = Some(SmartCentre {
            feedback: aurora_ui::Feedback::default(),
            surface: layer,
            pool,
            width: chrome::DRAWER_W as u32,
            height,
            tab,
            chrome_regions: Vec::new(),
            pane_regions: Vec::new(),
            focus: (tab == chrome::DrawerTab::Ai).then_some(DrawerAction::AiFocus),
            scrollable: DrawerScroll::default(),
            pointer: None,
            acrylic,
            anim: drawer_anim,
            appear,
            tab_capsule: None,
            closing: false,
            configured: false,
        });
        eprintln!("smart centre open tab={:?}", tab);
        if tab == chrome::DrawerTab::Ai {
            self.ai.history_requested = false;
            self.request_ai_history();
        }
        // The surfaces are not configured yet. Committing a buffer to an
        // unconfigured layer surface is a protocol error that tears down the
        // whole connection, which is what the first version did. The configure
        // handler paints both.
        Ok(())
    }

    // --- quick-settings sliders -------------------------------------------

    /// Act on a hardware media key.
    ///
    /// Every key path goes through `au_audio` / `aurora-power` rather than
    /// writing state here, so the OSD always shows what the device actually
    /// did. The step is 5 % for volume and 10 % for brightness: a panel that
    /// dims by 5 % per press needs twenty presses to go dark, which is more
    /// than the usual laptop key does.
    pub(super) fn handle_media_key(
        &mut self,
        key: aurora_common::ipc::MediaKey,
        qh: &QueueHandle<Self>,
    ) {
        use aurora_common::ipc::MediaKey;
        match key {
            MediaKey::VolumeUp | MediaKey::VolumeDown | MediaKey::VolumeMute => {
                let audio = aurora_audio::Audio::new();
                let result = match key {
                    MediaKey::VolumeMute => audio.toggle_mute(),
                    MediaKey::VolumeUp => {
                        // A press on a muted sink must make sound, not silently
                        // raise a level nobody can hear.
                        audio.unmute().and_then(|()| {
                            let current = audio.status()?.volume;
                            audio.set_volume(current.saturating_add(5).min(100))
                        })
                    }
                    _ => audio
                        .status()
                        .and_then(|snapshot| audio.set_volume(snapshot.volume.saturating_sub(5))),
                };
                match result.and_then(|()| audio.status()) {
                    Ok(snapshot) => {
                        self.volume_cache.store(snapshot);
                        // Mute is its own OSD kind: the design draws a muted
                        // icon and no bar, so the level is not the news.
                        let kind = if snapshot.muted { "mute" } else { "volume" };
                        let value = if snapshot.muted { 0 } else { snapshot.volume };
                        eprintln!("media key {:?}: {}", key, snapshot.summary());
                        if !snapshot.muted {
                            self.play_sound(
                                aurora_common::ipc::SoundEvent::VolumeFeedback,
                                Some(snapshot.volume),
                            );
                        }
                        self.show_osd(kind.to_string(), value, qh);
                    }
                    Err(err) => eprintln!("media key {:?} failed: {err}", key),
                }
                // The drawer may be open on the pane that shows this slider.
                if self
                    .drawer
                    .as_ref()
                    .is_some_and(|drawer| drawer.tab == chrome::DrawerTab::Quick)
                    && let Err(err) = self.draw_drawer()
                {
                    eprintln!("drawer redraw failed: {err:?}");
                }
            }
            MediaKey::BrightnessUp | MediaKey::BrightnessDown => {
                let Some(device) = self.brightness_cache.state().cloned() else {
                    eprintln!("media key {:?}: no backlight", key);
                    return;
                };
                let current = device.percent();
                let next = if key == MediaKey::BrightnessUp {
                    current.saturating_add(10).min(100)
                } else {
                    current.saturating_sub(10)
                };
                let path = std::env::var_os("AURORA_POWER")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("aurora-power"));
                let result = std::process::Command::new(&path)
                    .args([
                        "brightness",
                        &next.to_string(),
                        "--device",
                        &device.device,
                        "--max",
                        &device.max.to_string(),
                    ])
                    .output();
                match result {
                    Ok(output) if output.status.success() => {
                        let raw = (u64::from(next) * u64::from(device.max) / 100) as u32;
                        self.brightness_cache.store(raw);
                        eprintln!("media key {:?}: brightness {next}%", key);
                        self.show_osd("brightness".to_string(), next, qh);
                    }
                    Ok(output) => eprintln!(
                        "media key {:?} failed: {}",
                        key,
                        String::from_utf8_lossy(&output.stderr).trim()
                    ),
                    Err(err) => eprintln!("media key {:?} failed: {err}", key),
                }
                if self
                    .drawer
                    .as_ref()
                    .is_some_and(|drawer| drawer.tab == chrome::DrawerTab::Quick)
                    && let Err(err) = self.draw_drawer()
                {
                    eprintln!("drawer redraw failed: {err:?}");
                }
            }
        }
    }

    /// Begin a slider drag with a press at `x` on `track`.
    pub(super) fn begin_slider(&mut self, kind: SliderKind, track: Region, x: f64) {
        let percent = chrome::slider_percent(track, x);
        self.slider_drag = Some(SliderDrag {
            kind,
            track,
            last: percent,
        });
        eprintln!("slider {:?} grabbed at {percent}%", kind);
        // A press is also the first position: clicking the middle of the track
        // has to jump the level there, not wait for a motion event that may
        // never come.
        self.commit_slider(kind, percent);
    }

    /// Move the active drag to `x` and commit when the whole percent changes.
    pub(super) fn drag_slider(&mut self, x: f64) {
        let Some(drag) = self.slider_drag.as_ref() else {
            return;
        };
        let kind = drag.kind;
        let percent = chrome::slider_percent(drag.track, x);
        if percent == drag.last {
            return;
        }
        if let Some(drag) = self.slider_drag.as_mut() {
            drag.last = percent;
        }
        self.commit_slider(kind, percent);
    }

    /// Send a level to the device and record it so the next paint agrees.
    ///
    /// A failure is logged rather than shown: the slider's own value snapping
    /// back to the device's real level *is* the feedback, and a desktop that
    /// put an error toast on every pixel of a drag over a missing sink would be
    /// worse than one that quietly does nothing.
    fn commit_slider(&mut self, kind: SliderKind, percent: u8) {
        match kind {
            SliderKind::Volume => {
                let audio = aurora_audio::Audio::new();
                match audio.set_volume(percent) {
                    Ok(()) => {
                        let muted = self
                            .volume_cache
                            .state()
                            .is_some_and(|snapshot| snapshot.muted);
                        self.volume_cache.store(aurora_audio::Snapshot {
                            volume: percent,
                            muted,
                        });
                        if !muted {
                            self.play_sound(
                                aurora_common::ipc::SoundEvent::VolumeFeedback,
                                Some(percent),
                            );
                        }
                        eprintln!("volume set to {percent}%");
                    }
                    Err(err) => eprintln!("volume set to {percent}% failed: {err}"),
                }
            }
            SliderKind::Brightness => {
                let Some(device) = self.brightness_cache.state().cloned() else {
                    return;
                };
                let raw = (u64::from(percent) * u64::from(device.max) / 100) as u32;
                let path = std::env::var_os("AURORA_POWER")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("aurora-power"));
                let result = std::process::Command::new(&path)
                    .args([
                        "brightness",
                        &percent.to_string(),
                        "--device",
                        &device.device,
                        "--max",
                        &device.max.to_string(),
                    ])
                    .output();
                match result {
                    Ok(output) if output.status.success() => {
                        self.brightness_cache.store(raw);
                        eprintln!("brightness set to {percent}%");
                    }
                    Ok(output) => eprintln!(
                        "brightness set to {percent}% failed: {}",
                        String::from_utf8_lossy(&output.stderr).trim()
                    ),
                    Err(err) => eprintln!("brightness set to {percent}% failed: {err}"),
                }
            }
        }
        // The drawer's OSD is the level readout; repaint it in place.
        if let Err(err) = self.draw_drawer() {
            eprintln!("drawer redraw failed: {err:?}");
        }
    }

    /// Close the drawer and its veil, animating when motion is allowed.
    pub(super) fn close_drawer(&mut self) {
        let reduce_motion = self.settings.reduce_motion;
        if let Some(drawer) = self.drawer.as_mut() {
            self.search_ime.disable_for(drawer.surface.wl_surface());
            if drawer.closing {
                return;
            }
            drawer.closing = true;
            if reduce_motion {
                drawer.appear.snap_to(0.0);
            } else {
                drawer
                    .surface
                    .set_keyboard_interactivity(KeyboardInteractivity::None);
                if let Some(anim) = drawer.anim.as_ref() {
                    anim.animate_transform(
                        28.0,
                        0.0,
                        1.0,
                        1.0,
                        1.0,
                        0.5,
                        AnimCurve::SpringSmooth,
                        0,
                    );
                    anim.animate_opacity(0.0, AnimCurve::EaseStandard, 180);
                    if anim.version() >= 2 {
                        anim.animate_blur_strength(0.0, AnimCurve::EaseStandard, 180);
                    }
                } else {
                    drawer.appear.set_target(0.0);
                }
                drawer.surface.commit();
            }
        }
        if let Some(veil) = self.veil.as_mut() {
            veil.closing = true;
            if reduce_motion {
                veil.appear.snap_to(0.0);
            } else if let Some(anim) = veil.anim.as_ref() {
                anim.animate_opacity(0.0, AnimCurve::EaseStandard, 180);
                veil.surface.commit();
            } else {
                veil.appear.set_target(0.0);
            }
        }
        if reduce_motion {
            if let Some(drawer) = self.drawer.take() {
                Shell::destroy_overlay_acrylic(drawer.acrylic);
                Shell::destroy_surface_anim(drawer.anim);
            }
            if let Some(veil) = self.veil.take() {
                Shell::destroy_surface_anim(veil.anim);
            }
            eprintln!("smart centre closed");
        }
    }

    /// Whether the drawer's open animation or 3-tab sliding capsule is still running.
    pub(super) fn drawer_animating(&self) -> bool {
        self.drawer.as_ref().is_some_and(|drawer| {
            (drawer.anim.is_none() && !drawer.appear.is_settled())
                || drawer
                    .tab_capsule
                    .as_ref()
                    .is_some_and(|capsule| !capsule.is_settled())
        }) || self
            .veil
            .as_ref()
            .is_some_and(|veil| veil.anim.is_none() && !veil.appear.is_settled())
    }

    /// Advance the drawer's springs and drop it once closed.
    pub(super) fn tick_drawer(&mut self, dt: f32) {
        let mut finished = false;
        let reduce = self.settings.reduce_motion;
        if let Some(drawer) = self.drawer.as_mut() {
            if drawer.anim.is_none() {
                drawer.appear.step(dt);
                if drawer.closing && drawer.appear.is_settled() {
                    finished = true;
                }
            }
            if let Some(capsule) = drawer.tab_capsule.as_mut()
                && !capsule.is_settled()
            {
                if reduce {
                    let target = capsule.target();
                    capsule.snap_to(target);
                } else {
                    capsule.step(dt);
                }
            }
        }
        let mut veil_finished = false;
        if let Some(veil) = self.veil.as_mut()
            && veil.anim.is_none()
        {
            veil.appear.step(dt);
            if veil.closing && veil.appear.is_settled() {
                veil_finished = true;
            }
        }
        if finished && let Some(drawer) = self.drawer.take() {
            Shell::destroy_overlay_acrylic(drawer.acrylic);
            Shell::destroy_surface_anim(drawer.anim);
            eprintln!("smart centre closed");
        }
        if veil_finished && let Some(veil) = self.veil.take() {
            Shell::destroy_surface_anim(veil.anim);
        }
    }

    /// The drawer covers the whole output height and 402 px of its width.
    fn drawer_size(&self) -> (u32, u32) {
        let (width, height) = self.screen_size;
        (width.max(1), height.max(1))
    }

    // --- AI tab and permission modal --------------------------------------

    /// Take the poller's latest answer.
    ///
    /// The card reads the snapshot on every frame; this only stores it and
    /// leaves a line the integration test can assert on. Logging on change
    /// rather than per poll keeps a quiet session quiet while still proving
    /// the player name, track and state reached the shell.
    pub(super) fn handle_media_event(&mut self, event: media::Event) {
        let changed = self.media.snapshot != event.snapshot || !self.media.reported;
        self.media.reported = true;
        self.media.snapshot = event.snapshot;
        self.media.art = event.art;
        if !changed {
            return;
        }
        match &self.media.snapshot {
            Some(snapshot) => eprintln!(
                "media card: player={} status={} title={:?} artist={:?} album={:?}",
                snapshot.player,
                snapshot.status.as_str(),
                snapshot.title,
                snapshot.artists.join(", "),
                snapshot.album.as_deref().unwrap_or("")
            ),
            None => eprintln!("media card: none"),
        }
    }

    /// Run a click in the smart centre (drawer or veil).
    pub(super) fn network_summary(&self) -> String {
        if self.quick_settings.network_line.is_empty() {
            return "Offline".to_owned();
        }
        self.quick_settings.network_line.clone()
    }

    pub(super) fn bluetooth_summary(&self) -> Option<String> {
        self.quick_settings.bluetooth.as_ref()?.summary()
    }

    pub(super) fn update_quick_settings(
        &mut self,
        event: quick_settings::Event,
        qh: &QueueHandle<Self>,
    ) {
        use aurora_common::ipc::SoundEvent;
        use quick_settings::Control;

        // Detect Bluetooth / audio peripheral hotplug and battery transitions
        // for UF40 system cues without spamming on initial startup snapshot.
        let bt_connected = event
            .snapshot
            .bluetooth
            .as_ref()
            .map(|bt| bt.devices.iter().filter(|d| d.connected).count());
        let sink_count = event.snapshot.audio.as_ref().map(|a| a.sinks.len());
        if let (Some(prev), Some(curr)) = (self.prev_bt_connected, bt_connected) {
            if curr > prev {
                self.play_sound(SoundEvent::DeviceAdded, None);
            } else if curr < prev {
                self.play_sound(SoundEvent::DeviceRemoved, None);
            }
        } else if let (Some(prev), Some(curr)) = (self.prev_sink_count, sink_count) {
            if curr > prev {
                self.play_sound(SoundEvent::DeviceAdded, None);
            } else if curr < prev {
                self.play_sound(SoundEvent::DeviceRemoved, None);
            }
        }
        if bt_connected.is_some() {
            self.prev_bt_connected = bt_connected;
        }
        if sink_count.is_some() {
            self.prev_sink_count = sink_count;
        }
        if let Some(charging) = event.snapshot.battery_charging {
            if self.prev_charging == Some(false) && charging {
                self.play_sound(SoundEvent::PowerPlug, None);
            }
            if charging {
                self.low_battery_warned = false;
            } else if let Some(pct) = event.snapshot.battery_percent
                && pct <= 15
                && !self.low_battery_warned
            {
                self.low_battery_warned = true;
                self.play_sound(SoundEvent::BatteryLow, None);
            }
            self.prev_charging = Some(charging);
        }

        if self.quick_settings != event.snapshot {
            self.quick_settings = event.snapshot;
            self.dirty = true;
            if self
                .drawer
                .as_ref()
                .is_some_and(|drawer| drawer.tab == chrome::DrawerTab::Quick)
                && let Err(err) = self.draw_drawer()
            {
                eprintln!("drawer redraw failed: {err:?}");
            }
        }
        if let Some((control, result)) = event.result {
            self.quick_switch_pending = false;
            if let Err(err) = result {
                let label = match control {
                    Control::Wifi => "Wi-Fi".to_string(),
                    Control::Bluetooth => l10n::t(l10n::Key::QuickBluetooth),
                    Control::PowerSaver => l10n::t(l10n::Key::QuickPowerSaving),
                    Control::MicMute | Control::CycleOutput => l10n::t(l10n::Key::Volume),
                };
                eprintln!("quick settings {control:?} failed: {err:#}");
                self.play_sound(SoundEvent::Error, None);
                self.show_notification(label, err.to_string(), qh);
            }
        }
    }

    pub(super) fn drawer_key(&mut self, key: Keysym, qh: &QueueHandle<Self>) {
        if self.modifiers.ctrl || self.modifiers.alt || self.modifiers.logo {
            return;
        }
        let Some(drawer) = self.drawer.as_mut().filter(|drawer| !drawer.closing) else {
            return;
        };
        let controls: Vec<_> = drawer
            .chrome_regions
            .iter()
            .chain(
                drawer
                    .scrollable
                    .data
                    .iter()
                    .flat_map(|body| &body.controls),
            )
            .chain(&drawer.pane_regions)
            .map(|(_, action)| *action)
            .collect();
        if controls.is_empty() {
            return;
        }
        let current = controls
            .iter()
            .position(|action| Some(*action) == drawer.focus);
        if let Some(DrawerAction::Slider(kind)) = current.map(|index| controls[index])
            && matches!(
                key,
                Keysym::Left
                    | Keysym::Right
                    | Keysym::Up
                    | Keysym::Down
                    | Keysym::Home
                    | Keysym::End
                    | Keysym::Page_Up
                    | Keysym::Page_Down
            )
        {
            let level = match kind {
                SliderKind::Brightness => {
                    self.brightness_cache.state().map(|device| device.percent())
                }
                SliderKind::Volume => self.volume_cache.state().map(|volume| volume.volume),
            };
            if let Some(level) = level {
                let next = match key {
                    Keysym::Home => 0,
                    Keysym::End => 100,
                    Keysym::Page_Up => level.saturating_add(10).min(100),
                    Keysym::Page_Down => level.saturating_sub(10),
                    Keysym::Left | Keysym::Down => level.saturating_sub(1),
                    _ => level.saturating_add(1).min(100),
                };
                if next != level {
                    self.commit_slider(kind, next);
                }
            }
            return;
        }
        let step = |index: usize, direction: isize| {
            (index as isize + direction).rem_euclid(controls.len() as isize) as usize
        };
        let next = match key {
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                if self.modifiers.shift || key == Keysym::ISO_Left_Tab {
                    current.map_or(controls.len() - 1, |index| step(index, -1))
                } else {
                    current.map_or(0, |index| step(index, 1))
                }
            }
            Keysym::Home => 0,
            Keysym::End => controls.len() - 1,
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                if let Some(index) = current {
                    if controls[index] == DrawerAction::Tab(0)
                        && drawer.tab == chrome::DrawerTab::Ai
                    {
                        drawer.focus = Some(DrawerAction::AiFocus);
                        let _ = self.draw_drawer();
                        return;
                    }
                    self.activate_drawer(controls[index], qh);
                }
                return;
            }
            Keysym::Left | Keysym::Right | Keysym::Up | Keysym::Down => {
                let Some(index) = current else { return };
                let direction = if matches!(key, Keysym::Left | Keysym::Up) {
                    -1
                } else {
                    1
                };
                let horizontal = matches!(key, Keysym::Left | Keysym::Right);
                let tiles = [
                    DrawerAction::Switch(quick_settings::Control::Wifi),
                    DrawerAction::Switch(quick_settings::Control::Bluetooth),
                    DrawerAction::Dnd,
                    DrawerAction::Dark,
                    DrawerAction::Miracast,
                    DrawerAction::Switch(quick_settings::Control::PowerSaver),
                ];
                if drawer.tab == chrome::DrawerTab::Quick
                    && let Some(tile) = tiles.iter().position(|action| *action == controls[index])
                {
                    let columns = chrome::DRAWER_TILE_COLUMNS as isize;
                    let stride = if horizontal {
                        direction
                    } else {
                        direction * columns
                    };
                    let mut neighbor = tile as isize + stride;
                    let mut target = if horizontal {
                        index
                    } else {
                        step(index, direction)
                    };
                    while (0..tiles.len() as isize).contains(&neighbor)
                        && (!horizontal || neighbor / columns == tile as isize / columns)
                    {
                        if let Some(index) = controls
                            .iter()
                            .position(|action| *action == tiles[neighbor as usize])
                        {
                            target = index;
                            break;
                        }
                        neighbor += stride;
                    }
                    target
                } else if let DrawerAction::Tab(tab) = controls[index]
                    && horizontal
                {
                    1 + (tab as isize + direction)
                        .rem_euclid(chrome::DrawerTab::CHOICES.len() as isize)
                        as usize
                } else {
                    step(index, direction)
                }
            }
            _ => return,
        };
        drawer.focus = Some(controls[next]);
        if let Err(err) = self.draw_drawer() {
            eprintln!("drawer redraw failed: {err:?}");
        }
    }

    pub(super) fn activate_drawer(&mut self, action: DrawerAction, qh: &QueueHandle<Self>) {
        use aurora_common::ipc::SoundEvent;
        match action {
            DrawerAction::Close => {
                self.play_sound(SoundEvent::MenuClose, None);
                self.close_drawer();
            }
            // Sliders need either a pointer position or an adjustment key.
            DrawerAction::Slider(_) => {}
            DrawerAction::Tab(_)
            | DrawerAction::AiFocus
            | DrawerAction::Dnd
            | DrawerAction::Dark
            | DrawerAction::Switch(_) => {}
            _ => self.play_sound(SoundEvent::ButtonClick, None),
        }
        match action {
            DrawerAction::Close | DrawerAction::Slider(_) => {}
            DrawerAction::Tab(index) => {
                if let Some(tab) = chrome::DrawerTab::CHOICES.get(index)
                    && let Some(drawer) = self.drawer.as_mut()
                {
                    let changed = drawer.tab != *tab;
                    if changed {
                        drawer.scrollable = DrawerScroll::default();
                        drawer.pointer = None;
                    }
                    drawer.tab = *tab;
                    if *tab == chrome::DrawerTab::Ai {
                        if drawer.focus.is_none() {
                            drawer.focus = Some(DrawerAction::AiFocus);
                        }
                        self.ai.history_requested = false;
                    }
                    if changed {
                        self.play_sound(aurora_common::ipc::SoundEvent::TabSwitch, None);
                    }
                    if let Err(err) = self.draw_drawer() {
                        eprintln!("drawer redraw failed: {err:?}");
                    }
                }
                if chrome::DrawerTab::CHOICES.get(index) == Some(&chrome::DrawerTab::Ai) {
                    self.request_ai_history();
                }
            }
            DrawerAction::AiFocus => {
                if let Some(drawer) = self.drawer.as_mut() {
                    drawer.focus = Some(DrawerAction::AiFocus);
                }
                self.request_ai_history();
                let _ = self.draw_drawer();
            }
            DrawerAction::AiSend => {
                let prompt = self.ai.input.text().to_string();
                self.submit_ai(prompt);
            }
            DrawerAction::AiPrompt(index) => {
                let suggestions = ai_suggestions();
                let prompt = if let Some(key) = suggestions.get(index) {
                    Some(*key)
                } else {
                    ai_context_prompts()
                        .get(index.saturating_sub(suggestions.len()))
                        .copied()
                };
                if let Some(key) = prompt {
                    self.ai.show_all_history = false;
                    self.submit_ai(aurora_i18n::common::t(key));
                }
            }
            DrawerAction::AiShowHistory => {
                self.ai.show_all_history = !self.ai.show_all_history;
                if self.ai.show_all_history {
                    self.ai.history_requested = false;
                    self.request_ai_history();
                }
                if let Err(err) = self.draw_drawer() {
                    eprintln!("drawer redraw failed: {err:?}");
                }
            }
            DrawerAction::AiCancelRun => self.cancel_ai_run(),
            DrawerAction::AiBackgroundRun => self.background_ai_run(),
            DrawerAction::AiUndo => self.undo_ai(),
            DrawerAction::Dnd => {
                self.dnd = !self.dnd;
                self.edit_settings(|settings| settings.dnd = !settings.dnd);
                self.dnd = self.settings.dnd;
                self.play_sound(
                    if self.dnd {
                        aurora_common::ipc::SoundEvent::ToggleOn
                    } else {
                        aurora_common::ipc::SoundEvent::ToggleOff
                    },
                    None,
                );
                if let Err(err) = self.draw_drawer() {
                    eprintln!("drawer redraw failed: {err:?}");
                }
                if let Err(err) = self.draw_ribbon_all() {
                    eprintln!("ribbon redraw failed: {err:?}");
                }
            }
            DrawerAction::Dark => {
                self.edit_settings(|settings| settings.dark = !settings.dark);
                self.play_sound(
                    if self.settings.dark {
                        aurora_common::ipc::SoundEvent::ToggleOn
                    } else {
                        aurora_common::ipc::SoundEvent::ToggleOff
                    },
                    None,
                );
                self.dirty = true;
                self.update_acrylic();
                if let Err(err) = self.draw_drawer() {
                    eprintln!("drawer redraw failed: {err:?}");
                }
            }
            DrawerAction::Switch(control) => {
                let will_enable = self.quick_settings.powered(control) != Some(true);
                if !self.quick_switch_pending
                    && let Some(tx) = &self.quick_settings_tx
                    && tx.send(control).is_ok()
                {
                    self.quick_switch_pending = true;
                    self.play_sound(
                        if will_enable {
                            aurora_common::ipc::SoundEvent::ToggleOn
                        } else {
                            aurora_common::ipc::SoundEvent::ToggleOff
                        },
                        None,
                    );
                }
            }
            DrawerAction::Miracast => {
                if let Some(id) = self
                    .running_app(quick_settings::MIRACAST_APP_ID)
                    .map(|window| window.id)
                {
                    self.queue_command(ShellCommand::Activate { id });
                    self.close_drawer();
                } else {
                    match Self::spawn_miracast() {
                        Ok(()) => self.close_drawer(),
                        Err(err) => self.show_notification(
                            l10n::t(l10n::Key::QuickCast).to_string(),
                            err.to_string(),
                            qh,
                        ),
                    }
                }
            }
            DrawerAction::OpenSettings | DrawerAction::QuickConnection(_) => {
                self.launch_action(LauncherAction::Settings);
                self.close_drawer();
            }
            DrawerAction::Lock => self.start_lock_client(),
            DrawerAction::Media(action) => {
                if let Err(err) = self.media.control(action) {
                    eprintln!("media control {} failed: {err:#}", action.label());
                }
                // The poller re-polls immediately after a control, so the
                // icon and title catch up without waiting the full interval.
                if let Err(err) = self.draw_drawer() {
                    eprintln!("drawer redraw failed: {err:?}");
                }
            }
            DrawerAction::MediaRaise => {
                if let Err(err) = self.media.raise() {
                    eprintln!("media raise failed: {err:#}");
                } else {
                    self.close_drawer();
                }
            }
            DrawerAction::ClearAll => {
                self.history.clear();
                if let Some(drawer) = self.drawer.as_mut()
                    && drawer.focus == Some(DrawerAction::ClearAll)
                {
                    drawer.focus = Some(DrawerAction::OpenSettings);
                }
                self.refresh_notification_history();
            }
            DrawerAction::Notice(index) => {
                if let Some(notice) = self.history.notices.get_mut(index)
                    && !notice.read
                {
                    notice.read = true;
                    self.refresh_notification_history();
                }
            }
            DrawerAction::DismissNotice(index) => {
                if index >= self.history.notices.len() {
                    return;
                }
                if let Some(drawer) = self.drawer.as_mut()
                    && drawer.focus == Some(action)
                    && let Some(content) = &drawer.scrollable.data
                {
                    let mut order =
                        content
                            .controls
                            .iter()
                            .filter_map(|(_, action)| match action {
                                DrawerAction::DismissNotice(index) => Some(*index),
                                _ => None,
                            });
                    let mut previous = None;
                    for neighbor in order.by_ref() {
                        if neighbor == index {
                            break;
                        }
                        previous = Some(neighbor);
                    }
                    drawer.focus = Some(order.next().or(previous).map_or(
                        DrawerAction::Dnd,
                        |neighbor| {
                            DrawerAction::DismissNotice(neighbor - usize::from(neighbor > index))
                        },
                    ));
                }
                self.history.notices.remove(index);
                self.refresh_notification_history();
            }
        }
        let _ = qh;
    }

    fn refresh_notification_history(&mut self) {
        self.history.save();
        self.dirty = true;
        if let Err(err) = self.draw_drawer() {
            eprintln!("drawer redraw failed: {err:?}");
        }
    }
}
