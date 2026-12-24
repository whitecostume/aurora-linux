use super::*;
use aurora_text::{RasterSurface, WEIGHT_LABEL, WEIGHT_TITLE};

use crate::l10n;

// `prototype.html` .switcher, .switcher-card and .switcher-preview.
const CARD_WIDTH: i32 = 196;
const CARD_HEIGHT: i32 = 144;
const GAP: i32 = 8;
const INSET: i32 = 19;
const PANEL_HEIGHT: i32 = 239;
const PREVIEW_WIDTH: i32 = 180;
const PREVIEW_HEIGHT: i32 = 102;

pub(super) struct Switcher {
    ids: Vec<u64>,
    selected: usize,
    output: usize,
    workspace: u32,
    progress: Spring,
    selection: Spring,
}

struct Layout {
    panel: Rectangle<i32, Logical>,
    first: usize,
    count: usize,
}

impl Layout {
    fn card(&self, slot: usize) -> Rectangle<i32, Logical> {
        Rectangle::new(
            self.panel.loc + Point::from((INSET + slot as i32 * (CARD_WIDTH + GAP), 49)),
            Size::from((CARD_WIDTH, CARD_HEIGHT)),
        )
    }
}

impl Switcher {
    fn new(ids: Vec<u64>, selected: usize, output: usize, workspace: u32, reduced: bool) -> Self {
        let mut progress = Spring::new(SpringConfig::SNAPPY, if reduced { 1.0 } else { 0.0 });
        if !reduced {
            progress.set_target(1.0);
        }
        Self {
            ids,
            selected,
            output,
            workspace,
            progress,
            selection: Spring::new(SpringConfig::SNAPPY, selected as f32),
        }
    }

    pub(super) fn step(&mut self, dt: f32, reduced: bool) {
        if reduced {
            self.snap();
        } else {
            self.progress.step(dt);
            self.selection.step(dt);
        }
    }

    pub(super) fn snap(&mut self) {
        self.progress.snap_to(1.0);
        self.selection.snap_to(self.selected as f32);
    }

    pub(super) fn animating(&self) -> bool {
        !self.progress.is_settled() || !self.selection.is_settled()
    }

    fn set_selected(&mut self, index: usize, reduced: bool) {
        self.selected = index;
        if reduced {
            self.selection.snap_to(index as f32);
        } else {
            self.selection.set_target(index as f32);
        }
    }
    fn layout(&self, output: Rectangle<i32, Logical>) -> Layout {
        let count = ((output.size.w - 48) / (CARD_WIDTH + GAP)).clamp(1, 5) as usize;
        let count = count.min(self.ids.len());
        let first = self
            .selected
            .saturating_sub(count / 2)
            .min(self.ids.len() - count);
        let width = 2 * INSET + count as i32 * CARD_WIDTH + (count as i32 - 1) * GAP;
        let panel = Rectangle::new(
            output.loc
                + Point::from((
                    (output.size.w - width) / 2,
                    (output.size.h - PANEL_HEIGHT) / 2,
                )),
            Size::from((width, PANEL_HEIGHT)),
        );
        Layout {
            panel,
            first,
            count,
        }
    }

    fn selected(&self) -> u64 {
        self.ids[self.selected]
    }
}

impl App {
    pub(super) fn remember_switcher_focus(&mut self, id: u64) {
        self.switcher_mru.retain(|current| *current != id);
        self.switcher_mru.push_front(id);
    }

    fn switcher_candidates(&self, output: usize) -> Vec<u64> {
        let mut ids: Vec<_> = self
            .windows
            .iter()
            .rev()
            .filter(|w| {
                w.output == output && w.workspace == self.active_workspace(output) && w.listed()
            })
            .map(|w| w.id)
            .collect();
        ids.sort_by_key(|id| {
            self.switcher_mru
                .iter()
                .position(|candidate| candidate == id)
                .unwrap_or(usize::MAX)
        });
        ids
    }

    pub(super) fn move_switcher(&mut self, backwards: bool) {
        let reduced = self.settings.reduce_motion;
        if let Some(switcher) = self.switcher.as_mut() {
            let offset = if backwards { switcher.ids.len() - 1 } else { 1 };
            let next = (switcher.selected + offset) % switcher.ids.len();
            switcher.set_selected(next, reduced);
        } else {
            let active = self.active_window().map(|w| (w.id, w.output));
            let output = active.map_or_else(
                || {
                    self.layout
                        .output_for_position(self.pointer_location.to_i32_round())
                },
                |(_, output)| output,
            );
            let ids = self.switcher_candidates(output);
            if ids.len() < 2 {
                return;
            }
            let selected = active
                .and_then(|(id, _)| ids.iter().position(|candidate| *candidate == id))
                .map_or(0, |index| {
                    (index + if backwards { ids.len() - 1 } else { 1 }) % ids.len()
                });
            let workspace = self.active_workspace(output);
            self.switcher = Some(Switcher::new(ids, selected, output, workspace, reduced));
            self.send_shell_event(ShellEvent::DismissOverlays);
            info!(output, "opening Alt+Tab switcher");
        }
        if let Some(switcher) = self.switcher.as_ref() {
            info!(selected = switcher.selected(), "Alt+Tab selection");
        }
        self.note_scene_change();
    }

    pub(super) fn finish_switcher(&mut self, activate: bool) {
        let Some(switcher) = self.switcher.take() else {
            return;
        };
        self.note_scene_change();
        if !activate || self.locked || switcher.workspace != self.active_workspace(switcher.output)
        {
            return;
        }
        let id = switcher.selected();
        if !self.switcher_candidates(switcher.output).contains(&id) {
            return;
        }
        if let Some(index) = self
            .fullscreen_window()
            .filter(|index| self.windows[*index].id != id)
        {
            self.set_fullscreen(index, false);
        }
        self.apply_shell_command(ShellCommand::Activate { id });
        info!(id, "Alt+Tab activated window");
    }

    pub(super) fn switcher_click(&mut self, location: Point<f64, Logical>) {
        let Some(switcher) = self.switcher.as_mut() else {
            return;
        };
        let output = self.layout.outputs[switcher.output].rect();
        let layout = switcher.layout(output);
        let point = location.to_i32_round();
        let choice = (0..layout.count).find(|slot| layout.card(*slot).contains(point));
        if let Some(slot) = choice {
            switcher.selected = layout.first + slot;
        }
        self.finish_switcher(choice.is_some());
    }

    pub(super) fn sync_switcher(&mut self) {
        let Some(switcher) = self.switcher.as_ref() else {
            return;
        };
        if switcher.workspace != self.active_workspace(switcher.output)
            || switcher.output >= self.layout.outputs.len()
        {
            self.finish_switcher(false);
            return;
        }
        let live = self.switcher_candidates(switcher.output);
        let switcher = self.switcher.as_mut().expect("switcher is open");
        let selected = switcher.selected();
        switcher.ids.retain(|id| live.contains(id));
        if switcher.ids.len() < 2 {
            self.finish_switcher(false);
        } else {
            let next = switcher
                .ids
                .iter()
                .position(|id| *id == selected)
                .unwrap_or_else(|| switcher.selected.min(switcher.ids.len() - 1));
            switcher.set_selected(next, self.settings.reduce_motion);
        }
    }
}

pub(super) struct Frame {
    output: Rectangle<i32, Logical>,
    panel: Rectangle<i32, Logical>,
    chrome: GlesTexture,
    thumbnails: Vec<(Rectangle<i32, Logical>, GlesTexture)>,
    scrim: Color32F,
    opacity: f32,
    grow: f32,
    backdrop: Option<GlesTexture>,
}

impl Frame {
    pub(super) fn prepare(app: &mut App, renderer: &mut GlesRenderer) -> Result<Option<Self>> {
        app.sync_switcher();
        let Some(switcher) = app.switcher.as_ref() else {
            return Ok(None);
        };
        let output = app.layout.outputs[switcher.output].rect();
        let layout = switcher.layout(output);
        let theme = Theme::from(&app.settings);
        let color =
            |value: [u8; 4]| aurora_text::TextColor::rgba(value[0], value[1], value[2], value[3]);
        let mut canvas = RasterSurface::new_transparent(layout.panel.size.w, layout.panel.size.h);
        let width = layout.panel.size.w as f32;
        let height = layout.panel.size.h as f32;
        canvas.fill_rounded_rect(0.0, 0.0, width, height, 18.0, color(theme.glass_strong));
        canvas.stroke_rounded_rect(0.0, 0.0, width, height, 18.0, color(theme.glass_border));
        let title = l10n::switcher_title_for(app.settings.language);
        app.text_renderer.draw_styled(
            &mut canvas,
            &title,
            INSET,
            INSET,
            width - 80.0,
            TextStyle::new(13.0, 18.0, "Inter").weight(WEIGHT_TITLE),
            color(theme.text),
        );
        if switcher.ids.len() > layout.count {
            let count = format!("{} / {}", switcher.selected + 1, switcher.ids.len());
            let style = TextStyle::new(9.0, 13.0, "JetBrains Mono");
            let count_width = app.text_renderer.measure_styled(&count, style).ceil() as i32;
            app.text_renderer.draw_styled(
                &mut canvas,
                &count,
                layout.panel.size.w - INSET - count_width,
                INSET + 2,
                count_width as f32 + 1.0,
                style,
                color(theme.text_2),
            );
        }
        let gliding = !app.settings.reduce_motion && !switcher.selection.is_settled();
        let mut thumbnails = Vec::new();
        for (slot, index) in (layout.first..layout.first + layout.count).enumerate() {
            let id = switcher.ids[index];
            let card = layout.card(slot);
            let local = card.loc - layout.panel.loc;
            let (x, y) = (local.x as f32, local.y as f32);
            let selected = !gliding && index == switcher.selected;
            let hover = card.contains(app.pointer_location.to_i32_round());
            let background = if selected {
                theme.accent_soft
            } else if hover {
                theme.card_hover()
            } else {
                theme.card()
            };
            canvas.fill_rounded_rect(
                x,
                y,
                CARD_WIDTH as f32,
                CARD_HEIGHT as f32,
                10.0,
                color(background),
            );
            canvas.stroke_rounded_rect(
                x,
                y,
                CARD_WIDTH as f32,
                CARD_HEIGHT as f32,
                10.0,
                color(if selected {
                    theme.accent
                } else {
                    theme.hairline
                }),
            );
            canvas.fill_rounded_rect(
                x + 8.0,
                y + 8.0,
                PREVIEW_WIDTH as f32,
                PREVIEW_HEIGHT as f32,
                6.0,
                color(theme.surface_2),
            );
            let Some(window) = app.windows.iter().find(|w| w.id == id) else {
                continue;
            };
            let (title, app_id) = (&window.title, &window.app_id);
            let preview = app.window_texture_cache.get(&id).cloned().or_else(|| {
                hidden_thumbnail(
                    renderer,
                    window.as_xdg()?,
                    theme,
                    app.control_glyphs.as_ref(),
                    (PREVIEW_WIDTH, PREVIEW_HEIGHT),
                )
            });
            if let Some(texture) = preview {
                let size = texture.size();
                let ratio = overview::fit_scale(PREVIEW_WIDTH, PREVIEW_HEIGHT, (size.w, size.h));
                let w = (size.w as f32 * ratio).round() as i32;
                let h = (size.h as f32 * ratio).round() as i32;
                thumbnails.push((
                    Rectangle::new(
                        card.loc
                            + Point::from((
                                8 + (PREVIEW_WIDTH - w) / 2,
                                8 + (PREVIEW_HEIGHT - h) / 2,
                            )),
                        Size::from((w, h)),
                    ),
                    texture,
                ));
            } else if let Some(icon) = App::app_icon_bitmap(app_id, 30) {
                canvas.blend_bitmap(&icon, local.x + 83, local.y + 44);
            }
            if let Some(icon) = App::app_icon_bitmap(app_id, 14) {
                canvas.blend_bitmap(&icon, local.x + 8, local.y + 119);
            }
            let label = app.text_renderer.rasterize_styled(
                if title.is_empty() { app_id } else { title },
                TextStyle::new(10.5, 15.0, "Inter").weight(WEIGHT_LABEL),
                theme.text,
                159.0,
            );
            canvas.blend_bitmap(&label, local.x + 29, local.y + 118);
        }
        // Smooth spring selection highlight while cycling cards with Tab.
        if gliding && layout.count > 0 {
            let slot_f = (switcher.selection.position() - layout.first as f32)
                .clamp(0.0, (layout.count - 1) as f32);
            let gx = INSET as f32 + slot_f * (CARD_WIDTH + GAP) as f32;
            canvas.fill_rounded_rect(
                gx,
                49.0,
                CARD_WIDTH as f32,
                CARD_HEIGHT as f32,
                10.0,
                color(theme.accent_soft),
            );
            canvas.stroke_rounded_rect(
                gx,
                49.0,
                CARD_WIDTH as f32,
                CARD_HEIGHT as f32,
                10.0,
                color(theme.accent),
            );
        }
        let footer_y = PANEL_HEIGHT - INSET - 15;
        let footer = TextStyle::new(9.0, 14.0, "Inter");
        let hint = l10n::switcher_release_for(app.settings.language);
        let cancel = aurora_i18n::common::switcher_cancel_for(app.settings.language);
        let kbd = TextStyle::new(8.5, 11.0, "JetBrains Mono");
        for (key, label, align_right) in [
            ("Alt", hint.as_str(), false),
            ("Esc", cancel.as_str(), true),
        ] {
            let key_width = app.text_renderer.measure_styled(key, kbd).ceil() as i32 + 10;
            let max_label = layout.panel.size.w / 2 - INSET - key_width - 9;
            let label_width =
                (app.text_renderer.measure_styled(label, footer).ceil() as i32).min(max_label);
            let left = if align_right {
                layout.panel.size.w - INSET - label_width - 5 - key_width
            } else {
                INSET
            };
            canvas.fill_rounded_rect(
                left as f32,
                footer_y as f32,
                key_width as f32,
                15.0,
                4.0,
                color(theme.card()),
            );
            canvas.stroke_rounded_rect(
                left as f32,
                footer_y as f32,
                key_width as f32,
                15.0,
                4.0,
                color(theme.hairline),
            );
            app.text_renderer.draw_styled(
                &mut canvas,
                key,
                left + 5,
                footer_y + 2,
                key_width as f32 - 8.0,
                kbd,
                color(theme.text_3),
            );
            app.text_renderer.draw_styled(
                &mut canvas,
                label,
                left + key_width + 5,
                footer_y,
                label_width as f32 + 1.0,
                footer,
                color(theme.text_2),
            );
        }
        let mut pixels = canvas.into_pixels();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            for channel in 0..3 {
                pixel[channel] = (u16::from(pixel[channel]) * u16::from(pixel[3]) / 255) as u8;
            }
        }
        let chrome = renderer
            .import_memory(
                &pixels,
                DrmFourcc::Abgr8888,
                Size::from((layout.panel.size.w, layout.panel.size.h)),
                false,
            )
            .map_err(|err| anyhow::anyhow!("uploading window switcher: {err}"))?;
        let p = if app.settings.reduce_motion {
            1.0
        } else {
            switcher.progress.position().clamp(0.0, 1.0)
        };
        let opacity = p;
        let grow = 0.98 + 0.02 * p;
        let scrim = if app.settings.dark {
            premul(2.0 / 255.0, 5.0 / 255.0, 6.0 / 255.0, 0.52 * opacity)
        } else {
            premul(232.0 / 255.0, 240.0 / 255.0, 236.0 / 255.0, 0.60 * opacity)
        };
        Ok(Some(Self {
            output,
            panel: layout.panel,
            chrome,
            thumbnails,
            scrim,
            opacity,
            grow,
            backdrop: None,
        }))
    }

    pub(super) fn blur(
        &mut self,
        app: &mut App,
        renderer: &mut GlesRenderer,
        scene: &GlesTexture,
        scale: f64,
    ) {
        if app.settings.reduce_transparency {
            return;
        }
        let region = self
            .output
            .to_physical_precise_round(scale)
            .to_logical(1)
            .to_buffer(
                1,
                Transform::Normal,
                &scene.size().to_logical(1, Transform::Normal),
            );
        match build_acrylic_blur(
            app,
            renderer,
            scene,
            region,
            effects::Filter {
                sigma: 8. * scale as f32,
                saturation: 1.,
            },
        ) {
            Ok(texture) => self.backdrop = Some(texture),
            Err(err) => debug!(%err, "switcher backdrop unavailable"),
        }
    }

    pub(super) fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        scale: f64,
        damage: &[Rectangle<i32, Physical>],
    ) -> Result<()> {
        if let Some(backdrop) = &self.backdrop {
            self.draw_texture(frame, backdrop, self.output, scale)?;
        }
        frame
            .draw_solid(
                self.output.to_physical_precise_round(scale),
                damage,
                self.scrim,
            )
            .map_err(|err| anyhow::anyhow!("drawing switcher scrim: {err}"))?;
        let centre = self.panel.loc + self.panel.size.to_point().downscale(2);
        let scale_panel = |region: Rectangle<i32, Logical>| {
            Rectangle::new(
                centre
                    + (region.loc - centre)
                        .to_f64()
                        .upscale(f64::from(self.grow))
                        .to_i32_round(),
                region
                    .size
                    .to_f64()
                    .upscale(f64::from(self.grow))
                    .to_i32_round(),
            )
        };
        self.draw_texture(frame, &self.chrome, scale_panel(self.panel), scale)?;
        for (region, texture) in &self.thumbnails {
            self.draw_texture(frame, texture, scale_panel(*region), scale)?;
        }
        Ok(())
    }

    fn draw_texture(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        texture: &GlesTexture,
        destination: Rectangle<i32, Logical>,
        scale: f64,
    ) -> Result<()> {
        let destination = destination.to_physical_precise_round(scale);
        frame
            .render_texture_from_to(
                texture,
                Rectangle::from_size(texture.size()).to_f64(),
                destination,
                &[Rectangle::from_size(destination.size)],
                &[],
                Transform::Normal,
                self.opacity,
                None,
                &[],
            )
            .map_err(|err| anyhow::anyhow!("drawing switcher texture: {err}"))
    }
}

pub(super) fn hidden_thumbnail(
    renderer: &mut GlesRenderer,
    window: &XdgWindow,
    theme: Theme,
    glyphs: Option<&ControlGlyphs>,
    bounds: (i32, i32),
) -> Option<GlesTexture> {
    let size = window.visual_frame_size();
    let scale = f64::from(overview::fit_scale(bounds.0, bounds.1, (size.w, size.h)));
    if size.w <= 0 || size.h <= 0 {
        return None;
    }
    let buffer = size
        .to_physical_precise_round(scale)
        .to_logical(1)
        .to_buffer(1, Transform::Normal);
    let mut texture = renderer.create_buffer(DrmFourcc::Argb8888, buffer).ok()?;
    render_window_texture(
        renderer,
        window,
        &mut texture,
        false,
        theme,
        glyphs,
        scale,
        None,
    )
    .ok()?;
    Some(texture)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_keep_the_delivered_size_on_an_offset_narrow_output() {
        let switcher = Switcher::new((1..=6).collect(), 5, 1, 0, true);
        let output = Rectangle::new(Point::from((1440, 0)), Size::from((800, 600)));
        let layout = switcher.layout(output);
        assert_eq!(layout.count, 3);
        assert_eq!(layout.first, 3);
        assert_eq!(layout.panel.size, Size::from((642, 239)));
        assert_eq!(layout.panel.loc, Point::from((1519, 180)));
        assert_eq!(layout.card(2).size, Size::from((196, 144)));
        assert_eq!(layout.card(2).loc, Point::from((1946, 229)));
        assert!(!switcher.animating());
    }

    #[test]
    fn switcher_springs_enter_and_reverse_selection_mid_flight() {
        let mut switcher = Switcher::new(vec![1, 2, 3, 4], 1, 0, 0, false);
        assert!(switcher.animating());
        switcher.set_selected(3, false);
        for _ in 0..4 {
            switcher.step(1. / 60., false);
        }
        let mid = switcher.selection.position();
        assert!(mid > 1.1 && mid < 2.9);
        // Reverse selection mid-flight without jumping.
        switcher.set_selected(0, false);
        assert_eq!(switcher.selection.position(), mid);
        for _ in 0..180 {
            switcher.step(1. / 60., false);
        }
        assert!(!switcher.animating());
        assert_eq!(switcher.selection.position().round() as i32, 0);
        assert!((switcher.progress.position() - 1.0).abs() < 0.01);
    }
}
