//! Output-local elements eligible for KMS promotion. The DRM compositor
//! makes the final decision, including format, opacity and driver checks.
use super::*;
use smithay::backend::renderer::element::{
    Id, render_elements,
    solid::SolidColorRenderElement,
    texture::{TextureBuffer, TextureRenderElement},
};

render_elements! {
    pub(super) OutputElement<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Anim=surface_anim::AnimatedLayerElement,
    Texture=TextureRenderElement<GlesTexture>,
    Effect=Effect,
    Ring=SolidColorRenderElement,
}

#[derive(Default)]
pub(super) struct Planes {
    pub(super) scene: Desktop,
    osd: Option<(u32, TextureBuffer<GlesTexture>)>,
    cursor: Option<(usize, TextureBuffer<GlesTexture>)>,
    pub(super) backdrop: Option<TextureBuffer<GlesTexture>>,
    pub(super) cursor_on_output: bool,
}

impl Planes {
    pub(super) fn osd(
        &mut self,
        app: &mut App,
        renderer: &mut GlesRenderer,
        index: usize,
    ) -> Option<OutputElement> {
        if app.display_blanked || index != app.layout.primary || app.locked {
            return None;
        }
        let scale = app.layout.outputs[index].scale;
        app.prepare_perf_osd(renderer, scale);
        let (tex, position) = app.osd_plane()?;
        if self.osd.as_ref().is_none_or(|(id, _)| *id != tex.tex_id()) {
            self.osd = Some((
                tex.tex_id(),
                TextureBuffer::from_texture(renderer, tex.clone(), 1, Transform::Normal, None),
            ));
        }
        let size = tex
            .size()
            .to_logical(1, Transform::Normal)
            .to_f64()
            .downscale(scale)
            .to_i32_round();
        Some(
            TextureRenderElement::from_texture_buffer(
                position.to_f64().to_physical(scale),
                &self.osd.as_ref()?.1,
                None,
                Some(Rectangle::from_size(tex.size().to_logical(1, Transform::Normal)).to_f64()),
                Some(size),
                Kind::Unspecified,
            )
            .into(),
        )
    }

    pub(super) fn cursor(
        &mut self,
        app: &mut App,
        renderer: &mut GlesRenderer,
        index: usize,
    ) -> Option<OutputElement> {
        if !app.pointer_visible || app.display_blanked || app.client_cursor_hidden() {
            self.cursor_on_output = false;
            return None;
        }
        if let Some((surface, hotspot)) = app.client_cursor_surface() {
            let output = &app.layout.outputs[index];
            let point = app.pointer_location.to_i32_round() - hotspot - output.position;
            let pos = point.to_f64().to_physical_precise_round(output.scale);
            let mut elems = render_elements_from_surface_tree::<_, OutputElement>(
                renderer,
                &surface,
                pos,
                output.scale,
                1.0,
                Kind::Cursor,
            );
            if let Some(elem) = elems.pop() {
                let overlaps = elem
                    .geometry(output.scale.into())
                    .overlaps(Rectangle::from_size(output.mode_size));
                self.cursor_on_output = overlaps;
                return overlaps.then_some(elem);
            }
        }
        let shape = app.current_cursor_shape();
        let scale = app.layout.outputs[index].scale;
        let slot = shape.slot(scale);
        if !app.locked && app.timing.cursor.is_none() && shape == CursorShape::Arrow {
            self.cursor_on_output = false;
            return None;
        }
        if self
            .cursor
            .as_ref()
            .is_none_or(|(cached, _)| *cached != slot)
        {
            app.ensure_cursor(renderer, shape, scale);
            let texture = app.cursor_textures[slot].clone()?;
            self.cursor = Some((
                slot,
                TextureBuffer::from_texture(renderer, texture, 1, Transform::Normal, None),
            ));
        }
        let output = &app.layout.outputs[index];
        let point = app.pointer_location.to_i32_round() - cursor_hotspot(shape) - output.position;
        let pos = point.to_f64().to_physical(output.scale);
        let cursor = TextureRenderElement::from_texture_buffer(
            pos,
            &self.cursor.as_ref()?.1,
            None,
            None,
            Some((CURSOR_SIZE, CURSOR_SIZE).into()),
            Kind::Cursor,
        );
        let overlaps = cursor
            .geometry(output.scale.into())
            .overlaps(Rectangle::from_size(output.mode_size));
        self.cursor_on_output = overlaps;
        overlaps.then(|| cursor.into())
    }

    /// True if a pointer-only input event affects this connector: either the
    /// pointer currently overlaps it or it held the cursor on the previous frame
    /// (so its hardware/software cursor needs to clear when leaving).
    pub(super) fn pointer_affects_output(&self, app: &App, index: usize) -> bool {
        self.cursor_on_output
            || app
                .layout
                .outputs
                .get(index)
                .is_some_and(|out| out.rect().contains(app.pointer_location.to_i32_round()))
    }

    /// Build native per-output elements for DRM direct presentation:
    /// 1. Lock isolation (`ext-session-lock-v1` only — zero desktop windows, layers, or OSD).
    /// 2. Fullscreen direct scanout (`scanout_elements`).
    /// 3. Per-output composited scene (`Desktop::elements`).
    pub(super) fn native_elements(
        &mut self,
        app: &mut App,
        renderer: &mut GlesRenderer,
        output: usize,
        scene_size: Size<i32, Physical>,
    ) -> Option<Vec<OutputElement>> {
        if app.display_blanked {
            return Some(Vec::new());
        }
        if let Some(lock) = app.lock_elements(renderer, output) {
            return Some(lock);
        }
        app.scanout_elements(renderer, output).or_else(|| {
            self.scene.elements(
                app,
                renderer,
                output,
                scene_size,
                app.layout.outputs[output].scale,
                true,
            )
        })
    }
}

impl App {
    /// Per-output session-lock elements with strict lock isolation: renders ONLY
    /// the output's own `ext-session-lock-v1` surface (or an empty black frame
    /// while awaiting mapping). Desktop windows, Shell layers, and OSD are never
    /// included.
    pub(super) fn lock_elements(
        &self,
        renderer: &mut GlesRenderer,
        index: usize,
    ) -> Option<Vec<OutputElement>> {
        if !self.locked || self.display_blanked {
            return None;
        }
        let output = self.layout.outputs.get(index)?;
        let Some(entry) = self
            .lock_surfaces
            .iter()
            .find(|entry| entry.surface.alive() && entry.output == output.output)
        else {
            return Some(Vec::new());
        };
        let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
            render_elements_from_surface_tree(
                renderer,
                entry.surface.wl_surface(),
                (0, 0),
                output.scale,
                1.0,
                Kind::Unspecified,
            );
        Some(surfaces.into_iter().map(OutputElement::from).collect())
    }
    pub(super) fn capture_active(&self, args: &Args) -> bool {
        args.screenshot.is_some()
            || self.pending_screenshot.is_some()
            || !self.pending_screencopies.is_empty()
    }

    // A full opaque buffer can replace the entire stack below it. Never
    // promote across lock/blank, a pending capture or an outstanding effect.
    pub(super) fn scanout_elements(
        &self,
        renderer: &mut GlesRenderer,
        index: usize,
    ) -> Option<Vec<OutputElement>> {
        let output = &self.layout.outputs[index];
        if self.locked
            || self.display_blanked
            || self.pending_lock_confirmation.is_some()
            || self.overview
            || self.switcher.is_some()
            || self.dock_previews.is_some()
            || self.snap_preview.is_visible()
            || !self.closing_windows.is_empty()
            || self.dnd_icon.is_some()
            || !self.ime_popups.is_empty()
            || self.workspace_motion(index).is_some()
            || self.grab.is_some()
            || self
                .windows
                .iter()
                .filter_map(ManagedWindow::as_x11)
                .any(|w| w.output == index && self.window_on_active_workspace(w))
            || self.x11_popups.iter().any(|p| self.x11_popup_visible(p))
            || (self.perf_osd.is_some() && self.layout.primary == index)
        {
            return None;
        }
        let top = self
            .windows
            .iter()
            .filter_map(ManagedWindow::as_xdg)
            .rev()
            .find(|w| w.render_visible && w.output == index)?;
        if top.decorated()
            || top.alpha() != 1.
            || top.radius() != 0.
            || top.visual_position() != output.position
            || top.visual_frame_size() != output.logical_size
            || top.surface_offset != Point::from((0, 0))
            || PopupManager::popups_for_surface(top.surface())
                .next()
                .is_some()
        {
            return None;
        }
        let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
            render_elements_from_surface_tree(
                renderer,
                top.surface(),
                (0, 0),
                output.scale,
                1.,
                Kind::Unspecified,
            );
        let root = surfaces.last()?;
        let bounds = Rectangle::from_size(output.mode_size);
        if root.geometry(output.scale.into()) != bounds
            || !root.opaque_regions(output.scale.into()).contains(&bounds)
        {
            return None;
        }
        let mut layers: Vec<_> = self
            .layers
            .iter()
            .filter(|l| l.output == index && !below_windows(l.layer))
            .collect();
        layers.sort_by_key(|l| layer_rank(l.layer));
        let mut elements: Vec<OutputElement> = Vec::new();
        for layer in layers.into_iter().rev() {
            if !surface_anim::snapshot(layer.surface.wl_surface()).is_identity() {
                return None;
            }
            if !self.settings.opaque_panels()
                && with_states(layer.surface.wl_surface(), |s| {
                    s.data_map.get::<AcrylicData>().is_some_and(|a| {
                        let state = a.get();
                        state.enabled && state.opacity > 0.
                    })
                })
            {
                return None;
            }
            let location =
                (layer.position - output.position).to_physical_precise_round(output.scale);
            elements.extend(render_elements_from_surface_tree::<_, OutputElement>(
                renderer,
                layer.surface.wl_surface(),
                location,
                output.scale,
                1.,
                Kind::Unspecified,
            ));
        }
        elements.extend(surfaces.into_iter().map(OutputElement::from));
        Some(elements)
    }
}

use smithay::backend::renderer::{
    gles::element::TextureShaderElement,
    utils::{CommitCounter, OpaqueRegions},
};

/// Smithay assigns a fresh id to each shader element. Keep a stable id for
/// identical source pixels and uniforms so the output tracker can reuse them.
type History = smithay::backend::renderer::utils::DamageSnapshot<i32, Physical>;
#[derive(Debug)]
pub(super) struct Effect {
    history: Option<History>,
    opaque: Vec<Rectangle<i32, Physical>>,
    id: Id,
    shader: TextureShaderElement,
}
impl Element for Effect {
    fn id(&self) -> &Id {
        &self.id
    }
    fn current_commit(&self) -> CommitCounter {
        self.history
            .as_ref()
            .map_or_else(|| self.shader.current_commit(), History::current_commit)
    }
    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> smithay::backend::renderer::utils::DamageSet<i32, Physical> {
        if let Some(history) = &self.history {
            history.damage_since(commit).unwrap_or_else(|| {
                smithay::backend::renderer::utils::DamageSet::from_slice(&[Rectangle::from_size(
                    self.geometry(scale).size,
                )])
            })
        } else {
            self.shader.damage_since(scale, commit)
        }
    }
    fn opaque_regions(&self, _scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        OpaqueRegions::from_slice(&self.opaque)
    }
    fn src(&self) -> Rectangle<f64, BufferCoord> {
        self.shader.src()
    }
    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.shader.geometry(scale)
    }
    fn alpha(&self) -> f32 {
        self.shader.alpha()
    }
}

/// Conservative opaque interior of a rounded-window shader element in local
/// physical coordinates. Excludes the 1 px straight-edge AA band and all four
/// corner squares (`ceil(radius) + 1`) so Smithay can cull occluded wallpaper,
/// shadow and snap-preview pixels without touching anti-aliased edges.
fn rounded_opaque_regions(size: Size<i32, Physical>, radius: f32) -> Vec<Rectangle<i32, Physical>> {
    if size.w <= 2 || size.h <= 2 {
        return Vec::new();
    }
    if radius <= 0.0 {
        return vec![Rectangle::new(
            Point::from((1, 1)),
            Size::from((size.w - 2, size.h - 2)),
        )];
    }
    let margin = (radius.ceil() as i32 + 1).max(1);
    let mut regions = Vec::with_capacity(2);
    if size.w > 2 * margin {
        regions.push(Rectangle::new(
            Point::from((margin, 1)),
            Size::from((size.w - 2 * margin, size.h - 2)),
        ));
    }
    if size.h > 2 * margin {
        regions.push(Rectangle::new(
            Point::from((1, margin)),
            Size::from((size.w - 2, size.h - 2 * margin)),
        ));
    }
    regions
}
impl RenderElement<GlesRenderer> for Effect {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, BufferCoord>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque: &[Rectangle<i32, Physical>],
    ) -> Result<(), smithay::backend::renderer::gles::GlesError> {
        self.shader.draw(frame, src, dst, damage, opaque)
    }
}

#[derive(PartialEq)]
enum Pixels {
    Body(u64, f32),
    Shadow(f32, f64, effects::Shadow),
    Glass(f32, Color32F, f32),
    Ring(Color32F),
}

struct Identity {
    id: Id,
    pixels: Pixels,
    // Keep the source alive to prevent GL reusing its name between frames.
    texture: GlesTexture,
}

#[derive(Default)]
pub(super) struct Desktop {
    ids: HashMap<(u64, u8), Identity>,
    preview_ids: Option<[Id; 5]>,
    preview_backdrops: HashMap<usize, render::LocalBackdrop>,
    backdrops: HashMap<usize, render::LocalBackdrop>,
    wallpaper: Option<(Option<WallpaperKey>, TextureBuffer<GlesTexture>)>,
}

struct WindowLayer<'a> {
    id: u64,
    rect: Rectangle<i32, Logical>,
    alpha: f32,
    radius: f32,
    focused: bool,
    native: Option<&'a XdgWindow>,
}

// Stationary windows are clipped to their workspace output. During a move
// the same backing follows the pointer across connectors, including shadows.
fn window_layers(app: &App, index: usize) -> impl Iterator<Item = WindowLayer<'_>> {
    let moving =
        |s: &WlSurface| matches!(&app.grab, Some(Grab::Move { surface, .. }) if surface == s);
    app.windows
        .iter()
        .rev()
        .filter_map(move |entry| match entry {
            ManagedWindow::X11(w) => {
                let alpha = w.alpha();
                if alpha <= 0.
                    || (!moving(&w.surface)
                        && (w.output != index || !app.window_on_active_workspace(w)))
                {
                    return None;
                }
                Some(WindowLayer {
                    id: w.id,
                    rect: w.visual_frame(),
                    alpha,
                    radius: w.radius(),
                    focused: crate::xwayland::x11_ssd(&w.x11)
                        && app.active.as_ref() == Some(&w.surface),
                    native: None,
                })
            }
            ManagedWindow::Xdg(w) => (w.render_visible
                && (w.output == index || moving(w.surface())))
            .then(|| WindowLayer {
                id: w.id,
                rect: Rectangle::new(w.visual_position(), w.visual_frame_size()),
                alpha: w.alpha(),
                radius: w.radius(),
                focused: w.decorated() && app.active.as_ref() == Some(w.surface()),
                native: Some(w),
            }),
        })
}

impl Desktop {
    /// Build the desktop first so a blurred overlay can sample it locally.
    /// Smithay consumes the final stack front to back.
    pub(super) fn elements(
        &mut self,
        app: &mut App,
        renderer: &mut GlesRenderer,
        index: usize,
        screen: Size<i32, Physical>,
        scale: f64,
        prepare_windows: bool,
    ) -> Option<Vec<OutputElement>> {
        if app.locked
            || app.display_blanked
            || app.pending_lock_confirmation.is_some()
            || app.overview
            || app.switcher.is_some()
            || app.dock_previews.is_some()
            || app.dnd_icon.is_some()
            || !app.ime_popups.is_empty()
            || app.workspace_motion(index).is_some()
        {
            return None;
        }
        let theme = Theme::from(&app.settings);
        app.ensure_wallpaper(renderer, screen, theme.dark).ok()?;
        app.ensure_shadow_texture(renderer);
        // Share backing textures at the densest scale. Each connector
        // independently projects them into its own physical coordinates.
        let backing = app.scene_scale;
        app.ensure_control_glyphs(renderer, backing, theme);
        render::ensure_rounded_program(app, renderer);
        render::ensure_shadow_program(app, renderer);
        render::ensure_acrylic_program(app, renderer);
        // Virtual connectors are collected in order during one dispatch.
        // Reuse the first connector's full-stack preparation. DRM presents
        // independently and must always validate its own frame.
        if prepare_windows {
            let trees =
                render::collect_window_elements_with(renderer, &mut app.windows, backing, false);
            app.live_perf
                .begin_stage(renderer, crate::live_perf::GpuStage::Windows);
            let windows_result = render::render_window_textures(
                renderer,
                &mut app.windows,
                app.active.as_ref(),
                theme,
                app.control_glyphs.as_ref(),
                &mut app.window_texture_cache,
                backing,
                &trees,
            );
            app.live_perf
                .end_stage(renderer, crate::live_perf::GpuStage::Windows);
            windows_result.ok()?;
        }
        let extent = app.layout.output_source(index, scale).size;
        let mut acrylic = render::acrylic_targets(app, extent, Some(index), scale);
        // Only the sampled path can blur already composited Shell layers.
        if acrylic.iter().any(|target| target.include_layers) {
            return None;
        }
        let output = &app.layout.outputs[index];
        let offset = output.position;
        let mut elements = Vec::new();
        let mut ids = HashMap::new();
        let mut identify = |key, pixels, texture: &GlesTexture| {
            let entry = self
                .ids
                .remove(&key)
                .filter(|entry| {
                    entry.pixels == pixels && entry.texture.tex_id() == texture.tex_id()
                })
                .unwrap_or_else(|| Identity {
                    id: Id::new(),
                    pixels,
                    texture: texture.clone(),
                });
            let id = entry.id.clone();
            ids.insert(key, entry);
            id
        };
        // Match the sampled scene's stacking order. Override-redirect menus
        // have global coordinates. XDG popups stay just above their parent.
        for popup in render::collect_x11_popup_elements(renderer, app, scale, offset)
            .into_iter()
            .rev()
        {
            elements.extend(popup.into_iter().map(OutputElement::from));
        }
        let x11_menus = elements.len();
        let mut xdg_menus = 0;
        for layer in window_layers(app, index) {
            if let Some(window) = layer.native {
                let popups = render::xdg_popups(renderer, window, scale, offset);
                xdg_menus += popups.len();
                elements.extend(popups.into_iter().map(OutputElement::from));
            }
            let mut rect = layer.rect;
            rect.loc -= offset;
            if rect.size.w <= 0 || rect.size.h <= 0 {
                continue;
            }
            let physical: Rectangle<i32, Physical> = rect.to_physical_precise_round(scale);
            let texture = app.window_texture_cache.get(&layer.id)?;
            let revision = app.window_texture_cache.revision(layer.id)?;
            let exact = physical.size
                == texture
                    .size()
                    .to_logical(1, Transform::Normal)
                    .to_physical(1);
            let id = identify(
                (layer.id, 1),
                Pixels::Body(
                    if exact { 0 } else { revision },
                    layer.radius * scale as f32,
                ),
                texture,
            );
            let size = physical.size;
            let mut body = effect(
                renderer,
                id,
                texture,
                rect,
                scale,
                layer.alpha,
                app.rounded_program.as_ref()?,
                vec![
                    Uniform::new("size", (size.w as f32, size.h as f32)),
                    Uniform::new("radius", layer.radius * scale as f32),
                ],
            );
            if let OutputElement::Effect(shader) = &mut body {
                if exact {
                    shader.history = app.window_texture_cache.damage(layer.id);
                }
                if layer.alpha >= 1.0 && app.window_texture_cache.is_opaque(layer.id) {
                    shader.opaque = rounded_opaque_regions(size, layer.radius * scale as f32);
                }
            }
            elements.push(body);
            if layer.focused {
                let (strips, color) = render::focus_strips(rect, layer.alpha, theme);
                for (i, strip) in strips.into_iter().enumerate() {
                    let id = identify((layer.id, 3 + i as u8), Pixels::Ring(color), texture);
                    elements.push(
                        SolidColorRenderElement::new(
                            id,
                            strip.to_physical_precise_round(scale),
                            CommitCounter::default(),
                            color,
                            Kind::Unspecified,
                        )
                        .into(),
                    );
                }
            }
            let shadow = render::expand_rect(rect, SHADOW_MARGIN);
            let extent: Size<i32, Physical> = shadow.to_physical_precise_round(scale).size;
            let style = effects::Shadow::window(theme.dark);
            let texture = app.shadow_texture.as_ref()?;
            let id = identify(
                (layer.id, 2),
                Pixels::Shadow(layer.radius, scale, style),
                texture,
            );
            elements.push(effect(
                renderer,
                id,
                texture,
                shadow,
                scale,
                layer.alpha,
                app.shadow_program.as_ref()?,
                style.uniforms(extent, layer.radius, scale, SHADOW_MARGIN),
            ));
        }
        // Closing window offscreen fade-out snapshots (X11 and self-closing
        // Wayland clients) sit just behind live windows so they never cover
        // newly focused content while sharing the same rounded + shadow shaders.
        let active_ws = app.active_workspace(index);
        for closing in app
            .closing_windows
            .iter()
            .rev()
            .filter(|c| c.output == index && c.workspace == active_ws && c.alpha() > 0.0)
        {
            let mut rect = closing.visual_rect();
            rect.loc -= offset;
            if rect.size.w <= 0 || rect.size.h <= 0 {
                continue;
            }
            let alpha = closing.alpha();
            let physical: Rectangle<i32, Physical> = rect.to_physical_precise_round(scale);
            let size = physical.size;
            let id = identify(
                (closing.id, 7),
                Pixels::Body(0, closing.radius * scale as f32),
                &closing.texture,
            );
            elements.push(effect(
                renderer,
                id,
                &closing.texture,
                rect,
                scale,
                alpha,
                app.rounded_program.as_ref()?,
                vec![
                    Uniform::new("size", (size.w as f32, size.h as f32)),
                    Uniform::new("radius", closing.radius * scale as f32),
                ],
            ));
            let shadow = render::expand_rect(rect, SHADOW_MARGIN);
            let extent: Size<i32, Physical> = shadow.to_physical_precise_round(scale).size;
            let style = effects::Shadow::window(theme.dark);
            let texture = app.shadow_texture.as_ref()?;
            let id = identify(
                (closing.id, 8),
                Pixels::Shadow(closing.radius, scale, style),
                texture,
            );
            elements.push(effect(
                renderer,
                id,
                texture,
                shadow,
                scale,
                alpha,
                app.shadow_program.as_ref()?,
                style.uniforms(extent, closing.radius, scale, SHADOW_MARGIN),
            ));
        }
        // A pointer crossing the seam can arm snap for just one frame.
        // Keep output damage history alive across both edges of the preview.
        // The front-to-back stack places the border above the fill, behind
        // window shadows, and includes both in local acrylic samples.
        let preview = app
            .snap_preview
            .current()
            .filter(|(rect, _)| rect.overlaps(output.rect()));
        let preview_physical = preview.map(|(mut rect, _)| {
            rect.loc -= offset;
            rect.to_physical_precise_round(scale)
        });
        if let Some((mut rect, alpha)) = preview {
            rect.loc -= offset;
            let ids = self
                .preview_ids
                .get_or_insert_with(|| std::array::from_fn(|_| Id::new()));
            for ((part, color), id) in render::snap_parts(rect, alpha, scale)
                .into_iter()
                .zip(ids.iter())
                .rev()
            {
                elements.push(
                    SolidColorRenderElement::new(
                        id.clone(),
                        part,
                        CommitCounter::default(),
                        color,
                        Kind::Unspecified,
                    )
                    .into(),
                );
            }
        }
        // OutputElement lists are front to back. The opaque fullscreen
        // fast path above can omit these surfaces altogether.
        let mut lower: Vec<_> = app
            .layers
            .iter()
            .filter(|l| l.output == index && below_windows(l.layer))
            .collect();
        lower.sort_by_key(|l| layer_rank(l.layer));
        for l in lower.into_iter().rev() {
            let pos = (l.position - offset).to_physical_precise_round(scale);
            elements.extend(render_elements_from_surface_tree::<_, OutputElement>(
                renderer,
                l.surface.wl_surface(),
                pos,
                scale,
                1.,
                Kind::Unspecified,
            ));
        }
        if self
            .wallpaper
            .as_ref()
            .is_none_or(|(key, _)| *key != app.wallpaper_key)
        {
            self.wallpaper = Some((
                app.wallpaper_key,
                TextureBuffer::from_texture(
                    renderer,
                    app.wallpaper.clone()?,
                    1,
                    Transform::Normal,
                    None,
                ),
            ));
        }
        let src = app
            .layout
            .output_source(index, backing)
            .to_f64()
            .to_logical(1.);
        elements.push(
            TextureRenderElement::from_texture_buffer(
                (0., 0.),
                &self.wallpaper.as_ref()?.1,
                None,
                Some(src),
                Some(output.logical_size),
                Kind::Unspecified,
            )
            .into(),
        );
        // Only switch an acrylic panel to `preview_backdrops` when the snap
        // preview overlaps that panel's own destination. Panels outside the
        // work area (such as the top ribbon or an untouched Dock) keep their
        // steady texture and element Id across preview enter and exit.
        if app.grab.is_none() {
            self.preview_backdrops.clear();
        }
        app.live_perf
            .begin_stage(renderer, crate::live_perf::GpuStage::Blur);
        let blur_result = render::local_backdrops(
            app,
            renderer,
            extent,
            scale,
            &elements,
            &mut acrylic,
            &mut self.backdrops,
            &mut self.preview_backdrops,
            preview_physical,
            self.preview_ids.as_ref(),
        );
        app.live_perf
            .end_stage(renderer, crate::live_perf::GpuStage::Blur);
        blur_result.ok()?;
        let mut overlays = Vec::new();
        let mut layers: Vec<_> = app
            .layers
            .iter()
            .enumerate()
            .filter(|(_, l)| l.output == index && !below_windows(l.layer))
            .collect();
        layers.sort_by_key(|(_, l)| layer_rank(l.layer));
        for (n, l) in layers.into_iter().rev() {
            let anim = surface_anim::snapshot(l.surface.wl_surface());
            if anim.opacity <= 0.001 {
                continue;
            }
            let shifted = Point::<f64, Logical>::from((
                (l.position.x - offset.x) as f64 + anim.dx as f64,
                (l.position.y - offset.y) as f64 + anim.dy as f64,
            ));
            let pos = shifted.to_physical_precise_round(scale);
            let tree =
                render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                    renderer,
                    l.surface.wl_surface(),
                    pos,
                    scale,
                    anim.opacity,
                    Kind::Unspecified,
                );
            for elem in tree {
                if let Some(wrapped) = surface_anim::wrap_element(elem, &anim, pos, l.size, scale) {
                    overlays.push(OutputElement::Anim(wrapped));
                }
            }
            if let Some(a) = acrylic.iter().find(|a| a.layer == n) {
                let texture = a.texture.as_ref()?;
                let id = identify(
                    (n as u64, 0),
                    Pixels::Glass(a.radius, a.tint, a.filter.saturation),
                    texture,
                );
                let rect = a.destination;
                let logical = rect.to_f64().to_logical(scale).to_i32_round();
                if logical.to_physical_precise_round(scale) != rect {
                    return None;
                }
                overlays.push(effect(
                    renderer,
                    id,
                    texture,
                    logical,
                    scale,
                    a.opacity,
                    app.acrylic_program.as_ref()?,
                    render::acrylic_uniforms(a).into(),
                ));
            }
        }
        overlays.extend(elements);
        tracing::trace!(
            "output elements ready output={index} scale={scale} x11_menus={x11_menus} xdg_menus={xdg_menus}"
        );
        self.ids = ids;
        Some(overlays)
    }
}

#[allow(clippy::too_many_arguments)]
fn effect(
    renderer: &GlesRenderer,
    id: Id,
    texture: &GlesTexture,
    rect: Rectangle<i32, Logical>,
    scale: f64,
    alpha: f32,
    program: &GlesTexProgram,
    uniforms: Vec<Uniform<'static>>,
) -> OutputElement {
    let buffer = TextureBuffer::from_texture(renderer, texture.clone(), 1, Transform::Normal, None);
    let inner = TextureRenderElement::from_texture_buffer(
        rect.loc.to_f64().to_physical(scale),
        &buffer,
        Some(alpha),
        // Backing pixels differ from the destination for the 1px shadow,
        // downsampled glass, animated geometry and fractional scaling.
        Some(Rectangle::from_size(texture.size().to_logical(1, Transform::Normal)).to_f64()),
        Some(rect.size),
        Kind::Unspecified,
    );
    Effect {
        history: None,
        opaque: Vec::new(),
        id,
        shader: TextureShaderElement::new(inner, program.clone(), uniforms),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_opaque_regions_exclude_corners_and_edges() {
        let regions = rounded_opaque_regions(Size::from((1600, 1040)), 10.0);
        assert_eq!(regions.len(), 2);
        // Every opaque pixel lies strictly outside the 11 px corner squares.
        for rect in &regions {
            assert!(rect.loc.x >= 1 && rect.loc.y >= 1);
            assert!(rect.loc.x + rect.size.w <= 1599);
            assert!(rect.loc.y + rect.size.h <= 1039);
            assert!(!rect.overlaps(Rectangle::new((0, 0).into(), (11, 11).into())));
            assert!(!rect.overlaps(Rectangle::new((1589, 1029).into(), (11, 11).into())));
        }
        // Zero radius covers almost the full rectangle.
        let square = rounded_opaque_regions(Size::from((1600, 1040)), 0.0);
        assert_eq!(
            square,
            vec![Rectangle::new((1, 1).into(), (1598, 1038).into())]
        );
    }
}
