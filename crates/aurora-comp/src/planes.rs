//! Output-local elements eligible for KMS promotion. The DRM compositor
//! makes the final decision, including format, opacity and driver checks.
use super::*;
use smithay::backend::renderer::element::{
    Element as _, render_elements,
    texture::{TextureBuffer, TextureRenderElement},
};

render_elements! {
    pub(super) OutputElement<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Texture=TextureRenderElement<GlesTexture>,
}

#[derive(Default)]
pub(super) struct Planes {
    cursor: Option<(CursorShape, TextureBuffer<GlesTexture>)>,
    pub(super) backdrop: Option<TextureBuffer<GlesTexture>>,
}

impl Planes {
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
