//! Output lifecycle, hotplug, modes/scale, work areas and power blanking.

use super::*;

/// Which rectangle a window may occupy on an output.
///
/// Split out of `App` so the fallback is testable without a Smithay output:
/// given the output rectangle and whatever the shell last published, this
/// decides what "the usable area" means.
///
/// `published` wins when it has a positive width. Otherwise the design's
/// default applies (32 px ribbon, 88 px Dock band) so a compositor that
/// started before its shell — or lost it — still keeps windows off the ribbon.
pub(super) fn resolve_work_area(
    index: usize,
    output: Rectangle<i32, Logical>,
    published: Option<WorkArea>,
) -> Rectangle<i32, Logical> {
    if let Some(area) = published.filter(|area| area.width > 0) {
        return Rectangle::new(
            Point::from((area.x, area.y)),
            Size::from((area.width, area.height)),
        );
    }
    let area = WorkArea::for_output(
        index as u32,
        output.loc.x,
        output.loc.y,
        output.size.w,
        output.size.h,
        true,
    );
    Rectangle::new(
        Point::from((area.x, area.y)),
        Size::from((area.width, area.height)),
    )
}

impl OutputHandler for App {}

impl DmabufHandler for App {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        self.dmabuf_state
            .as_mut()
            .expect("dmabuf handler called while linux-dmabuf is disabled")
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        // The compositor has no renderer of its own here: each backend owns
        // one. Format support was captured at startup from that renderer, so
        // the check here is the same one the renderer would make. The actual
        // import happens lazily when the surface is drawn; a failure there
        // leaves the window blank rather than killing the session.
        if self.dmabuf_formats.contains(&dmabuf.format()) {
            let _ = notifier.successful::<App>();
        } else {
            notifier.failed();
        }
    }
}

impl FractionalScaleHandler for App {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        // The client created a wp_fractional_scale_v1 object for this
        // surface. Tell it the scale of the output it is currently on.
        let output = self.output_for_surface(&surface);
        let scale = self.layout.outputs[output].scale;
        with_states(&surface, |states| {
            fractional_scale::with_fractional_scale(states, |fractional| {
                fractional.set_preferred_scale(scale);
            });
        });
    }
}

/// Output description shared by the virtual backends and the DRM connector
/// that was selected at startup.
#[derive(Clone, Debug)]
pub(crate) struct OutputSpec {
    pub name: String,
    /// Size applications can use.
    pub size: Size<i32, Logical>,
    /// Size the output scans out: `size * scale` for virtual outputs, the
    /// connector's mode for DRM.
    pub mode_size: Size<i32, Physical>,
    /// Top-left corner in desktop coordinates. The primary output sits at the
    /// origin; extra outputs are laid out by the backend.
    pub position: Point<i32, Logical>,
    /// Logical-to-physical factor. `--output-scale` sets it for the primary and
    /// every output without an explicit `@SCALE`.
    pub scale: f64,
    pub refresh_mhz: i32,
    pub physical_mm: Size<i32, smithay::utils::Raw>,
    pub make: String,
    pub model: String,
    pub subpixel: Subpixel,
}

impl OutputSpec {
    pub(super) fn from_args(args: &Args) -> Result<Self> {
        let (width, height) = args.parse_size()?;
        let scale = args.output_scale.clamp(0.5, 4.0);
        let size = Size::from((width as i32, height as i32));
        let refresh_mhz = if args.refresh > 0 {
            (args.refresh.clamp(1, 1000) * 1000) as i32
        } else {
            60_000
        };
        Ok(Self {
            name: "Aurora-0".to_string(),
            size,
            mode_size: size.to_physical_precise_round(scale),
            position: Point::from((0, 0)),
            scale,
            refresh_mhz,
            physical_mm: Size::from((344, 194)),
            make: "Aurora".to_string(),
            model: "Aurora Virtual Output".to_string(),
            subpixel: Subpixel::Unknown,
        })
    }
}

/// Virtual outputs for the winit and headless backends: `--size` plus any
/// `--output` entries. Extra outputs are placed left to right, matching the
/// order on the command line.
pub(super) fn virtual_output_specs(args: &Args) -> Result<Vec<OutputSpec>> {
    let primary = OutputSpec::from_args(args)?;
    let mut specs = vec![primary.clone()];
    let mut next_x = primary.size.w;
    for value in &args.additional_outputs {
        let Some(parts) = output::parse_output_spec(value) else {
            warn!(
                value,
                "ignoring an output spec that is not WIDTHxHEIGHT[+X+Y][@SCALE][~HZ]"
            );
            continue;
        };
        let mut spec = primary.clone();
        spec.name = format!("Aurora-{}", specs.len());
        spec.size = parts.size;
        spec.scale = parts.scale.clamp(0.5, 4.0);
        spec.mode_size = parts.size.to_physical_precise_round(spec.scale);
        if let Some(refresh_mhz) = parts.refresh_mhz {
            spec.refresh_mhz = refresh_mhz;
        }
        // An explicit `+X+Y` wins; otherwise continue to the right.
        spec.position = if value.contains('+') {
            parts.position
        } else {
            Point::from((next_x, 0))
        };
        next_x = spec.position.x + parts.size.w;
        specs.push(spec);
    }
    Ok(specs)
}

/// Create an output global and publish its initial state.
///
/// A remembered display configuration from the settings file wins over the
/// command line defaults, so a scale chosen in the Display tab survives a
/// restart. Command-line flags still win over the remembered value: an explicit
/// `--output-scale` is a deliberate one-off.
pub(super) fn prepare_output(
    spec: &OutputSpec,
    remembered: Option<&DisplaySetting>,
    synthetic: bool,
) -> OutputState {
    let output = Output::new(
        spec.name.clone(),
        PhysicalProperties {
            size: spec.physical_mm,
            subpixel: spec.subpixel,
            make: spec.make.clone(),
            model: spec.model.clone(),
        },
    );
    let mut state = OutputState::new(output, None, spec.mode_size, spec.scale, spec.refresh_mhz);
    state.synthetic_mode = synthetic;
    state.position = spec.position;
    if let Some(remembered) = remembered {
        if let Some(scale) = remembered.scale {
            state.set_scale(scale);
        }
        if synthetic
            && let (Some(width), Some(height)) = (remembered.mode_width, remembered.mode_height)
        {
            // DRM resolves the remembered size against the connector before
            // creating the presenter. Synthetic outputs have no mode list.
            state.set_mode_size(Size::from((width, height)));
        }
        if let (Some(x), Some(y)) = (remembered.x, remembered.y) {
            state.position = Point::from((x, y));
        }
    }
    state.apply();
    state
}

pub(super) fn register_output(dh: &DisplayHandle, state: &mut OutputState, remembered: bool) {
    state.global = Some(state.output.create_global::<App>(dh));
    info!(
        output = %state.name,
        scale = state.scale,
        mode = ?state.mode_size,
        position = ?state.position,
        remembered,
        "output configured"
    );
}

impl App {
    /// Snapshot of the layout for `display.list` and the settings UI.
    pub(super) fn output_infos(&self) -> Vec<OutputInfo> {
        self.layout
            .outputs
            .iter()
            .enumerate()
            .map(|(index, output)| OutputInfo {
                name: output.name.clone(),
                x: output.position.x,
                y: output.position.y,
                width: output.logical_size.w,
                height: output.logical_size.h,
                mode_width: output.mode_size.w,
                mode_height: output.mode_size.h,
                refresh_mhz: output.refresh_mhz,
                scale: output.scale,
                available_modes: if output.synthetic_mode {
                    let mut sizes = vec![
                        (1920, 1080),
                        (1600, 900),
                        (1440, 900),
                        (1280, 800),
                        (1024, 768),
                        (800, 600),
                    ];
                    sizes.push((output.mode_size.w, output.mode_size.h));
                    sizes.sort_unstable_by(|a, b| b.cmp(a));
                    sizes.dedup();
                    sizes
                        .into_iter()
                        .map(|(width, height)| DisplayMode {
                            width,
                            height,
                            refresh_mhz: output.refresh_mhz,
                        })
                        .collect()
                } else {
                    self.drm_available_modes(index)
                },
            })
            .collect()
    }

    /// Create and publish a new output at runtime.
    ///
    /// This is the same path a hot-plugged monitor takes on DRM: the layout,
    /// the `wl_output` global and every surface's `enter` bookkeeping are set
    /// up here, so the backend only has to decide *when* to call it.
    pub(super) fn attach_output(&mut self, spec: &OutputSpec, synthetic: bool) -> Result<usize> {
        let remembered = Settings::load();
        let remembered = remembered.display(&spec.name).cloned();
        let mut state = prepare_output(spec, remembered.as_ref(), synthetic);
        register_output(&self.display_handle, &mut state, remembered.is_some());
        let name = state.name.clone();
        let position = spec.position;
        if let Some(workspace) = self.disconnected_workspaces.remove(&name) {
            state.workspace = workspace;
        }
        let index = self.layout.push(state, Some(position));
        // Re-normalise: the new output may sit left of or above the old ones.
        self.relayout_outputs();
        info!(output = %name, index, "output attached");
        Ok(index)
    }

    /// Remove an output and keep the session usable.
    ///
    /// The global is destroyed first so clients drop their `wl_output` and any
    /// surfaces bound to it; windows move to the surviving primary output and
    /// are clamped into the smaller desktop.
    pub(super) fn detach_output(&mut self, name: &str) -> Result<()> {
        if self.layout.outputs.len() <= 1 {
            anyhow::bail!("refusing to detach the only output");
        }
        let index = self
            .layout
            .outputs
            .iter()
            .position(|output| output.name == name)
            .with_context(|| format!("no output named {name}"))?;

        // Restore a fullscreen window before moving it to the remaining
        // WorkArea, including when a different window last showed a capsule.
        for i in 0..self.windows.len() {
            if self.windows[i].output == index && self.windows[i].fullscreen() {
                self.set_fullscreen(i, false);
            }
        }
        self.finish_switcher(false);
        self.interrupt_pointer_grab();
        self.workspace_gesture = None;
        self.touchpad_swipe = None;
        if self.overview_output == index {
            self.overview = false;
            self.overview_progress.snap_to(0.0);
            self.overview_drag = None;
            self.overview_text = None;
            self.overview_output = 0;
        } else if self.overview_output > index {
            self.overview_output -= 1;
        }
        if index < self.fullscreen_published.len()
            && let Some(previous) = self.fullscreen_published.remove(index)
        {
            self.send_shell_event(previous.event(index, false));
        }
        self.fullscreen_edge = None;
        if index < self.work_areas.len() {
            self.work_areas.remove(index);
        }
        // Output indices are compacted after a detach. Wait for the new
        // per-output icon map before using any of the old indices.
        self.dock_targets.clear();
        let state = self.layout.outputs.remove(index);
        self.disconnected_workspaces
            .insert(name.to_owned(), state.workspace);
        self.lock_surfaces.retain(|entry| {
            if entry.output == state.output {
                state.output.leave(entry.surface.wl_surface());
                false
            } else {
                true
            }
        });
        self.drm_reindex_after_detach(index);
        if let Some(global) = &state.global {
            self.display_handle.remove_global::<App>(global.clone());
        }
        // Windows and layers on the removed output move to the (possibly
        // re-elected) primary; everything after it shifts down one index.
        if self.layout.primary > index {
            self.layout.primary -= 1;
        } else if self.layout.primary == index {
            self.layout.primary = 0;
        }
        let primary = self.layout.primary;
        let primary_workspace = self.active_workspace(primary);
        for window in &mut self.windows {
            if window.output == index {
                state.output.leave(window.surface());
                window.dock.center = None;
                window.output = primary;
                // Keep visible windows visible and preserve the hidden group
                // that would otherwise collide with the primary's selection.
                if window.workspace == state.workspace {
                    window.workspace = primary_workspace;
                } else if window.workspace == primary_workspace {
                    window.workspace = state.workspace;
                }
            } else if window.output > index {
                window.output -= 1;
            }
        }
        for layer in &mut self.layers {
            if layer.output == index {
                layer.output = primary;
            } else if layer.output > index {
                layer.output -= 1;
            }
        }
        self.relayout_outputs();
        self.reflow_windows();
        self.refresh_surface_outputs();
        self.update_workspace_projection();
        self.persist_all_windows();
        let desktop = self.output_size().to_f64();
        self.pointer_location.x = self.pointer_location.x.clamp(0.0, desktop.w - 1.0);
        self.pointer_location.y = self.pointer_location.y.clamp(0.0, desktop.h - 1.0);
        if self.locked {
            self.update_locked_focus(self.now_ms());
        }
        self.note_scene_change();
        info!(output = %name, "output detached");
        Ok(())
    }

    /// Re-send a configure to every layer surface whose output geometry
    /// changed, so a panel that moved from a removed monitor fills the
    /// surviving one instead of keeping its old width.
    pub(super) fn reconfigure_layers(&mut self) {
        let layout = &self.layout;
        for layer in &mut self.layers {
            if !layer.configured {
                continue;
            }
            let output = layout.outputs.get(layer.output).map(|state| state.rect());
            let Some(output) = output else {
                continue;
            };
            let size = layer_size(layer.requested_size, output.size);
            let position = layer_position(size, layer.anchor, layer.margins, output);
            if layer.position == position && layer.size == size {
                continue;
            }
            layer.position = position;
            layer.size = size;
            layer.surface.with_pending_state(|state| {
                state.size = Some(size);
            });
            layer.surface.send_configure();
        }
    }

    /// Resolve a display request's output name. An empty name means "the
    /// primary output", which is what a single-monitor session expects.
    pub(super) fn output_index_by_name(&self, name: &str) -> Result<usize> {
        if name.is_empty() {
            return Ok(self.layout.primary);
        }
        self.layout
            .outputs
            .iter()
            .position(|output| output.name == name)
            .with_context(|| format!("no output named {name}"))
    }

    /// Evaluate the idle policy and act on it.
    ///
    /// Runs from the animation tick, which every backend drives at least once
    /// per frame. Blanking is done by not drawing the scene (the outputs go
    /// black through the renderer's clear); the wake path is an input event,
    /// which sets `last_input_at` and clears the flag.
    pub(super) fn tick_power(&mut self, now: Instant) {
        let idle = now
            .saturating_duration_since(self.last_input_at)
            .as_secs_f64();
        let settings = self.settings.power.clone();
        // Keep the logind inhibitor in step with the setting, including when
        // the file was edited while it was already in the wanted state.
        self.sync_sleep_inhibitor(settings.inhibit);
        match aurora_common::power::idle_action(idle, &settings) {
            aurora_common::power::IdleAction::Nothing => {}
            aurora_common::power::IdleAction::Blank => {
                if !self.display_blanked {
                    info!(idle_seconds = idle, "blanking the display after idling");
                    self.display_blanked = true;
                    self.pointer_visible = false;
                    self.note_session_change();
                }
            }
            aurora_common::power::IdleAction::Suspend => {
                if !self.suspend_requested {
                    self.suspend_requested = true;
                    info!(idle_seconds = idle, "requesting suspend after idling");
                    self.request_auto_suspend();
                }
            }
        }
    }

    /// Turn the display back on. Called from the input paths.
    pub(super) fn unblank_display(&mut self) {
        if self.display_blanked {
            info!("waking the display");
            self.display_blanked = false;
            self.pointer_visible = true;
            self.note_session_change();
        }
        self.last_input_at = Instant::now();
        self.suspend_requested = false;
    }

    /// Ask logind to suspend, as a separate process so a hung bus cannot take
    /// the compositor with it. Rate-limited: a call that fails silently would
    /// otherwise repeat every frame.
    pub(super) fn request_auto_suspend(&mut self) {
        let now = Instant::now();
        if self
            .last_suspend_at
            .is_some_and(|last| now.duration_since(last) < Duration::from_secs(60))
        {
            return;
        }
        self.last_suspend_at = Some(now);
        let binary = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("aurora-power")))
            .filter(|path| path.is_file())
            .unwrap_or_else(|| std::path::PathBuf::from("aurora-power"));
        let mut command = std::process::Command::new(binary);
        command.arg("sleep");
        if self.settings.power.inhibit {
            // Belt and braces: the policy already refused, but a race with a
            // settings edit must not suspend a session that asked not to.
            return;
        }
        match command.spawn() {
            Ok(_) => {}
            Err(err) => warn!(%err, "could not start aurora-power sleep"),
        }
    }

    /// Hold or release a logind "idle" inhibitor.
    ///
    /// logind's `Inhibit` returns a pipe; the inhibit lasts exactly as long as
    /// the fd stays open. Keeping the fd in the App is what makes releasing it
    /// trivial — dropping the stream closes the pipe.
    pub(super) fn sync_sleep_inhibitor(&mut self, wanted: bool) {
        if !wanted {
            self.inhibitor_retry_at = None;
        }
        if wanted && self.sleep_inhibitor.is_none() {
            // A missing system bus otherwise causes a blocking connection
            // attempt and a warning for every animation tick.
            if self
                .inhibitor_retry_at
                .is_some_and(|time| Instant::now() < time)
            {
                return;
            }
            match crate::take_sleep_inhibitor() {
                Ok(stream) => {
                    self.inhibitor_retry_at = None;
                    info!("holding a sleep inhibitor");
                    self.sleep_inhibitor = Some(stream);
                }
                Err(err) => {
                    self.inhibitor_retry_at = Some(Instant::now() + Duration::from_secs(5));
                    warn!(%err, "could not take a sleep inhibitor");
                }
            }
        } else if !wanted && self.sleep_inhibitor.take().is_some() {
            info!("released the sleep inhibitor");
        }
    }

    /// Push the pointer speed and acceleration onto the live libinput devices.
    /// Only the DRM backend owns libinput devices; the headless and winit
    /// backends have no pointer to configure, so this is a no-op there. The
    /// count is logged because a settings change that reached no device is
    /// worth noticing (a touchscreen-only machine, or a session whose seat
    /// could not be opened).
    pub(super) fn apply_pointer_settings(&mut self) {
        let pointer = self.settings.pointer.clone();
        let applied = self
            .drm
            .borrow_mut()
            .as_mut()
            .map(|runtime| runtime.apply_pointer_settings(&pointer))
            .unwrap_or(0);
        if !pointer.is_default() || applied > 0 {
            info!(
                speed = pointer.clamped_speed(),
                adaptive = pointer.acceleration,
                devices = applied,
                "pointer settings applied"
            );
        }
    }

    /// Apply a new scale to one output and republish the layout.
    ///
    /// The scale changes the logical size, so every window on that output is
    /// re-clamped into its new rectangle; clients learn the new value through
    /// `wp_fractional_scale_v1` and the updated `wl_output` mode.
    pub(super) fn apply_output_scale(&mut self, name: &str, scale: f64) -> Result<()> {
        let index = self.output_index_by_name(name)?;
        if !(0.5..=4.0).contains(&scale) {
            anyhow::bail!("scale {scale} is outside 0.5..=4.0");
        }
        let output = &mut self.layout.outputs[index];
        if (output.scale - scale).abs() < f64::EPSILON {
            return Ok(());
        }
        output.set_scale(scale);
        output.apply();
        let name = output.name.clone();
        info!(output = %name, scale, "display scale changed");
        self.remember_display(&name, |entry| entry.scale = Some(scale));
        self.relayout_outputs();
        self.reflow_windows();
        Ok(())
    }

    /// Only an explicit display.mode request pins the size. Remember it even
    /// when the guest already happens to match the requested resolution.
    pub(super) fn apply_output_mode(&mut self, name: &str, width: i32, height: i32) -> Result<()> {
        let index = self.output_index_by_name(name)?;
        self.switch_output_mode(index, width, height)?;
        let name = self.layout.outputs[index].name.clone();
        self.remember_display(&name, |entry| {
            entry.mode_width = Some(width);
            entry.mode_height = Some(height);
        });
        Ok(())
    }

    /// Host-driven resizes use the same modeset and reflow without writing
    /// settings, otherwise the first resize would disable every later one.
    pub(super) fn switch_output_mode(
        &mut self,
        index: usize,
        width: i32,
        height: i32,
    ) -> Result<()> {
        if !(320..=i32::from(u16::MAX)).contains(&width)
            || !(240..=i32::from(u16::MAX)).contains(&height)
        {
            anyhow::bail!("mode {width}x{height} is outside the supported size range");
        }
        let output = &self.layout.outputs[index];
        let mode_size: Size<i32, Physical> = Size::from((width, height));
        if output.mode_size == mode_size {
            return Ok(());
        }
        let refresh_mhz = if output.synthetic_mode {
            output.refresh_mhz
        } else {
            self.drm_apply_mode(index, mode_size)?
        };
        let output = &mut self.layout.outputs[index];
        output.set_mode_size(mode_size);
        output.refresh_mhz = refresh_mhz;
        output.apply();
        info!(output = %output.name, width, height, "display mode changed");
        self.relayout_outputs();
        self.reflow_windows();
        Ok(())
    }

    /// Move an output inside the desktop. Coordinates are relative to the
    /// primary output's origin, matching `--output`.
    pub(super) fn apply_output_position(&mut self, name: &str, x: i32, y: i32) -> Result<()> {
        let index = self.output_index_by_name(name)?;
        if index == self.layout.primary {
            anyhow::bail!("the primary output anchors the desktop at the origin");
        }
        let output = &mut self.layout.outputs[index];
        let position = Point::from((x, y));
        if output.position == position {
            return Ok(());
        }
        output.position = position;
        output.apply();
        let name = output.name.clone();
        info!(output = %name, x, y, "display position changed");
        self.remember_display(&name, |entry| {
            entry.x = Some(x);
            entry.y = Some(y);
        });
        self.relayout_outputs();
        self.reflow_windows();
        Ok(())
    }

    /// Record a display change in the settings file.
    ///
    /// The compositor owns the live state, so it also owns persistence: a
    /// request that succeeded is written immediately, and the next start
    /// applies it through `make_output`.
    pub(super) fn remember_display(
        &mut self,
        name: &str,
        update: impl FnOnce(&mut DisplaySetting),
    ) {
        if let Err(err) = Settings::save_display(name, update) {
            warn!(%err, output = %name, "could not save display settings");
            return;
        }
        // Keep the in-memory copy in step so `poll_settings` does not treat
        // this write as an external change.
        self.settings = Settings::load();
        self.settings_mtime = Settings::mtime();
    }

    /// The whole desktop: every output's rectangle unioned.
    pub(super) fn output_size(&self) -> Size<i32, Logical> {
        self.layout.desktop_size
    }

    /// Scale the shared scene is rendered at, given a framebuffer size.
    ///
    /// With one output this is that output's scale. With several, the scene
    /// spans the whole desktop, so the factor is the one that fills the
    /// framebuffer: a 2x panel placed right of a 1x panel makes the shared
    /// scene 2x, and the DRM crop for the HiDPI connector stays crisp.
    pub(super) fn effective_scale(&self, framebuffer: Size<i32, Physical>) -> f64 {
        let desktop = self.output_size();
        if desktop.w <= 0 || desktop.h <= 0 {
            return self.layout.primary().scale;
        }
        let horizontal = framebuffer.w as f64 / desktop.w as f64;
        let vertical = framebuffer.h as f64 / desktop.h as f64;
        // Never render below the densest output: a 2x panel next to a 1x panel
        // needs a 2x scene so its crop is crisp.
        horizontal
            .min(vertical)
            .max(self.layout.max_scale())
            .clamp(0.5, 8.0)
    }

    /// The scale the next headless frame will render at, given the current
    /// layout. Used to notice that a control request changed the desktop.
    pub(super) fn scene_scale_for_target(&self) -> f64 {
        self.layout.max_scale()
    }

    /// Advertise `linux-dmabuf` once a backend has created its renderer.
    ///
    /// The format list must come from the renderer that will import the
    /// buffers, so the global cannot be created before the backend starts.
    /// Without this, GL clients copy every frame through shared memory.
    pub(super) fn enable_dmabuf(
        &mut self,
        renderer: &GlesRenderer,
        scanout: Option<(libc::dev_t, Vec<Format>)>,
    ) {
        if !self.dmabuf_formats.is_empty() {
            return;
        }
        let Some(state) = self.dmabuf_state.as_mut() else {
            return;
        };
        let formats = renderer
            .dmabuf_formats()
            .iter()
            .copied()
            .collect::<Vec<_>>();
        if formats.is_empty() {
            warn!("the renderer exposes no dmabuf formats; clients fall back to wl_shm");
            return;
        }
        let feedback = scanout.and_then(|(device, scanout)| {
            use smithay::wayland::dmabuf::DmabufFeedbackBuilder;
            use wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::TrancheFlags;
            let scanout = scanout.into_iter().filter(|format| formats.contains(format));
            DmabufFeedbackBuilder::new(device, formats.iter().copied())
                .add_preference_tranche(device, Some(TrancheFlags::Scanout), scanout)
                .build().map_err(|err| warn!(%err,"dmabuf v4 feedback unavailable")).ok()
        });
        if let Some(feedback) = feedback {
            state.create_global_with_default_feedback::<App>(&self.display_handle, &feedback);
        } else {
            state.create_global::<App>(&self.display_handle, formats.iter().copied());
        }
        info!(
            formats = formats.len(),
            "linux-dmabuf advertised with the renderer's formats"
        );
        self.dmabuf_formats = formats;
    }

    /// Desktop rectangle of the output a window is currently on.
    pub(super) fn window_output(&self, index: usize) -> Rectangle<i32, Logical> {
        self.layout.outputs[self.windows[index].output].rect()
    }

    /// The usable area of the output holding this window.
    ///
    /// Maximise, snap and the overview must use this, not the output
    /// rectangle: the ribbon is 32 px tall and the Dock band is 88 px wide, so
    /// covering the output hides both. The shell owns the numbers and
    /// publishes them; until it has, the design's defaults apply.
    pub(super) fn work_area_for_window(&self, index: usize) -> Rectangle<i32, Logical> {
        self.work_area_for_output(self.windows[index].output)
    }

    /// The usable area of output `index`.
    pub(super) fn work_area_for_output(&self, index: usize) -> Rectangle<i32, Logical> {
        let last = self.layout.outputs.len().saturating_sub(1);
        resolve_work_area(
            index,
            self.layout.outputs[index.min(last)].rect(),
            self.work_areas.get(index).copied(),
        )
    }

    pub(super) fn maximized_area(&self, index: usize) -> Rectangle<i32, Logical> {
        let mut work = self.work_area_for_output(index);
        if self.settings.hide_dock_on_maximize {
            let output = self.layout.outputs[index.min(self.layout.outputs.len() - 1)].rect();
            work.size.w += work.loc.x - output.loc.x;
            work.loc.x = output.loc.x;
        }
        work
    }

    pub(super) fn fit_maximized(
        &mut self,
        index: usize,
        work: Rectangle<i32, Logical>,
        reduce_motion: bool,
    ) {
        if matches!(self.windows[index], ManagedWindow::X11(_)) {
            return self.set_x11_maximized(index, true);
        }
        let window = self.windows[index].xdg_mut();
        let decorated = window.decorated();
        let inset = frame_size_for(Size::from((0, 0)), if decorated { 1.0 } else { 0.0 });
        let size = Size::from((
            (work.size.w - inset.w).max(1),
            (work.size.h - inset.h).max(1),
        ));
        window.set_geometry(work.loc, size, decorated, reduce_motion);
        window
            .toplevel
            .with_pending_state(|state| state.size = Some(size));
        window.geometry_configure = Some(window.toplevel.send_configure());
    }

    /// The output a surface belongs to. Surfaces that carry no assignment
    /// fall back to the primary output.
    pub(super) fn output_for_surface(&self, surface: &WlSurface) -> usize {
        if let Some(w) = self.windows.iter().find(|w| w.surface() == surface) {
            return w.output;
        }
        if let Some(layer) = self
            .layers
            .iter()
            .find(|layer| layer.surface.wl_surface().id() == surface.id())
        {
            return layer.output;
        }
        if let Some(lock) = self
            .lock_surfaces
            .iter()
            .find(|entry| entry.surface.wl_surface() == surface)
            && let Some(index) = self
                .layout
                .outputs
                .iter()
                .position(|output| output.output == lock.output)
        {
            return index;
        }
        self.layout.primary
    }

    /// Send `wl_surface.enter` for the output a surface lives on and tell
    /// fractional-scale clients the exact scale for that output. Smithay emits
    /// `wl_output` enter/leave from the output global; this is the matching
    /// server-side bookkeeping that clients rely on to choose a buffer size.
    pub(super) fn announce_surface_output(&self, surface: &WlSurface, output: usize) {
        let state = &self.layout.outputs[output];
        state.output.enter(surface);
        let scale = state.scale;
        with_states(surface, |states| {
            fractional_scale::with_fractional_scale(states, |fractional| {
                fractional.set_preferred_scale(scale);
            });
        });
    }

    /// Re-announce every surface after an output arrangement changed. Clients
    /// that were on a moved output get a new `wl_surface.enter` for the output
    /// that now contains them; the fractional scale follows the new output.
    pub(super) fn refresh_surface_outputs(&mut self) {
        let mut entries: Vec<(WlSurface, usize)> = Vec::new();
        for window in self.windows.iter().filter_map(ManagedWindow::as_xdg) {
            entries.push((window.surface().clone(), window.output));
        }
        for layer in &self.layers {
            entries.push((layer.surface.wl_surface().clone(), layer.output));
        }
        for window in self.windows.iter().filter_map(ManagedWindow::as_x11) {
            let output = self.layout.output_for_position(window.position);
            entries.push((window.surface.clone(), output));
        }
        for popup in &self.x11_popups {
            let Some(surface) = popup.surface.as_ref().filter(|surface| surface.is_alive()) else {
                continue;
            };
            let output = self.layout.output_for_position(popup.geometry.loc);
            entries.push((surface.clone(), output));
        }
        for (surface, output) in entries {
            self.announce_surface_output(&surface, output);
        }
    }

    pub(super) fn refresh_lock_outputs(&mut self) {
        for entry in &mut self.lock_surfaces {
            if !entry.surface.alive() {
                continue;
            }
            let Some(output) = self
                .layout
                .outputs
                .iter()
                .find(|out| out.output == entry.output)
            else {
                continue;
            };
            let size = lock_surface_size(output.logical_size);
            if size != entry.configured_size {
                entry.configured_size = size;
                entry
                    .surface
                    .with_pending_state(|state| state.size = Some(size));
                entry.surface.send_configure();
            }
            with_states(entry.surface.wl_surface(), |states| {
                fractional_scale::with_fractional_scale(states, |fractional| {
                    fractional.set_preferred_scale(output.scale);
                });
            });
        }
    }

    /// Recompute the desktop box after an output was added, removed or moved,
    /// then tell every surface about its new output. Backends call this when
    /// hotplug support lands; it is also the hook the display-settings panel
    /// will use to apply an arrangement.
    #[allow(dead_code)]
    pub(super) fn relayout_outputs(&mut self) {
        self.live_perf.layout_changed();
        self.finish_switcher(false);
        if self.layout.relayout() {
            self.refresh_surface_outputs();
        }
        self.reconfigure_layers();
        if self.locked {
            self.refresh_lock_outputs();
            self.update_locked_focus(self.now_ms());
        }
        self.shell_dirty = true;
    }
}
