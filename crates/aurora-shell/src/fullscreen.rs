use super::*;

/// The fullscreen capsule's app name: the design's `.app-fs-chip b` at 10 px.
pub(super) const CHIP_TITLE_FONT: f32 = 10.0;
pub(super) const CHIP_TITLE_LINE: f32 = 13.0;

pub(super) struct FullscreenWindow {
    pub(super) id: u64,
    pub(super) app_id: String,
    pub(super) title: String,
}

pub(super) struct FullscreenOutput {
    pub(super) window: Option<FullscreenWindow>,
    /// Keep the spring through exit so this output's own chrome fades back.
    pub(super) chrome_fade: Spring,
    pub(super) chip: Option<FullscreenChip>,
}

/// The fullscreen control capsule.
///
/// The design's `.app-fs-chip`: a 32 px glass chip at the top right with the
/// app's 18 px tile, its name, a "全屏" sub-label, an `Esc 退出全屏` button, a
/// separator and the AI button. It is not permanently visible: it fades in
/// when the pointer reaches the top edge of the screen and fades out three
/// seconds after the pointer last moved, so a fullscreen app gets the whole
/// screen back.
pub(super) struct FullscreenChip {
    pub(super) feedback: aurora_ui::Feedback,
    pub(super) surface: LayerSurface,
    pub(super) pool: SlotPool,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) configured: bool,
    pub(super) dirty: bool,
    pub(super) buttons: Vec<(Region, ChipAction)>,
    /// 0 -> hidden, 1 -> shown. The capsule's own spring, separate from the
    /// chrome fade: the chrome fades out on entering fullscreen, but the
    /// capsule must be able to come and go repeatedly while fullscreen.
    pub(super) appear: Spring,
    /// `Instant` of the last pointer motion, or the moment it was shown.
    /// Past `FS_HIDE_AFTER_MS` the capsule starts hiding.
    pub(super) shown_at: Instant,
    /// True once the pointer has summoned it and it has not yet timed out.
    pub(super) summoned: bool,
    /// The input region is enabled only while the capsule is actually shown, so
    /// a hidden capsule cannot eat a click meant for the app under it.
    pub(super) input_enabled: bool,
}

/// A click on the fullscreen capsule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChipAction {
    Exit,
    Ai,
}

impl Shell {
    /// Enter or leave fullscreen chrome.
    ///
    /// On entry the ribbon and Dock fade to 0 and the capsule appears; on exit
    /// both fade back and the capsule is dropped. The fade is a spring, so a
    /// second toggle mid-animation reverses from wherever it is instead of
    /// jumping to an endpoint.
    pub(super) fn set_fullscreen(
        &mut self,
        name: String,
        state: Option<FullscreenWindow>,
        qh: &QueueHandle<Self>,
    ) {
        let entering = state.is_some();
        if !entering && !self.fullscreen_outputs.contains_key(&name) {
            // An output removal on Wayland can beat the IPC exit event.
            return;
        }
        let output = self
            .fullscreen_outputs
            .entry(name.clone())
            .or_insert_with(|| FullscreenOutput {
                window: None,
                chrome_fade: Spring::new(SpringConfig::SNAPPY, 1.0),
                chip: None,
            });
        let same_window = output.window.as_ref().map(|window| window.id)
            == state.as_ref().map(|window| window.id);
        output.window = state;
        let target = if entering { 0.0 } else { 1.0 };
        output.chrome_fade.set_target(target);
        if self.settings.reduce_motion {
            output.chrome_fade.snap_to(target);
        }
        // A late title or app ID still uses the same capsule and idle timer.
        if !same_window && output.chip.take().is_some() {
            eprintln!("fullscreen chip closed");
        }
        if let Some(chip) = output.chip.as_mut() {
            chip.dirty = true;
        }
        if entering {
            self.ensure_chip(&name, qh);
            // The notification remains in history when its toast is cleared.
            if !self.toasts.is_empty() {
                self.clear_toasts();
                eprintln!("notifications hidden for fullscreen");
            }
        }
        self.apply_chrome_input_regions();
        self.set_chrome_acrylic_enabled();
    }

    fn fullscreen_for_output(&self, output: &wl_output::WlOutput) -> Option<&FullscreenOutput> {
        let name = self.output_state.info(output)?.name?;
        self.fullscreen_outputs.get(&name)
    }

    pub(super) fn output_is_fullscreen(&self, output: &wl_output::WlOutput) -> bool {
        self.fullscreen_for_output(output)
            .is_some_and(|entry| entry.window.is_some())
    }

    pub(super) fn chrome_opacity(&self, output: &wl_output::WlOutput) -> f32 {
        self.fullscreen_for_output(output)
            .map_or(1.0, |entry| entry.chrome_fade.position().clamp(0.0, 1.0))
    }

    /// Enable or disable the chrome's input regions.
    ///
    /// Fading *pixels* is not enough: a fully transparent surface still takes
    /// clicks. The region is switched off as soon as fullscreen is entered and
    /// back on as soon as it is left — the moments the user acts on — rather
    /// than tracking the spring, because a click during the fade must reach
    /// whichever surface is on top when it lands. Entering: the app should get
    /// it. Leaving: the chrome is coming back and should get it.
    pub(super) fn apply_chrome_input_regions(&mut self) {
        while self.chrome_input_enabled.len() < self.ribbons.len() {
            self.chrome_input_enabled.push(true);
        }
        for index in 0..self.ribbons.len() {
            let ribbon = &self.ribbons[index];
            let wanted = !self.output_is_fullscreen(&ribbon.output)
                && (!ribbon.auto_hidden || ribbon.revealed);
            if self.chrome_input_enabled[index] == wanted {
                continue;
            }
            self.chrome_input_enabled[index] = wanted;
            eprintln!(
                "chrome input {} on output {}",
                if wanted { "enabled" } else { "disabled" },
                self.ribbons[index].output_index
            );
            // An empty region means "nothing here is interactive"; a region
            // with no rectangles is exactly wl_region's semantics for that.
            let Ok(region) =
                smithay_client_toolkit::compositor::Region::new(&self.compositor_state)
            else {
                break;
            };
            if wanted {
                region.add(0, 0, self.ribbons[index].width as i32, METRICS.topbar_h);
            }
            self.ribbons[index]
                .surface
                .wl_surface()
                .set_input_region(Some(region.wl_region()));
            self.ribbons[index].surface.commit();
        }

        for index in 0..self.docks.len() {
            let dock = &self.docks[index];
            let wanted = !self.output_is_fullscreen(&dock.output)
                && (!dock.auto_hidden || dock.reveal.target() > 0.0);
            if dock.input_enabled == wanted {
                continue;
            }
            if let Err(error) = self.set_dock_input_region(&dock.surface, dock.layout.pill, wanted)
            {
                eprintln!("could not update Dock input: {error:?}");
                continue;
            }
            dock.surface.commit();
            eprintln!(
                "dock input {} on output {}",
                if wanted { "enabled" } else { "disabled" },
                dock.output_index
            );
            self.docks[index].input_enabled = wanted;
        }
    }

    pub(super) fn tick_dock_reveal(&mut self, now: Instant, dt: f32) -> bool {
        // prototype.html .dock-autohide: a 350 ms dwell with a separate
        // corridor so moving from the hot edge to the Dock keeps it visible.
        const DWELL: Duration = Duration::from_millis(350);
        let mut changed = false;
        let mut animating = false;
        for index in 0..self.docks.len() {
            let fullscreen = self.output_is_fullscreen(&self.docks[index].output);
            let dock = &mut self.docks[index];
            let output = dock.output_index;
            let menu_on_output = self
                .dock_windows
                .as_ref()
                .is_some_and(|menu| menu.on_output(&dock.output))
                || self
                    .app_menu
                    .as_ref()
                    .and_then(|menu| menu.dock_source.as_ref())
                    .is_some_and(|(source, _, _)| *source == dock.output);
            let hide = self.settings.dock.hide_on_maximize
                && self.maximized_outputs.contains(&output)
                && !fullscreen
                && !self.clip_locked;
            let edge = dock.at_reveal_edge(self.dock_edge);
            if !hide || !edge {
                dock.reveal_at = None;
            } else if dock.reveal_at.is_none() {
                dock.reveal_at = Some(now + DWELL);
            }
            let dwell = dock.reveal_at.is_some_and(|deadline| now >= deadline);
            let stay = dock.auto_hidden
                && dock.reveal.target() > 0.0
                && (self.dock_corridor == Some(output) || menu_on_output);
            let target = if !hide || dwell || stay || dock.keyboard.is_some() {
                1.0
            } else {
                0.0
            };
            if dock.auto_hidden != hide || dock.reveal.target() != target {
                changed = true;
                dock.auto_hidden = hide;
                dock.reveal.set_target(target);
                if target == 0.0 {
                    dock.hover = None;
                }
            }
            if !dock.reveal.is_settled() {
                animating = true;
                if self.settings.reduce_motion {
                    dock.reveal.snap_to(target);
                } else {
                    dock.reveal.step(dt);
                }
            }
        }
        if changed {
            self.apply_chrome_input_regions();
            self.set_chrome_acrylic_enabled();
        }
        changed || animating
    }

    /// macOS-style top-bar auto-hide when a window is maximized:
    /// - Hide when maximized on this output (unless fullscreen or locked).
    /// - Reveal after dwelling briefly (`300 ms`) at the top edge (`y < 4 px`).
    /// - Stay revealed while the pointer remains in the top corridor or any
    ///   ribbon-anchored popover/menu is open.
    /// - Slide down/up smoothly via `OrgAuroraSurfaceAnimV1` (`SpringSnappy`).
    pub(super) fn tick_ribbon_reveal(&mut self, now: Instant) -> bool {
        const DWELL: Duration = Duration::from_millis(300);
        let popup_open = self.calendar.as_ref().is_some_and(|c| !c.closing)
            || self.session_menu.is_some()
            || self.tray.popup.as_ref().is_some_and(|p| !p.closing)
            || self.ime_popup.as_ref().is_some_and(|p| !p.closing)
            || self.workspace_popup.as_ref().is_some_and(|p| !p.closing)
            || self.drawer.as_ref().is_some_and(|d| !d.closing)
            || self.clip_popover.as_ref().is_some_and(|p| !p.closing);
        let reduce_motion = self.settings.reduce_motion;
        let mut changed = false;
        for index in 0..self.ribbons.len() {
            let fullscreen = self.output_is_fullscreen(&self.ribbons[index].output);
            let ribbon = &mut self.ribbons[index];
            let output = ribbon.output_index;
            let hide = self.settings.hide_topbar_on_maximize
                && self.maximized_outputs.contains(&output)
                && !fullscreen
                && !self.clip_locked;
            let at_edge = self.ribbon_edge == Some(output);
            let in_corridor = self.ribbon_corridor == Some(output);
            if !hide || !at_edge || ribbon.revealed {
                ribbon.reveal_at = None;
            } else if ribbon.reveal_at.is_none() {
                ribbon.reveal_at = Some(now + DWELL);
            }
            let dwell = ribbon.reveal_at.is_some_and(|deadline| now >= deadline);
            let stay = ribbon.auto_hidden && ribbon.revealed && (in_corridor || popup_open);
            let want_revealed = !hide || dwell || stay || popup_open;
            if ribbon.auto_hidden != hide || ribbon.revealed != want_revealed {
                ribbon.auto_hidden = hide;
                if ribbon.revealed != want_revealed {
                    ribbon.revealed = want_revealed;
                    if want_revealed {
                        ribbon.reveal_at = None;
                    }
                    let dy = if want_revealed {
                        0.0
                    } else {
                        -f64::from(METRICS.topbar_h)
                    };
                    let opacity = if want_revealed { 1.0 } else { 0.0 };
                    if let Some(a) = ribbon.anim.as_ref() {
                        if reduce_motion {
                            a.set_from_transform(0.0, dy, 1.0, 1.0, 0.5, 0.0);
                            a.set_from_opacity(opacity);
                        } else {
                            a.animate_transform(
                                0.0,
                                dy,
                                1.0,
                                1.0,
                                0.5,
                                0.0,
                                AnimCurve::SpringSnappy,
                                0,
                            );
                            a.animate_opacity(
                                opacity,
                                AnimCurve::EaseStandard,
                                if want_revealed { 140 } else { 160 },
                            );
                        }
                        ribbon.surface.commit();
                    }
                }
                changed = true;
            }
        }
        if changed {
            self.apply_chrome_input_regions();
            self.set_chrome_acrylic_enabled();
        }
        changed
    }

    /// Build the fullscreen capsule for the app that just went fullscreen.
    ///
    /// It starts visible: the user has just asked for fullscreen, and the first
    /// thing they need to see is how to get back out. It then hides three
    /// seconds after the pointer last moves, which the main loop drives.
    pub(super) fn ensure_chip(&mut self, name: &str, qh: &QueueHandle<Self>) {
        if self
            .fullscreen_outputs
            .get(name)
            .is_none_or(|entry| entry.window.is_none() || entry.chip.is_some())
        {
            return;
        }
        let Some(output) = self.output_state.outputs().find(|output| {
            self.output_state
                .info(output)
                .and_then(|info| info.name)
                .as_deref()
                == Some(name)
        }) else {
            return;
        };
        let layout = chrome::fullscreen_chip_layout();
        let pool = match SlotPool::new((layout.width * layout.height * 4) as usize, &self.shm) {
            Ok(pool) => pool,
            Err(err) => {
                eprintln!("could not create the fullscreen chip pool: {err:?}");
                return;
            }
        };
        let layer = self.create_layer_surface(
            qh,
            Layer::Overlay,
            Some("aurora-fullscreen-chip"),
            Some(&output),
        );
        layer.set_anchor(Anchor::TOP | Anchor::RIGHT);
        layer.set_size(layout.width as u32, layout.height as u32);
        layer.set_margin(chrome::FS_CHIP_TOP, chrome::FS_CHIP_RIGHT, 0, 0);
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        // The input region is the capsule itself; the main loop clears it while
        // the capsule is hidden so it cannot swallow a click meant for the app.
        let region = smithay_client_toolkit::compositor::Region::new(&self.compositor_state).ok();
        if let Some(region) = region.as_ref() {
            region.add(0, 0, layout.width, layout.height);
            layer
                .wl_surface()
                .set_input_region(Some(region.wl_region()));
        }
        layer.commit();
        let mut appear = Spring::new(SpringConfig::SNAPPY, 0.0);
        appear.set_target(1.0);
        if self.settings.reduce_motion {
            appear.snap_to(1.0);
        }
        let Some(entry) = self.fullscreen_outputs.get_mut(name) else {
            return;
        };
        entry.chip = Some(FullscreenChip {
            feedback: aurora_ui::Feedback::default(),
            surface: layer,
            pool,
            width: layout.width as u32,
            height: layout.height as u32,
            configured: false,
            dirty: true,
            buttons: Vec::new(),
            appear,
            shown_at: Instant::now(),
            summoned: true,
            input_enabled: true,
        });
        eprintln!("fullscreen chip opened on {name}");
    }

    /// Summon the capsule because the pointer reached the top edge.
    ///
    /// The compositor detects the edge crossing and sends `FullscreenEdge`;
    /// this is the shell's half. It does not decide to *hide* on the pointer
    /// leaving the band — the design hides on stillness, not on movement, so
    /// that moving from the edge down to the capsule's own buttons does not
    /// make it disappear on the way.
    ///
    /// `AURORA_CHIP_HOLD=1` pins the capsule open, which the fullscreen test
    /// uses to capture its layout; the 3 s timer is exercised by the scene that
    /// deliberately waits it out.
    pub(super) fn summon_chip(&mut self, name: &str) {
        let reduce_motion = self.settings.reduce_motion;
        let Some(chip) = self
            .fullscreen_outputs
            .get_mut(name)
            .and_then(|entry| entry.chip.as_mut())
        else {
            return;
        };
        chip.shown_at = Instant::now();
        if chip.summoned {
            return;
        }
        chip.summoned = true;
        chip.appear.set_target(1.0);
        chip.dirty = true;
        if reduce_motion {
            chip.appear.snap_to(1.0);
        }
        eprintln!("fullscreen chip summoned on {name}");
    }

    /// Advance each chrome fade and capsule idle timer, including the frame
    /// where a spring settles so a hidden chip actually clears its buffer.
    pub(super) fn tick_fullscreen(&mut self, dt: f32) -> bool {
        let reduce_motion = self.settings.reduce_motion;
        // A test can pin the capsule open to capture it. The timer itself is
        // covered by the scene that waits it out, so this is not hiding a gap.
        let hold = std::env::var_os("AURORA_CHIP_HOLD").is_some();
        let mut chrome_changed = false;
        let mut redraw = Vec::new();
        for (name, output) in &mut self.fullscreen_outputs {
            let fading = !output.chrome_fade.is_settled();
            if fading {
                if reduce_motion {
                    output.chrome_fade.snap_to(output.chrome_fade.target());
                } else {
                    output.chrome_fade.step(dt);
                }
                chrome_changed = true;
            }
            let Some(chip) = output.chip.as_mut() else {
                continue;
            };
            if !hold
                && chip.summoned
                && chip.shown_at.elapsed() >= Duration::from_millis(chrome::FS_HIDE_AFTER_MS)
            {
                chip.summoned = false;
                chip.appear.set_target(0.0);
                if reduce_motion {
                    chip.appear.snap_to(0.0);
                }
                chip.dirty = true;
                eprintln!("fullscreen chip hidden on {name}");
            }
            if !chip.appear.is_settled() {
                if reduce_motion {
                    chip.appear.snap_to(chip.appear.target());
                } else {
                    chip.appear.step(dt);
                }
                chip.dirty = true;
            }
            // The input region follows the capsule's *target*, not the spring: a
            // capsule that is fading out must already be click-through, or the
            // last 200 ms of the fade would swallow a click meant for the app.
            let wanted = chip.summoned;
            if chip.input_enabled != wanted
                && Self::set_chip_input(&self.compositor_state, chip, wanted)
            {
                chip.input_enabled = wanted;
            }
            if chip.configured && (fading || chip.dirty || chip.feedback.animating()) {
                redraw.push(name.clone());
            }
        }
        for name in redraw {
            if let Err(err) = self.draw_chip(&name) {
                eprintln!("chip draw failed: {err:?}");
            }
        }
        self.fullscreen_outputs
            .retain(|_, output| output.window.is_some() || !output.chrome_fade.is_settled());
        chrome_changed
    }

    /// Whether an output still needs frames for its chrome or capsule.
    pub(super) fn fullscreen_animating(&self) -> bool {
        self.fullscreen_outputs.values().any(|output| {
            !output.chrome_fade.is_settled()
                || output
                    .chip
                    .as_ref()
                    .is_some_and(|chip| !chip.appear.is_settled())
        })
    }

    /// Enable or clear the capsule's input region.
    ///
    /// A hidden capsule is transparent but still a surface; leaving its region
    /// in place would let the top-right corner of the screen eat the app's
    /// clicks. The region is built from the layout so it matches exactly what
    /// is painted, and an empty region means "nothing here is interactive".
    fn set_chip_input(compositor: &CompositorState, chip: &FullscreenChip, enabled: bool) -> bool {
        let Ok(region) = smithay_client_toolkit::compositor::Region::new(compositor) else {
            return false;
        };
        if enabled {
            let layout = chrome::fullscreen_chip_layout();
            region.add(0, 0, layout.width, layout.height);
        }
        chip.surface
            .wl_surface()
            .set_input_region(Some(region.wl_region()));
        chip.surface.commit();
        true
    }
}
