//! Protocol-specific window preparation with shared texture and damage tracking.
use super::*;
use smithay::backend::renderer::utils::{DamageBag, DamageSnapshot};

#[derive(Default)]
pub(crate) struct WindowCache {
    entries: HashMap<u64, CachedWindow>,
    serial: u64,
    pub(crate) stats: [crate::live_perf::CacheStats; 2],
}
impl WindowCache {
    pub(crate) fn damage(&self, id: u64) -> Option<DamageSnapshot<i32, Physical>> {
        self.entries.get(&id).map(|entry| entry.damage.snapshot())
    }
    pub(crate) fn revision(&self, id: u64) -> Option<u64> {
        self.entries.get(&id).map(|w| w.revision)
    }
    pub(crate) fn get(&self, id: &u64) -> Option<&GlesTexture> {
        self.entries.get(id).map(|w| &w.texture)
    }
    pub(crate) fn is_opaque(&self, id: u64) -> bool {
        self.entries.get(&id).is_some_and(|w| w.opaque)
    }
    /// Take ownership of a cached window texture (for example to drive a
    /// closing fade-out snapshot after an X11 client unmaps).
    pub(crate) fn take(&mut self, id: u64) -> Option<GlesTexture> {
        self.entries.remove(&id).map(|w| w.texture)
    }
}
struct CachedWindow {
    damage: DamageBag<i32, Physical>,
    texture: GlesTexture,
    key: WindowKey,
    revision: u64,
    opaque: bool,
}
#[derive(PartialEq)]
struct PartKey {
    id: smithay::backend::renderer::element::Id,
    commit: smithay::backend::renderer::utils::CommitCounter,
    geometry: Rectangle<i32, Physical>,
    src: Rectangle<f64, BufferCoord>,
    transform: Transform,
}

// Window position, opacity and animated size belong to the composition
// pass. Only changes in client-local pixels need another offscreen pass.
#[derive(Clone, Copy, PartialEq)]
enum Protocol {
    Wayland,
    X11,
}

#[derive(PartialEq)]
struct WindowKey {
    protocol: Protocol,
    theme: Theme,
    scale: f64,
    focused: bool,
    decorated: bool,
    chrome: f32,
    controls: [f32; 4],
    title: String,
    app_id: String,
    // Text size can change while the title and texture readiness stay the same.
    title_size: Option<Size<i32, BufferCoord>>,
    icon_ready: bool,
    offset: Point<i32, Logical>,
    tree: Vec<PartKey>,
}
impl WindowCache {
    // Both protocols share a compositor id space and the same damage contract.
    // Only a content change needs a new revision. Moving the window does not.
    fn update(
        &mut self,
        renderer: &mut GlesRenderer,
        id: u64,
        size: Size<i32, Physical>,
        key: WindowKey,
        tree: &[SurfaceElement],
        paint: impl FnOnce(
            &mut GlesRenderer,
            &mut GlesTexture,
            Option<Rectangle<i32, Physical>>,
        ) -> Result<()>,
    ) -> Result<()> {
        let stats = &mut self.stats[key.protocol as usize];
        let buffer = size.to_logical(1).to_buffer(1, Transform::Normal);
        if self
            .entries
            .get(&id)
            .is_some_and(|entry| entry.texture.size() == buffer && entry.key == key)
        {
            stats.hits += 1;
            return Ok(());
        }
        let scale = key.scale;
        let bounds = Rectangle::from_size(size);
        let opaque = (key.decorated && key.chrome > 0.001 && key.theme.surface[3] == 255)
            || tree
                .iter()
                .any(|el| el.opaque_regions(scale.into()).contains(&bounds));
        let (mut texture, mut history, clip) = match self.entries.remove(&id) {
            Some(mut old) if old.texture.size() == buffer => {
                // Compare every other field after removing the commit delta.
                // Any change to the tree, title, chrome or sampling geometry
                // invalidates the whole backing, including translucent edges.
                let inset = if key.decorated {
                    Point::from((BORDER, FRAME_TOP))
                } else {
                    Point::from((0, 0))
                };
                let offset: Point<i32, Physical> =
                    (inset - key.offset).to_physical_precise_round(scale);
                let mut dirty: Option<Rectangle<i32, Physical>> = None;
                for ((before, after), el) in old.key.tree.iter_mut().zip(&key.tree).zip(tree) {
                    if before.commit != after.commit {
                        for mut change in el.damage_since(scale.into(), Some(before.commit)) {
                            change.loc += after.geometry.loc + offset;
                            if let Some(clipped) = bounds.intersection(change) {
                                dirty = Some(dirty.map_or(clipped, |area| area.merge(clipped)));
                            }
                        }
                        before.commit = after.commit;
                    }
                }
                let partial = if old.key == key { dirty } else { None };
                (old.texture, old.damage, partial)
            }
            _ => (
                renderer
                    .create_buffer(DrmFourcc::Argb8888, buffer)
                    .map_err(|err| anyhow::anyhow!("creating window texture: {err:?}"))?,
                DamageBag::new(8),
                None,
            ),
        };
        paint(renderer, &mut texture, clip)?;
        let damage = clip.unwrap_or(bounds);
        stats.updated(damage.size.w, damage.size.h, damage != bounds);
        history.add([damage]);
        self.serial = self.serial.wrapping_add(1);
        self.entries.insert(
            id,
            CachedWindow {
                damage: history,
                texture,
                key,
                revision: self.serial,
                opaque,
            },
        );
        Ok(())
    }
}

fn parts(tree: &[SurfaceElement], scale: f64, origin: Point<i32, Physical>) -> Vec<PartKey> {
    tree.iter()
        .map(|element| {
            let mut geometry = element.geometry(scale.into());
            geometry.loc -= origin;
            PartKey {
                id: element.id().clone(),
                commit: element.current_commit(),
                geometry,
                src: element.src(),
                transform: element.transform(),
            }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_window_textures(
    renderer: &mut GlesRenderer,
    windows: &mut [ManagedWindow],
    active: Option<&WlSurface>,
    theme: Theme,
    glyphs: Option<&ControlGlyphs>,
    cache: &mut WindowCache,
    scale: f64,
    trees: &[Vec<SurfaceElement>],
) -> Result<()> {
    // IDs belong to the compositor, so a single retention pass must see
    // both protocols before releasing hidden or destroyed backings.
    assert_eq!(windows.len(), trees.len());
    let mut live = HashSet::with_capacity(windows.len());
    for (entry, tree) in windows.iter_mut().zip(trees) {
        match entry {
            ManagedWindow::Xdg(window) => {
                if !window.render_visible || window.content_size.w <= 0 {
                    continue;
                }
                live.insert(window.id);
                let focused = active.is_some_and(|active| active.id() == window.surface().id());
                let origin = window
                    .visual_surface_origin()
                    .to_physical_precise_round(scale);
                let key = WindowKey {
                    protocol: Protocol::Wayland,
                    theme,
                    scale,
                    focused,
                    decorated: window.decorated(),
                    chrome: window.chrome(),
                    controls: window.control_fades.map(HoverFade::value),
                    title: window.title.clone(),
                    app_id: window.app_id.clone(),
                    offset: window.surface_offset,
                    title_size: window.title_texture.as_ref().map(|texture| texture.size()),
                    icon_ready: window.icon_texture.is_some(),
                    tree: parts(tree, scale, origin),
                };
                cache.update(
                    renderer,
                    window.id,
                    window.frame_size().to_physical_precise_round(scale),
                    key,
                    tree,
                    |renderer, texture, clip| {
                        render_window_texture(
                            renderer, window, texture, focused, theme, glyphs, scale, clip,
                        )
                    },
                )?;
            }
            ManagedWindow::X11(window) => {
                if window.x11.is_minimized() && window.dock.progress.is_settled() {
                    continue;
                }
                let fullscreen = window.x11.is_fullscreen();
                let chrome = window.chrome();
                let decorated = !fullscreen || chrome > 0.001;
                let frame_size = if fullscreen {
                    window.geometry.size
                } else {
                    Size::from((
                        window.geometry.size.w + 2 * BORDER,
                        window.geometry.size.h + FRAME_TOP + BORDER,
                    ))
                };
                if frame_size.w <= 0 || frame_size.h <= 0 {
                    continue;
                }
                live.insert(window.id);
                let physical: Size<i32, Physical> = frame_size.to_physical_precise_round(scale);
                let content_offset: Point<i32, Logical> = if decorated {
                    Point::from((
                        (BORDER as f32 * chrome).round() as i32,
                        (FRAME_TOP as f32 * chrome).round() as i32,
                    ))
                } else {
                    Point::from((0, 0))
                };
                // Upload the title and icon textures lazily, like the Wayland titlebar.
                if decorated
                    && window.title_texture.is_none()
                    && let Some(bitmap) = window.title_bitmap.as_ref()
                {
                    match upload_texture(renderer, bitmap) {
                        Some(uploaded) => window.title_texture = Some(uploaded),
                        None => window.title_bitmap = None,
                    }
                }
                if decorated {
                    App::ensure_x11_icon(window, scale);
                    if window.icon_texture.is_none()
                        && let Some(bitmap) = window.icon_bitmap.as_ref()
                    {
                        match upload_texture(renderer, bitmap) {
                            Some(uploaded) => window.icon_texture = Some(uploaded),
                            None => window.icon_bitmap = None,
                        }
                    }
                }
                let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                    render_elements_from_surface_tree(
                        renderer,
                        &window.surface,
                        content_offset.to_physical_precise_round(scale),
                        scale,
                        1.0,
                        Kind::Unspecified,
                    );
                let focused = active == Some(&window.surface);
                let key = WindowKey {
                    protocol: Protocol::X11,
                    theme,
                    scale,
                    focused,
                    decorated,
                    chrome,
                    controls: [0.; 4],
                    title: window.title.clone(),
                    app_id: window.app_id.clone(),
                    title_size: window.title_texture.as_ref().map(|texture| texture.size()),
                    icon_ready: window.icon_texture.is_some(),
                    offset: (0, 0).into(),
                    tree: parts(
                        &elements,
                        scale,
                        content_offset.to_physical_precise_round(scale),
                    ),
                };
                cache.update(
                    renderer,
                    window.id,
                    physical,
                    key,
                    &elements,
                    |renderer, texture, clip| {
                        let damage = [clip.unwrap_or_else(|| Rectangle::from_size(physical))];
                        {
                            let mut target = renderer.bind(texture).map_err(|err| {
                                anyhow::anyhow!("binding an X11 window texture: {err:?}")
                            })?;
                            let mut frame = renderer
                                .render(&mut target, physical, Transform::Normal)
                                .map_err(|err| {
                                    anyhow::anyhow!("starting an X11 window frame: {err:?}")
                                })?;
                            frame.clear(Color32F::TRANSPARENT, &damage).map_err(|err| {
                                anyhow::anyhow!("clearing an X11 window texture: {err:?}")
                            })?;
                            with_scene_clip(&mut frame, physical, clip, |frame| {
                                draw_frame_rect(
                                    frame,
                                    Rectangle::new(Point::from((0, 0)), frame_size),
                                    decorated,
                                    chrome,
                                    decorated,
                                    [0.; 4],
                                    1.0,
                                    theme,
                                    glyphs,
                                    scale,
                                    &damage,
                                )
                                .map_err(|err| {
                                    anyhow::anyhow!("drawing an X11 window frame: {err:?}")
                                })?;
                                if decorated && chrome > 0.05 {
                                    draw_titlebar_content_at(
                                        frame,
                                        window.title_texture.as_ref(),
                                        window.icon_texture.as_ref(),
                                        &titlebar::layout(0, 0, frame_size.w),
                                        Point::from((0, 0)),
                                        chrome,
                                        focused,
                                        scale,
                                        &damage,
                                    )
                                    .map_err(|err| {
                                        anyhow::anyhow!("drawing an X11 window title: {err:?}")
                                    })?;
                                }
                                for element in &elements {
                                    let geometry = element.geometry(Scale::from(scale));
                                    if geometry.size.w <= 0 || geometry.size.h <= 0 {
                                        continue;
                                    }
                                    let local_damage = [Rectangle::from_size(geometry.size)];
                                    element
                                        .draw(frame, element.src(), geometry, &local_damage, &[])
                                        .map_err(|err| {
                                            anyhow::anyhow!("drawing X11 window content: {err:?}")
                                        })?;
                                }
                                Ok(())
                            })?;
                            let _ = frame.finish().map_err(|err| {
                                anyhow::anyhow!("finishing an X11 window texture: {err:?}")
                            })?;
                        }
                        Ok(())
                    },
                )?;
            }
        }
    }
    cache.entries.retain(|id, _| live.contains(id));
    Ok(())
}
