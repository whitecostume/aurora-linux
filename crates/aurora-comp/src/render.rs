//! Shared GLES scene and output-independent effects. Backends own their
//! framebuffer, presentation and timing, never a second copy of the scene.
use super::*;
mod window_cache;
pub(super) use window_cache::{WindowCache, render_window_textures};

type SurfaceElement = WaylandSurfaceRenderElement<GlesRenderer>;

struct SceneElements {
    window_elements: Vec<Vec<SurfaceElement>>,
    xdg_popup_elements: Vec<Vec<SurfaceElement>>,
    ime_popup_elements: Vec<SurfaceElement>,
    layer_elements: Vec<Vec<surface_anim::AnimatedLayerElement>>,
    x11_popup_elements: Vec<Vec<SurfaceElement>>,
    dnd_icon_elements: Vec<SurfaceElement>,
}

fn build_scene_elements(renderer: &mut GlesRenderer, state: &mut App, scale: f64) -> SceneElements {
    aurora_common::profile_scope!("scene.elements");
    let window_elements =
        collect_window_elements_with(renderer, &mut state.windows, scale, state.overview);
    let xdg_popup_elements = collect_xdg_popup_elements(renderer, &state.windows, scale);
    let ime_popup_elements =
        collect_ime_popup_elements(renderer, &state.ime_popups, &state.windows, scale);
    let layer_elements = collect_layer_elements(renderer, &state.layers, scale);
    let x11_popup_elements = collect_x11_popup_elements(renderer, state, scale, (0, 0).into());
    // The icon is a client surface, drawn
    // above the layers and below the cursor.
    let dnd_icon_elements = collect_dnd_icon_elements(
        renderer,
        state.dnd_icon.as_ref(),
        state.pointer_location,
        scale,
    );
    SceneElements {
        window_elements,
        xdg_popup_elements,
        ime_popup_elements,
        layer_elements,
        x11_popup_elements,
        dnd_icon_elements,
    }
}

pub(super) fn render_winit(
    state: &mut App,
    backend: &mut winit_backend::WinitGraphicsBackend<GlesRenderer>,
    args: &Args,
) -> Result<bool> {
    state.poll_settings();
    state.tick_animations();
    let size = backend.window_size();
    let mut scene = ensure_scene_texture(state, backend.renderer(), size)?;
    let buffer = scene.size();
    if render_scene(state, backend.renderer(), &mut scene, size, buffer, args)? {
        return Ok(true);
    }
    let damage = Rectangle::from_size(size);
    {
        let (renderer, mut target) = backend
            .bind()
            .map_err(|err| anyhow::anyhow!("binding winit framebuffer: {err}"))?;
        let mut frame = renderer
            .render(&mut target, size, Transform::Flipped180)
            .map_err(|err| anyhow::anyhow!("starting winit frame: {err}"))?;
        frame
            .render_texture_at(
                &scene,
                Point::from((0, 0)),
                1,
                1.0,
                Transform::Normal,
                &[damage],
                &[],
                1.0,
            )
            .map_err(|err| anyhow::anyhow!("compositing winit output: {err}"))?;
        let _ = frame
            .finish()
            .map_err(|err| anyhow::anyhow!("finishing winit frame: {err}"))?;
    }
    backend
        .submit(Some(&[damage]))
        .map_err(|err| anyhow::anyhow!("submitting winit frame: {err}"))?;
    state.confirm_lock_if_presented();
    Ok(false)
}

/// Whether a `--screenshot` is due on a locked frame.
///
/// `--screenshot-on-lock` captures a few frames after the lock is confirmed
/// (the client needs one frame to draw the clock and prompt) regardless of
/// absolute frame numbers, so the lock test does not depend on process
/// startup timing. `--screenshot-on-unlock` never captures the lock screen.
fn locked_screenshot_due(args: &Args, frames: u64, mapped: Option<u64>) -> bool {
    args.screenshot.is_some()
        && if args.screenshot_on_lock {
            mapped.is_some_and(|at| frames >= at + 30)
        } else if args.screenshot_on_unlock {
            false
        } else {
            frames == args.screenshot_frame
        }
}

/// Whether a `--screenshot` is due on a normal (unlocked, unblanked) frame.
fn unlocked_screenshot_due(args: &Args, frames: u64, unlocked_after_lock: bool) -> bool {
    args.screenshot.is_some()
        && if args.screenshot_on_unlock {
            unlocked_after_lock
        } else if args.screenshot_on_lock || crate::test_hooks::dnd_screenshot_pending(args) {
            // The DnD captures are keyed to a drag stage; the frame number is
            // meaningless because the clients may map at any frame.
            false
        } else {
            frames == args.screenshot_frame
        }
}

fn render_locked_offscreen(
    state: &mut App,
    renderer: &mut GlesRenderer,
    target: &mut GlesTexture,
    output_size: Size<i32, Physical>,
    buffer_size: Size<i32, BufferCoord>,
    args: &Args,
) -> Result<bool> {
    let damage = Rectangle::from_size(output_size);
    let scale = state.effective_scale(output_size);
    state.scene_scale = scale;
    state.prepare_perf_osd(renderer, scale);
    let cursor_shape = state.current_cursor_shape();
    if state.pointer_visible && !state.display_blanked {
        state.ensure_cursor(renderer, cursor_shape, scale);
    }
    let elements = if state.display_blanked {
        Vec::new()
    } else {
        collect_lock_elements(renderer, state, scale)
    };
    if let Some((_, mut stream)) = state.pending_screenshot.take() {
        control::respond_control_err(
            &mut stream,
            ControlErrorCode::SessionLocked,
            "session locked",
        );
    }
    {
        let mut framebuffer = renderer
            .bind(target)
            .map_err(|err| anyhow::anyhow!("binding offscreen target: {err}"))?;
        let mut frame = renderer
            .render(&mut framebuffer, output_size, Transform::Normal)
            .map_err(|err| anyhow::anyhow!("starting offscreen lock frame: {err}"))?;
        frame
            .clear(Color32F::new(0.0, 0.0, 0.0, 1.0), &[damage])
            .map_err(|err| anyhow::anyhow!("clearing offscreen lock frame: {err}"))?;
        draw_render_elements(&mut frame, 1.0, &elements, &[damage])
            .map_err(|err| anyhow::anyhow!("drawing offscreen lock surface: {err}"))?;
        if !state.display_blanked {
            draw_osd_and_cursor(&mut frame, state, cursor_shape, scale, &[damage])?;
        }
        let _ = frame
            .finish()
            .map_err(|err| anyhow::anyhow!("finishing offscreen lock frame: {err}"))?;
    }

    flush_screencopies(state, renderer, false, |renderer, region| {
        renderer
            .copy_texture(target, region, DrmFourcc::Argb8888)
            .map_err(|err| anyhow::anyhow!("copying offscreen texture for screencopy: {err}"))
    })?;

    if !state.separate_cursor && state.dock_previews.is_none() {
        state.send_frame_callbacks();
    }

    let capture_due = args
        .screenshot
        .as_ref()
        .filter(|_| !args.screenshot_on_lock || !elements.is_empty())
        .filter(|_| locked_screenshot_due(args, state.frames, state.lock_mapped_frame));
    if let Some(path) = capture_due {
        capture_offscreen(renderer, target, buffer_size, path)?;
        info!(path = %path.display(), "headless lock screenshot written");
        return Ok(true);
    }

    if matches!(args.backend, Backend::Headless) {
        state.confirm_lock_if_presented();
    }
    Ok(false)
}

/// Draw a black frame for a blanked display.
///
/// Deliberately a full clear and nothing else: a blanked screen must not leak a
/// frozen last frame, and the next input re-renders the scene normally.
fn render_blank_offscreen(
    state: &mut App,
    renderer: &mut GlesRenderer,
    target: &mut GlesTexture,
    output_size: Size<i32, Physical>,
    buffer_size: Size<i32, BufferCoord>,
    args: &Args,
) -> Result<bool> {
    let damage = Rectangle::from_size(output_size);
    if let Some((_, mut stream)) = state.pending_screenshot.take() {
        // A screenshot of a blanked screen is a black image; refusing is more
        // honest than returning something the user cannot see.
        control::respond_control_err(
            &mut stream,
            ControlErrorCode::SessionLocked,
            "display is blanked",
        );
    }
    {
        let mut framebuffer = renderer
            .bind(target)
            .map_err(|err| anyhow::anyhow!("binding offscreen target: {err}"))?;
        let mut frame = renderer
            .render(&mut framebuffer, output_size, Transform::Normal)
            .map_err(|err| anyhow::anyhow!("starting blank frame: {err}"))?;
        frame
            .clear(Color32F::new(0.0, 0.0, 0.0, 1.0), &[damage])
            .map_err(|err| anyhow::anyhow!("clearing blank frame: {err}"))?;
        let _ = frame
            .finish()
            .map_err(|err| anyhow::anyhow!("finishing blank frame: {err}"))?;
    }

    // A screencopy during blanking must still be answered, or a client would
    // hang; hand it the black frame.
    flush_screencopies(state, renderer, false, |renderer, region| {
        renderer
            .copy_texture(target, region, DrmFourcc::Argb8888)
            .map_err(|err| anyhow::anyhow!("copying blank frame for screencopy: {err}"))
    })?;

    let capture_due = args.screenshot.as_ref().filter(|_| {
        !args.screenshot_on_unlock
            && !args.screenshot_on_lock
            && state.frames == args.screenshot_frame
    });
    if let Some(path) = capture_due {
        capture_offscreen(renderer, target, buffer_size, path)?;
        info!(path = %path.display(), "headless blank screenshot written");
        return Ok(true);
    }
    Ok(false)
}

type Region = Rectangle<i32, Physical>;

// Headless and winit retain the same offscreen texture across frames. Track
// each output in local coordinates so motion on one connector cannot dirty
// its idle neighbour. Keeping the texture alive rules out GL name reuse.
pub(super) struct VirtualDamage {
    target: GlesTexture,
    scale: f64,
    background: Color32F,
    regions: Vec<Region>,
    trackers: Vec<smithay::backend::renderer::damage::OutputDamageTracker>,
    cursor: Option<Region>,
}

fn virtual_damage(
    state: &mut App,
    target: &GlesTexture,
    stacks: &[Vec<crate::planes::OutputElement>],
    scale: f64,
    full: Region,
    cursor: Option<Region>,
) -> Result<Vec<Region>> {
    let mut previous = state.virtual_damage.take();
    if stacks.len() < 2 || state.perf_osd.is_some() {
        return Ok(vec![full]);
    }
    let regions: Vec<_> = (0..stacks.len())
        .map(|i| state.layout.output_source(i, scale))
        .collect();
    let background = state.background_color();
    let valid = previous.as_ref().is_some_and(|p| {
        p.target.tex_id() == target.tex_id()
            && p.scale == scale
            && p.regions == regions
            && p.background == background
    });
    if !valid {
        previous = None;
    }
    let mut history = previous.unwrap_or_else(|| VirtualDamage {
        target: target.clone(),
        scale,
        background,
        trackers: regions
            .iter()
            .map(|r| {
                smithay::backend::renderer::damage::OutputDamageTracker::new(
                    r.size,
                    scale,
                    Transform::Normal,
                )
            })
            .collect(),
        regions,
        cursor: None,
    });
    let mut dirty = Vec::new();
    for ((tracker, region), elements) in history
        .trackers
        .iter_mut()
        .zip(&history.regions)
        .zip(stacks)
    {
        let (damage, _) = tracker.damage_output(1, elements)?;
        if let Some(rects) = damage {
            for mut rect in rects.iter().copied() {
                rect.loc += region.loc;
                dirty.push(rect);
            }
        }
    }
    // The software cursor is painted last, outside the output stacks.
    // Restore both footprints, including any part over a gap in the layout.
    dirty.extend(history.cursor);
    dirty.extend(cursor);
    history.cursor = cursor;
    state.virtual_damage = Some(history);
    if !valid {
        return Ok(vec![full]);
    }
    // Never draw overlapping translucent fragments twice, and avoid inflating
    // partially overlapping regions (such as a dragged window plus a snap
    // preview) into one giant bounding box by splitting into disjoint strips.
    Ok(disjoint_regions(
        dirty.into_iter().filter_map(|r| r.intersection(full)),
    ))
}

/// Subtract `cut` from `rect`, pushing up to four non-overlapping strips.
fn subtract_region(rect: Region, cut: Region, out: &mut Vec<Region>) {
    let Some(hit) = rect.intersection(cut) else {
        out.push(rect);
        return;
    };
    let rx2 = rect.loc.x + rect.size.w;
    let ry2 = rect.loc.y + rect.size.h;
    let hx2 = hit.loc.x + hit.size.w;
    let hy2 = hit.loc.y + hit.size.h;
    // Top strip above `hit`.
    if hit.loc.y > rect.loc.y {
        out.push(Rectangle::new(
            rect.loc,
            Size::from((rect.size.w, hit.loc.y - rect.loc.y)),
        ));
    }
    // Bottom strip below `hit`.
    if hy2 < ry2 {
        out.push(Rectangle::new(
            Point::from((rect.loc.x, hy2)),
            Size::from((rect.size.w, ry2 - hy2)),
        ));
    }
    // Left strip alongside `hit`.
    if hit.loc.x > rect.loc.x {
        out.push(Rectangle::new(
            Point::from((rect.loc.x, hit.loc.y)),
            Size::from((hit.loc.x - rect.loc.x, hit.size.h)),
        ));
    }
    // Right strip alongside `hit`.
    if hx2 < rx2 {
        out.push(Rectangle::new(
            Point::from((hx2, hit.loc.y)),
            Size::from((rx2 - hx2, hit.size.h)),
        ));
    }
}

/// Decompose dirty rectangles into pairwise-disjoint rectangles with the exact
/// same union (falling back to AABB merge only if the list exceeds 16 strips).
fn disjoint_regions(rects: impl IntoIterator<Item = Region>) -> Vec<Region> {
    let mut out: Vec<Region> = Vec::new();
    let mut scratch: Vec<Region> = Vec::new();
    for rect in rects {
        if rect.size.w <= 0 || rect.size.h <= 0 {
            continue;
        }
        let mut pending = vec![rect];
        for existing in &out {
            scratch.clear();
            for piece in pending.drain(..) {
                subtract_region(piece, *existing, &mut scratch);
            }
            std::mem::swap(&mut pending, &mut scratch);
            if pending.is_empty() {
                break;
            }
        }
        out.extend(pending);
        if out.len() > 16 {
            let mut merged: Vec<Region> = Vec::new();
            for mut r in out.drain(..) {
                while let Some(i) = merged.iter().position(|m| m.overlaps(r)) {
                    r = r.merge(merged.swap_remove(i));
                }
                merged.push(r);
            }
            out = merged;
        }
    }
    out
}

/// Draw front-to-back `elements` back-to-front while subtracting accumulated
/// `opaque_regions` from each lower element's damage (matching DRM's
/// `OutputDamageTracker::render_output`, which Smithay's `draw_render_elements`
/// skips for partially occluded elements like wallpaper, shadows and previews).
fn draw_occluded_elements<E: RenderElement<GlesRenderer>>(
    frame: &mut GlesFrame<'_, '_>,
    scale: f64,
    elements: &[E],
    damage: &[Region],
) -> Result<(), smithay::backend::renderer::gles::GlesError> {
    let scale = Scale::from(scale);
    let mut opaque: Vec<Region> = Vec::new();
    let mut draws: Vec<(&E, Region, Vec<Region>)> = Vec::with_capacity(elements.len());
    for element in elements {
        let geometry = element.geometry(scale);
        let mut visible: Vec<Region> = damage
            .iter()
            .filter_map(|d| d.intersection(geometry))
            .collect();
        if !visible.is_empty() && !opaque.is_empty() {
            visible = Region::subtract_rects_many(visible, opaque.iter().copied());
        }
        if !visible.is_empty() {
            for rect in &mut visible {
                rect.loc -= geometry.loc;
            }
            draws.push((element, geometry, visible));
        }
        for mut region in element.opaque_regions(scale) {
            region.loc += geometry.loc;
            opaque.push(region);
        }
    }
    for (element, geometry, local_damage) in draws.into_iter().rev() {
        element.draw(frame, element.src(), geometry, &local_damage, &[])?;
    }
    Ok(())
}

/// Shared by winit, headless and DRM. The latter holds the device mutably here,
/// including on page flips between timer ticks. Reloading settings here
/// would re-borrow that device to configure libinput and panic.
pub(super) fn render_scene(
    state: &mut App,
    renderer: &mut GlesRenderer,
    target: &mut GlesTexture,
    output_size: Size<i32, Physical>,
    buffer_size: Size<i32, BufferCoord>,
    args: &Args,
) -> Result<bool> {
    aurora_common::profile_scope!("compositor.scene");
    if state.locked || state.display_blanked {
        state.virtual_damage = None;
    }
    if state.locked {
        return render_locked_offscreen(state, renderer, target, output_size, buffer_size, args);
    }
    if state.display_blanked {
        // A blanked display is a black frame, not a paused compositor: clients
        // keep running and their next commit is what wakes the screen.
        return render_blank_offscreen(state, renderer, target, output_size, buffer_size, args);
    }
    let scale = state.effective_scale(output_size);
    state.scene_scale = scale;
    state.prepare_perf_osd(renderer, scale);
    // A virtual framebuffer uses one pixel density for the whole desktop.
    // Project both stacks at the shared target density, including acrylic
    // samples. Client configuration still uses each connector's own scale.
    let stacks = if !state.separate_cursor {
        let mut desktops = std::mem::take(&mut state.virtual_desktops);
        desktops.resize_with(state.layout.outputs.len(), crate::planes::Desktop::default);
        let stacks = desktops
            .iter_mut()
            .enumerate()
            .map(|(index, desktop)| {
                desktop.elements(state, renderer, index, output_size, scale, index == 0)
            })
            .collect::<Option<Vec<_>>>();
        state.virtual_desktops = desktops;
        stacks
    } else {
        None
    };
    if let Some(stacks) = stacks {
        let shape = state.current_cursor_shape();
        state.ensure_cursor(renderer, shape, scale);
        let client_cursor_elems = collect_client_cursor_elements(renderer, state, scale);
        let damage = Rectangle::from_size(output_size);
        let cursor = software_cursor(state, shape, scale)
            .map(|(loc, _)| Rectangle::new(loc, cursor_size(scale)))
            .or_else(|| {
                client_cursor_elems
                    .first()
                    .map(|e| e.geometry(Scale::from(scale)))
            });
        let dirty = virtual_damage(state, target, &stacks, scale, damage, cursor)?;
        state
            .live_perf
            .begin_stage(renderer, crate::live_perf::GpuStage::Composite);
        let draw_res: Result<()> = (|| {
            let mut framebuffer = renderer.bind(target)?;
            let mut frame = renderer.render(&mut framebuffer, output_size, Transform::Normal)?;
            // Each stack ends in a full-output wallpaper. Avoid writing the
            // same high-DPI pixels twice. A cursor or merged rectangle that
            // touches a gap still needs the background underneath.
            let clear: Vec<_> = dirty
                .iter()
                .copied()
                .filter(|rect| {
                    !state.wallpaper_opaque
                        || !(0..stacks.len()).any(|index| {
                            state.layout.output_source(index, scale).intersection(*rect)
                                == Some(*rect)
                        })
                })
                .collect();
            if !clear.is_empty() {
                frame.clear(state.background_color(), &clear)?;
            }
            for (index, elements) in stacks.iter().enumerate() {
                use smithay::backend::renderer::element::utils::{Relocate, RelocateRenderElement};
                let region = state.layout.output_source(index, scale);
                let clips: Vec<_> = dirty
                    .iter()
                    .filter_map(|r| r.intersection(region))
                    .collect();
                if clips.is_empty() {
                    continue;
                }
                if region == damage {
                    draw_occluded_elements(&mut frame, scale, elements, &clips)?;
                } else {
                    let local: Vec<_> = elements
                        .iter()
                        .map(|e| {
                            RelocateRenderElement::from_element(e, region.loc, Relocate::Relative)
                        })
                        .collect();
                    draw_occluded_elements(&mut frame, scale, &local, &clips)?;
                }
            }
            draw_osd_and_cursor(&mut frame, state, shape, scale, &[damage])?;
            if !client_cursor_elems.is_empty() {
                draw_render_elements(&mut frame, scale, &client_cursor_elems, &[damage])
                    .map_err(|err| anyhow::anyhow!("drawing client cursor surface: {err}"))?;
            }
            let _ = frame.finish()?;
            Ok(())
        })();
        state
            .live_perf
            .end_stage(renderer, crate::live_perf::GpuStage::Composite);
        draw_res?;
    } else {
        state.virtual_damage = None;
        draw_sampled_scene(state, renderer, target, output_size, scale)?;
    }

    flush_screencopies(state, renderer, false, |renderer, region| {
        renderer
            .copy_texture(target, region, DrmFourcc::Argb8888)
            .map_err(|err| anyhow::anyhow!("copying offscreen texture for screencopy: {err}"))
    })?;

    if !state.separate_cursor {
        state.send_frame_callbacks();
    }

    let capture_due = args.screenshot.as_ref().filter(|_| {
        unlocked_screenshot_due(args, state.frames, state.unlocked_after_lock)
            || crate::test_hooks::dnd_screenshot_due(args, state)
    });
    if let Some((path, mut stream)) = state.pending_screenshot.take() {
        match capture_offscreen(renderer, target, buffer_size, &path) {
            Ok(()) => {
                info!(path = %path.display(), "portal screenshot written");
                control::respond_control_ok(&mut stream);
            }
            Err(err) => {
                warn!(%err, "portal screenshot failed");
                control::respond_control_err(
                    &mut stream,
                    ControlErrorCode::Internal,
                    &format!("{err}"),
                );
            }
        }
    }
    if let Some(path) = capture_due {
        capture_offscreen(renderer, target, buffer_size, path)?;
        info!(path = %path.display(), "headless screenshot written");
        return Ok(true);
    }

    Ok(false)
}

fn draw_sampled_scene(
    state: &mut App,
    renderer: &mut GlesRenderer,
    target: &mut GlesTexture,
    output_size: Size<i32, Physical>,
    scale: f64,
) -> Result<()> {
    let background = state.background_color();
    let accent = state.accent_color();
    let dark = state.settings.dark;
    let damage = Rectangle::from_size(output_size);
    state.ensure_wallpaper(renderer, output_size, dark)?;
    let cursor_shape = state.current_cursor_shape();
    state.ensure_cursor(renderer, cursor_shape, scale);
    state.ensure_shadow_texture(renderer);
    state.ensure_overview_textures(renderer);
    // Resolve acrylic layers before the scene pass: when every backdrop is
    // cached the layers can share the scene frame instead of paying a second
    // pass (and its fence) every refresh.
    ensure_acrylic_program(state, renderer);
    let SceneElements {
        window_elements,
        xdg_popup_elements,
        ime_popup_elements,
        layer_elements,
        x11_popup_elements,
        dnd_icon_elements,
    } = build_scene_elements(renderer, state, scale);
    if !dnd_icon_elements.is_empty() && !state.dnd_icon_logged {
        state.dnd_icon_logged = true;
        info!("drawing the drag icon at the pointer");
    }
    let overview = state.overview;
    let theme = Theme::from(&state.settings);
    state.ensure_control_glyphs(renderer, scale, theme);
    let overview_cards = if overview {
        state.overview_cards()
    } else {
        Vec::new()
    };
    let overview_progress = state.overview_progress.position();
    let overview_selected = state.overview_selected;
    let overview_layout = overview.then(|| state.overview_layout());
    let overview_counts = if overview {
        state.overview_counts()
    } else {
        Vec::new()
    };
    let overview_workspace = state.active_workspace(state.overview_output);
    ensure_rounded_program(state, renderer);
    ensure_shadow_program(state, renderer);
    if overview {
        ensure_overview_card_program(state, renderer);
    }
    let control_glyphs = state.control_glyphs.as_ref();
    state
        .live_perf
        .begin_stage(renderer, crate::live_perf::GpuStage::Windows);
    let win_res = render_window_textures(
        renderer,
        &mut state.windows,
        state.active.as_ref(),
        theme,
        control_glyphs,
        &mut state.window_texture_cache,
        scale,
        &window_elements,
    );
    state
        .live_perf
        .end_stage(renderer, crate::live_perf::GpuStage::Windows);
    win_res?;
    let dock_shots = prepare_dock_shots(state, renderer, theme, scale);
    let mut acrylic = resolve_acrylic(state, output_size);
    let mut layer_order = (0..state.layers.len()).collect::<Vec<_>>();
    layer_order.sort_by_key(|index| layer_rank(state.layers[*index].layer));
    let needs_backdrop =
        state.switcher.is_some() || acrylic.iter().any(|target| target.texture.is_none());

    let mut switcher_frame = switcher::Frame::prepare(state, renderer)?;

    state
        .live_perf
        .begin_stage(renderer, crate::live_perf::GpuStage::Composite);
    let scene_res: Result<()> = (|| {
        let mut framebuffer = renderer
            .bind(target)
            .map_err(|err| anyhow::anyhow!("binding offscreen target: {err}"))?;
        let mut frame = renderer
            .render(&mut framebuffer, output_size, Transform::Normal)
            .map_err(|err| anyhow::anyhow!("starting offscreen frame: {err}"))?;
        frame
            .clear(background, &[damage])
            .map_err(|err| anyhow::anyhow!("clearing offscreen frame: {err}"))?;
        draw_workspace_wallpaper(&mut frame, state, output_size, scale, damage)?;
        if let Some(preview) = state.snap_preview {
            draw_snap_preview(&mut frame, preview, scale, &[damage])
                .map_err(|err| anyhow::anyhow!("drawing offscreen snap preview: {err}"))?;
        }
        for closing in &state.closing_windows {
            if closing.workspace != state.active_workspace(closing.output) || closing.alpha() <= 0.0
            {
                continue;
            }
            let rect = closing.visual_rect();
            let alpha = closing.alpha();
            draw_shadow_rect(
                &mut frame,
                rect,
                alpha,
                theme.dark,
                state.shadow_program.as_ref(),
                state.shadow_texture.as_ref(),
                closing.radius,
                scale,
                &[damage],
            )
            .map_err(|err| anyhow::anyhow!("drawing closing window shadow: {err}"))?;
            let destination = rect.to_physical_precise_round(scale);
            let source = Rectangle::from_size(closing.texture.size()).to_f64();
            let local_damage = [Rectangle::from_size(destination.size)];
            let uniforms = [
                Uniform::new(
                    "size",
                    (destination.size.w as f32, destination.size.h as f32),
                ),
                Uniform::new("radius", closing.radius * scale as f32),
            ];
            frame
                .render_texture_from_to(
                    &closing.texture,
                    source,
                    destination,
                    &local_damage,
                    &[],
                    Transform::Normal,
                    alpha,
                    state.rounded_program.as_ref(),
                    if state.rounded_program.is_some() {
                        &uniforms
                    } else {
                        &[]
                    },
                )
                .map_err(|err| anyhow::anyhow!("drawing closing window snapshot: {err:?}"))?;
        }
        for (index, entry) in state.windows.iter().enumerate() {
            match entry {
                ManagedWindow::Xdg(window) => draw_workspace_window(
                    &mut frame,
                    state,
                    index,
                    window,
                    &window_elements,
                    &xdg_popup_elements,
                    theme,
                    output_size,
                    scale,
                    damage,
                )?,
                ManagedWindow::X11(window) => {
                    draw_x11_window(&mut frame, state, window, theme, output_size, scale, damage)?
                }
            }
        }

        // Keep popups above X11 toplevels, below
        // the shell layers, the drag icon and the cursor.
        for elements in &x11_popup_elements {
            draw_render_elements(&mut frame, 1.0, elements, &[damage])
                .map_err(|err| anyhow::anyhow!("drawing an X11 popup: {err}"))?;
        }

        if overview && let Some(layout) = overview_layout.as_ref() {
            let overview_rect = state.layout.outputs[state.overview_output].rect();
            let clip = Some(overview_rect.to_physical_precise_round(scale));
            with_scene_clip(&mut frame, output_size, clip, |frame| {
                draw_overview(
                    frame,
                    state,
                    &window_elements,
                    &overview_cards,
                    layout,
                    &overview_counts,
                    overview_workspace,
                    state.overview_drag.as_ref(),
                    state.overview_textures.as_ref(),
                    overview_rect,
                    scale,
                    overview_progress,
                    overview_selected,
                    accent,
                    &[damage],
                )
            })?;
        }

        if !ime_popup_elements.is_empty() {
            draw_render_elements(&mut frame, 1.0, &ime_popup_elements, &[damage])
                .map_err(|err| anyhow::anyhow!("drawing offscreen input popup: {err}"))?;
        }

        if !needs_backdrop {
            draw_scene_layers(
                &mut frame,
                &layer_order,
                &layer_elements,
                &acrylic,
                state.acrylic_program.as_ref(),
                &[damage],
                &dock_shots,
            )?;
            if !dnd_icon_elements.is_empty() {
                draw_render_elements(&mut frame, 1.0, &dnd_icon_elements, &[damage])
                    .map_err(|err| anyhow::anyhow!("drawing offscreen drag icon: {err}"))?;
            }
            draw_osd_and_cursor(&mut frame, state, cursor_shape, scale, &[damage])
                .map_err(|err| anyhow::anyhow!("drawing offscreen cursor: {err}"))?;
        }

        let _ = frame
            .finish()
            .map_err(|err| anyhow::anyhow!("finishing offscreen scene: {err}"))?;
        Ok(())
    })();
    state
        .live_perf
        .end_stage(renderer, crate::live_perf::GpuStage::Composite);
    scene_res?;

    if needs_backdrop {
        // A window (or the overview, a snap preview or an IME popup) sits
        // behind at least one acrylic layer, so its blur must sample the scene
        // that was just rendered: finish the scene, build the missing
        // backdrops and draw the layers in a second pass.
        state
            .live_perf
            .begin_stage(renderer, crate::live_perf::GpuStage::Blur);
        build_dynamic_acrylic(state, renderer, target, &mut acrylic);
        state
            .live_perf
            .end_stage(renderer, crate::live_perf::GpuStage::Blur);
        // Finish the frame before sampling it. Each modal sees the layers
        // below it, but never itself, a drag icon or the hardware cursor.
        let mut start = 0;
        for end in 0..=layer_order.len() {
            let next = layer_order.get(end).and_then(|&layer| {
                acrylic
                    .iter()
                    .position(|a| a.include_layers && a.layer == layer)
            });
            if next.is_none() && end != layer_order.len() {
                continue;
            }
            if end > start || next.is_none() {
                state
                    .live_perf
                    .begin_stage(renderer, crate::live_perf::GpuStage::Shell);
                let shell_res: Result<()> = (|| {
                    let mut framebuffer = renderer
                        .bind(target)
                        .map_err(|err| anyhow::anyhow!("binding offscreen target: {err}"))?;
                    let mut frame = renderer
                        .render(&mut framebuffer, output_size, Transform::Normal)
                        .map_err(|err| anyhow::anyhow!("starting offscreen overlay: {err}"))?;
                    draw_scene_layers(
                        &mut frame,
                        &layer_order[start..end],
                        &layer_elements,
                        &acrylic,
                        state.acrylic_program.as_ref(),
                        &[damage],
                        &dock_shots,
                    )?;
                    if next.is_none() && !dnd_icon_elements.is_empty() {
                        draw_render_elements(&mut frame, 1.0, &dnd_icon_elements, &[damage])
                            .map_err(|err| anyhow::anyhow!("drawing offscreen drag icon: {err}"))?;
                    }
                    if next.is_none() && switcher_frame.is_none() {
                        draw_osd_and_cursor(&mut frame, state, cursor_shape, scale, &[damage])
                            .map_err(|err| anyhow::anyhow!("drawing offscreen cursor: {err}"))?;
                    }
                    let _ = frame
                        .finish()
                        .map_err(|err| anyhow::anyhow!("finishing offscreen overlay: {err}"))?;
                    Ok(())
                })();
                state
                    .live_perf
                    .end_stage(renderer, crate::live_perf::GpuStage::Shell);
                shell_res?;
            }
            if let Some(index) = next {
                state
                    .live_perf
                    .begin_stage(renderer, crate::live_perf::GpuStage::Blur);
                blur_backdrop(state, renderer, target, &mut acrylic[index]);
                state
                    .live_perf
                    .end_stage(renderer, crate::live_perf::GpuStage::Blur);
            }
            start = end;
        }
    }

    if let Some(switcher) = switcher_frame.as_mut() {
        switcher.blur(state, renderer, target, scale);
        let mut framebuffer = renderer
            .bind(target)
            .map_err(|err| anyhow::anyhow!("binding the offscreen switcher: {err}"))?;
        let mut frame = renderer
            .render(&mut framebuffer, output_size, Transform::Normal)
            .map_err(|err| anyhow::anyhow!("starting the offscreen switcher frame: {err}"))?;
        switcher.draw(&mut frame, scale, &[damage])?;
        draw_osd_and_cursor(&mut frame, state, cursor_shape, scale, &[damage])?;
        let _ = frame
            .finish()
            .map_err(|err| anyhow::anyhow!("finishing the offscreen switcher frame: {err}"))?;
    }

    Ok(())
}

pub(super) fn layer_rank(layer: Layer) -> u8 {
    match layer {
        Layer::Background => 0,
        Layer::Bottom => 1,
        Layer::Top => 2,
        Layer::Overlay => 3,
    }
}

pub(super) fn lock_surface_size(size: Size<i32, Logical>) -> Size<u32, Logical> {
    Size::from((size.w.max(1) as u32, size.h.max(1) as u32))
}

fn collect_lock_elements(
    renderer: &mut GlesRenderer,
    state: &App,
    scale: f64,
) -> Vec<CropRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>> {
    state
        .lock_surfaces
        .iter()
        .filter(|entry| entry.surface.alive())
        .filter_map(|entry| {
            let index = state
                .layout
                .outputs
                .iter()
                .position(|out| out.output == entry.output)?;
            let rect = state.layout.output_source(index, scale);
            Some((entry.surface.wl_surface(), rect))
        })
        .flat_map(|(surface, rect)| {
            // The previous buffer can be larger while a configure is in
            // flight. Confine it to its own output throughout the resize.
            render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                renderer,
                surface,
                rect.loc,
                scale,
                1.0,
                Kind::Unspecified,
            )
            .into_iter()
            .filter_map(move |element| CropRenderElement::from_element(element, 1.0, rect))
        })
        .collect()
}

/// Collect the client's drag icon at the pointer.
///
/// `wl_data_device.start_drag` hands the compositor an icon surface with the
/// `dnd_icon` role; nothing maps it as a window, so this is the only path that
/// paints it. The client sets the hotspot with `wl_surface.offset`, which
/// Smithay stores in `SurfaceAttributes::buffer_delta`; adding it to the
/// pointer is the same convention other compositors use.
fn collect_dnd_icon_elements(
    renderer: &mut GlesRenderer,
    icon: Option<&WlSurface>,
    pointer: Point<f64, Logical>,
    scale: f64,
) -> Vec<WaylandSurfaceRenderElement<GlesRenderer>> {
    let Some(icon) = icon.filter(|icon| icon.is_alive()) else {
        return Vec::new();
    };
    let offset = with_states(icon, |states| {
        states
            .cached_state
            .get::<SurfaceAttributes>()
            .current()
            .buffer_delta
    })
    .unwrap_or_default();
    let location = Point::<f64, Logical>::from((
        pointer.x + f64::from(offset.x),
        pointer.y + f64::from(offset.y),
    ));
    render_elements_from_surface_tree(
        renderer,
        icon,
        location.to_physical_precise_round(scale),
        scale,
        1.0,
        Kind::Unspecified,
    )
}

fn collect_layer_elements(
    renderer: &mut GlesRenderer,
    layers: &[LayerWindow],
    scale: f64,
) -> Vec<Vec<surface_anim::AnimatedLayerElement>> {
    layers
        .iter()
        .map(|layer| {
            let anim = surface_anim::snapshot(layer.surface.wl_surface());
            if anim.opacity <= 0.001 {
                return Vec::new();
            }
            let shifted = Point::<f64, Logical>::from((
                layer.position.x as f64 + anim.dx as f64,
                layer.position.y as f64 + anim.dy as f64,
            ));
            let pos = shifted.to_physical_precise_round(scale);
            render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                renderer,
                layer.surface.wl_surface(),
                pos,
                scale,
                anim.opacity,
                Kind::Unspecified,
            )
            .into_iter()
            .filter_map(|elem| surface_anim::wrap_element(elem, &anim, pos, layer.size, scale))
            .collect()
        })
        .collect()
}

/// Collect one element list per mapped override-redirect X11 window.
///
/// Popups are drawn at their root-coordinate rectangle with no Aurora frame,
/// shadow or Mica: a menu paints its own border and any inset would move its
/// items away from where the X11 client hit-tests them. The list is drawn
/// after the X11 toplevels, so popups are above the windows that own them.
pub(super) fn collect_x11_popup_elements(
    renderer: &mut GlesRenderer,
    state: &App,
    scale: f64,
    offset: Point<i32, Logical>,
) -> Vec<Vec<SurfaceElement>> {
    state
        .x11_popups
        .iter()
        .filter(|popup| state.x11_popup_visible(popup))
        .filter_map(|popup| {
            let surface = popup
                .surface
                .as_ref()
                .filter(|surface| surface.is_alive())?;
            Some(render_elements_from_surface_tree(
                renderer,
                surface,
                (popup.geometry.loc - offset).to_physical_precise_round(scale),
                scale,
                1.0,
                Kind::Unspecified,
            ))
        })
        .collect()
}

/// Collect one element list per window, skipping hidden ones.
///
/// The overview needs the other variant: [`collect_window_elements_with`] with
/// `include_hidden`, because a thumbnail on another workspace has to show a
/// window that is not currently on screen.
/// Upload a CPU bitmap as an RGBA texture.
///
/// The pixels are straight RGBA; [`TextBitmap::premultiplied_rgba`] converts
/// them because the GLES blend path expects premultiplied alpha.
pub(super) fn upload_texture(
    renderer: &mut GlesRenderer,
    bitmap: &TextBitmap,
) -> Option<GlesTexture> {
    let size: Size<i32, BufferCoord> = Size::from((bitmap.width as i32, bitmap.height as i32));
    let pixels = bitmap.premultiplied_rgba();
    match renderer.import_memory(&pixels, DrmFourcc::Abgr8888, size, false) {
        Ok(texture) => Some(texture),
        Err(err) => {
            warn!(%err, "could not upload a compositor bitmap");
            None
        }
    }
}

/// Separate popup elements preserve their extent beyond the rounded window.
fn collect_xdg_popup_elements(
    renderer: &mut GlesRenderer,
    windows: &[ManagedWindow],
    scale: f64,
) -> Vec<Vec<WaylandSurfaceRenderElement<GlesRenderer>>> {
    windows
        .iter()
        .map(|entry| {
            let ManagedWindow::Xdg(window) = entry else {
                return Vec::new();
            };
            if !window.render_visible {
                return Vec::new();
            }
            xdg_popups(renderer, window, scale, (0, 0).into())
        })
        .collect()
}

pub(super) fn xdg_popups(
    renderer: &mut GlesRenderer,
    window: &XdgWindow,
    scale: f64,
    offset: Point<i32, Logical>,
) -> Vec<SurfaceElement> {
    PopupManager::popups_for_surface(window.surface())
        .flat_map(|(popup, location)| {
            let origin = window.visual_content_origin() + location - popup.geometry().loc;
            render_elements_from_surface_tree(
                renderer,
                popup.wl_surface(),
                (origin - offset).to_physical_precise_round(scale),
                scale,
                window.alpha(),
                Kind::Unspecified,
            )
        })
        .collect()
}

pub(super) fn collect_window_elements_with(
    renderer: &mut GlesRenderer,
    windows: &mut [ManagedWindow],
    scale: f64,
    include_hidden: bool,
) -> Vec<Vec<WaylandSurfaceRenderElement<GlesRenderer>>> {
    windows
        .iter_mut()
        .map(|entry| {
            let ManagedWindow::Xdg(window) = entry else {
                return Vec::new();
            };
            if !include_hidden && !window.render_visible {
                return Vec::new();
            }
            if window.title_texture.is_none()
                && let Some(bitmap) = window.title_bitmap.as_ref()
            {
                match upload_texture(renderer, bitmap) {
                    Some(texture) => window.title_texture = Some(texture),
                    None => window.title_bitmap = None,
                }
            }
            // The icon is decoded here because this is the pass that knows
            // the output scale; the textures are cached on the window until
            // an app id or scale change replaces them. CSD clients draw no
            // Aurora titlebar, so they need neither bitmap.
            if window.ssd {
                App::ensure_window_icon(window, scale);
                if window.icon_texture.is_none()
                    && let Some(bitmap) = window.icon_bitmap.as_ref()
                {
                    match upload_texture(renderer, bitmap) {
                        Some(texture) => window.icon_texture = Some(texture),
                        None => window.icon_bitmap = None,
                    }
                }
            }

            let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                render_elements_from_surface_tree(
                    renderer,
                    window.surface(),
                    window
                        .visual_surface_origin()
                        .to_physical_precise_round(scale),
                    scale,
                    window.alpha(),
                    Kind::Unspecified,
                );

            elements
        })
        .collect()
}

/// Render elements for the IME candidate popup. The popup is positioned at
/// the text cursor (set by the app through text-input-v3) inside the parent
/// window's on-screen content area.
fn collect_ime_popup_elements(
    renderer: &mut GlesRenderer,
    popups: &[ImePopupSurface],
    windows: &[ManagedWindow],
    scale: f64,
) -> Vec<WaylandSurfaceRenderElement<GlesRenderer>> {
    let mut elements = Vec::new();
    for popup in popups {
        if !popup.alive() {
            continue;
        }
        let Some(parent) = popup.get_parent() else {
            continue;
        };
        let parent_window = windows
            .iter()
            .filter_map(ManagedWindow::as_xdg)
            .find(|window| window.surface() == &parent.surface);
        if parent_window.is_some_and(|window| !window.render_visible) {
            continue;
        }
        let base = parent_window
            .map(XdgWindow::visual_surface_origin)
            .unwrap_or(parent.location.loc);
        let location = popup.location();
        let origin = Point::from((base.x + location.x, base.y + location.y))
            .to_physical_precise_round(scale);
        elements.extend(render_elements_from_surface_tree(
            renderer,
            popup.wl_surface(),
            origin,
            scale,
            1.0,
            Kind::Unspecified,
        ));
    }
    elements
}

pub(super) fn expand_rect(rect: Rectangle<i32, Logical>, margin: i32) -> Rectangle<i32, Logical> {
    Rectangle::new(
        Point::from((rect.loc.x - margin, rect.loc.y - margin)),
        Size::from((rect.size.w + 2 * margin, rect.size.h + 2 * margin)),
    )
}

/// Premultiplied colour for translucent `draw_solid` fills.
///
/// The GLES renderer blends solids with `ONE, ONE_MINUS_SRC_ALPHA`, so every
/// colour with alpha < 1 must arrive already multiplied by its alpha.
pub(super) fn premul(r: f32, g: f32, b: f32, a: f32) -> Color32F {
    Color32F::new(r * a, g * a, b * a, a)
}

fn draw_window_title<F: Frame<TextureId = GlesTexture>>(
    frame: &mut F,
    window: &XdgWindow,
    focused: bool,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), F::Error> {
    if !window.decorated() {
        return Ok(());
    }
    draw_titlebar_content_at(
        frame,
        window.title_texture.as_ref(),
        window.icon_texture.as_ref(),
        &window.titlebar_layout(),
        window.visual_position(),
        window.alpha() * window.chrome(),
        focused,
        scale,
        damage,
    )
}

fn draw_window_title_at<F: Frame<TextureId = GlesTexture>>(
    frame: &mut F,
    window: &XdgWindow,
    origin: Point<i32, Logical>,
    alpha: f32,
    focused: bool,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), F::Error> {
    if !window.decorated() {
        return Ok(());
    }
    draw_titlebar_content_at(
        frame,
        window.title_texture.as_ref(),
        window.icon_texture.as_ref(),
        &titlebar::layout(origin.x, origin.y, window.frame_size().w),
        origin,
        alpha * window.chrome(),
        focused,
        scale,
        damage,
    )
}

/// Draw the 16 px app icon and the ellipsized title.
///
/// The icon keeps its full alpha; only the title text drops to 80 % when the
/// window is not focused (design-spec §7.3). A missing icon leaves the 16+7 px
/// slot empty instead of drawing a placeholder block, so the title stays at
/// the designed X+35.
#[allow(clippy::too_many_arguments)]
fn draw_titlebar_content_at<F: Frame<TextureId = GlesTexture>>(
    frame: &mut F,
    title: Option<&GlesTexture>,
    icon: Option<&GlesTexture>,
    layout: &titlebar::Layout,
    _origin: Point<i32, Logical>,
    alpha: f32,
    focused: bool,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), F::Error> {
    if let Some(icon) = icon {
        let destination = Rectangle::new(
            Point::from((layout.icon.x as i32, layout.icon.y as i32)),
            Size::from((titlebar::ICON, titlebar::ICON)),
        )
        .to_physical_precise_round(scale);
        let source = Rectangle::from_size(icon.size()).to_f64();
        let local_damage = [Rectangle::from_size(destination.size)];
        frame.render_texture_from_to(
            icon,
            source,
            destination,
            &local_damage,
            &[],
            Transform::Normal,
            alpha,
        )?;
    }
    if let Some(title) = title {
        // Only the title text dims on focus loss; the icon and controls keep
        // their colour.
        let title_alpha = alpha * if focused { 1.0 } else { 0.8 };
        let top = titlebar::text_top(layout, title.size().h);
        frame.render_texture_at(
            title,
            Point::<i32, Logical>::from((layout.title.x as i32, top))
                .to_physical_precise_round(scale),
            scale.ceil() as i32,
            1.0,
            Transform::Normal,
            damage,
            &[],
            title_alpha,
        )?;
    }
    Ok(())
}

/// XWayland entries use the same stack order as native windows.
fn draw_x11_window(
    frame: &mut GlesFrame<'_, '_>,
    state: &App,
    window: &X11Window,
    theme: Theme,
    size: Size<i32, Physical>,
    scale: f64,
    damage: Rectangle<i32, Physical>,
) -> Result<()> {
    let rounded_program = state.rounded_program.as_ref();
    let shadow_program = state.shadow_program.as_ref();
    if state.window_texture_cache.get(&window.id).is_none() {
        return Ok(());
    }
    if state.overview && window.output == state.overview_output {
        return Ok(());
    }
    let alpha = window.alpha();
    if alpha <= 0.0 {
        return Ok(());
    }
    let output = &state.layout.outputs[window.output];
    let moving =
        matches!(&state.grab, Some(Grab::Move { surface, .. }) if surface == &window.surface);
    let offset = if moving {
        0
    } else if let Some(offset) = state.x11_workspace_offset(window) {
        offset
    } else {
        return Ok(());
    };
    let mut frame_rect = window.visual_frame();
    frame_rect.loc.x += offset;
    let clip = (state.layout.outputs.len() > 1 && !moving)
        .then(|| output.rect().to_physical_precise_round(scale));
    with_scene_clip(frame, size, clip, |frame| {
        let focused = state.active.as_ref() == Some(&window.surface);
        draw_shadow_rect(
            frame,
            frame_rect,
            alpha,
            theme.dark,
            shadow_program,
            state.shadow_texture.as_ref(),
            window.radius(),
            scale,
            &[damage],
        )
        .map_err(|err| anyhow::anyhow!("drawing an X11 shadow: {err}"))?;
        if crate::xwayland::x11_ssd(&window.x11) {
            draw_focus_ring(frame, frame_rect, focused, alpha, theme, scale, &[damage])
                .map_err(|err| anyhow::anyhow!("drawing an X11 focus ring: {err}"))?;
        }
        if let Some(texture) = state.window_texture_cache.get(&window.id) {
            let destination = frame_rect.to_physical_precise_round(scale);
            let source = Rectangle::from_size(texture.size()).to_f64();
            let local_damage = [Rectangle::from_size(destination.size)];
            let uniforms = [
                Uniform::new(
                    "size",
                    (destination.size.w as f32, destination.size.h as f32),
                ),
                Uniform::new("radius", window.radius() * scale as f32),
            ];
            frame
                .render_texture_from_to(
                    texture,
                    source,
                    destination,
                    &local_damage,
                    &[],
                    Transform::Normal,
                    alpha,
                    rounded_program,
                    if rounded_program.is_some() {
                        &uniforms
                    } else {
                        &[]
                    },
                )
                .map_err(|err| anyhow::anyhow!("compositing an X11 window: {err:?}"))?;
        }

        Ok(())
    })?;

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_workspace_window(
    frame: &mut GlesFrame<'_, '_>,
    state: &App,
    index: usize,
    window: &XdgWindow,
    window_elements: &[Vec<WaylandSurfaceRenderElement<GlesRenderer>>],
    popup_elements: &[Vec<WaylandSurfaceRenderElement<GlesRenderer>>],
    theme: Theme,
    size: Size<i32, Physical>,
    scale: f64,
    damage: Rectangle<i32, Physical>,
) -> Result<()> {
    if window_elements[index].is_empty()
        || !window.render_visible
        || (state.overview && window.output == state.overview_output)
    {
        return Ok(());
    }
    let moving =
        matches!(&state.grab, Some(Grab::Move { surface, .. }) if surface == window.surface());
    let clip = (state.layout.outputs.len() > 1 && !moving).then(|| {
        state.layout.outputs[window.output]
            .rect()
            .to_physical_precise_round(scale)
    });
    with_scene_clip(frame, size, clip, |frame| {
        let focused = state.active.as_ref() == Some(window.surface());
        draw_window_shadow(
            frame,
            window,
            window.alpha(),
            theme.dark,
            state.shadow_program.as_ref(),
            state.shadow_texture.as_ref(),
            scale,
            &[damage],
        )?;
        let geometry = Rectangle::new(window.visual_position(), window.visual_frame_size());
        if window.decorated() {
            draw_focus_ring(
                frame,
                geometry,
                focused,
                window.alpha(),
                theme,
                scale,
                &[damage],
            )?;
        }
        if let Some(texture) = state.window_texture_cache.get(&window.id) {
            let destination = geometry.to_physical_precise_round(scale);
            let source = Rectangle::from_size(texture.size()).to_f64();
            let uniforms = [
                Uniform::new(
                    "size",
                    (destination.size.w as f32, destination.size.h as f32),
                ),
                Uniform::new("radius", window.radius() * scale as f32),
            ];
            frame.render_texture_from_to(
                texture,
                source,
                destination,
                &[Rectangle::from_size(destination.size)],
                &[],
                Transform::Normal,
                window.alpha(),
                state.rounded_program.as_ref(),
                if state.rounded_program.is_some() {
                    &uniforms
                } else {
                    &[]
                },
            )?;
        } else {
            draw_window_frame(
                frame,
                window,
                window.alpha(),
                theme,
                state.control_glyphs.as_ref(),
                window.visual_position(),
                scale,
                &[damage],
            )?;
            draw_window_title(frame, window, focused, scale, &[damage])?;
            draw_render_elements(frame, 1.0, &window_elements[index], &[damage])?;
        }
        draw_render_elements(frame, 1.0, &popup_elements[index], &[damage])?;
        Ok(())
    })
    .context("drawing a workspace window")?;

    Ok(())
}

/// Both scene paths render an untransformed framebuffer. Smithay enables
/// scissoring at frame start and maps scene coordinates directly to GL here.
fn with_scene_clip(
    frame: &mut GlesFrame<'_, '_>,
    size: Size<i32, Physical>,
    clip: Option<Rectangle<i32, Physical>>,
    draw: impl FnOnce(&mut GlesFrame<'_, '_>) -> Result<()>,
) -> Result<()> {
    let Some(clip) = clip else {
        return draw(frame);
    };
    // SAFETY: The frame owns the current GL context and the scissor is
    // restored to the full framebuffer on every return from the draw.
    frame.with_context(|gl| unsafe {
        gl.Scissor(clip.loc.x, clip.loc.y, clip.size.w, clip.size.h);
    })?;
    let result = draw(frame);
    frame.with_context(|gl| unsafe { gl.Scissor(0, 0, size.w, size.h) })?;
    result
}

fn draw_workspace_wallpaper(
    frame: &mut GlesFrame<'_, '_>,
    state: &App,
    size: Size<i32, Physical>,
    scale: f64,
    damage: Rectangle<i32, Physical>,
) -> Result<()> {
    let Some(wallpaper) = state.wallpaper.as_ref() else {
        return Ok(());
    };
    let draw = |frame: &mut GlesFrame<'_, '_>, offset| {
        frame.render_texture_at(
            wallpaper,
            Point::<i32, Logical>::from((offset, 0)).to_physical_precise_round(scale),
            1,
            1.0,
            Transform::Normal,
            &[damage],
            &[],
            1.0,
        )?;
        Ok(())
    };
    if !state
        .layout
        .outputs
        .iter()
        .enumerate()
        .any(|(index, _)| state.workspace_motion(index).is_some())
    {
        return draw(frame, 0);
    }
    for (index, output) in state.layout.outputs.iter().enumerate() {
        let clip = output.rect().to_physical_precise_round(scale);
        let offset = state
            .workspace_motion(index)
            .map_or(0, |(_, _, direction, progress)| {
                workspace_parallax(direction, progress)
            });
        with_scene_clip(frame, size, Some(clip), |frame| draw(frame, offset))?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_overview(
    frame: &mut GlesFrame<'_, '_>,
    state: &App,
    window_elements: &[Vec<WaylandSurfaceRenderElement<GlesRenderer>>],
    cards: &[OverviewCard],
    layout: &overview::Layout,
    counts: &[usize],
    active_workspace: u32,
    drag: Option<&OverviewDrag>,
    text: Option<&OverviewTextures>,
    output_rect: Rectangle<i32, Logical>,
    scale: f64,
    progress: f32,
    selected: usize,
    accent: Color32F,
    damage: &[Rectangle<i32, Physical>],
) -> anyhow::Result<()> {
    if progress <= 0.001 {
        return Ok(());
    }
    let full = output_rect.to_physical_precise_round(scale);
    frame
        .draw_solid(full, damage, premul(0.02, 0.025, 0.035, 0.58 * progress))
        .map_err(|err| anyhow::anyhow!("drawing overview backdrop: {err:?}"))?;

    let draw_rounded_card = |frame: &mut GlesFrame<'_, '_>,
                             dest: Rectangle<i32, Physical>,
                             radius: f32,
                             fill: Color32F,
                             border_width: f32,
                             border: Color32F|
     -> anyhow::Result<()> {
        if let (Some(program), Some(texture)) = (
            state.overview_card_program.as_ref(),
            state.shadow_texture.as_ref(),
        ) {
            frame
                .render_texture_from_to(
                    texture,
                    Rectangle::new(Point::from((0.0, 0.0)), Size::from((1.0, 1.0))),
                    dest,
                    damage,
                    &[],
                    Transform::Normal,
                    progress,
                    Some(program),
                    &[
                        Uniform::new("size", (dest.size.w as f32, dest.size.h as f32)),
                        Uniform::new("radius", radius * scale as f32),
                        Uniform::new("border_width", border_width * scale as f32),
                        Uniform::new("fill_color", [fill.r(), fill.g(), fill.b(), fill.a()]),
                        Uniform::new(
                            "border_color",
                            [border.r(), border.g(), border.b(), border.a()],
                        ),
                    ],
                )
                .map_err(|err| anyhow::anyhow!("drawing rounded overview card: {err:?}"))?;
            return Ok(());
        }
        frame
            .draw_solid(
                dest,
                damage,
                premul(fill.r(), fill.g(), fill.b(), fill.a() * progress),
            )
            .map_err(|err| anyhow::anyhow!("drawing overview fallback rect: {err:?}"))
    };
    let logical = |rect: overview::Rect| {
        Rectangle::new(
            Point::from((rect.x, rect.y)),
            Size::from((rect.width, rect.height)),
        )
    };

    // --- the four columns ------------------------------------------------
    // The column under a dragged thumbnail is the drop target and is
    // highlighted while the drag is over it, which is how the design shows
    // where the window would land.
    let drop_column = drag.and_then(|drag| {
        overview::column_at(layout, drag.at.x, drag.at.y).filter(|target| *target != drag.column())
    });
    for (index, column) in layout.columns.iter().enumerate() {
        let active = index as u32 == active_workspace;
        let target = drop_column == Some(index);
        let fill = if target {
            premul(accent.r(), accent.g(), accent.b(), 0.12)
        } else if active {
            premul(accent.r(), accent.g(), accent.b(), 0.07)
        } else {
            premul(0.10, 0.11, 0.13, 0.55)
        };
        let edge = if target || active {
            premul(accent.r(), accent.g(), accent.b(), 0.55)
        } else {
            premul(1.0, 1.0, 1.0, 0.10)
        };
        draw_rounded_card(
            frame,
            logical(column.rect).to_physical_precise_round(scale),
            overview::COLUMN_RADIUS,
            fill,
            1.0,
            edge,
        )?;
        // The header's rule, under the number.
        let rule = Rectangle::new(
            Point::from((column.header.x, column.header.y + column.header.height - 1)),
            Size::from((column.header.width, 1)),
        );
        frame
            .draw_solid(
                rule.to_physical_precise_round(scale),
                damage,
                premul(1.0, 1.0, 1.0, 0.08 * progress),
            )
            .map_err(|err| anyhow::anyhow!("drawing column rule: {err:?}"))?;

        // An empty column's dashed slot. The design fills it with a plus and
        // "拖放窗口到这里"; a dashed border reads at this size, so it is drawn
        // as a broken outline instead of a texture.
        if counts.get(index).copied().unwrap_or(0) == 0
            && let Some(empty) = column.empty
        {
            let dash = 6;
            let gap = 5;
            let color = premul(1.0, 1.0, 1.0, 0.16 * progress);
            let mut x = empty.x;
            while x < empty.x + empty.width {
                let width = dash.min(empty.x + empty.width - x);
                for y in [empty.y, empty.y + empty.height - 1] {
                    frame
                        .draw_solid(
                            Rectangle::new(Point::from((x, y)), Size::from((width, 1)))
                                .to_physical_precise_round(scale),
                            damage,
                            color,
                        )
                        .map_err(|err| anyhow::anyhow!("drawing drop slot: {err:?}"))?;
                }
                x += dash + gap;
            }
            let mut y = empty.y;
            while y < empty.y + empty.height {
                let height = dash.min(empty.y + empty.height - y);
                for x in [empty.x, empty.x + empty.width - 1] {
                    frame
                        .draw_solid(
                            Rectangle::new(Point::from((x, y)), Size::from((1, height)))
                                .to_physical_precise_round(scale),
                            damage,
                            color,
                        )
                        .map_err(|err| anyhow::anyhow!("drawing drop slot: {err:?}"))?;
                }
                y += dash + gap;
            }
        }
    }

    // The header line, each column's label and the footer hints. These are
    // rasterized text textures; a frame without them (the rasterization has
    // not happened yet) still draws the geometry, which is what keeps the
    // overview usable rather than blank.
    if let Some(text) = text {
        let draw_text = |frame: &mut GlesFrame<'_, '_>,
                         texture: &GlesTexture,
                         x: i32,
                         y: i32|
         -> anyhow::Result<()> {
            frame
                .render_texture_at(
                    texture,
                    Point::<i32, Logical>::from((x, y)).to_physical_precise_round(scale),
                    scale.ceil() as i32,
                    1.0,
                    Transform::Normal,
                    damage,
                    &[],
                    progress,
                )
                .map_err(|err| anyhow::anyhow!("drawing overview text: {err:?}"))
        };
        draw_text(frame, &text.title, layout.title.x, layout.title.y + 4)?;
        draw_text(frame, &text.footer, layout.footer.x, layout.footer.y)?;
        for (index, column) in layout.columns.iter().enumerate() {
            if let Some(texture) = text.columns.get(index) {
                draw_text(
                    frame,
                    texture,
                    column.header.x + 2,
                    column.header.y + (column.header.height - texture.height() as i32) / 2,
                )?;
            }
        }
    }

    let grow = 0.92 + 0.08 * progress;
    for (slot, card) in cards.iter().enumerate() {
        // The thumbnail being dragged is drawn as a ghost under the pointer at
        // 40 % instead of in its slot, like the design's `.dragging` class.
        let dragging = drag.is_some_and(|drag| drag.id == card.id && drag.moved);
        let card_rect = if dragging {
            let drag = drag.expect("checked above");
            let origin = Point::from((
                (drag.at.x - drag.offset.x).round() as i32,
                (drag.at.y - drag.offset.y).round() as i32,
            ));
            Rectangle::new(origin, Size::from((card.card.size.w, card.card.size.h)))
        } else {
            card.card
        };
        let alpha = if dragging { 0.40 } else { 0.94 };
        let card_rect = card_rect.to_physical_precise_round(scale);
        let is_selected = slot == selected && !dragging;
        let card_fill = if is_selected {
            premul(
                0.085 + accent.r() * 0.10,
                0.095 + accent.g() * 0.10,
                0.12 + accent.b() * 0.10,
                alpha,
            )
        } else {
            premul(0.085, 0.095, 0.12, alpha)
        };
        let (border_w, border_col) = if is_selected {
            (2.0, premul(accent.r(), accent.g(), accent.b(), 1.0))
        } else {
            (1.0, premul(1.0, 1.0, 1.0, 0.09))
        };
        draw_rounded_card(
            frame,
            card_rect,
            overview::MINI_RADIUS,
            card_fill,
            border_w,
            border_col,
        )?;

        // Card geometry is logical; the scene is rendered at `scale`, so the
        // thumbnail's own scale maps scene pixels into card pixels.
        let thumb_w = (card.thumb.size.w as f32 * grow).round().max(1.0) as i32;
        let thumb_h = (card.thumb.size.h as f32 * grow).round().max(1.0) as i32;
        let thumb_x = card_rect.loc.x + (card_rect.size.w - thumb_w) / 2;
        let thumb_y = card_rect.loc.y + (card_rect.size.h - thumb_h) / 2;
        let thumb_scale = card.scale * grow;
        let card_alpha = if dragging { 0.40 } else { 1.0 };

        let title_texture = match card.window {
            OverviewWindow::Wayland(index) => {
                let window = state.windows[index].xdg();
                let origin: Point<i32, Physical> = window
                    .visual_content_origin()
                    .to_physical_precise_round(scale);
                for element in window_elements[index].iter().rev() {
                    let base = element.geometry(Scale::from(scale));
                    let relative_x: i32 = base.loc.x - origin.x;
                    let relative_y: i32 = base.loc.y - origin.y;
                    if base.size.w <= 0 || base.size.h <= 0 {
                        continue;
                    }
                    let destination = Rectangle::new(
                        Point::from((
                            thumb_x + (relative_x as f32 * thumb_scale).round() as i32,
                            thumb_y + (relative_y as f32 * thumb_scale).round() as i32,
                        )),
                        Size::from((
                            (base.size.w as f32 * thumb_scale).round().max(1.0) as i32,
                            (base.size.h as f32 * thumb_scale).round().max(1.0) as i32,
                        )),
                    );
                    let local_damage = [Rectangle::from_size(destination.size)];
                    element
                        .draw(frame, element.src(), destination, &local_damage, &[])
                        .map_err(|err| anyhow::anyhow!("drawing overview thumbnail: {err:?}"))?;
                }
                window.title_texture.as_ref()
            }
            OverviewWindow::X11(index) => {
                let window = state.windows[index].x11();
                if let Some(texture) = state.window_texture_cache.get(&card.id) {
                    // The cached X11 texture includes the Aurora chrome. Use
                    // its content rectangle to match native miniatures.
                    let source = if !crate::xwayland::x11_ssd(&window.x11) {
                        Rectangle::from_size(texture.size()).to_f64()
                    } else {
                        let pixels = texture.size();
                        Rectangle::new(
                            (f64::from(BORDER) * scale, f64::from(FRAME_TOP) * scale).into(),
                            (
                                (f64::from(pixels.w) - f64::from(2 * BORDER) * scale).max(1.0),
                                (f64::from(pixels.h) - f64::from(FRAME_TOP + BORDER) * scale)
                                    .max(1.0),
                            )
                                .into(),
                        )
                    };
                    let destination = Rectangle::new(
                        Point::from((thumb_x, thumb_y)),
                        Size::from((thumb_w, thumb_h)),
                    );
                    let local_damage = [Rectangle::from_size(destination.size)];
                    frame
                        .render_texture_from_to(
                            texture,
                            source,
                            destination,
                            &local_damage,
                            &[],
                            Transform::Normal,
                            progress * card_alpha,
                            None,
                            &[],
                        )
                        .map_err(|err| {
                            anyhow::anyhow!("drawing X11 overview thumbnail: {err:?}")
                        })?;
                }
                window.title_texture.as_ref()
            }
        };

        if let Some(texture) = title_texture {
            // The title goes *inside* the miniature's bottom edge, not above
            // the card: above it would collide with the column header, which
            // sits exactly there in the design's layout.
            let label_y = card_rect.loc.y + card_rect.size.h - texture.height() as i32 - 2;
            let location = Point::<i32, Logical>::from((
                (card_rect.loc.x as f64 / scale) as i32 + 10,
                (label_y as f64 / scale) as i32,
            ))
            .to_physical_precise_round(scale);
            frame
                .render_texture_at(
                    texture,
                    location,
                    scale.ceil() as i32,
                    1.0,
                    Transform::Normal,
                    damage,
                    &[],
                    progress * card_alpha,
                )
                .map_err(|err| anyhow::anyhow!("drawing overview title: {err:?}"))?;
        }
    }
    Ok(())
}

/// Pre-composite one SSD window (frame, title, popups and client content)
/// into a texture so the main frame can draw it with a rounded-corner shader.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_window_texture(
    renderer: &mut GlesRenderer,
    window: &XdgWindow,
    texture: &mut GlesTexture,
    focused: bool,
    theme: Theme,
    glyphs: Option<&ControlGlyphs>,
    scale: f64,
    clip: Option<Rectangle<i32, Physical>>,
) -> Result<()> {
    // The backing texture is allocated at the configured size. Using the
    // animated destination as the viewport here cropped the client twice.
    let logical = window.frame_size();
    let physical: Size<i32, Physical> = logical.to_physical_precise_round(scale);

    let local_content: Point<i32, Logical> = if window.decorated() {
        Point::from((BORDER, FRAME_TOP))
    } else {
        Point::from((0, 0))
    };
    let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
        render_elements_from_surface_tree(
            renderer,
            window.surface(),
            (local_content - window.surface_offset).to_physical_precise_round(scale),
            scale,
            1.0,
            Kind::Unspecified,
        );

    let damage = [clip.unwrap_or_else(|| Rectangle::from_size(physical))];
    {
        let mut target = renderer
            .bind(texture)
            .map_err(|err| anyhow::anyhow!("binding window texture: {err:?}"))?;
        let mut frame = renderer
            .render(&mut target, physical, Transform::Normal)
            .map_err(|err| anyhow::anyhow!("starting window frame: {err:?}"))?;
        frame
            .clear(Color32F::TRANSPARENT, &damage)
            .map_err(|err| anyhow::anyhow!("clearing window texture: {err:?}"))?;
        with_scene_clip(&mut frame, physical, clip, |frame| {
            draw_frame_rect(
                frame,
                Rectangle::from_size(logical),
                window.decorated(),
                window.chrome(),
                true,
                window.control_fades.map(HoverFade::value),
                1.0,
                theme,
                glyphs,
                scale,
                &damage,
            )
            .map_err(|err| anyhow::anyhow!("drawing window frame: {err:?}"))?;
            draw_window_title_at(
                frame,
                window,
                Point::from((0, 0)),
                1.0,
                focused,
                scale,
                &damage,
            )
            .map_err(|err| anyhow::anyhow!("drawing window title: {err:?}"))?;
            // Smithay supplies the surface tree front-to-back. Use its
            // compositor helper so the parent cannot cover above-parent
            // subsurfaces such as Chromium's download bubble.
            draw_render_elements(frame, scale, &elements, &damage)
                .map_err(|err| anyhow::anyhow!("drawing window content: {err:?}"))?;
            Ok(())
        })?;
        let _ = frame
            .finish()
            .map_err(|err| anyhow::anyhow!("finishing window texture: {err:?}"))?;
    }
    Ok(())
}

pub(super) fn ensure_overview_card_program(app: &mut App, renderer: &mut GlesRenderer) {
    if app.overview_card_program.is_some() {
        return;
    }
    if let Ok(program) = renderer.compile_custom_texture_shader(
        overview::CARD_SHADER,
        &[
            UniformName::new("size", UniformType::_2f),
            UniformName::new("radius", UniformType::_1f),
            UniformName::new("border_width", UniformType::_1f),
            UniformName::new("fill_color", UniformType::_4f),
            UniformName::new("border_color", UniformType::_4f),
        ],
    ) {
        app.overview_card_program = Some(program);
    }
}

pub(super) fn ensure_rounded_program(app: &mut App, renderer: &mut GlesRenderer) {
    if app.rounded_program.is_some() || app.rounded_program_failed {
        return;
    }
    match renderer.compile_custom_texture_shader(
        ROUNDED_WINDOW_SHADER,
        &[
            UniformName::new("size", UniformType::_2f),
            UniformName::new("radius", UniformType::_1f),
        ],
    ) {
        Ok(program) => app.rounded_program = Some(program),
        Err(err) => {
            warn!(
                ?err,
                "could not compile rounded-window shader; windows stay square"
            );
            app.rounded_program_failed = true;
        }
    }
}

pub(super) fn ensure_shadow_program(app: &mut App, renderer: &mut GlesRenderer) {
    if app.shadow_program.is_some() || app.shadow_program_failed {
        return;
    }
    match renderer.compile_custom_texture_shader(
        WINDOW_SHADOW_SHADER,
        &[
            UniformName::new("size", UniformType::_2f),
            UniformName::new("radius", UniformType::_1f),
            UniformName::new("inset", UniformType::_1f),
            UniformName::new("sigma", UniformType::_1f),
            UniformName::new("spread", UniformType::_1f),
            UniformName::new("pixel", UniformType::_1f),
            UniformName::new("offset", UniformType::_2f),
            UniformName::new("shadow_color", UniformType::_4f),
            UniformName::new("ring_color", UniformType::_4f),
        ],
    ) {
        Ok(program) => app.shadow_program = Some(program),
        Err(err) => {
            warn!(
                ?err,
                "could not compile window-shadow shader; using a flat shadow"
            );
            app.shadow_program_failed = true;
        }
    }
}

fn ensure_blur_program(app: &mut App, renderer: &mut GlesRenderer) {
    if app.blur_program.is_some() || app.blur_program_failed {
        return;
    }
    match renderer.compile_custom_texture_shader(
        BLUR_SHADER,
        &[
            UniformName::new("texel", UniformType::_2f),
            UniformName::new("decay", UniformType::_1f),
        ],
    ) {
        Ok(program) => app.blur_program = Some(program),
        Err(err) => {
            warn!(?err, "could not compile Gaussian shader; acrylic disabled");
            app.blur_program_failed = true;
        }
    }
}

pub(super) fn ensure_acrylic_program(app: &mut App, renderer: &mut GlesRenderer) {
    if app.acrylic_program.is_some() || app.acrylic_program_failed {
        return;
    }
    match renderer.compile_custom_texture_shader(
        ACRYLIC_SHADER,
        &[
            UniformName::new("size", UniformType::_2f),
            UniformName::new("radius", UniformType::_1f),
            UniformName::new("tint", UniformType::_4f),
            UniformName::new("noise_amount", UniformType::_1f),
            UniformName::new("saturation", UniformType::_1f),
        ],
    ) {
        Ok(program) => app.acrylic_program = Some(program),
        Err(err) => {
            warn!(
                ?err,
                "could not compile acrylic shader; panel blur disabled"
            );
            app.acrylic_program_failed = true;
        }
    }
}

/// The winit backend has no texture holding the composited scene, so render
/// the desktop into one and then composite it to the window. The texture is
/// also the backdrop sampled by the acrylic chain.
fn ensure_scene_texture(
    app: &mut App,
    renderer: &mut GlesRenderer,
    size: Size<i32, Physical>,
) -> Result<GlesTexture> {
    let buffer_size: Size<i32, BufferCoord> = Size::from((size.w.max(1), size.h.max(1)));
    if app
        .scene_texture
        .as_ref()
        .is_none_or(|(current, _)| *current != buffer_size)
    {
        let texture = renderer
            .create_buffer(DrmFourcc::Argb8888, buffer_size)
            .map_err(|err| anyhow::anyhow!("allocating the scene texture: {err:?}"))?;
        app.scene_texture = Some((buffer_size, texture));
    }
    Ok(app
        .scene_texture
        .as_ref()
        .expect("scene texture was just ensured")
        .1
        .clone())
}

fn create_acrylic_chain(
    renderer: &mut GlesRenderer,
    sample: Size<i32, BufferCoord>,
    output: Size<i32, BufferCoord>,
    mut levels: u32,
) -> Result<AcrylicChain> {
    let mut downs = Vec::new();
    let mut size = sample;
    while levels > 0 {
        let reduction = 1 << levels.min(2);
        size = Size::from(((size.w / reduction).max(1), (size.h / reduction).max(1)));
        downs.push(renderer.create_buffer(DrmFourcc::Argb8888, size)?);
        levels = levels.saturating_sub(2);
    }
    Ok(AcrylicChain {
        downs,
        horizontal: renderer.create_buffer(DrmFourcc::Argb8888, size)?,
        vertical: renderer.create_buffer(DrmFourcc::Argb8888, size)?,
        output: renderer.create_buffer(DrmFourcc::Argb8888, output)?,
    })
}

/// Keep the padded neighbourhood until both axes have been filtered.
/// Crop only on reconstruction, using fractional texels for odd extents.
pub(super) fn build_acrylic_blur(
    app: &mut App,
    renderer: &mut GlesRenderer,
    scene: &GlesTexture,
    region: Rectangle<i32, BufferCoord>,
    filter: effects::Filter,
) -> Result<GlesTexture> {
    ensure_blur_program(app, renderer);
    let sample = sample_extent(region, filter)
        .intersection(Rectangle::from_size(scene.size()))
        .context("empty blur input")?;
    let levels = effects::levels(filter.sigma);
    let key = (sample.size.w, sample.size.h, levels);
    let mut chain = match app.acrylic_chains.remove(&key) {
        Some(chain) => chain,
        None => create_acrylic_chain(renderer, sample.size, region.size, levels)?,
    };
    // Equal footprints can have different crops or different contributors.
    if chain.output.size() != region.size || !chain.output.is_unique_reference() {
        chain.output = renderer.create_buffer(DrmFourcc::Argb8888, region.size)?;
    }
    let program = app
        .blur_program
        .as_ref()
        .context("Gaussian shader unavailable")?;
    let mut source = scene;
    let mut source_rect = sample;
    for target in &mut chain.downs {
        let step = (
            source_rect.size.w as f32 / target.size().w as f32,
            source_rect.size.h as f32 / target.size().h as f32,
        );
        blur_pass(
            renderer,
            source,
            source_rect.to_f64(),
            target,
            Some(program),
            (step.0 * 0.25, step.1 * 0.25),
            0.,
        )?;
        source = target;
        source_rect = Rectangle::from_size(target.size());
    }
    let dx = sample.size.w as f64 / source_rect.size.w as f64;
    let dy = sample.size.h as f64 / source_rect.size.h as f64;
    let decay = |step: f64| (-0.5 / effects::kernel_sigma(filter.sigma, step as f32).powi(2)).exp();
    blur_pass(
        renderer,
        source,
        source_rect.to_f64(),
        &mut chain.horizontal,
        Some(program),
        (1., 0.),
        decay(dx),
    )?;
    blur_pass(
        renderer,
        &chain.horizontal,
        Rectangle::from_size(chain.horizontal.size()).to_f64(),
        &mut chain.vertical,
        Some(program),
        (0., 1.),
        decay(dy),
    )?;
    let offset = region.loc - sample.loc;
    let crop = Rectangle::new(
        (offset.x as f64 / dx, offset.y as f64 / dy).into(),
        (region.size.w as f64 / dx, region.size.h as f64 / dy).into(),
    );
    blur_pass(
        renderer,
        &chain.vertical,
        crop,
        &mut chain.output,
        None,
        (0., 0.),
        0.,
    )?;
    let texture = chain.output.clone();
    if app.acrylic_chains.len() >= 16 {
        app.acrylic_chains.clear();
    }
    app.acrylic_chains.insert(key, chain);
    Ok(texture)
}

/// Resolve every enabled acrylic layer to a physical, on-screen region.
pub(super) fn acrylic_targets(
    app: &App,
    screen: Size<i32, Physical>,
    output: Option<usize>,
    scale: f64,
) -> Vec<AcrylicTarget> {
    if app.settings.opaque_panels() {
        return Vec::new();
    }
    let screen = Rectangle::from_size(screen);
    let origin = output
        .map(|i| app.layout.outputs[i].position)
        .unwrap_or((0, 0).into());
    let mut targets = Vec::new();
    for (index, layer) in app.layers.iter().enumerate() {
        if output.is_some_and(|i| layer.output != i) {
            continue;
        }
        let acrylic = with_states(layer.surface.wl_surface(), |states| {
            states.data_map.get::<AcrylicData>().map(AcrylicData::get)
        });
        let Some(acrylic) = acrylic else {
            continue;
        };
        let anim = surface_anim::snapshot(layer.surface.wl_surface());
        let effective_opacity = acrylic.opacity * anim.opacity;
        if !acrylic.enabled || effective_opacity <= 0.001 {
            continue;
        }
        let layer_rect = Rectangle::from_size(layer.size);
        let local = acrylic.region.unwrap_or(layer_rect);
        let Some(region) = local.intersection(layer_rect) else {
            continue;
        };
        let layer_rel = Point::from((layer.position.x - origin.x, layer.position.y - origin.y));
        let Some(transformed) = anim.transform_rect(layer_rel, layer.size, region) else {
            continue;
        };
        let global = transformed.to_physical_precise_round(scale);
        let Some(destination) = global.intersection(screen) else {
            continue;
        };
        let radius_scale = anim.scale_x.min(anim.scale_y);
        // Both .power-backdrop and .modal blur the Shell underneath. Only
        // the full-output region of the session menu is a power confirmation.
        let power_backdrop = layer.namespace == "aurora-session-menu" && region == layer_rect;
        let include_layers = power_backdrop || layer.namespace == "aurora-ai-modal";
        let filter = if power_backdrop {
            effects::Filter {
                sigma: (if app.settings.dark { 5. } else { 3. }) * scale as f32,
                saturation: 1.,
            }
        } else {
            effects::Filter::for_layer(&layer.namespace, scale)
        };
        targets.push(AcrylicTarget {
            include_layers,
            filter,
            layer: index,
            destination,
            radius: acrylic.radius * radius_scale * scale as f32,
            tint: acrylic.tint,
            opacity: effective_opacity,
            texture: None,
        });
    }
    targets
}

/// Resolve acrylic layers, reusing a cached texture when only the wallpaper
/// is visible behind the region.
pub(super) fn resolve_acrylic(app: &mut App, screen: Size<i32, Physical>) -> Vec<AcrylicTarget> {
    let mut targets = acrylic_targets(app, screen, None, app.scene_scale);
    for target in &mut targets {
        // The backdrop key does not track commits from lower Shell layers.
        if target.include_layers {
            continue;
        }
        let destination = target.destination;
        let Some(scene_key) = backdrop_key(app, destination, target.filter) else {
            continue;
        };
        let key = (
            destination.loc.x,
            destination.loc.y,
            destination.size.w,
            destination.size.h,
        );
        if let Some((cached, texture)) = app.acrylic_cache.get(&key)
            && *cached == scene_key
        {
            target.texture = Some(texture.clone());
        }
    }
    targets
}

// The local render, cache invalidation and full-scene path must agree on
// the entire neighbourhood influencing the visible panel.
fn sample_extent<K>(rect: Rectangle<i32, K>, filter: effects::Filter) -> Rectangle<i32, K> {
    let guard = filter.guard();
    Rectangle::new(
        rect.loc - Point::from((guard, guard)),
        Size::from((rect.size.w + 2 * guard, rect.size.h + 2 * guard)),
    )
}

// Track the actual contributors in stacking order, including popups. A
// commit on a large window can leave every pixel behind a panel unchanged.
#[derive(PartialEq)]
struct SampleGeometry {
    id: smithay::backend::renderer::element::Id,
    geometry: Rectangle<i32, Physical>,
    src: Rectangle<f64, BufferCoord>,
    transform: Transform,
    alpha: f32,
}

struct SamplePart {
    placement: SampleGeometry,
    commit: smithay::backend::renderer::utils::CommitCounter,
}

pub(super) struct LocalBackdrop {
    filter: effects::Filter,
    sample: Rectangle<i32, Physical>,
    destination: Rectangle<i32, Physical>,
    parts: Vec<SamplePart>,
    texture: GlesTexture,
}

fn intersects_sample(
    geometry: Rectangle<i32, Physical>,
    sample: Rectangle<i32, Physical>,
    mut damage: Rectangle<i32, Physical>,
) -> bool {
    damage.loc += geometry.loc;
    damage.overlaps(sample)
}

/// Replay just the intersecting elements into a small sample texture.
/// The input excludes shell layers, including the requesting panel.
#[allow(clippy::too_many_arguments)]
pub(super) fn local_backdrops(
    app: &mut App,
    renderer: &mut GlesRenderer,
    extent: Size<i32, Physical>,
    scale: f64,
    stack: &[crate::planes::OutputElement],
    targets: &mut [AcrylicTarget],
    steady_cache: &mut HashMap<usize, LocalBackdrop>,
    preview_cache: &mut HashMap<usize, LocalBackdrop>,
    preview_physical: Option<Rectangle<i32, Physical>>,
    preview_ids: Option<&[smithay::backend::renderer::element::Id; 5]>,
) -> Result<()> {
    use smithay::backend::renderer::element::utils::{Relocate, RelocateRenderElement};
    let output = Rectangle::from_size(extent);
    let mut prev_steady = std::mem::take(steady_cache);
    let mut prev_preview = std::mem::take(preview_cache);
    let is_preview_el = |e: &crate::planes::OutputElement| {
        preview_ids.is_some_and(|ids| ids.iter().any(|id| id == e.id()))
    };
    for target in targets {
        let destination = target.destination;
        let sample = sample_extent(destination, target.filter)
            .intersection(output)
            .context("acrylic outside output")?;
        // A transient snap preview stays inside the work area. Only panels
        // whose sampling footprint overlaps the preview need a separate blur
        // entry; untouched panels (such as the top ribbon) keep their steady
        // texture and Id across preview enter and exit.
        let use_preview = preview_physical.is_some_and(|p| p.overlaps(sample));
        let (prev_map, active_map) = if use_preview {
            (&mut prev_preview, &mut *preview_cache)
        } else {
            (&mut prev_steady, &mut *steady_cache)
        };
        let old = prev_map.remove(&target.layer).filter(|b| {
            b.sample == sample && b.destination == destination && b.filter == target.filter
        });
        let mut parts = Vec::new();
        let mut reusable = old.is_some();
        for e in stack {
            if !use_preview && is_preview_el(e) {
                continue;
            }
            let geometry = e.geometry(scale.into());
            if !geometry.overlaps(sample) {
                continue;
            }
            let part = SamplePart {
                placement: SampleGeometry {
                    id: e.id().clone(),
                    geometry,
                    src: e.src(),
                    transform: e.transform(),
                    alpha: e.alpha(),
                },
                commit: e.current_commit(),
            };
            if reusable {
                reusable = old
                    .as_ref()
                    .and_then(|b| b.parts.get(parts.len()))
                    .is_some_and(|before| {
                        before.placement == part.placement
                            && (part.commit == before.commit
                                || !e
                                    .damage_since(scale.into(), Some(before.commit))
                                    .iter()
                                    .any(|d| intersects_sample(geometry, sample, *d)))
                    });
            }
            parts.push(part);
        }
        if let Some(mut hit) = old.filter(|b| reusable && b.parts.len() == parts.len()) {
            hit.parts = parts;
            target.texture = Some(hit.texture.clone());
            active_map.insert(target.layer, hit);
            continue;
        }
        let size = sample.size.to_logical(1).to_buffer(1, Transform::Normal);
        let mut input = match app.acrylic_inputs.iter().position(|t| t.size() == size) {
            Some(slot) => app.acrylic_inputs.swap_remove(slot),
            None => renderer.create_buffer(DrmFourcc::Argb8888, size)?,
        };
        {
            let shift = output.loc - sample.loc;
            let damage = Rectangle::from_size(sample.size);
            let local: Vec<_> = stack
                .iter()
                .filter(|e| {
                    if !use_preview && is_preview_el(e) {
                        return false;
                    }
                    let mut geo = e.geometry(scale.into());
                    geo.loc += shift;
                    geo.overlaps(damage)
                })
                .map(|e| RelocateRenderElement::from_element(e, shift, Relocate::Relative))
                .collect();
            let mut bound = renderer.bind(&mut input)?;
            let mut frame = renderer.render(&mut bound, sample.size, Transform::Normal)?;
            if !app.wallpaper_opaque {
                frame.clear(app.background_color(), &[damage])?;
            }
            draw_occluded_elements(&mut frame, scale, &local, &[damage])?;
            let _ = frame.finish()?;
        }
        let offset = destination.loc - sample.loc;
        let region = Rectangle::new(
            Point::from((offset.x, offset.y)),
            Size::from((destination.size.w, destination.size.h)),
        );
        let texture = build_acrylic_blur(app, renderer, &input, region, target.filter)?;
        if app.acrylic_inputs.len() < 4 && i64::from(size.w) * i64::from(size.h) <= 1_048_576 {
            app.acrylic_inputs.push(input);
        }
        if active_map.len() < 8 {
            active_map.insert(
                target.layer,
                LocalBackdrop {
                    filter: target.filter,
                    sample,
                    destination,
                    parts,
                    texture: texture.clone(),
                },
            );
        }
        target.texture = Some(texture);
    }
    // Keep untouched entries from the inactive cache so a one-frame preview
    // does not evict steady backdrops (or vice versa during one drag).
    for (layer, entry) in prev_steady {
        steady_cache.entry(layer).or_insert(entry);
    }
    for (layer, entry) in prev_preview {
        preview_cache.entry(layer).or_insert(entry);
    }
    Ok(())
}

fn save_backdrop(app: &mut App, target: &mut AcrylicTarget, texture: GlesTexture) {
    let rect = target.destination;
    let key = (rect.loc.x, rect.loc.y, rect.size.w, rect.size.h);
    if let Some(scene) = backdrop_key(app, rect, target.filter) {
        if app.acrylic_cache.len() >= 8 && !app.acrylic_cache.contains_key(&key) {
            app.acrylic_cache.clear();
        }
        app.acrylic_cache.insert(key, (scene, texture.clone()));
    } else {
        app.acrylic_cache.remove(&key);
    }
    target.texture = Some(texture);
}

/// Blur the regions that could not be served from the cache.
fn build_dynamic_acrylic(
    app: &mut App,
    renderer: &mut GlesRenderer,
    scene: &GlesTexture,
    targets: &mut [AcrylicTarget],
) {
    for target in targets.iter_mut() {
        if target.texture.is_none() && !target.include_layers {
            blur_backdrop(app, renderer, scene, target);
        }
    }
}

fn blur_backdrop(
    app: &mut App,
    renderer: &mut GlesRenderer,
    scene: &GlesTexture,
    target: &mut AcrylicTarget,
) {
    let destination = target.destination;
    let region: Rectangle<i32, BufferCoord> = Rectangle::new(
        Point::from((destination.loc.x, destination.loc.y)),
        Size::from((destination.size.w, destination.size.h)),
    );
    match build_acrylic_blur(app, renderer, scene, region, target.filter) {
        Ok(texture) if target.include_layers => target.texture = Some(texture),
        Ok(texture) => save_backdrop(app, target, texture),
        Err(err) => warn!(%err, "acrylic backdrop failed; drawing the layer without it"),
    }
}

#[derive(PartialEq)]
pub(super) struct BackdropKey {
    filter: effects::Filter,
    dark: bool,
    wallpaper: Option<WallpaperKey>,
    windows: Vec<Contributor>,
}

#[derive(PartialEq)]
struct Contributor {
    id: u64,
    revision: u64,
    rect: Rectangle<i32, Logical>,
    alpha: f32,
    radius: f32,
}

// The blur samples the scene before layers, so a shell-only commit cannot
// invalidate its own backdrop. Include stacking order, shadows, animation
// geometry and every intersecting client revision. Untracked effects bypass
// the cache rather than leaving stale pixels after a popup or X11 move.
fn backdrop_key(
    app: &App,
    region: Rectangle<i32, Physical>,
    filter: effects::Filter,
) -> Option<BackdropKey> {
    let region = sample_extent(region, filter);
    if app.overview
        || !app.ime_popups.is_empty()
        || !app.windows.iter().all(|w| w.as_x11().is_none())
        || !app.x11_popups.is_empty()
        || !app.closing_windows.is_empty()
        || app.snap_preview.is_some()
        || (app.grab.is_some() && app.layout.outputs.len() > 1)
        || (0..app.layout.outputs.len()).any(|idx| app.workspace_motion(idx).is_some())
    {
        return None;
    }
    let mut windows = Vec::new();
    for w in app
        .windows
        .iter()
        .filter_map(ManagedWindow::as_xdg)
        .filter(|w| w.render_visible)
    {
        if PopupManager::popups_for_surface(w.surface())
            .next()
            .is_some()
        {
            return None;
        }
        let rect = Rectangle::new(w.visual_position(), w.visual_frame_size());
        if expand_rect(rect, SHADOW_MARGIN)
            .to_physical_precise_round(app.scene_scale)
            .overlaps(region)
        {
            let revision = app.window_texture_cache.revision(w.id)?;
            windows.push(Contributor {
                id: w.id,
                revision,
                rect,
                alpha: w.alpha(),
                radius: w.radius(),
            });
        }
    }
    Some(BackdropKey {
        filter,
        dark: app.settings.dark,
        wallpaper: app.wallpaper_key,
        windows,
    })
}

fn collect_client_cursor_elements(
    renderer: &mut GlesRenderer,
    state: &App,
    scale: f64,
) -> Vec<WaylandSurfaceRenderElement<GlesRenderer>> {
    if state.separate_cursor
        || !state.pointer_visible
        || state.client_cursor_hidden()
        || state
            .pending_screencopies
            .iter()
            .any(|pending| !pending.overlay_cursor)
    {
        return Vec::new();
    }
    let Some((surface, hotspot)) = state.client_cursor_surface() else {
        return Vec::new();
    };
    let pos = Point::<i32, Logical>::from((
        state.pointer_location.x.round() as i32 - hotspot.x,
        state.pointer_location.y.round() as i32 - hotspot.y,
    ))
    .to_physical_precise_round(scale);
    render_elements_from_surface_tree(renderer, &surface, pos, scale, 1.0, Kind::Cursor)
}

fn cursor_size(scale: f64) -> Size<i32, Physical> {
    let side = (CURSOR_SIZE as f64 * scale).round() as i32;
    (side, side).into()
}

fn software_cursor(
    state: &App,
    shape: CursorShape,
    scale: f64,
) -> Option<(Point<i32, Physical>, &GlesTexture)> {
    if state.separate_cursor
        || !state.pointer_visible
        || state.client_cursor_hidden()
        || state.client_cursor_surface().is_some()
        || (!state.locked && state.timing.cursor.is_none() && shape == CursorShape::Arrow)
        || state
            .pending_screencopies
            .iter()
            .any(|pending| !pending.overlay_cursor)
    {
        return None;
    }
    let texture = state.cursor_textures[shape.slot(scale)].as_ref()?;
    let hotspot = cursor_hotspot(shape);
    let location = Point::<i32, Logical>::from((
        state.pointer_location.x.round() as i32 - hotspot.x,
        state.pointer_location.y.round() as i32 - hotspot.y,
    ))
    .to_physical_precise_round(scale);
    Some((location, texture))
}

/// The beta OSD sits above all clients, even when screencopy omits the cursor.
fn draw_osd_and_cursor(
    frame: &mut GlesFrame<'_, '_>,
    state: &App,
    shape: CursorShape,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<()> {
    state.draw_perf_osd(frame)?;
    let Some((location, cursor)) = software_cursor(state, shape, scale) else {
        return Ok(());
    };
    frame
        .render_texture_from_to(
            cursor,
            Rectangle::from_size(cursor.size()).to_f64(),
            Rectangle::new(location, cursor_size(scale)),
            damage,
            &[],
            Transform::Normal,
            1.,
            None,
            &[],
        )
        .map_err(|err| anyhow::anyhow!("drawing the cursor: {err:?}"))?;
    Ok(())
}

fn draw_acrylic_backdrop(
    frame: &mut GlesFrame<'_, '_>,
    program: Option<&GlesTexProgram>,
    texture: &GlesTexture,
    target: &AcrylicTarget,
) -> Result<()> {
    let destination = target.destination;
    let Some(program) = program else {
        return Ok(());
    };
    let source = Rectangle::from_size(texture.size()).to_f64();
    let local_damage = [Rectangle::from_size(destination.size)];
    let uniforms = acrylic_uniforms(target);
    frame
        .render_texture_from_to(
            texture,
            source,
            destination,
            &local_damage,
            &[],
            Transform::Normal,
            target.opacity,
            Some(program),
            &uniforms,
        )
        .map_err(|err| anyhow::anyhow!("drawing the acrylic backdrop: {err:?}"))?;
    Ok(())
}

pub(super) struct DockPreviews {
    pub output: usize,
    pub app_id: String,
    pub previews: Vec<aurora_common::ipc::DockPreview>,
    pub expose: bool,
}

struct DockShot {
    layer: usize,
    texture: GlesTexture,
    bounds: Region,
    dismiss: Region,
    opacity: f32,
    background: Color32F,
}

// Only rectangles and stable window IDs cross the shell socket. Sample the
// same textures as Alt-Tab, including unmapped workspaces, inside GLES.
fn prepare_dock_shots(
    app: &App,
    renderer: &mut GlesRenderer,
    theme: Theme,
    scale: f64,
) -> Vec<DockShot> {
    let Some(panel) = &app.dock_previews else {
        return vec![];
    };
    let namespace = if panel.expose {
        "aurora-app-expose"
    } else {
        "aurora-dock-window-list"
    };
    let Some((index, layer)) = app
        .layers
        .iter()
        .enumerate()
        .rev()
        .find(|(_, l)| l.output == panel.output && l.namespace == namespace && l.configured)
    else {
        return vec![];
    };
    let anim = surface_anim::snapshot(layer.surface.wl_surface());
    if anim.opacity <= 0.001 {
        return vec![];
    }
    let transform = |[x, y, w, h]: [i32; 4]| {
        if x < 0
            || y < 0
            || w <= 0
            || h <= 0
            || x.saturating_add(w) > layer.size.w
            || y.saturating_add(h) > layer.size.h
        {
            return None;
        }
        let local = Rectangle::new((x, y).into(), (w, h).into());
        anim.transform_rect(layer.position, layer.size, local)
            .map(|r| r.to_physical_precise_round(scale))
    };
    panel
        .previews
        .iter()
        .filter_map(|p| {
            let bounds = transform(p.shot)?;
            let dismiss = transform(p.dismiss)?;
            let window = app.windows.iter().find(|w| w.id == p.id)?;
            let texture = app.window_texture_cache.get(&p.id).cloned().or_else(|| {
                switcher::hidden_thumbnail(
                    renderer,
                    window.as_xdg()?,
                    theme,
                    app.control_glyphs.as_ref(),
                    (bounds.size.w, bounds.size.h),
                )
            })?;
            Some(DockShot {
                layer: index,
                texture,
                bounds,
                dismiss,
                opacity: anim.opacity,
                background: token(theme.sidebar, anim.opacity),
            })
        })
        .collect()
}

impl DockShot {
    fn draw(&self, frame: &mut GlesFrame<'_, '_>) -> Result<()> {
        let size = self.texture.size();
        let bounds = self.bounds;
        let ratio = overview::fit_scale(bounds.size.w, bounds.size.h, (size.w, size.h));
        let w = (size.w as f32 * ratio).round() as i32;
        let h = (size.h as f32 * ratio).round() as i32;
        let destination = Rectangle::new(
            bounds.loc + Point::from(((bounds.size.w - w) / 2, (bounds.size.h - h) / 2)),
            (w, h).into(),
        );
        // Cover the fallback label even for portrait windows. GLES damage
        // is destination-relative. Leave the shell's close control on top.
        let mut damage = Vec::with_capacity(4);
        let mut cut = self.dismiss;
        cut.loc -= bounds.loc;
        subtract_region(Rectangle::from_size(bounds.size), cut, &mut damage);
        frame.draw_solid(bounds, &damage, self.background)?;
        damage.clear();
        cut.loc = self.dismiss.loc - destination.loc;
        subtract_region(Rectangle::from_size(destination.size), cut, &mut damage);
        frame.render_texture_from_to(
            &self.texture,
            Rectangle::from_size(size).to_f64(),
            destination,
            &damage,
            &[],
            Transform::Normal,
            self.opacity,
            None,
            &[],
        )?;
        Ok(())
    }
}

fn draw_scene_layers(
    frame: &mut GlesFrame<'_, '_>,
    order: &[usize],
    elements: &[Vec<surface_anim::AnimatedLayerElement>],
    acrylic: &[AcrylicTarget],
    program: Option<&GlesTexProgram>,
    damage: &[Rectangle<i32, Physical>],
    shots: &[DockShot],
) -> Result<()> {
    for &index in order {
        if let Some(target) = acrylic.iter().find(|target| target.layer == index)
            && let Some(texture) = target.texture.as_ref()
        {
            draw_acrylic_backdrop(frame, program, texture, target)?;
        }
        draw_render_elements(frame, 1.0, &elements[index], damage)
            .map_err(|err| anyhow::anyhow!("drawing layer: {err}"))?;
        if !elements[index].is_empty() {
            for shot in shots.iter().filter(|s| s.layer == index) {
                shot.draw(frame)?;
            }
        }
    }
    Ok(())
}

fn blur_pass(
    renderer: &mut GlesRenderer,
    source: &GlesTexture,
    source_rect: Rectangle<f64, BufferCoord>,
    target: &mut GlesTexture,
    program: Option<&GlesTexProgram>,
    step: (f32, f32),
    decay: f32,
) -> Result<()> {
    let source_size = source.size();
    let target_size = target.size();
    let destination: Rectangle<i32, Physical> =
        Rectangle::from_size(Size::from((target_size.w.max(1), target_size.h.max(1))));
    let mut bound = renderer
        .bind(target)
        .map_err(|err| anyhow::anyhow!("binding blur target: {err:?}"))?;
    let mut frame = renderer
        .render(&mut bound, destination.size, Transform::Normal)
        .map_err(|err| anyhow::anyhow!("starting blur pass: {err:?}"))?;
    frame
        .clear(Color32F::new(0.0, 0.0, 0.0, 1.0), &[destination])
        .map_err(|err| anyhow::anyhow!("clearing blur target: {err:?}"))?;
    let uniforms = [
        Uniform::new(
            "texel",
            (step.0 / source_size.w as f32, step.1 / source_size.h as f32),
        ),
        Uniform::new("decay", decay),
    ];
    frame
        .render_texture_from_to(
            source,
            source_rect,
            destination,
            &[destination],
            &[],
            Transform::Normal,
            1.0,
            program,
            if program.is_some() { &uniforms } else { &[] },
        )
        .map_err(|err| anyhow::anyhow!("running blur pass: {err:?}"))?;
    let _ = frame
        .finish()
        .map_err(|err| anyhow::anyhow!("finishing blur pass: {err:?}"))?;
    Ok(())
}

/// Generate the Aurora wallpaper: a soft vertical gradient with two subtle
/// accent glows and a light dither to avoid banding.
/// Test-only high-frequency wallpaper. A window frame is opaque, so the
/// 32 px checker must remain perfectly sharp outside the window and must not
/// change any titlebar pixel; the test also proves no Mica is sampled under
/// the frame.
pub(super) fn checkerboard_pixels(width: i32, height: i32, dark: bool) -> Vec<u8> {
    let width = width.max(1);
    let height = height.max(1);
    let (a, b) = if dark {
        ([24u8, 27, 34], [196, 202, 214])
    } else {
        ([34u8, 37, 44], [222, 226, 234])
    };
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let color = if ((x / 32) + (y / 32)) % 2 == 0 { a } else { b };
            pixels.extend_from_slice(&[color[0], color[1], color[2], 255]);
        }
    }
    pixels
}

pub(super) fn wallpaper_pixels(width: i32, height: i32, dark: bool, accent: [u8; 3]) -> Vec<u8> {
    let width = width.max(1);
    let height = height.max(1);
    let accent = [
        accent[0] as f32 / 255.0,
        accent[1] as f32 / 255.0,
        accent[2] as f32 / 255.0,
    ];
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let ty = y as f32 / (height - 1).max(1) as f32;
        for x in 0..width {
            let tx = x as f32 / (width - 1).max(1) as f32;
            let mut color = if dark {
                [
                    0.045 + (0.080 - 0.045) * ty,
                    0.052 + (0.095 - 0.052) * ty,
                    0.075 + (0.140 - 0.075) * ty,
                ]
            } else {
                [
                    0.960 + (0.900 - 0.960) * ty,
                    0.966 + (0.914 - 0.966) * ty,
                    0.980 + (0.944 - 0.980) * ty,
                ]
            };

            // Accent glow in the upper right.
            let dx = tx - 0.74;
            let dy = (ty - 0.16) * 1.35;
            let glow = (1.0 - (dx * dx + dy * dy).sqrt() / 0.72)
                .clamp(0.0, 1.0)
                .powi(2);
            let strength = if dark { 0.22 } else { 0.10 };
            if dark {
                for (channel, accent) in color.iter_mut().zip(accent) {
                    *channel += accent * glow * strength;
                }
            } else {
                for (channel, accent) in color.iter_mut().zip(accent) {
                    *channel += (accent - *channel) * glow * strength;
                }
            }

            // Violet glow near the lower left.
            let dx = tx - 0.12;
            let dy = (ty - 0.94) * 1.2;
            let glow = (1.0 - (dx * dx + dy * dy).sqrt() / 0.58)
                .clamp(0.0, 1.0)
                .powi(2);
            let strength = if dark { 0.12 } else { 0.05 };
            for (channel, tint) in color.iter_mut().zip([0.42, 0.24, 0.78]) {
                *channel += (tint - *channel) * glow * strength;
            }

            // Gentle vignette.
            let dx = (tx - 0.5) * 1.15;
            let dy = ty - 0.5;
            let vignette = ((dx * dx + dy * dy).sqrt() / 0.82).clamp(0.0, 1.0);
            let dim = if dark { 0.16 } else { 0.05 };
            for channel in &mut color {
                *channel *= 1.0 - vignette * dim;
            }

            let hash = (x as u32)
                .wrapping_mul(374_761_393)
                .wrapping_add((y as u32).wrapping_mul(668_265_263))
                .wrapping_mul(1_274_126_177);
            let noise = ((hash >> 24) as f32 / 255.0 - 0.5) * 0.010;
            let byte = |value: f32| ((value + noise).clamp(0.0, 1.0) * 255.0).round() as u8;
            pixels.extend_from_slice(&[byte(color[0]), byte(color[1]), byte(color[2]), 255]);
        }
    }
    pixels
}

#[allow(clippy::too_many_arguments)]
fn draw_window_shadow(
    frame: &mut GlesFrame<'_, '_>,
    window: &XdgWindow,
    alpha: f32,
    dark: bool,
    program: Option<&GlesTexProgram>,
    texture: Option<&GlesTexture>,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> anyhow::Result<()> {
    draw_shadow_rect(
        frame,
        Rectangle::new(window.visual_position(), window.visual_frame_size()),
        alpha,
        dark,
        program,
        texture,
        window.radius(),
        scale,
        damage,
    )
}

/// Soft shadow behind an arbitrary window-frame rectangle.
#[allow(clippy::too_many_arguments)]
fn draw_shadow_rect(
    frame: &mut GlesFrame<'_, '_>,
    frame_rect: Rectangle<i32, Logical>,
    alpha: f32,
    dark: bool,
    program: Option<&GlesTexProgram>,
    texture: Option<&GlesTexture>,
    radius: f32,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> anyhow::Result<()> {
    if let (Some(program), Some(texture)) = (program, texture) {
        let rect: Rectangle<i32, Physical> =
            expand_rect(frame_rect, SHADOW_MARGIN).to_physical_precise_round(scale);
        let source = Rectangle::from_size(texture.size()).to_f64();
        let local_damage = [Rectangle::from_size(rect.size)];
        let uniforms =
            effects::Shadow::window(dark).uniforms(rect.size, radius, scale, SHADOW_MARGIN);
        frame
            .render_texture_from_to(
                texture,
                source,
                rect,
                &local_damage,
                &[],
                Transform::Normal,
                alpha,
                Some(program),
                &uniforms,
            )
            .map_err(|err| anyhow::anyhow!("drawing soft shadow: {err:?}"))?;
    } else {
        let shadow = (if dark { 0.26 } else { 0.13 }) * alpha;
        let rect = expand_rect(frame_rect, 6).to_physical_precise_round(scale);
        frame
            .draw_solid(rect, damage, premul(0.0, 0.0, 0.0, shadow))
            .map_err(|err| anyhow::anyhow!("drawing flat shadow: {err:?}"))?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_window_frame<F: Frame<TextureId = GlesTexture>>(
    frame: &mut F,
    window: &XdgWindow,
    alpha: f32,
    theme: Theme,
    glyphs: Option<&ControlGlyphs>,
    origin: Point<i32, Logical>,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), F::Error> {
    draw_frame_rect(
        frame,
        Rectangle::new(origin, window.visual_frame_size()),
        window.decorated(),
        window.chrome(),
        true,
        window.control_fades.map(HoverFade::value),
        alpha,
        theme,
        glyphs,
        scale,
        damage,
    )
}

/// The design's focused-window ring:
/// `.window.focused{box-shadow:…,0 0 0 1px var(--accent-line)}`.
///
/// The ring sits *outside* the window's 1 px `--glass-border`, so it is drawn
/// in the scene rather than into the window texture (a texture is exactly the
/// frame rectangle and would clip it). Four 1 px strips keep it out of the
/// content; at a screen edge the renderer clips the strip, which is what the
/// delivery does (a maximised window keeps its left ring and loses the right
/// one at x=1440).
#[allow(clippy::too_many_arguments)]
fn draw_focus_ring<F: Frame<TextureId = GlesTexture>>(
    frame: &mut F,
    frame_rect: Rectangle<i32, Logical>,
    focused: bool,
    alpha: f32,
    theme: Theme,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), F::Error> {
    if !focused {
        return Ok(());
    }
    let (strips, color) = focus_strips(frame_rect, alpha, theme);
    for strip in strips {
        frame.draw_solid(strip.to_physical_precise_round(scale), damage, color)?;
    }
    Ok(())
}

/// A theme token as a premultiplied solid colour.
pub(super) fn token(color: [u8; 4], alpha: f32) -> Color32F {
    let alpha = (alpha * f32::from(color[3]) / 255.0).clamp(0.0, 1.0);
    let channel = |value: u8| f32::from(value) / 255.0 * alpha;
    Color32F::new(
        channel(color[0]),
        channel(color[1]),
        channel(color[2]),
        alpha,
    )
}

/// Draw an Aurora frame around a client area: an opaque titlebar, the
/// 1 px `--glass-border` and (for Wayland windows) the four window controls.
///
/// The frame is `border(1) | titlebar(34, content 33 + hairline 1) |
/// content | border(1)`; `content_size` is not needed once `FRAME_TOP` and
/// the frame rectangle are known. X11 windows pass `buttons = false`; the X11
/// WM owns their close/maximize requests.
///
/// The frame is always opaque. `--win`/`--titlebar` are solid CSS tokens and
/// the design's windows do not sample Mica; the earlier 0.72 `frame_opacity`
/// composited every frame pixel over the blurred wallpaper and made the
/// titlebar (16,25,29) render as (18,29,34), the hairline 5–9 levels too dark
/// and the glyphs 44 % covered instead of 65 %. Mica stays a shell-panel
/// effect (`test-acrylic.sh`), not a window effect.
#[allow(clippy::too_many_arguments)]
fn draw_frame_rect<F: Frame<TextureId = GlesTexture>>(
    frame: &mut F,
    frame_rect: Rectangle<i32, Logical>,
    decorated: bool,
    chrome: f32,
    buttons: bool,
    hovered: [f32; 4],
    alpha: f32,
    theme: Theme,
    glyphs: Option<&ControlGlyphs>,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), F::Error> {
    let position = frame_rect.loc;
    let frame_size = frame_rect.size;
    // CSD clients and fullscreen toplevels draw no Aurora frame.
    if !decorated {
        return Ok(());
    }
    // During a fullscreen transition the frame is mid-fade: the titlebar
    // shrinks towards zero while its alpha drops, which is what makes the
    // window read as growing into the screen rather than swapping frames.
    let chrome = chrome.clamp(0.0, 1.0);
    if chrome <= 0.001 {
        return Ok(());
    }
    let draw_alpha = alpha;
    let border = (BORDER as f32 * chrome).round() as i32;
    let inset_top = (FRAME_TOP as f32 * chrome).round() as i32;
    // 34 px at full chrome, of which the bottom row is the hairline.
    let titlebar = (inset_top - border).max(0);
    let title_content = titlebar.saturating_sub(1);

    // The window body under the client. The client paints the content
    // rectangle; the remaining 1 px edge is the border below.
    frame.draw_solid(
        frame_rect.to_physical_precise_round(scale),
        damage,
        token(theme.surface, draw_alpha),
    )?;
    let inner_width = (frame_size.w - 2 * border).max(0);
    if titlebar > 0 {
        // `.titlebar` is 34 px border-box and its background extends behind
        // the 1 px `border-bottom`, so the hairline row is white 8 % over
        // --titlebar (35,43,47), not over --win (31,37,40). The controls still
        // stretch to the 33 px content row; only the background is 34 px.
        frame.draw_solid(
            Rectangle::new(
                Point::from((position.x + border, position.y + border)),
                Size::from((inner_width, titlebar)),
            )
            .to_physical_precise_round(scale),
            damage,
            token(theme.titlebar, draw_alpha),
        )?;
    }
    if titlebar > 0 {
        // `.titlebar{border-bottom:1px solid var(--hairline)}` is inside the
        // 34 px height; it is part of the titlebar, not the client content.
        frame.draw_solid(
            Rectangle::new(
                Point::from((position.x + border, position.y + border + title_content)),
                Size::from((inner_width, 1)),
            )
            .to_physical_precise_round(scale),
            damage,
            token(theme.hairline, draw_alpha),
        )?;
    }

    // Hover background and glyphs. The cluster is fixed to the right edge;
    // only its vertical offset and glyph size follow the chrome spring so the
    // controls shrink with the titlebar instead of hanging in the content.
    if buttons && chrome > 0.05 {
        let layout = titlebar::layout(position.x, position.y, frame_size.w);
        let glyph_size = (titlebar::GLYPH as f32 * chrome).round().max(1.0) as i32;
        // The delivered 16 px rasters' ink sits one row above the measured
        // design glyph; shift the blit, not the CSS box (see GLYPH_INK_SHIFT).
        let ink_shift = (titlebar::GLYPH_INK_SHIFT as f32 * chrome).round() as i32;
        let glyph_top =
            position.y + (titlebar::GLYPH_TOP as f32 * chrome).round() as i32 + ink_shift;
        for control in titlebar::Control::ALL {
            let rects = layout.controls[control.index()];
            let amount = hovered[control.index()];
            if amount > 0. && !control.is_close() && title_content > 1 {
                // `.win-controls button:hover{background:var(--card)}` is
                // composited over the *titlebar* the cell sits on, not over
                // `--win`; `card()` would be one step too dark (D2).
                frame.draw_solid(
                    Rectangle::new(
                        Point::from((rects.cell.x as i32, position.y + border)),
                        Size::from((titlebar::CONTROL, title_content)),
                    )
                    .to_physical_precise_round(scale),
                    damage,
                    token(theme.titlebar_hover(), draw_alpha * chrome * amount),
                )?;
            }
            let Some(glyphs) = glyphs else {
                continue;
            };
            let hot = if control.is_close() {
                &glyphs.close_hot
            } else {
                &glyphs.hot[control.index()]
            };
            let quiet = &glyphs.quiet[control.index()];
            let glyph_rect = Rectangle::<i32, Logical>::new(
                Point::from((rects.glyph.x as i32, glyph_top)),
                Size::from((glyph_size, glyph_size)),
            )
            .to_physical_precise_round(scale);
            for (texture, weight) in [(quiet, 1. - amount), (hot, amount)] {
                if weight <= 0. {
                    continue;
                }
                let source = Rectangle::from_size(texture.size()).to_f64();
                let local_damage = [Rectangle::from_size(glyph_rect.size)];
                frame.render_texture_from_to(
                    texture,
                    source,
                    glyph_rect,
                    &local_damage,
                    &[],
                    Transform::Normal,
                    draw_alpha * chrome * weight,
                )?;
            }
        }
    }

    // `border:1px solid var(--glass-border)` on all four sides. It is neutral
    // in both focus states; focus only adds the outer ring.
    if border > 0 {
        let border_color = token(theme.glass_border, draw_alpha);
        let right = position.x + frame_size.w;
        let bottom = position.y + frame_size.h;
        for rect in [
            Rectangle::new(position, Size::from((frame_size.w, border))),
            Rectangle::new(
                Point::from((position.x, bottom - border)),
                Size::from((frame_size.w, border)),
            ),
            Rectangle::new(
                Point::from((position.x, position.y + border)),
                Size::from((border, (frame_size.h - 2 * border).max(0))),
            ),
            Rectangle::new(
                Point::from((right - border, position.y + border)),
                Size::from((border, (frame_size.h - 2 * border).max(0))),
            ),
        ] {
            frame.draw_solid(rect.to_physical_precise_round(scale), damage, border_color)?;
        }
    }

    Ok(())
}

fn draw_snap_preview<F: Frame>(
    frame: &mut F,
    rect: Rectangle<i32, Logical>,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), F::Error> {
    for (part, color) in snap_parts(rect, scale) {
        frame.draw_solid(part, damage, color)?;
    }
    Ok(())
}

pub(super) fn snap_parts(
    rect: Rectangle<i32, Logical>,
    scale: f64,
) -> [(Rectangle<i32, Physical>, Color32F); 5] {
    let rect = rect.to_physical_precise_round(scale);
    let fill = premul(0.25, 0.45, 1.0, 0.16);

    let border = premul(0.35, 0.55, 1.0, 0.55);
    let thickness = (2.0 * scale).round().max(1.0) as i32;
    let strips = [
        Rectangle::new(rect.loc, Size::from((rect.size.w, thickness))),
        Rectangle::new(
            Point::from((rect.loc.x, rect.loc.y + rect.size.h - thickness)),
            Size::from((rect.size.w, thickness)),
        ),
        Rectangle::new(rect.loc, Size::from((thickness, rect.size.h))),
        Rectangle::new(
            Point::from((rect.loc.x + rect.size.w - thickness, rect.loc.y)),
            Size::from((thickness, rect.size.h)),
        ),
    ];
    [
        (rect, fill),
        (strips[0], border),
        (strips[1], border),
        (strips[2], border),
        (strips[3], border),
    ]
}

fn capture_offscreen(
    renderer: &mut GlesRenderer,
    target: &GlesTexture,
    buffer_size: Size<i32, BufferCoord>,
    path: &Path,
) -> Result<()> {
    let region = Rectangle::from_size(buffer_size);
    let mapping = renderer
        .copy_texture(target, region, DrmFourcc::Argb8888)
        .map_err(|err| anyhow::anyhow!("copying offscreen texture: {err}"))?;
    let (width, height, rgba) = mapping_to_rgba(renderer, mapping, false)?;
    write_png(path, width, height, &rgba)?;
    Ok(())
}

/// Fulfil queued screencopy requests from the frame that was just rendered.
///
/// The capture closure reads the target back into CPU memory; the pixels are
/// then copied into the client's `wl_shm` buffer. `flip_y` is true for the
/// winit framebuffer (bottom-up readback) and false for the offscreen texture.
fn flush_screencopies<F>(
    state: &mut App,
    renderer: &mut GlesRenderer,
    flip_y: bool,
    mut capture: F,
) -> Result<()>
where
    F: FnMut(&mut GlesRenderer, Rectangle<i32, BufferCoord>) -> Result<GlesMapping>,
{
    if state.pending_screencopies.is_empty() {
        return Ok(());
    }
    let now = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let pending = std::mem::take(&mut state.pending_screencopies);
    for request in pending {
        let result = (|| -> Result<()> {
            let mapping = capture(renderer, request.region)?;
            copy_mapping_to_shm(renderer, &mapping, &request.buffer, flip_y)?;
            request.frame.flags(ScreencopyFlags::empty());
            request.frame.ready(
                (now.as_secs() >> 32) as u32,
                now.as_secs() as u32,
                now.subsec_nanos(),
            );
            Ok(())
        })();
        if let Err(err) = result {
            warn!(%err, "screencopy failed");
            request.frame.failed();
        }
    }
    Ok(())
}

/// Copy a readback mapping into a client shm buffer, converting between the
/// BGRA byte order produced by `copy_texture`/`copy_framebuffer` and the
/// format the client chose.
fn copy_mapping_to_shm(
    renderer: &mut GlesRenderer,
    mapping: &GlesMapping,
    buffer: &wl_buffer::WlBuffer,
    flip_y: bool,
) -> Result<()> {
    let format = TextureMapping::format(mapping);
    if !matches!(
        format,
        DrmFourcc::Argb8888 | DrmFourcc::Xrgb8888 | DrmFourcc::Bgra8888 | DrmFourcc::Bgrx8888
    ) {
        anyhow::bail!("unsupported readback format {format:?}");
    }
    let width = mapping.width() as usize;
    let height = mapping.height() as usize;
    if width == 0 || height == 0 {
        anyhow::bail!("empty screencopy region");
    }
    let source = renderer
        .map_texture(mapping)
        .map_err(|err| anyhow::anyhow!("mapping screencopy pixels: {err}"))?;
    let row_bytes = width * 4;
    if source.len() < row_bytes * height {
        anyhow::bail!("short screencopy readback");
    }

    with_buffer_contents_mut(buffer, |pointer, length, data| -> Result<()> {
        if data.width < width as i32 || data.height < height as i32 {
            anyhow::bail!(
                "client buffer too small ({}x{} for {width}x{height})",
                data.width,
                data.height
            );
        }
        let destination = unsafe {
            std::slice::from_raw_parts_mut(
                pointer.add(data.offset.max(0) as usize),
                (length as i64 - data.offset.max(0) as i64).max(0) as usize,
            )
        };
        let stride = data.stride as usize;
        if stride < row_bytes || (height - 1) * stride + row_bytes > destination.len() {
            anyhow::bail!("client buffer stride/offset out of bounds");
        }
        let swap_red_blue = matches!(
            data.format,
            wl_shm::Format::Abgr8888
                | wl_shm::Format::Xbgr8888
                | wl_shm::Format::Rgba8888
                | wl_shm::Format::Rgbx8888
        );
        for y in 0..height {
            let source_y = if flip_y { height - 1 - y } else { y };
            let source_row = &source[source_y * row_bytes..][..row_bytes];
            let destination_row = &mut destination[y * stride..][..row_bytes];
            if swap_red_blue {
                for (pixel, source) in destination_row
                    .chunks_mut(4)
                    .zip(source_row.as_chunks::<4>().0)
                {
                    pixel[0] = source[2];
                    pixel[1] = source[1];
                    pixel[2] = source[0];
                    pixel[3] = 0xFF;
                }
            } else {
                destination_row.copy_from_slice(source_row);
                for pixel in destination_row.chunks_mut(4) {
                    pixel[3] = 0xFF;
                }
            }
        }
        Ok(())
    })
    .map_err(|err| anyhow::anyhow!("accessing client shm buffer: {err}"))?
}

fn mapping_to_rgba(
    renderer: &mut GlesRenderer,
    mapping: GlesMapping,
    flip_y: bool,
) -> Result<(u32, u32, Vec<u8>)> {
    let format = TextureMapping::format(&mapping);
    let width = mapping.width() as usize;
    let height = mapping.height() as usize;
    let data = renderer
        .map_texture(&mapping)
        .map_err(|err| anyhow::anyhow!("mapping framebuffer: {err}"))?;

    let mut rgba = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let source_y = if flip_y { height - 1 - y } else { y };
        for x in 0..width {
            let index = (source_y * width + x) * 4;
            let (r, g, b) = match format {
                DrmFourcc::Argb8888 | DrmFourcc::Xrgb8888 => {
                    (data[index + 2], data[index + 1], data[index])
                }
                DrmFourcc::Abgr8888 | DrmFourcc::Xbgr8888 => {
                    (data[index], data[index + 1], data[index + 2])
                }
                DrmFourcc::Rgba8888 | DrmFourcc::Rgbx8888 => {
                    (data[index], data[index + 1], data[index + 2])
                }
                DrmFourcc::Bgra8888 | DrmFourcc::Bgrx8888 => {
                    (data[index + 2], data[index + 1], data[index])
                }
                _ => (data[index], data[index + 1], data[index + 2]),
            };
            rgba.extend_from_slice(&[r, g, b, 0xFF]);
        }
    }

    Ok((width as u32, height as u32, rgba))
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    image::save_buffer(path, rgba, width, height, image::ColorType::Rgba8)
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

pub(super) fn focus_strips(
    frame_rect: Rectangle<i32, Logical>,
    alpha: f32,
    theme: Theme,
) -> ([Rectangle<i32, Logical>; 4], Color32F) {
    // `--accent-line` is 42 % accent in dark and 35 % in light.
    let color = if theme.high_contrast {
        token(theme.focus, alpha)
    } else {
        let strength = if theme.dark { 0.42 } else { 0.35 };
        token(theme.accent, alpha * strength)
    };
    let (x, y) = (frame_rect.loc.x, frame_rect.loc.y);
    let (w, h) = (frame_rect.size.w, frame_rect.size.h);
    let strips = [
        Rectangle::new(
            Point::from((x - BORDER, y - BORDER)),
            Size::from((w + 2 * BORDER, BORDER)),
        ),
        Rectangle::new(
            Point::from((x - BORDER, y + h)),
            Size::from((w + 2 * BORDER, BORDER)),
        ),
        Rectangle::new(Point::from((x - BORDER, y)), Size::from((BORDER, h))),
        Rectangle::new(Point::from((x + w, y)), Size::from((BORDER, h))),
    ];
    (strips, color)
}

pub(super) fn acrylic_uniforms(target: &AcrylicTarget) -> [Uniform<'static>; 5] {
    let destination = target.destination;
    let radius = target.radius;
    let tint = target.tint;
    [
        Uniform::new(
            "size",
            (destination.size.w as f32, destination.size.h as f32),
        ),
        Uniform::new("radius", radius),
        Uniform::new("tint", (tint.r(), tint.g(), tint.b(), tint.a())),
        Uniform::new("noise_amount", 0.),
        Uniform::new("saturation", target.filter.saturation),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_damage_is_relative_to_the_element_and_includes_the_filter_guard() {
        let panel = Rectangle::new((100, 200).into(), (300, 44).into());
        let sample = sample_extent(panel, effects::Filter::for_layer("aurora-ribbon", 1.));
        let window = Rectangle::new((-50, 150).into(), (900, 500).into());
        let changed =
            |x, y| intersects_sample(window, sample, Rectangle::new((x, y).into(), (1, 1).into()));
        assert!(changed(150, 50));
        assert!(changed(148, 48));
        assert!(changed(451, 95));
        assert!(changed(73, 50));
        assert!(!changed(72, 50));
        assert!(changed(150, 170));
        assert!(!changed(150, 171));
        assert!(!changed(700, 200));
    }

    #[test]
    fn disjoint_regions_preserve_exact_union_without_aabb_bloat() {
        let preview = Rectangle::new((0, 64).into(), (1440, 1736).into());
        let window = Rectangle::new((800, 400).into(), (1400, 900).into());
        let parts = disjoint_regions([preview, window]);
        // Pairwise disjoint.
        for (i, a) in parts.iter().enumerate() {
            for b in &parts[i + 1..] {
                assert!(!a.overlaps(*b), "overlap between {a:?} and {b:?}");
            }
        }
        // Exact area equals |A| + |B| - |A ∩ B|, strictly smaller than AABB merge.
        let area = |r: Region| i64::from(r.size.w) * i64::from(r.size.h);
        let total: i64 = parts.iter().copied().map(area).sum();
        let expected = area(preview) + area(window) - area(preview.intersection(window).unwrap());
        let aabb = area(preview.merge(window));
        assert_eq!(total, expected);
        assert!(total < aabb);
    }
}
