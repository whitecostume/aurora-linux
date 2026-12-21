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
    Texture=TextureRenderElement<GlesTexture>,
    Effect=Effect,
    Ring=SolidColorRenderElement,
}

#[derive(Default)]
pub(super) struct Planes {
    pub(super) scene: Desktop,
    osd: Option<(u32, TextureBuffer<GlesTexture>)>,
    cursor: Option<(CursorShape, TextureBuffer<GlesTexture>)>,
    pub(super) backdrop: Option<TextureBuffer<GlesTexture>>,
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
        if !app.pointer_visible || app.display_blanked {
            return None;
        }
        let shape = app.current_cursor_shape();
        if !app.locked && app.timing.cursor.is_none() && shape == CursorShape::Arrow {
            return None;
        }
        if self
            .cursor
            .as_ref()
            .is_none_or(|(cached, _)| *cached != shape)
        {
            app.ensure_cursor(renderer, shape);
            let texture = app.cursor_textures[shape.index()].clone()?;
            self.cursor = Some((
                shape,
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
            None,
            Kind::Cursor,
        );
        cursor
            .geometry(output.scale.into())
            .overlaps(Rectangle::from_size(output.mode_size))
            .then(|| cursor.into())
    }
}

impl App {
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
            || self.snap_preview.is_some()
            || self.dnd_icon.is_some()
            || !self.ime_popups.is_empty()
            || self.workspace_motion(index).is_some()
            || self.grab.is_some()
            || self
                .x11_windows
                .iter()
                .any(|w| w.output == index && self.x11_on_active_workspace(w))
            || self.x11_popups.iter().any(|p| self.x11_popup_visible(p))
            || (self.perf_osd.is_some() && self.layout.primary == index)
        {
            return None;
        }
        let top = self
            .windows
            .iter()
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
        let mut layers: Vec<_> = self.layers.iter().filter(|l| l.output == index).collect();
        layers.sort_by_key(|l| layer_rank(l.layer));
        let mut elements: Vec<OutputElement> = Vec::new();
        for layer in layers.into_iter().rev() {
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

use smithay::backend::renderer::{gles::element::TextureShaderElement, utils::CommitCounter};

/// Smithay assigns a fresh id to each shader element. Keep a stable id for
/// identical source pixels and uniforms so the output tracker can reuse them.
type History = smithay::backend::renderer::utils::DamageSnapshot<i32, Physical>;
#[derive(Debug)]
pub(super) struct Effect {
    history: Option<History>,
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
    Shadow(f32, f32),
    Glass(f32, Color32F),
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
    wallpaper: Option<(Option<WallpaperKey>, TextureBuffer<GlesTexture>)>,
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
    ) -> Option<Vec<OutputElement>> {
        let scale = app.layout.outputs[index].scale;
        if app.locked
            || app.display_blanked
            || app.pending_lock_confirmation.is_some()
            || app.overview
            || app.switcher.is_some()
            || app.snap_preview.is_some()
            || app.dnd_icon.is_some()
            || !app.ime_popups.is_empty()
            || app.workspace_motion(index).is_some()
            || (app.grab.is_some() && app.layout.outputs.len() > 1)
            || !app.x11_windows.is_empty()
            || !app.x11_popups.is_empty()
            || app.scene_scale != scale
            || app.windows.iter().any(|w| {
                w.render_visible
                    && PopupManager::popups_for_surface(w.surface())
                        .next()
                        .is_some()
            })
        {
            return None;
        }
        let theme = Theme::from(&app.settings);
        app.ensure_wallpaper(renderer, screen, theme.dark).ok()?;
        app.ensure_shadow_texture(renderer);
        app.ensure_control_glyphs(renderer, scale, theme);
        render::ensure_rounded_program(app, renderer);
        render::ensure_shadow_program(app, renderer);
        render::ensure_acrylic_program(app, renderer);
        let trees = render::collect_window_elements_with(renderer, &mut app.windows, scale, false);
        render::render_window_textures(
            renderer,
            &app.windows,
            app.active.as_ref(),
            theme,
            app.control_glyphs.as_ref(),
            &mut app.window_texture_cache,
            scale,
            &trees,
        )
        .ok()?;
        let mut acrylic = render::resolve_acrylic(app, screen);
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
        for w in app
            .windows
            .iter()
            .rev()
            .filter(|w| w.render_visible && w.output == index)
        {
            let rect = Rectangle::new(w.visual_position() - offset, w.visual_frame_size());
            if rect.size.w <= 0 || rect.size.h <= 0 {
                continue;
            }
            let physical: Rectangle<i32, Physical> = rect.to_physical_precise_round(scale);
            let texture = app.window_texture_cache.get(&w.id)?;
            let revision = app.window_texture_cache.revision(w.id)?;
            let exact = physical.size
                == texture
                    .size()
                    .to_logical(1, Transform::Normal)
                    .to_physical(1);
            let id = identify(
                (w.id, 1),
                Pixels::Body(if exact { 0 } else { revision }, w.radius()),
                texture,
            );
            let size = physical.size;
            let mut body = effect(
                renderer,
                id,
                texture,
                rect,
                scale,
                w.alpha(),
                app.rounded_program.as_ref()?,
                vec![
                    Uniform::new("size", (size.w as f32, size.h as f32)),
                    Uniform::new("radius", w.radius()),
                ],
            );
            if exact && let OutputElement::Effect(shader) = &mut body {
                shader.history = app.window_texture_cache.damage(w.id);
            }
            elements.push(body);
            if w.decorated() && app.active.as_ref() == Some(w.surface()) {
                let (strips, color) = render::focus_strips(rect, w.alpha(), theme);
                for (i, strip) in strips.into_iter().enumerate() {
                    let id = identify((w.id, 3 + i as u8), Pixels::Ring(color), texture);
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
            let inset = (extent.w - size.w) as f32 * 0.5;
            let texture = app.shadow_texture.as_ref()?;
            let id = identify((w.id, 2), Pixels::Shadow(w.radius(), inset), texture);
            elements.push(effect(
                renderer,
                id,
                texture,
                shadow,
                scale,
                w.alpha() * if theme.dark { 0.26 } else { 0.13 },
                app.shadow_program.as_ref()?,
                vec![
                    Uniform::new("size", (extent.w as f32, extent.h as f32)),
                    Uniform::new("radius", w.radius()),
                    Uniform::new("inset", inset),
                    Uniform::new("sigma", SHADOW_SIGMA),
                ],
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
            .output_source(index, scale)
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
        render::local_backdrops(app, renderer, index, &elements, &mut acrylic).ok()?;
        let mut overlays = Vec::new();
        let mut layers: Vec<_> = app
            .layers
            .iter()
            .enumerate()
            .filter(|(_, l)| l.output == index)
            .collect();
        layers.sort_by_key(|(_, l)| layer_rank(l.layer));
        for (n, l) in layers.into_iter().rev() {
            let pos = (l.position - offset).to_physical_precise_round(scale);
            overlays.extend(render_elements_from_surface_tree::<_, OutputElement>(
                renderer,
                l.surface.wl_surface(),
                pos,
                scale,
                1.,
                Kind::Unspecified,
            ));
            if let Some(a) = acrylic.iter().find(|a| a.layer == n) {
                let texture = a.texture.as_ref()?;
                let id = identify((n as u64, 0), Pixels::Glass(a.radius, a.tint), texture);
                let mut rect = a.destination;
                rect.loc -= offset.to_physical_precise_round(scale);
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
                    render::acrylic_uniforms(rect, a.radius, a.tint).into(),
                ));
            }
        }
        overlays.extend(elements);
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
        id,
        shader: TextureShaderElement::new(inner, program.clone(), uniforms),
    }
    .into()
}
