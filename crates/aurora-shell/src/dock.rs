//! Skia + `aurora-scene` rendering for the Dock, app context menu, fullscreen
//! exit capsule, and drawer veil.
//!
//! Every surface here builds a retained `aurora_scene::Node` tree and
//! rasterizes it into `wl_shm` via Skia (`aurora_scene::raster`).

use super::*;

use aurora_scene::{
    Fill, GradientStop, Image as SceneImage, Label as SceneLabel, Node as SceneNode,
    Rect as SceneRect, Semantics, Stroke, TextAlign,
};

pub(super) struct IdGen(pub(super) u64);

fn trash_has_items() -> bool {
    let dir = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share"))
        });
    let Some(files_dir) = dir.map(|d| d.join("Trash/files")) else {
        return false;
    };
    std::fs::read_dir(files_dir)
        .ok()
        .and_then(|mut it| it.next())
        .is_some()
}

impl IdGen {
    pub(super) fn next(&mut self) -> u64 {
        let id = self.0;
        self.0 += 1;
        id
    }
}

pub(super) fn region_rect(r: Region) -> SceneRect {
    SceneRect::xywh(
        r.x.round() as i32,
        r.y.round() as i32,
        r.width.round().max(0.0) as i32,
        r.height.round().max(0.0) as i32,
    )
}

pub(super) fn rgba_icon(icon: &IconImage) -> SceneImage {
    SceneImage::Rgba {
        width: icon.width.max(0) as u32,
        height: icon.height.max(0) as u32,
        pixels: std::sync::Arc::from(icon.pixels.as_slice()),
    }
}

pub(super) fn alpha_mask_icon(icon: &IconImage, tint: [u8; 4]) -> SceneImage {
    let alpha: Vec<u8> = icon
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[3])
        .collect();
    SceneImage::AlphaMask {
        width: icon.width.max(0) as u32,
        height: icon.height.max(0) as u32,
        alpha: std::sync::Arc::from(alpha),
        tint,
    }
}

pub(super) fn scale_alpha([r, g, b, a]: [u8; 4], factor: f32) -> [u8; 4] {
    [r, g, b, (a as f32 * factor.clamp(0.0, 1.0)).round() as u8]
}

pub(super) fn orb_gradient() -> Fill {
    // prototype.html .dock-orb: 135-degree blue -> violet (@0.55) -> mint.
    Fill::LinearGradient {
        angle_deg: 135.0,
        stops: vec![
            GradientStop::new(0.0, [0x40, 0x6E, 0xFF, 255]),
            GradientStop::new(0.55, [0x8B, 0x5C, 0xF6, 255]),
            GradientStop::new(1.0, [0x22, 0xC5, 0x8A, 255]),
        ],
    }
}

/// Push a hover fill and/or 2 px inset focus ring onto `parent`, matching the
/// legacy `paint_control_highlight` geometry and high-contrast focus token.
#[allow(clippy::too_many_arguments)]
pub(super) fn push_control_highlight(
    parent: &mut SceneNode,
    ids: &mut IdGen,
    rect: SceneRect,
    radius: f32,
    hover: bool,
    focus: bool,
    focus_color: [u8; 4],
    card_color: [u8; 4],
) {
    if !hover && !focus {
        return;
    }
    let mut node = SceneNode::new(ids.next(), rect);
    node.radius = radius;
    if hover {
        node.fill = Some(Fill::Solid(card_color));
    }
    if focus {
        node.stroke = Some(Stroke::new(focus_color, 2.0));
    }
    parent.children.push(node);
}

/// Push a dashed rounded-rect outline along the four straight sides of `rect`,
/// matching `.media-empty` and the missing-icon placeholder border.
pub(super) fn push_dashed_rounded_rect(
    parent: &mut SceneNode,
    ids: &mut IdGen,
    rect: Region,
    radius: f32,
    color: [u8; 4],
) {
    let (x, y, w, h) = (
        rect.x.round() as i32,
        rect.y.round() as i32,
        rect.width.round() as i32,
        rect.height.round() as i32,
    );
    let r = (radius.round() as i32).min(w / 2).min(h / 2);
    let dash = 4;
    let step = 7;
    let mut cx = x + r;
    while cx < x + w - r {
        let len = dash.min(x + w - r - cx).max(1);
        for yy in [y, y + h - 1] {
            let mut seg = SceneNode::new(ids.next(), SceneRect::xywh(cx, yy, len, 1));
            seg.fill = Some(Fill::Solid(color));
            parent.children.push(seg);
        }
        cx += step;
    }
    let mut cy = y + r;
    while cy < y + h - r {
        let len = dash.min(y + h - r - cy).max(1);
        for xx in [x, x + w - 1] {
            let mut seg = SceneNode::new(ids.next(), SceneRect::xywh(xx, cy, 1, len));
            seg.fill = Some(Fill::Solid(color));
            parent.children.push(seg);
        }
        cy += step;
    }
    // Subtle corner dots so the rounded corners read cleanly.
    let mut corners = SceneNode::new(ids.next(), SceneRect::xywh(x, y, w, h));
    corners.radius = radius;
    corners.stroke = Some(Stroke::new(scale_alpha(color, 0.35), 1.0));
    parent.children.push(corners);
}

/// Rasterize an `aurora-scene` tree with Skia and commit it to a `LayerSurface`.
pub(super) fn submit_scene(
    surface: &LayerSurface,
    pool: &mut SlotPool,
    fonts: &aurora_text::TextRenderer,
    theme: &aurora_common::theme::Theme,
    root: &SceneNode,
    size: (i32, i32),
    opacity: f32,
) -> Result<()> {
    submit_with_effects(
        surface,
        pool,
        fonts,
        theme,
        root,
        size,
        opacity,
        std::iter::empty(),
    )
}

struct RetainedLayer {
    shadow: Vec<u8>,
    width: i32,
    height: i32,
    scale_120: u32,
    opacity: f32,
    needs_commit: bool,
    snapshot: Option<aurora_scene::Snapshot>,
}

thread_local! {
    static RETAINED_LAYERS: std::cell::RefCell<
        std::collections::HashMap<wayland_client::backend::ObjectId, RetainedLayer>
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Mark a layer surface as needing a buffer commit on its next draw (e.g.
/// after a Wayland `layer_surface.configure` ack).
pub(super) fn mark_needs_commit(surface: &wl_surface::WlSurface) {
    use wayland_client::Proxy;
    mark_needs_commit_id(&surface.id());
}

pub(super) fn mark_needs_commit_id(id: &wayland_client::backend::ObjectId) {
    RETAINED_LAYERS.with(|map| {
        if let Some(entry) = map.borrow_mut().get_mut(id) {
            entry.needs_commit = true;
        }
    });
}

/// Query the latest retained scene snapshot for `surface`, used by UF4 pointer
/// cursor resolution and hit-testing.
pub(super) fn snapshot_for(surface: &wl_surface::WlSurface) -> Option<aurora_scene::Snapshot> {
    use wayland_client::Proxy;
    let id = surface.id();
    RETAINED_LAYERS.with(|map| {
        map.borrow()
            .get(&id)
            .and_then(|layer| layer.snapshot.clone())
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn submit_with_effects(
    surface: &LayerSurface,
    pool: &mut SlotPool,
    fonts: &aurora_text::TextRenderer,
    theme: &aurora_common::theme::Theme,
    root: &SceneNode,
    size: (i32, i32),
    opacity: f32,
    effects: impl Iterator<Item = aurora_ui::ControlEffect>,
) -> Result<()> {
    use wayland_client::Proxy;
    let logical_w = size.0.max(1);
    let logical_h = size.1.max(1);
    let (width, height, scale_120) =
        crate::surface_scale::configure(surface.wl_surface(), logical_w, logical_h);
    let stride = (width * 4) as usize;
    let scale_factor = scale_120 as f32 / 120.0;
    let opacity = opacity.clamp(0.0, 1.0);
    let effects: Vec<aurora_ui::ControlEffect> = effects.collect();
    let has_shrink = effects.iter().any(|e| e.scale < 0.999);
    let snapshot = root.snapshot(theme);
    let surf_id = surface.wl_surface().id();

    let mut damage_rects: Option<Vec<SceneRect>> = None;
    let skip_commit = RETAINED_LAYERS.with(|map| {
        let mut map = map.borrow_mut();
        if map.len() > 64 {
            map.retain(|k, _| *k == surf_id);
        }
        let entry = map.entry(surf_id.clone()).or_insert_with(|| RetainedLayer {
            shadow: Vec::new(),
            width: 0,
            height: 0,
            scale_120: 0,
            opacity: -1.0,
            needs_commit: true,
            snapshot: None,
        });
        if !entry.needs_commit
            && !has_shrink
            && entry.width == width
            && entry.height == height
            && entry.scale_120 == scale_120
            && (entry.opacity - opacity).abs() < 1e-4
            && entry
                .snapshot
                .as_ref()
                .is_some_and(|prev| snapshot.is_same(prev))
        {
            return true;
        }
        let was_needs_commit = entry.needs_commit;
        entry.needs_commit = false;
        if opacity >= 0.999 && !has_shrink {
            let needed = stride * height as usize;
            if entry.width != width
                || entry.height != height
                || entry.scale_120 != scale_120
                || entry.shadow.len() != needed
            {
                entry.shadow.resize(needed, 0);
                entry.shadow.fill(0);
                entry.width = width;
                entry.height = height;
                entry.scale_120 = scale_120;
                entry.snapshot = None;
            }
            let mut target = aurora_scene::raster::RasterTarget {
                pixels: &mut entry.shadow,
                width,
                height,
                stride,
                scale_120,
            };
            if let Ok(mut dmg) =
                target.paint_with_text(&snapshot, entry.snapshot.as_ref(), Some(fonts))
            {
                if dmg.is_empty() && was_needs_commit {
                    dmg.push(SceneRect::xywh(0, 0, width, height));
                }
                entry.opacity = 1.0;
                entry.snapshot = Some(snapshot.clone());
                damage_rects = Some(dmg);
                return false;
            }
        }
        // Fading or press-shrunk frame: record snapshot for cursor hit-testing
        // on the next frame, but mark shadow invalid so post-animation repairs cleanly.
        entry.width = 0;
        entry.height = 0;
        entry.scale_120 = 0;
        entry.opacity = opacity;
        entry.snapshot = Some(snapshot.clone());
        false
    });

    if skip_commit {
        return Ok(());
    }

    let (buffer, shm_canvas) = pool
        .create_buffer(width, height, stride as i32, wl_shm::Format::Argb8888)
        .context("creating Skia scene buffer")?;

    if let Some(damage) = damage_rects {
        RETAINED_LAYERS.with(|map| {
            if let Some(entry) = map.borrow().get(&surf_id)
                && shm_canvas.len() >= entry.shadow.len()
            {
                shm_canvas[..entry.shadow.len()].copy_from_slice(&entry.shadow);
            }
        });
        for rect in &damage {
            surface
                .wl_surface()
                .damage_buffer(rect.left, rect.top, rect.width(), rect.height());
        }
    } else {
        if opacity <= 0.001 {
            shm_canvas.fill(0);
        } else {
            let image = aurora_scene::raster::snapshot_image(
                &snapshot,
                Some(fonts),
                width,
                height,
                scale_factor,
            )
            .map_err(|err| anyhow::anyhow!("Skia scene raster failed: {err}"))?;
            aurora_scene::raster::composite_transformed_argb8888(
                shm_canvas,
                width,
                height,
                stride,
                [0, 0, 0, 0],
                &image,
                1.0,
                0.0,
                0.0,
                opacity,
            )
            .map_err(|err| anyhow::anyhow!("Skia scene composite failed: {err}"))?;
        }
        for effect in effects {
            let phys_bounds = crate::surface_scale::scale_rect(
                effect.bounds.rect(),
                scale_120,
                width,
                height,
            );
            aurora_text::shrink_region(shm_canvas, width, height, phys_bounds, effect.scale);
        }
        surface.wl_surface().damage_buffer(0, 0, width, height);
    }
    buffer
        .attach_to(surface.wl_surface())
        .context("attaching Skia scene buffer")?;
    surface.commit();
    Ok(())
}

impl Shell {
    /// Draw the Dock via `aurora-scene` + Skia: launcher orb, pinned apps with
    /// running indicators, settings/trash group, and hover tooltip.
    ///
    /// Matches `prototype.html` `.dock`, `.dock-orb`, `.side-sep`, `.dock-app`,
    /// `.app-ic`, `.run-dot` and `.dock-app::after`.
    pub(super) fn draw_dock(&mut self, dock_index: usize) -> Result<()> {
        self.docks[dock_index]
            .feedback
            .sample(self.settings.reduce_motion);
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);

        let dock = &self.docks[dock_index];
        let (width, height) = (dock.layout.width, dock.layout.height);
        let layout = dock.layout.clone();
        let offset = dock.offset;
        let keyboard = dock.keyboard;
        let hover = keyboard.or(dock.hover);
        let window_list_open = self.dock_windows_on(&dock.output);
        let mut regions = Vec::new();
        let now = Instant::now();
        if let Some((id, start)) = &dock.motion.launching
            && (now.duration_since(*start) > Duration::from_secs(15)
                || self.running_app(id).is_some()
                || self.matching_sni_item_for_app(id).is_some()
                || self.tracked_pids_for_app(id).is_empty())
        {
            self.docks[dock_index].motion.launching = None;
        }

        let mut ids = IdGen(2);
        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, width, height));
        root.semantics = Some(Semantics {
            role: "navigation".into(),
            label: "dock".into(),
            disabled: false,
        });

        // `.dock` pill: base dark backing + 72% glass tint + subtle inner top
        // highlight + hairline border.
        let pill_rect = region_rect(layout.pill);
        let mut pill_base = SceneNode::new(ids.next(), pill_rect);
        pill_base.radius = 20.0 * layout.ratio;
        pill_base.fill = Some(Fill::Solid(palette.pill_base.as_rgba()));
        root.children.push(pill_base);

        let mut pill_glass = SceneNode::new(ids.next(), pill_rect);
        pill_glass.radius = 20.0 * layout.ratio;
        pill_glass.fill = Some(Fill::Solid(palette.panel_bg.as_rgba()));
        pill_glass.stroke = Some(Stroke::new(palette.glass_border.as_rgba(), 1.0));
        root.children.push(pill_glass);

        let mut pill_inner = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                pill_rect.left + 1,
                pill_rect.top + 1,
                layout.pill.width as i32 - 2,
                layout.pill.height as i32 - 2,
            ),
        );
        pill_inner.radius = (20.0 * layout.ratio - 1.0).max(0.0);
        pill_inner.fill = Some(Fill::Solid([255, 255, 255, 6]));
        root.children.push(pill_inner);

        // `.dock-orb`: 44x44 radius 13 with Aurora 3-stop gradient + white star glyph.
        let orb_hover = self.docks[dock_index].feedback.opacity(layout.orb);
        let mut orb = SceneNode::new(ids.next(), region_rect(layout.orb));
        orb.radius = 12.0 * layout.ratio;
        orb.fill = Some(orb_gradient());
        orb.interactive = true;
        orb.semantics = Some(Semantics {
            role: "button".into(),
            label: "dock.launcher".into(),
            disabled: false,
        });
        if orb_hover > 0.01 {
            let mut tint = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    0,
                    0,
                    layout.orb.width.round() as i32,
                    layout.orb.height.round() as i32,
                ),
            );
            tint.radius = orb.radius;
            tint.fill = Some(Fill::Solid([
                255,
                255,
                255,
                (255.0 * 0.08 * orb_hover).round() as u8,
            ]));
            orb.children.push(tint);
        }
        let orb_icon_size = (layout.orb_icon.width - 2.0).round().max(1.0) as i32;
        if let Some(icon) = self.dock_icon("aurora", orb_icon_size) {
            let ox = (layout.orb_icon.x - layout.orb.x + 1.0).round() as i32;
            let oy = (layout.orb_icon.y - layout.orb.y + 1.0).round() as i32;
            let mut glyph = SceneNode::new(
                ids.next(),
                SceneRect::xywh(ox, oy, orb_icon_size, orb_icon_size),
            );
            glyph.image = Some(alpha_mask_icon(&icon, [255, 255, 255, 255]));
            orb.children.push(glyph);
        }
        root.children.push(orb);
        regions.push((layout.orb, DockAction::Launcher));

        // `.side-sep`: 28x1 hairlines.
        for &separator in &layout.separators {
            let mut sep = SceneNode::new(ids.next(), region_rect(separator));
            sep.fill = Some(Fill::Solid(palette.hairline.as_rgba()));
            root.children.push(sep);
        }

        // Pinned and running applications.
        let active_drag = self
            .dock_drag
            .as_ref()
            .filter(|drag| drag.active && drag.dock_index == dock_index)
            .map(|drag| (drag.current_index, drag.pointer, drag.axis_offset));
        #[allow(clippy::type_complexity)]
        let mut dragged_overlay: Option<(
            chrome::DockCell,
            Option<IconImage>,
            String,
            bool,
            bool,
            bool,
            CellMotion,
            usize,
        )> = None;
        for (slot, cell) in layout.apps.iter().enumerate() {
            let index = offset + slot;
            let Some(app_id) = self.dock_apps.get(index).cloned() else {
                continue;
            };
            let name = self.dock_app_name(&app_id);
            let focused = self.app_windows(&app_id).any(|window| window.active);
            let running = self.running_app(&app_id).is_some();
            let background = !running && self.is_background_app(&app_id);
            let icon = self
                .app_index(&app_id)
                .and_then(|idx| self.app_icon_at(idx, cell.icon.width as i32))
                .or_else(|| {
                    chrome::PINNED_APPS
                        .iter()
                        .find(|(id, _, _)| *id == app_id)
                        .and_then(|(_, _, icon)| self.dock_icon(icon, cell.icon.width as i32))
                });
            let motion = self.docks[dock_index].motion.sample(
                DockAction::App(index),
                &app_id,
                now,
                theme.reduce_motion,
            );
            if let Some((drag_idx, pointer, axis_offset)) = active_drag
                && drag_idx == index
            {
                let mut slot_hint = SceneNode::new(ids.next(), region_rect(cell.region));
                slot_hint.radius = 12.0 * layout.ratio;
                slot_hint.fill = Some(Fill::Solid(scale_alpha(theme.accent_soft, 0.45)));
                slot_hint.stroke = Some(Stroke::new(scale_alpha(theme.accent, 0.55), 1.5));
                root.children.push(slot_hint);

                let horizontal = layout.edge == aurora_common::settings::DockPosition::Bottom;
                let first = layout.apps.first().unwrap().region;
                let last = layout.apps.last().unwrap().region;
                let mut floating = cell.clone();
                if horizontal {
                    let target_x =
                        (pointer.0 - axis_offset - cell.region.width / 2.0).clamp(first.x, last.x);
                    let dx = target_x - cell.region.x;
                    floating.region.x += dx;
                    floating.icon.x += dx;
                } else {
                    let target_y =
                        (pointer.1 - axis_offset - cell.region.height / 2.0).clamp(first.y, last.y);
                    let dy = target_y - cell.region.y;
                    floating.region.y += dy;
                    floating.icon.y += dy;
                }
                dragged_overlay = Some((
                    floating,
                    icon,
                    name,
                    running,
                    background,
                    focused,
                    CellMotion {
                        hover: 1.0,
                        press: 0.0,
                        drop: 0.65,
                        drop_active: true,
                        launch: motion.launch,
                        launch_bounce: 0.0,
                    },
                    index,
                ));
            } else {
                push_dock_cell(
                    &mut root,
                    &mut ids,
                    cell,
                    icon,
                    &name,
                    running,
                    background,
                    focused,
                    motion,
                    &layout,
                    &theme,
                    format!("dock.app.{index}"),
                );
            }
            regions.push((cell.region, DockAction::App(index)));
        }

        // Bottom group: settings and trash.
        for (index, cell) in layout.bottom.iter().enumerate() {
            let (icon_name, name, action, sem_label) = if index == 0 && layout.bottom.len() == 2 {
                (
                    "settings",
                    l10n::t(l10n::Key::DockSettings),
                    DockAction::Settings,
                    "dock.settings",
                )
            } else {
                let trash_icon = if trash_has_items() {
                    "trash-full"
                } else {
                    "trash"
                };
                (
                    trash_icon,
                    l10n::t(l10n::Key::DockTrash),
                    DockAction::Trash,
                    "dock.trash",
                )
            };
            let running = action == DockAction::Settings
                && self.running_app(chrome::DOCK_SETTINGS_ID).is_some();
            let focused = action == DockAction::Settings
                && self
                    .app_windows(chrome::DOCK_SETTINGS_ID)
                    .any(|window| window.active);
            let icon = self.dock_icon(icon_name, cell.icon.width as i32);
            let motion = self.docks[dock_index].motion.sample(
                action,
                chrome::DOCK_SETTINGS_ID,
                now,
                theme.reduce_motion,
            );
            push_dock_cell(
                &mut root,
                &mut ids,
                cell,
                icon,
                &name,
                running,
                false,
                focused,
                motion,
                &layout,
                &theme,
                sem_label.to_string(),
            );
            regions.push((cell.region, action));
        }

        if let Some((floating, icon, name, running, background, focused, motion, index)) =
            dragged_overlay
        {
            push_dock_cell(
                &mut root,
                &mut ids,
                &floating,
                icon,
                &name,
                running,
                background,
                focused,
                motion,
                &layout,
                &theme,
                format!("dock.app.{index}"),
            );
        }
        if let Some((cell, _)) = regions.iter().find(|(_, action)| Some(*action) == keyboard) {
            dump_region("dock.focus", *cell);
            push_control_highlight(
                &mut root,
                &mut ids,
                region_rect(*cell),
                12. * layout.ratio,
                false,
                true,
                theme.accent,
                theme.card_hover(),
            );
        }
        // Hover tooltip (`.dock-app::after`) in the transparent strip.
        if active_drag.is_none()
            && self.app_menu.is_none()
            && !window_list_open
            && let Some(action) = hover
            && !self
                .dock_app_id(action)
                .is_some_and(|id| self.app_windows(id).nth(1).is_some())
            && let Some(name) = self.dock_hover_label(action)
            && let Some((cell, _)) = regions.iter().find(|(_, target)| *target == action)
        {
            let tip_style = TextStyle::new(11., 16., "Inter");
            let text_w = self
                .ribbon_text
                .engine()
                .measure_styled(&name, tip_style)
                .ceil();
            let tooltip_w = (text_w as f64 + 18.0)
                .min(TOOLTIP_SPACE as f64 - 12.0)
                .round() as i32;
            let tooltip_h = 26;
            let mut tip = SceneNode::new(
                ids.next(),
                region_rect(layout.tooltip(*cell, tooltip_w, tooltip_h)),
            );
            tip.radius = 7.;
            tip.fill = Some(Fill::Solid(palette.launcher_bg.as_rgba()));
            tip.stroke = Some(Stroke::new(palette.glass_border.as_rgba(), 1.0));
            let mut lbl = SceneNode::new(
                ids.next(),
                SceneRect::xywh(9, 0, (tooltip_w - 18).max(1), tooltip_h),
            );
            lbl.label = Some(
                SceneLabel::new(name, tip_style)
                    .color(palette.text.as_rgba())
                    .single_line()
                    .vertical_center(),
            );
            tip.children.push(lbl);
            root.children.push(tip);
        }

        let fullscreen_fade = self.chrome_opacity(&self.docks[dock_index].output);
        let expose = self
            .dock_windows
            .as_ref()
            .is_some_and(|m| m.exposing(&self.docks[dock_index].output));
        let fade = if expose {
            0.
        } else {
            fullscreen_fade * self.docks[dock_index].reveal.position()
        };
        if let Some(a) = &self.docks[dock_index].acrylic {
            a.set_enabled(i32::from(
                !expose && !self.settings.opaque_panels() && fade > 0.,
            ));
        }
        self.docks[dock_index].regions = regions;
        let fonts = self.ribbon_text.engine();
        let dock = &mut self.docks[dock_index];
        let effects = dock.feedback.effects(&theme, [layout.orb.background()]);
        submit_with_effects(
            &dock.surface,
            &mut dock.pool,
            fonts,
            &theme,
            &root,
            (width, height),
            fade,
            effects,
        )
    }

    /// Draw the right-click application context menu via `aurora-scene` + Skia.
    pub(super) fn draw_app_menu(&mut self) -> Result<()> {
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let focus_color = theme.focus;
        let opaque_panels = self.settings.opaque_panels();
        let pinned_ids = Self::dock_pins(&self.settings);

        let Some(menu) = self.app_menu.as_ref().filter(|menu| menu.configured) else {
            return Ok(());
        };
        let surf_w = menu.size.0 as i32;
        let surf_h = menu.size.1 as i32;
        let (x, y) = (menu.region.x as i32, menu.region.y as i32);
        let w = menu.region.width as i32;
        let h = menu.region.height as i32;
        let inset = chrome::APP_MENU_INSET;
        let row_h = chrome::app_menu_row_height(menu.scale);
        let scale = menu.scale;
        let selected = menu.selected;
        let keyboard_focus = menu.keyboard_focus;
        let pinned = pinned_ids
            .iter()
            .any(|id| id.eq_ignore_ascii_case(&menu.id));
        let pin = if pinned {
            l10n::Key::AppMenuUnpin
        } else {
            l10n::Key::AppMenuPin
        };
        let labels: Vec<(i32, bool, l10n::Key)> = [l10n::Key::AppMenuOpen, pin]
            .into_iter()
            .chain(menu.removal.is_some().then_some(l10n::Key::AppMenuRemove))
            .chain(menu.has_develop().then_some(l10n::Key::AppMenuDevelop))
            .chain(menu.quit.then_some(l10n::Key::AppMenuQuit))
            .enumerate()
            .map(|(index, key)| (menu.row_y(index) - y, menu.quit_row() == Some(index), key))
            .collect();
        let danger_fg: [u8; 4] = if theme.dark {
            [0xFF, 0x6B, 0x6B, 255]
        } else {
            [0xB8, 0x28, 0x28, 255]
        };
        let danger_bg: [u8; 4] = if theme.dark {
            [0xFF, 0x6B, 0x6B, 31]
        } else {
            [0xB8, 0x28, 0x28, 26]
        };

        // `.app-menu` rounded 10 px strong glass card laid out with `taffy` Flex.
        use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};
        let style = TextStyle::new(11.0 * scale, 16.0 * scale, "Inter");
        let mut card = E::column()
            .name("app.menu")
            .size(w as f32, h as f32)
            .p(inset as f32)
            .radius(10.0)
            .bg(palette.launcher_bg.as_rgba())
            .border(palette.glass_border.as_rgba(), 1.0)
            .absolute()
            .inset(Some(y as f32), None, None, Some(x as f32));

        let mut focus_dump_idx: Option<usize> = None;
        for (index, (_row_y, is_quit, label_key)) in labels.into_iter().enumerate() {
            if is_quit {
                card = card.child(
                    E::column()
                        .w_full()
                        .h(chrome::MENU_SEPARATOR_HEIGHT as f32)
                        .px(4.0)
                        .justify_content(LayoutJustify::CENTER)
                        .child(E::box_().w_full().h(1.0).bg(palette.hairline.as_rgba())),
                );
            }
            let is_selected = selected == Some(index);
            let mut row = E::row()
                .name(format!("row.{index}"))
                .w_full()
                .h(row_h as f32)
                .px(8.0)
                .radius(6.0)
                .align_items(LayoutAlignItems::CENTER)
                .interactive();
            let text_color = if is_selected {
                let accent = palette.accent;
                row = row.bg(if is_quit {
                    danger_bg
                } else {
                    [accent.r(), accent.g(), accent.b(), 36]
                });
                if keyboard_focus {
                    row = row.border(focus_color, 2.0);
                    focus_dump_idx = Some(index);
                }
                if is_quit { danger_fg } else { accent.as_rgba() }
            } else if is_quit {
                danger_fg
            } else {
                palette.text.as_rgba()
            };
            row = row.child(
                E::label(
                    SceneLabel::new(l10n::t(label_key), style)
                        .color(text_color)
                        .single_line()
                        .vertical_center(),
                )
                .flex_1()
                .min_w(1.0)
                .h_full(),
            );
            card = card.child(row);
        }

        let root_el = E::box_()
            .size(surf_w as f32, surf_h as f32)
            .relative()
            .semantics(Semantics {
                role: "menu".into(),
                label: "app-menu".into(),
                disabled: false,
            })
            .child(card);
        let fonts = self.ribbon_text.engine();
        let out = layout_to_scene(root_el, surf_w, surf_h, Some(fonts));
        if let Some(idx) = focus_dump_idx
            && let Some(r) = out.rect(&format!("row.{idx}"))
        {
            dump_region(
                "launcher.menu.focus",
                Region::new(r.left, r.top, r.width(), r.height()),
            );
        }

        let Some(menu) = self.app_menu.as_mut() else {
            return Ok(());
        };
        if let Some(acrylic) = &menu.acrylic {
            acrylic.set_enabled(i32::from(!opaque_panels));
        }
        let controls = (0..menu.row_count())
            .filter_map(|row| {
                out.rect(&format!("row.{row}"))
                    .map(|r| Region::new(r.left, r.top, r.width(), r.height()).custom())
            })
            .collect::<Vec<_>>();
        submit_with_effects(
            &menu.surface,
            &mut menu.pool,
            fonts,
            &theme,
            &out.root,
            (surf_w, surf_h),
            1.0,
            menu.feedback.effects(&theme, controls),
        )
    }

    /// Draw the dimming veil behind the Smart Centre via `aurora-scene` + Skia.
    pub(super) fn draw_veil(&mut self) -> Result<()> {
        let Some(veil) = self.veil.as_ref() else {
            return Ok(());
        };
        if !veil.configured {
            return Ok(());
        }
        let width = veil.width.max(1) as i32;
        let height = veil.height.max(1) as i32;
        let alpha = veil.appear.position().clamp(0.0, 1.0);
        let theme = aurora_common::theme::Theme::from(&self.settings);

        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, width, height));
        root.fill = Some(Fill::Solid([
            0x02,
            0x05,
            0x06,
            (0.28 * 255.0 * alpha).round() as u8,
        ]));
        let fonts = self.ribbon_text.engine();
        let Some(veil) = self.veil.as_mut() else {
            return Ok(());
        };
        submit_scene(
            &veil.surface,
            &mut veil.pool,
            fonts,
            &theme,
            &root,
            (width, height),
            1.0,
        )
    }

    /// Draw the fullscreen exit capsule (`.app-fs-chip`) via `aurora-scene` + Skia.
    pub(super) fn draw_chip(&mut self, name: &str) -> Result<()> {
        let entry = &self.fullscreen_outputs[name];
        let (Some(chip), Some(window)) = (&entry.chip, &entry.window) else {
            return Ok(());
        };
        let (width, height) = (chip.width.max(1) as i32, chip.height.max(1) as i32);
        let app_id = window.app_id.clone();
        let title = window.title.clone();
        let appear = chip.appear.position().clamp(0.0, 1.0);
        let chrome_vis = (1.0 - entry.chrome_fade.position()).clamp(0.0, 1.0);
        let alpha = (appear * chrome_vis).clamp(0.0, 1.0);
        let theme = aurora_common::theme::Theme::from(&self.settings);
        if alpha <= 0.001 {
            let empty = SceneNode::new(1, SceneRect::xywh(0, 0, width, height));
            let fonts = self.ribbon_text.engine();
            let chip = self
                .fullscreen_outputs
                .get_mut(name)
                .and_then(|entry| entry.chip.as_mut())
                .expect("fullscreen chip still exists");
            chip.feedback = aurora_ui::Feedback::default();
            chip.dirty = false;
            return submit_scene(
                &chip.surface,
                &mut chip.pool,
                fonts,
                &theme,
                &empty,
                (width, height),
                0.0,
            );
        }

        let layout = chrome::fullscreen_chip_layout();
        let palette = self.palette();
        let drop = ((1.0 - appear) * -6.0).round() as i32;
        let icon = chrome::PINNED_APPS
            .iter()
            .find(|(id, _, _)| *id == app_id)
            .and_then(|(_, _, icon)| self.dock_icon(icon, chrome::FS_ICON));
        let chip = self
            .fullscreen_outputs
            .get_mut(name)
            .and_then(|entry| entry.chip.as_mut())
            .expect("fullscreen chip still exists");
        chip.feedback.sample(theme.reduce_motion);
        let exit_hover = chip.feedback.opacity(layout.exit);
        let ai_hover = chip.feedback.opacity(layout.ai);

        // `.app-fs-chip` laid out via `taffy` Flex directly outputting `SceneNode`.
        use aurora_ui::flex::{Element as E, LayoutAlignItems, layout_to_scene};
        let mut icon_el = E::box_()
            .size(chrome::FS_ICON as f32, chrome::FS_ICON as f32)
            .radius(5.0)
            .flex_shrink(0.0);
        if let Some(img) = icon {
            icon_el.image = Some(rgba_icon(&img));
        } else {
            icon_el = icon_el.bg(palette.accent.as_rgba());
        }
        let label = if title.is_empty() {
            chrome::app_display_name(&app_id)
        } else {
            title
        };
        let exit_btn = E::row()
            .name("chip.exit")
            .size(chrome::FS_EXIT_W as f32, chrome::FS_BUTTON_H as f32)
            .padding(0.0, 3.0, 0.0, 5.0)
            .radius(5.0)
            .bg(if exit_hover > 0.01 {
                theme.card_hover()
            } else {
                palette.button.as_rgba()
            })
            .align_items(LayoutAlignItems::CENTER)
            .interactive()
            .flex_shrink(0.0)
            .child(
                E::label(
                    SceneLabel::new("Esc", TextStyle::new(7.5, 10.0, "Inter"))
                        .color(palette.tertiary.as_rgba())
                        .single_line()
                        .vertical_center(),
                )
                .size(20.0, chrome::FS_BUTTON_H as f32)
                .flex_shrink(0.0),
            )
            .child(
                E::label(
                    SceneLabel::new(
                        l10n::t(l10n::Key::ExitFullscreen),
                        TextStyle::new(9.0, 12.0, "Inter"),
                    )
                    .color(palette.secondary.as_rgba())
                    .single_line()
                    .vertical_center(),
                )
                .flex_1()
                .min_w(1.0)
                .h_full(),
            );
        let ai_btn = E::label(
            SceneLabel::new("AI", TextStyle::new(9.0, 12.0, "Inter"))
                .color(palette.text.as_rgba())
                .align(TextAlign::Center)
                .single_line()
                .vertical_center(),
        )
        .name("chip.ai")
        .size(chrome::FS_AI_W as f32, chrome::FS_BUTTON_H as f32)
        .radius(5.0)
        .bg(if ai_hover > 0.01 {
            theme.card_hover()
        } else {
            palette.card.as_rgba()
        })
        .interactive()
        .flex_shrink(0.0);

        let capsule = E::row()
            .size(width as f32, height as f32)
            .padding(
                0.0,
                chrome::FS_PAD_RIGHT as f32,
                0.0,
                chrome::FS_PAD_LEFT as f32,
            )
            .gap(chrome::FS_GAP as f32)
            .align_items(LayoutAlignItems::CENTER)
            .radius(chrome::FS_CHIP_RADIUS)
            .bg(palette.launcher_bg.as_rgba())
            .border(palette.glass_border.as_rgba(), 1.0)
            .absolute()
            .inset(Some(drop as f32), None, None, Some(0.0))
            .child(icon_el)
            .child(
                E::label(
                    SceneLabel::new(
                        label,
                        TextStyle::new(CHIP_TITLE_FONT, CHIP_TITLE_LINE, "Inter")
                            .weight(WEIGHT_LABEL),
                    )
                    .color(palette.text.as_rgba())
                    .single_line()
                    .vertical_center(),
                )
                .size(chrome::FS_TITLE_W as f32, height as f32)
                .flex_shrink(0.0),
            )
            .child(
                E::label(
                    SceneLabel::new(
                        l10n::t(l10n::Key::Fullscreen),
                        TextStyle::new(9.0, 12.0, "Inter"),
                    )
                    .color(palette.tertiary.as_rgba())
                    .single_line()
                    .vertical_center(),
                )
                .size(chrome::FS_SUB_W as f32, height as f32)
                .flex_shrink(0.0),
            )
            .child(exit_btn)
            .child(
                E::box_()
                    .size(chrome::FS_SEPARATOR_W as f32, 14.0)
                    .bg(palette.hairline.as_rgba())
                    .flex_shrink(0.0),
            )
            .child(ai_btn);

        let root_el = E::box_()
            .size(width as f32, height as f32)
            .relative()
            .child(capsule);
        let fonts = self.ribbon_text.engine();
        let out = layout_to_scene(root_el, width, height, Some(fonts));
        let chip = self
            .fullscreen_outputs
            .get_mut(name)
            .and_then(|entry| entry.chip.as_mut())
            .expect("fullscreen chip still exists");
        chip.buttons = vec![(layout.exit, ChipAction::Exit), (layout.ai, ChipAction::Ai)];
        chip.dirty = false;
        submit_with_effects(
            &chip.surface,
            &mut chip.pool,
            fonts,
            &theme,
            &out.root,
            (width, height),
            alpha,
            chip.feedback
                .effects(&theme, chip.buttons.iter().map(|(r, _)| r.background())),
        )
    }
}

#[derive(Default)]
pub(super) struct Motion {
    cells: Vec<(DockAction, DockSpring, DockSpring)>,
    drop_target: Option<DockAction>,
    drop_springs: Vec<(DockAction, DockSpring)>,
    launch_hops: Vec<(String, Spring)>,
    pub(super) launching: Option<(String, Instant)>,
    last_step: Option<Instant>,
}

/// Analytic `TACTILE` spring channel for one Dock cell's hover or press state
/// (`Motion Spec v2` §4.2: interruptible with velocity preservation).
struct DockSpring {
    spring: Spring,
    target: bool,
}

impl Default for DockSpring {
    fn default() -> Self {
        Self {
            spring: Spring::new(SpringConfig::TACTILE, 0.0),
            target: false,
        }
    }
}

impl DockSpring {
    fn set_target(&mut self, active: bool, reduce: bool) {
        if self.target == active {
            return;
        }
        self.target = active;
        let to = if active { 1.0 } else { 0.0 };
        if reduce {
            self.spring.snap_to(to);
        } else {
            self.spring.set_target(to);
        }
    }

    fn step(&mut self, dt: f32, reduce: bool) -> f32 {
        let to = if self.target { 1.0 } else { 0.0 };
        if reduce {
            self.spring.snap_to(to);
            return to;
        }
        if !self.spring.is_settled() && dt > 0.0 {
            self.spring.step(dt);
        }
        self.spring.position()
    }

    fn is_settled(&self) -> bool {
        self.spring.is_settled()
    }
}

struct CellMotion {
    hover: f32,
    press: f32,
    drop: f32,
    drop_active: bool,
    launch: Option<f32>,
    launch_bounce: f32,
}

impl Motion {
    pub(super) fn set_drop_target(&mut self, action: Option<DockAction>, reduce: bool) -> bool {
        if self.drop_target == action {
            return false;
        }
        let now = Instant::now();
        self.advance_to(now, reduce);
        self.drop_target = action;
        if let Some(a) = action
            && !self.drop_springs.iter().any(|(existing, _)| *existing == a)
        {
            self.drop_springs.push((
                a,
                DockSpring {
                    spring: Spring::new(SpringConfig::BOUNCY, 0.0),
                    target: false,
                },
            ));
        }
        for (a, s) in &mut self.drop_springs {
            s.set_target(action == Some(*a), reduce);
        }
        true
    }

    pub(super) fn target(&mut self, action: Option<DockAction>, press: bool, reduce: bool) {
        let now = Instant::now();
        self.advance_to(now, reduce);
        if let Some(a) = action
            && a != DockAction::Launcher
            && !self.cells.iter().any(|c| c.0 == a)
        {
            self.cells
                .push((a, DockSpring::default(), DockSpring::default()));
        }
        for (a, h, p) in &mut self.cells {
            let tr = if press { p } else { h };
            tr.set_target(action == Some(*a), reduce);
        }
    }

    /// Trigger a `BOUNCY` spring launch hop for `app_id` (`Motion Spec v2` §4.2).
    pub(super) fn trigger_launch(&mut self, app_id: &str, reduce: bool) {
        self.launching = Some((app_id.to_owned(), Instant::now()));
        if reduce {
            return;
        }
        let mut hop = Spring::new(SpringConfig::BOUNCY, 0.0);
        hop.set_target(0.0);
        // Upward/outward impulse along the dock normal; BOUNCY overshoots and settles cleanly.
        hop.set_velocity(7.5);
        if let Some((_, existing)) = self.launch_hops.iter_mut().find(|(id, _)| id == app_id) {
            *existing = hop;
        } else {
            self.launch_hops.push((app_id.to_owned(), hop));
        }
    }

    fn advance_to(&mut self, now: Instant, reduce: bool) {
        let dt = self
            .last_step
            .replace(now)
            .map_or(0.0, |prev| {
                now.saturating_duration_since(prev).as_secs_f32()
            })
            .min(0.05);
        if dt <= 0.0 && !reduce {
            return;
        }
        for (_, h, p) in &mut self.cells {
            h.step(dt, reduce);
            p.step(dt, reduce);
        }
        for (_, d) in &mut self.drop_springs {
            d.step(dt, reduce);
        }
        self.drop_springs.retain(|(a, d)| {
            self.drop_target == Some(*a) || !d.is_settled() || d.spring.position() > 0.001
        });
        for (_, hop) in &mut self.launch_hops {
            if reduce {
                hop.snap_to(0.0);
            } else if !hop.is_settled() {
                hop.step(dt);
            }
        }
        self.launch_hops.retain(|(_, hop)| !hop.is_settled());
        if !self.animating(reduce) {
            self.last_step = None;
        }
    }

    pub(super) fn animating(&self, reduce: bool) -> bool {
        (!reduce && (self.launching.is_some() || !self.launch_hops.is_empty()))
            || self
                .cells
                .iter()
                .any(|(_, h, p)| !h.is_settled() || !p.is_settled())
            || self.drop_springs.iter().any(|(_, d)| !d.is_settled())
    }

    fn sample(&mut self, action: DockAction, id: &str, now: Instant, reduce: bool) -> CellMotion {
        self.advance_to(now, reduce);
        let (hover, press) = self
            .cells
            .iter()
            .find(|c| c.0 == action)
            .map_or((0., 0.), |(_, h, p)| {
                (h.spring.position(), p.spring.position())
            });
        let drop = self
            .drop_springs
            .iter()
            .find(|(a, _)| *a == action)
            .map_or(0.0, |(_, d)| d.spring.position().max(0.0));
        let drop_active = self.drop_target == Some(action);
        let launch = self
            .launching
            .as_ref()
            .filter(|(app, _)| app == id && action != DockAction::Trash)
            .map(|(_, start)| {
                if reduce {
                    1.
                } else {
                    0.675
                        + 0.325
                            * (now.duration_since(*start).as_secs_f32() * std::f32::consts::PI
                                / 0.9)
                                .cos()
                }
            });
        let launch_bounce = if reduce || action == DockAction::Trash {
            0.0
        } else {
            self.launch_hops
                .iter()
                .find(|(app, _)| app == id)
                .map_or(0.0, |(_, hop)| hop.position().max(-0.25))
        };
        CellMotion {
            hover,
            press,
            drop,
            drop_active,
            launch,
            launch_bounce,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_dock_cell(
    root: &mut SceneNode,
    ids: &mut IdGen,
    cell: &chrome::DockCell,
    icon: Option<IconImage>,
    name: &str,
    running: bool,
    background: bool,
    focused: bool,
    motion: CellMotion,
    layout: &chrome::DockLayout,
    theme: &aurora_common::theme::Theme,
    semantic_label: String,
) {
    let mut cell_node = SceneNode::new(ids.next(), region_rect(cell.region));
    cell_node.interactive = true;
    let is_trash = semantic_label == "dock.trash";
    cell_node.semantics = Some(Semantics {
        role: "button".into(),
        label: semantic_label,
        disabled: false,
    });
    use aurora_common::settings::DockPosition::*;
    let r = layout.ratio;
    cell_node.radius = 12. * r;
    cell_node.opacity = (1. - 0.16 * motion.press.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    if motion.drop_active || motion.drop > 0.02 {
        let strength = if theme.reduce_motion && motion.drop_active {
            1.0
        } else {
            motion.drop.clamp(0.0, 1.0)
        };
        cell_node.fill = Some(Fill::Solid(scale_alpha(
            theme.accent_soft,
            strength.max(0.35),
        )));
        cell_node.stroke = Some(Stroke::new(scale_alpha(theme.accent, strength), 2.0));
    } else if focused {
        cell_node.fill = Some(Fill::LinearGradient {
            angle_deg: 145.,
            stops: vec![
                GradientStop::new(0., theme.card_hover()),
                GradientStop::new(1., theme.accent_soft),
            ],
        });
    } else if motion.hover > 0.005 {
        cell_node.fill = Some(Fill::Solid(scale_alpha(
            theme.card_hover(),
            motion.hover.clamp(0.0, 1.0),
        )));
    }
    if let Some(alpha) = motion.launch {
        cell_node.stroke = Some(Stroke::new(scale_alpha(theme.accent, alpha), 2.));
    }
    let lift = if theme.reduce_motion {
        0.
    } else {
        motion.hover.max(motion.drop)
    };
    let drop_scale = if theme.reduce_motion {
        0.
    } else if is_trash {
        0.14 * motion.drop
    } else {
        0.10 * motion.drop
    };
    let zoom = if theme.reduce_motion {
        1.
    } else {
        (1. + 0.06 * lift * (1. - motion.press.clamp(0.0, 1.0)) - 0.08 * motion.press
            + 0.04 * motion.launch_bounce
            + drop_scale)
            .clamp(0.85, 1.22)
    };
    let size = (cell.icon.width * f64::from(zoom)).round().max(1.) as i32;
    let inset = (cell.icon.width - f64::from(size)) / 2.;
    let shift = f64::from(2.2 * lift + 4.5 * motion.launch_bounce);
    let (dx, dy) = match layout.edge {
        Left => (shift, 0.),
        Right => (-shift, 0.),
        Bottom => (0., -shift),
    };
    let ix = (cell.icon.x - cell.region.x + inset + dx).round() as i32;
    let iy = (cell.icon.y - cell.region.y + inset + dy).round() as i32;
    let mut icon_node = SceneNode::new(ids.next(), SceneRect::xywh(ix, iy, size, size));
    icon_node.radius = 11. * r * zoom;
    match icon {
        Some(img) => {
            icon_node.image = Some(rgba_icon(&img));
        }
        None => {
            let tint = TILE_TINTS[icon_tint(name)];
            icon_node.fill = Some(Fill::Solid([tint.0, tint.1, tint.2, 255]));
            let initial = name
                .chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string();
            icon_node.label = Some(
                SceneLabel::new(
                    initial,
                    TextStyle::new((size as f32 * 0.42).max(8.0), size as f32 * 0.55, "Inter")
                        .weight(WEIGHT_LABEL),
                )
                .color([255, 255, 255, 255])
                .align(TextAlign::Center)
                .single_line()
                .vertical_center(),
            );
        }
    }
    cell_node.children.push(icon_node);

    // dock-v2.css .run-dot sits outside the rounded cell's clip.
    if running || background {
        let (w, h) = if focused {
            (3, 18)
        } else if background {
            (6, 6)
        } else {
            (5, 5)
        };
        let d = cell.region.width as i32;
        let mid = (d - h) / 2;
        let cell_rect = region_rect(cell.region);
        let (x, y) = (cell_rect.left, cell_rect.top);
        let rect = match layout.edge {
            Left => SceneRect::xywh(x - 5, y + mid, w, h),
            Right => SceneRect::xywh(x + d + 5 - w, y + mid, w, h),
            Bottom => SceneRect::xywh(x + mid, y + d + 5 - w, h, w),
        };
        let mut dot = SceneNode::new(ids.next(), rect);
        dot.radius = w as f32 / 2.;
        if background {
            dot.stroke = Some(Stroke::new(theme.accent, 1.5));
        } else {
            dot.fill = Some(Fill::Solid(theme.accent));
        }
        dot.opacity = cell_node.opacity;
        root.children.push(dot);
    }
    root.children.push(cell_node);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_release_reverses_from_the_current_scale_and_settles() {
        // Mid-flight reversal preserves position & velocity without jumping.
        let mut tr = DockSpring::default();
        tr.set_target(true, false);
        let halfway = tr.step(0.035, false);
        assert!((0.0..1.0).contains(&halfway), "halfway={halfway}");
        tr.set_target(false, false);
        assert_eq!(tr.spring.position(), halfway);
        for _ in 0..80 {
            tr.step(0.016, false);
        }
        assert!(tr.is_settled());
        assert_eq!(tr.spring.position(), 0.0);

        // Full press -> release exhibits TACTILE (bounce=0.12) gentle overshoot.
        tr.spring.snap_to(1.0);
        tr.target = true;
        tr.set_target(false, false);
        let mut min_val = 1.0_f32;
        for _ in 0..100 {
            min_val = min_val.min(tr.step(0.008, false));
        }
        assert!(
            min_val < 0.0,
            "expected gentle TACTILE release overshoot, min={min_val}"
        );
        assert!(tr.is_settled());
        assert_eq!(tr.spring.position(), 0.0);

        // reduce_motion snaps immediately without animating.
        tr.set_target(true, true);
        assert!(tr.is_settled());
        assert_eq!(tr.spring.position(), 1.0);
        tr.set_target(false, true);
        assert!(tr.is_settled());
        assert_eq!(tr.spring.position(), 0.0);
    }

    #[test]
    fn dock_scene_matches_prototype_pill_width_and_semantics() {
        let settings = aurora_common::settings::Settings::default();
        let theme = aurora_common::theme::Theme::from(&settings);
        let layout = chrome::dock_layout(5, true);
        let mut ids = IdGen(2);
        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, METRICS.dock_w, layout.height));
        let mut orb = SceneNode::new(ids.next(), region_rect(layout.orb));
        orb.radius = 13.0;
        orb.fill = Some(orb_gradient());
        orb.semantics = Some(Semantics {
            role: "button".into(),
            label: "dock.launcher".into(),
            disabled: false,
        });
        root.children.push(orb);

        let snap = root.snapshot(&theme);
        let json: serde_json::Value = serde_json::from_str(&snap.layout_json().unwrap()).unwrap();
        let orb_json = json
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["semantics"]["label"] == "dock.launcher")
            .expect("dock.launcher in layout JSON");
        assert_eq!(
            orb_json["bounds"]["right"].as_i64().unwrap()
                - orb_json["bounds"]["left"].as_i64().unwrap(),
            44
        );
        assert_eq!(
            orb_json["bounds"]["bottom"].as_i64().unwrap()
                - orb_json["bounds"]["top"].as_i64().unwrap(),
            44
        );
    }
}
