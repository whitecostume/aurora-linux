//! Composite window pixels directly into the shell's preview slots.
use super::*;

pub(crate) struct DockPreviews {
    pub output: usize,
    pub app_id: String,
    pub previews: Vec<aurora_common::ipc::DockPreview>,
    pub expose: bool,
}

pub(super) struct DockShot {
    pub(super) layer: usize,
    texture: GlesTexture,
    bounds: Region,
    dismiss: Region,
    opacity: f32,
    background: Color32F,
}

// Only rectangles and stable window IDs cross the shell socket. Sample the
// same textures as Alt-Tab, including unmapped workspaces, inside GLES.
pub(super) fn prepare_dock_shots(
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
    pub(super) fn draw(&self, frame: &mut GlesFrame<'_, '_>) -> Result<()> {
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
