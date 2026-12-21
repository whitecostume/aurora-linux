//! Full-screen Studio application launcher and unified search surface.
//!
//! Every visible element (header orb, title, search field, category chips,
//! recent cards, application grid, icons, search results, AI fallback card,
//! pagination and footer) is recorded into an `aurora_scene::Node` tree and
//! rasterized by Skia. Open/close transitions composite a cached Skia snapshot
//! over a stationary scrim so animation frames avoid re-shaping text or CPU
//! nearest-neighbour resampling.

use super::*;

use aurora_scene::{
    Fill, GradientStop, Image as SceneImage, Label as SceneLabel, Node as SceneNode,
    Rect as SceneRect, Semantics, Snapshot as SceneSnapshot, Stroke, TextAlign,
};

pub(super) struct LauncherSceneCache {
    snapshot: SceneSnapshot,
    image: skia_safe::Image,
    size: (i32, i32),
}

fn region_rect(r: Region) -> SceneRect {
    SceneRect::xywh(
        r.x.round() as i32,
        r.y.round() as i32,
        r.width.round().max(0.0) as i32,
        r.height.round().max(0.0) as i32,
    )
}

fn rgba_icon(icon: &IconImage) -> SceneImage {
    SceneImage::Rgba {
        width: icon.width.max(0) as u32,
        height: icon.height.max(0) as u32,
        pixels: std::sync::Arc::from(icon.pixels.as_slice()),
    }
}

fn alpha_mask_icon(icon: &IconImage, tint: [u8; 4]) -> SceneImage {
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

fn scene_focus_ring(id: u64, region: Region, radius: f32, color: [u8; 4]) -> SceneNode {
    // `.launcher button:focus-visible { outline: 2px solid var(--launch-focus); outline-offset: 2px }`
    let outset = 4.0;
    let r = SceneRect::xywh(
        (region.x as f32 - outset).round() as i32,
        (region.y as f32 - outset).round() as i32,
        (region.width as f32 + outset * 2.0).round() as i32,
        (region.height as f32 + outset * 2.0).round() as i32,
    );
    let mut node = SceneNode::new(id, r);
    node.radius = radius + outset;
    node.stroke = Some(Stroke::new(color, 2.0));
    node
}

fn blend_alpha([r, g, b, a]: [u8; 4], factor: f32) -> [u8; 4] {
    [r, g, b, (a as f32 * factor.clamp(0.0, 1.0)).round() as u8]
}

fn orb_gradient() -> Fill {
    Fill::LinearGradient {
        angle_deg: 135.0,
        stops: vec![
            GradientStop::new(0.0, [0x40, 0x6E, 0xFF, 255]),
            GradientStop::new(0.55, [0x8B, 0x5C, 0xF6, 255]),
            GradientStop::new(1.0, [0x22, 0xC5, 0x8A, 255]),
        ],
    }
}

struct IdGen(u64);

impl IdGen {
    fn next(&mut self) -> u64 {
        let id = self.0;
        self.0 += 1;
        id
    }
}

fn kbd_node(
    ids: &mut IdGen,
    x: i32,
    y: i32,
    width: i32,
    label: &str,
    style: TextStyle,
    palette: &ShellPalette,
) -> SceneNode {
    let height = (style.line_height.ceil() + 5.0) as i32;
    let mut node = SceneNode::new(ids.next(), SceneRect::xywh(x, y, width, height));
    node.radius = 4.0;
    node.fill = Some(Fill::Solid(palette.card.as_rgba()));
    node.stroke = Some(Stroke::new(palette.hairline.as_rgba(), 1.0));
    node.label = Some(
        SceneLabel::new(label, style)
            .color(palette.tertiary.as_rgba())
            .align(TextAlign::Center)
            .single_line()
            .vertical_center(),
    );
    node
}

impl Shell {
    /// The category chips' widths at the current language.
    ///
    /// The design's 46 px chip is sized for two Chinese characters. English
    /// labels such as "Frequent" do not fit, and a pseudo-locale in the QA
    /// phase will be longer still, so the chip grows to its shaped label plus
    /// the design's horizontal padding instead of clipping the word.
    pub(super) fn launcher_chip_widths(&mut self) -> Vec<i32> {
        let scale = self.settings.text_size.factor();
        let style = TextStyle::new(11.0 * scale, 14.0 * scale, "Inter").weight(WEIGHT_LABEL);
        let padding = if scale > 1.0 { 24 } else { 18 };
        Category::CHOICES
            .iter()
            .map(|category| {
                let label = category_label(*category);
                let width = self.measure_launcher_text(&label, style);
                (width + padding).max(chrome::LAUNCH_CHIP_W)
            })
            .collect()
    }

    fn measure_launcher_text(&mut self, text: &str, style: TextStyle) -> i32 {
        let engine = self.ribbon_text.engine();
        if engine.has_all_glyphs(text, style) {
            return engine.measure_styled(text, style).ceil() as i32;
        }
        self.text.measure_styled(text, style).ceil() as i32
    }

    pub(super) fn launcher_layout(
        &mut self,
        recent: usize,
        visible: usize,
        total: usize,
    ) -> chrome::LaunchLayout {
        let (width, height) = self.launcher.as_ref().map_or((1440, 900), |launcher| {
            (launcher.width.max(1) as i32, launcher.height.max(1) as i32)
        });
        let chip_widths = self.launcher_chip_widths();
        chrome::launch_layout_paged_widths(
            width,
            height,
            &chip_widths,
            recent,
            visible,
            total,
            self.settings.text_size.factor(),
        )
    }

    /// `prototype.html:73,86`: `--scrim: rgba(2,5,6,.52)` dark, `rgba(232,240,236,.6)` light.
    fn launcher_scrim(&self, theme: &aurora_common::theme::Theme) -> [u8; 4] {
        if self.settings.opaque_panels() {
            if theme.high_contrast {
                theme.ink
            } else {
                theme.surface
            }
        } else if theme.dark {
            [0x02, 0x05, 0x06, 133]
        } else {
            [0xE8, 0xF0, 0xEC, 153]
        }
    }

    /// The launcher: the design's full-screen application grid.
    ///
    /// A 1040 px column starting 86 px down, over a blurred scrim — explicitly
    /// not a 700 px command palette. Layout comes from
    /// [`chrome::launch_layout`], so what is painted and what is clickable are
    /// the same rectangles.
    pub(super) fn draw_app_grid(&mut self) -> Result<()> {
        let palette = self.palette();
        let accent = palette.accent;
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let scale = self.settings.text_size.factor();
        let scaled = |value: i32| (value as f32 * scale).round() as i32;
        let text_style = |size, line| TextStyle::new(size * scale, line * scale, "Inter");
        let (width, height) = match self.launcher.as_ref() {
            Some(launcher) => (launcher.width.max(1) as i32, launcher.height.max(1) as i32),
            None => return Ok(()),
        };

        self.refresh_search();
        let query = self
            .launcher
            .as_ref()
            .map(|launcher| launcher.search.text().to_string())
            .unwrap_or_default();
        let search_mode = !query.trim().is_empty();
        let category = self
            .launcher
            .as_ref()
            .map(|launcher| launcher.category)
            .unwrap_or(Category::All);
        let recent_items = if query.is_empty() && category == Category::All {
            self.recent_items.clone()
        } else {
            Vec::new()
        };
        let results = if search_mode {
            Vec::new()
        } else {
            self.launcher_results(&query, category)
        };

        let recent_count = recent_items.len().min(4);
        let per_page = self.launcher_layout(recent_count, 0, 0).page_size;
        let launcher = self.launcher.as_mut().expect("checked above");
        launcher.feedback.sample(self.settings.reduce_motion);
        let focus = launcher.focus;
        if !search_mode {
            launcher.selected = launcher.selected.min(results.len().saturating_sub(1));
        }
        let selected = launcher.selected;
        let page = if search_mode { 0 } else { selected / per_page };
        let first = (page * per_page).min(results.len());
        let last = ((page + 1) * per_page).min(results.len());
        let page_results = first..last;
        let mut layout = self.launcher_layout(recent_count, page_results.len(), results.len());

        let mut ids = IdGen(2);
        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, width, height));
        root.semantics = Some(Semantics {
            role: "dialog".into(),
            label: "launcher".into(),
            disabled: false,
        });

        // ---- Header (.launch-head) -----------------------------------------
        let mut orb = SceneNode::new(ids.next(), region_rect(layout.orb));
        orb.radius = 11.0;
        orb.fill = Some(orb_gradient());
        orb.semantics = Some(Semantics {
            role: "img".into(),
            label: "launcher.orb".into(),
            disabled: false,
        });
        if let Some(icon) = self.dock_icon("aurora", 16) {
            let mut glyph = SceneNode::new(ids.next(), SceneRect::xywh(8, 8, 18, 18));
            glyph.image = Some(alpha_mask_icon(&icon, [255, 255, 255, 255]));
            orb.children.push(glyph);
        }
        root.children.push(orb);

        let mut title_node = SceneNode::new(ids.next(), region_rect(layout.title));
        title_node.label = Some(
            SceneLabel::new(
                crate::l10n::t(crate::l10n::Key::LauncherTitle),
                TextStyle::new(19.0 * scale, 24.0 * scale, "Inter")
                    .weight(WEIGHT_TITLE)
                    .tracking(-0.01),
            )
            .color(palette.text.as_rgba())
            .single_line(),
        );
        title_node.semantics = Some(Semantics {
            role: "heading".into(),
            label: "launcher.title".into(),
            disabled: false,
        });
        root.children.push(title_node);

        let close_style = TextStyle::new(10.0 * scale, 13.0 * scale, "Inter");
        let close_label = crate::l10n::t(crate::l10n::Key::LauncherClose);
        let close_width = self.measure_launcher_text(&close_label, close_style);
        let esc_style = TextStyle::new(8.5 * scale, 11.0 * scale, "JetBrains Mono");
        let esc_width = self.measure_launcher_text("Esc", esc_style) + 10;
        let esc_total = esc_width + 7 + close_width;
        let esc_start = (layout.esc.x + layout.esc.width) as i32 - esc_total;
        let esc_hover = self
            .launcher
            .as_ref()
            .map_or(0.0, |l| l.feedback.opacity(layout.esc));
        if esc_hover > 0.01 {
            let mut hover = SceneNode::new(ids.next(), region_rect(layout.esc));
            hover.radius = 6.0;
            hover.fill = Some(Fill::Solid(blend_alpha(theme.card_hover(), esc_hover)));
            root.children.push(hover);
        }
        root.children.push(kbd_node(
            &mut ids,
            esc_start,
            layout.esc.y as i32
                + (layout.esc.height as i32 - esc_style.line_height.ceil() as i32 - 5) / 2,
            esc_width,
            "Esc",
            esc_style,
            &palette,
        ));
        let mut close_node = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                esc_start + esc_width + 7,
                layout.esc.y as i32,
                close_width.max(1),
                layout.esc.height as i32,
            ),
        );
        close_node.label = Some(
            SceneLabel::new(close_label, close_style)
                .color(palette.tertiary.as_rgba())
                .single_line()
                .vertical_center(),
        );
        close_node.interactive = true;
        close_node.semantics = Some(Semantics {
            role: "button".into(),
            label: "launcher.esc".into(),
            disabled: false,
        });
        root.children.push(close_node);

        // ---- Search Bar (.launch-search) -----------------------------------
        let search_focused = focus == LauncherFocus::Search;
        if search_focused {
            root.children.push(scene_focus_ring(
                ids.next(),
                layout.search,
                16.0,
                theme.focus,
            ));
        }
        let search_rect = region_rect(layout.search);
        let mut search_node = SceneNode::new(ids.next(), search_rect);
        search_node.radius = 16.0;
        search_node.fill = Some(Fill::Solid(palette.launcher_bg.as_rgba()));
        search_node.stroke = Some(Stroke::new(palette.glass_border.as_rgba(), 1.0));
        search_node.interactive = true;
        search_node.semantics = Some(Semantics {
            role: "searchbox".into(),
            label: "launcher.search".into(),
            disabled: false,
        });
        if let Some(icon) = self.dock_icon("search", 16) {
            let mut mag = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    16,
                    ((layout.search.height - 16.0) * 0.5).round() as i32,
                    16,
                    16,
                ),
            );
            mag.image = Some(alpha_mask_icon(&icon, palette.tertiary.as_rgba()));
            search_node.children.push(mag);
        }
        let kbd_style = TextStyle::new(8.5 * scale, 11.0 * scale, "JetBrains Mono");
        let kbd_width = self.measure_launcher_text("Ctrl K", kbd_style) + 10;
        let line_height = scaled(18);
        let input_style = InputStyle {
            font_size: 13.0 * scale,
            line_height: 18.0 * scale,
            family: "Inter",
            text: palette.text,
            placeholder: palette.tertiary,
            background: TextColor::rgba(0, 0, 0, 0),
            border: TextColor::rgba(0, 0, 0, 0),
            accent,
            radius: 0.0,
            padding: 0.0,
        };
        let input_w = (layout.search.width as i32 - kbd_width - 72).max(1);
        let input_y = layout.search.y as i32 + (layout.search.height as i32 - line_height) / 2;
        let input_x = layout.search.x as i32 + 44;
        let caret = {
            let launcher = self.launcher.as_mut().expect("checked above");
            let active_ime = self.search_ime.is_entered(launcher.surface.wl_surface());
            let preview_text = if active_ime {
                self.search_ime
                    .preview(&launcher.search)
                    .map(|p| p.field.text().to_owned())
            } else {
                None
            };
            let placeholder = crate::l10n::t(crate::l10n::Key::LauncherSearch);
            let probe = preview_text
                .as_deref()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| {
                    if launcher.search.text().is_empty() {
                        &placeholder
                    } else {
                        launcher.search.text()
                    }
                });
            let renderer =
                self.ribbon_text
                    .input(&mut self.text, "launcher search", probe, &input_style);
            let mut input_canvas = Canvas::new_transparent(input_w, line_height.max(1));
            let local_rect = InputRect::new(0, 0, input_w, line_height.max(1));
            let (local_caret, show_caret) = self.search_ime.draw_field(
                &mut input_canvas,
                renderer,
                &mut launcher.search,
                local_rect,
                &input_style,
                false,
                active_ime,
                &placeholder,
            );
            if search_focused && show_caret {
                input_canvas.fill_rect(
                    local_caret.clamp(0, (input_w - 1).max(0)),
                    2,
                    1,
                    (line_height - 4).max(1),
                    palette.text,
                );
            }
            let pixels = input_canvas.into_pixels();
            let mut input_node = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    44,
                    (layout.search.height as i32 - line_height) / 2,
                    input_w,
                    line_height.max(1),
                ),
            );
            input_node.image = Some(SceneImage::Rgba {
                width: input_w as u32,
                height: line_height.max(1) as u32,
                pixels: std::sync::Arc::from(pixels),
            });
            input_node.semantics = Some(Semantics {
                role: "textbox".into(),
                label: "launcher.search.input".into(),
                disabled: false,
            });
            search_node.children.push(input_node);
            input_x + local_caret
        };
        search_node.children.push(kbd_node(
            &mut ids,
            layout.search.width as i32 - kbd_width - 16,
            (layout.search.height as i32 - (kbd_style.line_height.ceil() as i32 + 5)) / 2,
            kbd_width,
            "Ctrl K",
            kbd_style,
            &palette,
        ));
        root.children.push(search_node);

        // ---- Category Chips (.launch-chips) --------------------------------
        let mut buttons: Vec<(Region, LauncherAction)> = Vec::new();
        for (index, choice) in Category::CHOICES.iter().enumerate() {
            let Some(&chip) = layout.chips.get(index) else {
                break;
            };
            let active = *choice == category;
            if focus == LauncherFocus::Category(index) {
                root.children
                    .push(scene_focus_ring(ids.next(), chip, 9.0, theme.focus));
            }
            let hover = self
                .launcher
                .as_ref()
                .map_or(0.0, |l| l.feedback.hover_amount(chip, active));
            let mut chip_node = SceneNode::new(ids.next(), region_rect(chip));
            chip_node.radius = 9.0;
            if active {
                chip_node.fill = Some(Fill::Solid([accent.r(), accent.g(), accent.b(), 36]));
            } else if hover > 0.01 {
                chip_node.fill = Some(Fill::Solid(blend_alpha(palette.card.as_rgba(), hover)));
            }
            let style =
                text_style(11.0, 14.0).weight(if active { WEIGHT_LABEL } else { WEIGHT_BODY });
            chip_node.label = Some(
                SceneLabel::new(category_label(*choice), style)
                    .color(if active {
                        accent.as_rgba()
                    } else {
                        palette.secondary.as_rgba()
                    })
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            );
            chip_node.interactive = true;
            chip_node.semantics = Some(Semantics {
                role: "tab".into(),
                label: format!("launcher.chip.{index}"),
                disabled: false,
            });
            root.children.push(chip_node);
            buttons.push((chip, LauncherAction::Category(index)));
        }

        // ---- Recent Items (.recent-grid) -----------------------------------
        let mut recent_buttons = Vec::new();
        if recent_count > 0 {
            let mut head = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    layout.recent_label.x as i32,
                    layout.recent_label.y as i32,
                    240,
                    scaled(15),
                ),
            );
            head.label = Some(
                SceneLabel::new(
                    crate::l10n::t(crate::l10n::Key::LauncherRecent),
                    text_style(11.0, 15.0).weight(WEIGHT_TITLE),
                )
                .color(palette.secondary.as_rgba())
                .single_line(),
            );
            root.children.push(head);

            let mut note = SceneNode::new(ids.next(), region_rect(layout.recent_label));
            note.label = Some(
                SceneLabel::new(
                    crate::l10n::t(crate::l10n::Key::LauncherRecentNote),
                    text_style(10.5, 15.0),
                )
                .color(palette.tertiary.as_rgba())
                .align(TextAlign::Right)
                .single_line(),
            );
            root.children.push(note);
        }
        for (index, item) in recent_items.iter().enumerate() {
            let Some(&card) = layout.recent.get(index) else {
                break;
            };
            if focus == LauncherFocus::Recent(index) {
                root.children
                    .push(scene_focus_ring(ids.next(), card, 12.0, theme.focus));
            }
            let hover = self
                .launcher
                .as_ref()
                .map_or(0.0, |l| l.feedback.opacity(card));
            let mut card_node = SceneNode::new(ids.next(), region_rect(card));
            card_node.radius = 12.0;
            card_node.fill = Some(Fill::Solid(if hover > 0.01 {
                theme.card_hover()
            } else {
                palette.card.as_rgba()
            }));
            // `.recent-card { border: 1px solid var(--hairline-2) }` (5 % vs 8 % hairline).
            let recent_border = if theme.high_contrast {
                theme.hairline
            } else {
                [
                    theme.hairline[0],
                    theme.hairline[1],
                    theme.hairline[2],
                    (theme.hairline[3] * 5 / 8).max(1),
                ]
            };
            card_node.stroke = Some(Stroke::new(recent_border, 1.0));
            card_node.interactive = true;
            card_node.semantics = Some(Semantics {
                role: "button".into(),
                label: format!("launcher.recent.{index}"),
                disabled: false,
            });
            let icon = self
                .dock_icon("editor", 32)
                .filter(|_| item.mime.starts_with("text/"))
                .or_else(|| {
                    self.dock_icon("photos", 32)
                        .filter(|_| item.mime.starts_with("image/"))
                })
                .or_else(|| self.dock_icon("files", 32))
                .or_else(|| self.dock_icon("folder", 32));
            let mut icon_node = SceneNode::new(
                ids.next(),
                SceneRect::xywh(10, (card.height as i32 - 32) / 2, 32, 32),
            );
            icon_node.radius = 9.0;
            match icon {
                Some(icon) => icon_node.image = Some(rgba_icon(&icon)),
                None => icon_node.fill = Some(Fill::Solid(palette.accent.as_rgba())),
            }
            card_node.children.push(icon_node);

            let text_w = (card.width as i32 - 60).max(1);
            let text_y = (card.height as i32 - scaled(27)) / 2;
            let mut title_n =
                SceneNode::new(ids.next(), SceneRect::xywh(52, text_y, text_w, scaled(14)));
            title_n.label = Some(
                SceneLabel::new(
                    item.display_name(),
                    text_style(11.0, 14.0).weight(WEIGHT_LABEL),
                )
                .color(palette.text.as_rgba())
                .single_line(),
            );
            card_node.children.push(title_n);

            let mut loc_n = SceneNode::new(
                ids.next(),
                SceneRect::xywh(52, text_y + scaled(15), text_w, scaled(12)),
            );
            loc_n.label = Some(
                SceneLabel::new(item.location(), text_style(9.5, 12.0))
                    .color(palette.tertiary.as_rgba())
                    .single_line(),
            );
            card_node.children.push(loc_n);

            root.children.push(card_node);
            recent_buttons.push((card, LauncherAction::Recent(index)));
        }

        // ---- App Grid / Search Results / AI Card ---------------------------
        let mut tile_buttons = Vec::new();
        if !page_results.is_empty() {
            let mut head = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    layout.apps_label.x as i32,
                    layout.apps_label.y as i32,
                    260,
                    scaled(15),
                ),
            );
            head.label = Some(
                SceneLabel::new(
                    crate::l10n::t(crate::l10n::Key::LauncherAllApps),
                    text_style(11.0, 15.0).weight(WEIGHT_TITLE),
                )
                .color(palette.secondary.as_rgba())
                .single_line(),
            );
            root.children.push(head);

            let count = crate::l10n::one(crate::l10n::Key::LauncherAppCount, results.len());
            let mut count_n = SceneNode::new(ids.next(), region_rect(layout.apps_label));
            count_n.label = Some(
                SceneLabel::new(count, text_style(10.5, 15.0))
                    .color(palette.tertiary.as_rgba())
                    .align(TextAlign::Right)
                    .single_line(),
            );
            root.children.push(count_n);
        }

        if search_mode && self.launcher_result_count() > 0 {
            let bottom = self.build_search_results_scene(
                &mut root,
                &mut ids,
                &layout,
                &palette,
                &theme,
                &mut buttons,
            );
            if scale > 1.0
                && let Some(bottom) = bottom
            {
                layout.foot_left.y = bottom + 18.0;
                layout.foot_right.y = layout.foot_left.y;
            }
        } else if page_results.is_empty() {
            if focus == LauncherFocus::Result {
                root.children
                    .push(scene_focus_ring(ids.next(), layout.ai, 16.0, theme.focus));
            }
            self.build_launcher_ai_scene(&mut root, &mut ids, &layout, &palette, &query, scale);
            buttons.push((layout.ai, LauncherAction::AskAi));
        } else {
            for (visible, result) in page_results.enumerate() {
                let Some(&tile) = layout.tiles.get(visible) else {
                    break;
                };
                let entry = &results[result];
                let focused = focus == LauncherFocus::Result && result == selected;
                if focused {
                    root.children
                        .push(scene_focus_ring(ids.next(), tile, 16.0, theme.focus));
                }
                let hover = self
                    .launcher
                    .as_ref()
                    .map_or(0.0, |l| l.feedback.hover_amount(tile, focused));
                let mut tile_node = SceneNode::new(ids.next(), region_rect(tile));
                tile_node.radius = 16.0;
                if focused {
                    tile_node.fill = Some(Fill::Solid([accent.r(), accent.g(), accent.b(), 36]));
                    tile_node.stroke =
                        Some(Stroke::new([accent.r(), accent.g(), accent.b(), 110], 1.0));
                } else if hover > 0.01 {
                    tile_node.fill = Some(Fill::Solid(blend_alpha(palette.card.as_rgba(), hover)));
                }
                tile_node.interactive = true;
                tile_node.semantics = Some(Semantics {
                    role: "button".into(),
                    label: format!("launcher.tile.{}", first + visible),
                    disabled: false,
                });

                let icon_size = 56;
                let icon_x = ((tile.width - icon_size as f64) * 0.5).round() as i32;
                let content_h = 56 + 9 + scaled(15) + 3 + scaled(12);
                let icon_y = (tile.height as i32 - content_h) / 2;
                let mut icon_node = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(icon_x, icon_y, icon_size, icon_size),
                );
                icon_node.radius = 16.0;
                match self.app_icon(LauncherAction::Desktop(entry.index)) {
                    Some(icon) => icon_node.image = Some(rgba_icon(&icon)),
                    None => {
                        let tint = TILE_TINTS[usize::from(entry.tile_index) % TILE_TINTS.len()];
                        icon_node.fill = Some(Fill::Solid([tint.0, tint.1, tint.2, 220]));
                        icon_node.label = Some(
                            SceneLabel::new(
                                entry.initial.clone(),
                                TextStyle::new(22.0, 26.0, "Inter").weight(WEIGHT_STRONG),
                            )
                            .color([255, 255, 255, 255])
                            .align(TextAlign::Center)
                            .single_line()
                            .vertical_center(),
                        );
                    }
                }
                tile_node.children.push(icon_node);

                let text_w = (tile.width as i32 - 12).max(1);
                let mut name_node = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(6, icon_y + 65, text_w, scaled(15)),
                );
                name_node.label = Some(
                    SceneLabel::new(
                        entry.name.clone(),
                        text_style(11.5, 15.0).weight(WEIGHT_LABEL),
                    )
                    .color(palette.text.as_rgba())
                    .align(TextAlign::Center)
                    .single_line(),
                );
                tile_node.children.push(name_node);

                let mut desc_node = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(6, icon_y + 68 + scaled(15), text_w, scaled(12)),
                );
                desc_node.label = Some(
                    SceneLabel::new(entry.description.clone(), text_style(9.5, 12.0))
                        .color(palette.tertiary.as_rgba())
                        .align(TextAlign::Center)
                        .single_line(),
                );
                tile_node.children.push(desc_node);

                root.children.push(tile_node);
                tile_buttons.push((tile, LauncherAction::Desktop(entry.index)));
            }
        }

        // ---- Pagination ----------------------------------------------------
        let mut page_buttons = Vec::new();
        if !layout.dots.is_empty() {
            for (index, &dot) in layout.dots.iter().enumerate() {
                let active = index == page;
                let mut dot_node = SceneNode::new(ids.next(), region_rect(dot));
                dot_node.radius = (dot.height * 0.5) as f32;
                dot_node.fill = Some(Fill::Solid(if active {
                    accent.as_rgba()
                } else {
                    palette.tertiary.as_rgba()
                }));
                root.children.push(dot_node);
            }
            if layout.dots.len() > 1 {
                for (region, glyph, direction) in [(layout.prev, "‹", -1), (layout.next, "›", 1)]
                {
                    if focus == LauncherFocus::Page(direction) {
                        root.children
                            .push(scene_focus_ring(ids.next(), region, 5.0, theme.focus));
                    }
                    let mut arrow = SceneNode::new(ids.next(), region_rect(region));
                    arrow.label = Some(
                        SceneLabel::new(glyph, TextStyle::new(16.0, 18.0, "Inter"))
                            .color(palette.secondary.as_rgba())
                            .align(TextAlign::Center)
                            .single_line()
                            .vertical_center(),
                    );
                    arrow.interactive = true;
                    root.children.push(arrow);
                    page_buttons.push((region, LauncherAction::Page(direction)));
                }
            }
        }

        // ---- Footer (.launch-foot) -----------------------------------------
        let left_hint = if search_mode {
            crate::l10n::t(crate::l10n::Key::LauncherHintSearch)
        } else {
            crate::l10n::t(crate::l10n::Key::LauncherHintGrid)
        };
        let right_hint = if search_mode {
            crate::l10n::t(crate::l10n::Key::LauncherSources)
        } else {
            crate::l10n::t(crate::l10n::Key::LauncherNatural)
        };
        let foot_style = text_style(9.5, 12.0);
        let mut foot_l = SceneNode::new(ids.next(), region_rect(layout.foot_left));
        foot_l.label = Some(
            SceneLabel::new(left_hint, foot_style)
                .color(palette.tertiary.as_rgba())
                .single_line(),
        );
        foot_l.semantics = Some(Semantics {
            role: "note".into(),
            label: "launcher.footer".into(),
            disabled: false,
        });
        root.children.push(foot_l);

        let mut foot_r = SceneNode::new(ids.next(), region_rect(layout.foot_right));
        foot_r.label = Some(
            SceneLabel::new(right_hint, foot_style)
                .color(palette.tertiary.as_rgba())
                .align(TextAlign::Right)
                .single_line(),
        );
        root.children.push(foot_r);

        // ---- Layout dump & optional scene JSON export ----------------------
        let snapshot = root.snapshot(&theme);
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            println!(
                "launcher surface backend={}",
                self.ribbon_text.backend_label()
            );
            eprintln!("launcher layout focus={focus:?} selected={selected} page={page}");
            dump_region("launcher.search", layout.search);
            dump_region("launcher.footer", layout.foot_left);
            for (index, region) in layout.chips.iter().enumerate() {
                dump_region(&format!("launcher.chip.{index}"), *region);
            }
            for (region, action) in &recent_buttons {
                if let LauncherAction::Recent(index) = action {
                    dump_region(&format!("launcher.recent.{index}"), *region);
                }
            }
            for (index, tile) in layout.tiles.iter().enumerate() {
                dump_region(&format!("launcher.tile.{}", first + index), *tile);
            }
            if buttons
                .iter()
                .any(|(_, action)| matches!(action, LauncherAction::AskAi))
            {
                dump_region("launcher.ai", layout.ai);
            }
        }
        if let Ok(path) = std::env::var("AURORA_LAUNCHER_SCENE_JSON")
            && let Ok(json) = snapshot.layout_json()
        {
            let _ = std::fs::write(&path, json);
        }

        // ---- Rasterize or reuse cached Skia snapshot, then composite -------
        let scrim = self.launcher_scrim(&theme);
        let fonts = self.ribbon_text.engine();
        let Some(launcher) = self.launcher.as_mut() else {
            return Ok(());
        };
        let reuse = launcher.scene_cache.as_ref().is_some_and(|cache| {
            cache.size == (width, height) && snapshot.damage_since(&cache.snapshot).is_empty()
        });
        if !reuse {
            let image =
                aurora_scene::raster::snapshot_image(&snapshot, Some(fonts), width, height, 1.0)
                    .map_err(|err| anyhow::anyhow!("Skia launcher raster failed: {err}"))?;
            launcher.scene_cache = Some(LauncherSceneCache {
                snapshot,
                image,
                size: (width, height),
            });
        }
        let content_image = &launcher
            .scene_cache
            .as_ref()
            .expect("populated above")
            .image;

        launcher.buttons = tile_buttons;
        launcher.buttons.extend(recent_buttons);
        launcher.buttons.extend(buttons);
        launcher.buttons.extend(page_buttons);
        launcher.close = layout.esc;
        launcher.search_region = layout.search;

        let stride = width * 4;
        let (buffer, shm_canvas) = launcher
            .pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .context("creating Skia launcher buffer")?;
        let appearance = launcher.appear.position().clamp(0.0, 1.0);
        let transform = aurora_motion::Transform2D::launcher(appearance);
        let (dx, dy) = transform.offset(width, height);
        aurora_scene::raster::composite_transformed_argb8888(
            shm_canvas,
            width,
            height,
            stride as usize,
            scrim,
            content_image,
            transform.scale,
            dx,
            dy,
            appearance,
        )
        .map_err(|err| anyhow::anyhow!("Skia launcher composite failed: {err}"))?;

        if appearance < 1.0 {
            let project = |r: &mut Region| {
                r.x = r.x * f64::from(transform.scale) + f64::from(dx);
                r.y = r.y * f64::from(transform.scale) + f64::from(dy);
                r.width *= f64::from(transform.scale);
                r.height *= f64::from(transform.scale);
            };
            for (r, _) in &mut launcher.buttons {
                project(r);
            }
            project(&mut launcher.close);
            project(&mut launcher.search_region);
        }

        launcher
            .surface
            .wl_surface()
            .damage_buffer(0, 0, width, height);
        buffer
            .attach_to(launcher.surface.wl_surface())
            .context("attaching Skia launcher buffer")?;
        self.search_ime.sync(
            launcher,
            [
                (caret as f32 * transform.scale + dx).round() as i32,
                (input_y as f32 * transform.scale + dy).round() as i32,
                1,
                (line_height as f32 * transform.scale).round().max(1.) as i32,
            ],
        );
        launcher.surface.commit();
        Ok(())
    }

    fn build_launcher_ai_scene(
        &mut self,
        root: &mut SceneNode,
        ids: &mut IdGen,
        layout: &chrome::LaunchLayout,
        palette: &ShellPalette,
        query: &str,
        scale: f32,
    ) {
        let card = layout.ai;
        let mut outer = SceneNode::new(ids.next(), region_rect(card));
        outer.radius = 16.0;
        outer.fill = Some(Fill::LinearGradient {
            angle_deg: 135.0,
            stops: vec![
                GradientStop::new(0.0, [0x40, 0x6E, 0xFF, 140]),
                GradientStop::new(0.5, [0x8B, 0x5C, 0xF6, 140]),
                GradientStop::new(1.0, [0x22, 0xC5, 0x8A, 140]),
            ],
        });
        outer.interactive = true;
        outer.semantics = Some(Semantics {
            role: "button".into(),
            label: "launcher.ai".into(),
            disabled: false,
        });

        let w = card.width as i32;
        let h = card.height as i32;
        let mut inner = SceneNode::new(
            ids.next(),
            SceneRect::xywh(1, 1, (w - 2).max(1), (h - 2).max(1)),
        );
        inner.radius = 15.0;
        inner.fill = Some(Fill::Solid(palette.launcher_bg.as_rgba()));
        if let Some(icon) = self.dock_icon("sparkle", 16) {
            let mut star = SceneNode::new(
                ids.next(),
                SceneRect::xywh(13, ((h - 2 - 22) / 2).max(0), 22, 22),
            );
            star.image = Some(alpha_mask_icon(&icon, [0x9B, 0x7B, 0xFF, 0xFF]));
            inner.children.push(star);
        }

        let label = if query.is_empty() {
            crate::l10n::t(crate::l10n::Key::LauncherAskAi).to_string()
        } else {
            crate::l10n::one(crate::l10n::Key::LauncherAskAiQuery, query)
        };
        let text_y = (((h - 2) as f32 - 30.0 * scale) * 0.5).round() as i32;
        let text_w = (w - 140).max(1);
        let mut title = SceneNode::new(
            ids.next(),
            SceneRect::xywh(47, text_y, text_w, (16.0 * scale).ceil() as i32),
        );
        title.label = Some(
            SceneLabel::new(
                label,
                TextStyle::new(12.0 * scale, 16.0 * scale, "Inter").weight(WEIGHT_LABEL),
            )
            .color(palette.text.as_rgba())
            .single_line(),
        );
        inner.children.push(title);

        let mut sub = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                47,
                text_y + (18.0 * scale).round() as i32,
                text_w,
                (12.0 * scale).ceil() as i32,
            ),
        );
        sub.label = Some(
            SceneLabel::new(
                crate::l10n::t(crate::l10n::Key::LauncherAiPreview),
                TextStyle::new(9.0 * scale, 12.0 * scale, "Inter"),
            )
            .color(palette.tertiary.as_rgba())
            .single_line(),
        );
        inner.children.push(sub);

        let mut tag = SceneNode::new(
            ids.next(),
            SceneRect::xywh((w - 55).max(0), ((h - 2 - 24) / 2).max(0), 40, 24),
        );
        tag.radius = 6.0;
        tag.fill = Some(Fill::LinearGradient {
            angle_deg: 135.0,
            stops: vec![
                GradientStop::new(0.0, [0x40, 0x6E, 0xFF, 220]),
                GradientStop::new(1.0, [0x8B, 0x5C, 0xF6, 220]),
            ],
        });
        tag.label = Some(
            SceneLabel::new(
                "AI",
                TextStyle::new(8.5 * scale, 12.0 * scale, "Inter").weight(WEIGHT_STRONG),
            )
            .color([255, 255, 255, 255])
            .align(TextAlign::Center)
            .single_line()
            .vertical_center(),
        );
        inner.children.push(tag);
        outer.children.push(inner);
        root.children.push(outer);
    }

    fn build_search_results_scene(
        &mut self,
        root: &mut SceneNode,
        ids: &mut IdGen,
        grid: &chrome::LaunchLayout,
        palette: &ShellPalette,
        theme: &aurora_common::theme::Theme,
        buttons: &mut Vec<(Region, LauncherAction)>,
    ) -> Option<f64> {
        let launcher = self.launcher.as_mut().expect("launcher is drawing");
        let height = launcher.height as i32;
        let counts: Vec<usize> = launcher.hits.iter().map(|group| group.hits.len()).collect();
        let scale = self.settings.text_size.factor();
        let total = counts.iter().sum::<usize>();
        launcher.selected = launcher.selected.min(total.saturating_sub(1));
        let selected = launcher.selected;
        let focused = launcher.focus == LauncherFocus::Result;
        let mut offset = launcher.offset.min(selected);
        let mut layout = chrome::search_layout(grid, height, &counts, scale, offset);
        if focused {
            while offset < selected
                && offset + layout.iter().map(|group| group.rows.len()).sum::<usize>() <= selected
            {
                offset += 1;
                layout = chrome::search_layout(grid, height, &counts, scale, offset);
            }
        }
        launcher.offset = offset;
        let groups = launcher.hits.clone();
        let accent = palette.accent;
        let mut flat = offset;
        let mut bottom = None;

        for section in layout {
            let group = &groups[section.group];
            if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                dump_region(
                    &format!("launcher.group.{:?}", group.source),
                    section.header,
                );
            }
            let mut heading = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    section.header.x as i32 + 4,
                    section.header.y as i32 + 4,
                    (section.header.width as i32 - 4).max(1),
                    (12.0 * scale).ceil() as i32,
                ),
            );
            heading.label = Some(
                SceneLabel::new(
                    source_label(group.source),
                    TextStyle::new(9.5 * scale, 12.0 * scale, "Inter").weight(WEIGHT_TITLE),
                )
                .color(palette.tertiary.as_rgba())
                .single_line(),
            );
            root.children.push(heading);

            for (row_index, row) in section.rows {
                let hit = &group.hits[row_index];
                let action = search_action(hit);
                if focused && flat == selected {
                    root.children
                        .push(scene_focus_ring(ids.next(), row, 10.0, theme.focus));
                }
                let is_sel = (focused || scale == 1.0) && flat == selected;
                let hover = self
                    .launcher
                    .as_ref()
                    .map_or(0.0, |l| l.feedback.hover_amount(row, is_sel));
                let mut row_node = SceneNode::new(ids.next(), region_rect(row));
                row_node.radius = 10.0;
                if is_sel {
                    row_node.fill = Some(Fill::Solid([accent.r(), accent.g(), accent.b(), 36]));
                    row_node.stroke =
                        Some(Stroke::new([accent.r(), accent.g(), accent.b(), 110], 1.0));
                } else if hover > 0.01 {
                    row_node.fill = Some(Fill::Solid(blend_alpha(palette.card.as_rgba(), hover)));
                }
                row_node.interactive = true;
                row_node.semantics = Some(Semantics {
                    role: "option".into(),
                    label: format!("launcher.result.{flat}"),
                    disabled: false,
                });

                let icon_y = (row.height as i32 - 20) / 2;
                let mut icon_node = SceneNode::new(ids.next(), SceneRect::xywh(12, icon_y, 20, 20));
                icon_node.radius = 6.0;
                match &hit.target {
                    aurora_search::Target::App(index) => {
                        match self.app_icon(LauncherAction::Desktop(*index)) {
                            Some(icon) => icon_node.image = Some(rgba_icon(&icon)),
                            None => {
                                let entry = self.apps.entries().get(*index);
                                let tint = entry
                                    .map(|entry| {
                                        TILE_TINTS
                                            [usize::from(entry.tile_index()) % TILE_TINTS.len()]
                                    })
                                    .unwrap_or(TILE_TINTS[0]);
                                icon_node.fill = Some(Fill::Solid([tint.0, tint.1, tint.2, 220]));
                                let initial =
                                    entry.map(|entry| entry.initial()).unwrap_or_default();
                                if !initial.is_empty() {
                                    icon_node.label = Some(
                                        SceneLabel::new(
                                            initial,
                                            TextStyle::new(9.5, 12.0, "Inter").weight(WEIGHT_LABEL),
                                        )
                                        .color([255, 255, 255, 255])
                                        .align(TextAlign::Center)
                                        .single_line()
                                        .vertical_center(),
                                    );
                                }
                            }
                        }
                    }
                    target => {
                        let name = if matches!(target, aurora_search::Target::Setting(_)) {
                            "settings"
                        } else {
                            "files"
                        };
                        if let Some(icon) = self.dock_icon(name, 20) {
                            icon_node.image = Some(rgba_icon(&icon));
                        }
                    }
                }
                row_node.children.push(icon_node);

                let (title, subtitle) = match &hit.target {
                    aurora_search::Target::Setting(index) => {
                        let page = &pages::PAGES[*index];
                        (
                            aurora_i18n::page_label(page.id).to_string(),
                            aurora_i18n::group_label(page.group).to_string(),
                        )
                    }
                    _ => (hit.title.clone(), hit.subtitle.clone()),
                };
                let text_w = (row.width as i32 - 56).max(1);
                let text_y = ((row.height as f32 - 30.0 * scale) * 0.5).round() as i32;
                let mut title_n = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(42, text_y, text_w, (15.0 * scale).ceil() as i32),
                );
                title_n.label = Some(
                    SceneLabel::new(
                        title,
                        TextStyle::new(11.5 * scale, 15.0 * scale, "Inter").weight(WEIGHT_LABEL),
                    )
                    .color(palette.text.as_rgba())
                    .single_line(),
                );
                row_node.children.push(title_n);

                let mut sub_n = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(
                        42,
                        text_y + (18.0 * scale).round() as i32,
                        text_w,
                        (12.0 * scale).ceil() as i32,
                    ),
                );
                sub_n.label = Some(
                    SceneLabel::new(subtitle, TextStyle::new(9.0 * scale, 12.0 * scale, "Inter"))
                        .color(palette.tertiary.as_rgba())
                        .single_line(),
                );
                row_node.children.push(sub_n);

                root.children.push(row_node);
                buttons.push((row, action));
                if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                    dump_region(&format!("launcher.result.{flat}"), row);
                }
                bottom = Some(row.y + row.height);
                flat += 1;
            }
        }
        bottom
    }
}

#[cfg(test)]
mod skia_tests {
    use super::*;

    #[test]
    fn launcher_scene_exports_semantics_and_isolates_tile_damage() {
        let settings = aurora_common::settings::Settings::default();
        let theme = aurora_common::theme::Theme::from(&settings);
        let layout =
            chrome::launch_layout_paged_widths(1440, 900, &[46, 46, 46, 46, 46], 4, 12, 12, 1.0);

        let build = |selected_tile: usize| {
            let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, 1440, 900));
            let mut search = SceneNode::new(2, region_rect(layout.search));
            search.radius = 16.0;
            search.fill = Some(Fill::Solid(theme.glass_strong));
            search.semantics = Some(Semantics {
                role: "searchbox".into(),
                label: "launcher.search".into(),
                disabled: false,
            });
            root.children.push(search);
            for (i, &tile) in layout.tiles.iter().enumerate() {
                let mut n = SceneNode::new(10 + i as u64, region_rect(tile));
                n.radius = 16.0;
                if i == selected_tile {
                    n.fill = Some(Fill::AccentSoft);
                }
                n.semantics = Some(Semantics {
                    role: "button".into(),
                    label: format!("launcher.tile.{i}"),
                    disabled: false,
                });
                root.children.push(n);
            }
            root.snapshot(&theme)
        };

        let s0 = build(0);
        let s0_again = build(0);
        // Identical animation frames must emit zero damage so cached SkImage is reused.
        assert!(s0_again.damage_since(&s0).is_empty());

        let s1 = build(1);
        let dmg = s1.damage_since(&s0);
        assert_eq!(
            dmg.len(),
            2,
            "expected damage only for old and new selected tiles: {dmg:?}"
        );
        assert!(dmg.iter().all(|r| r.width() < 200 && r.height() == 116));

        let json: serde_json::Value = serde_json::from_str(&s0.layout_json().unwrap()).unwrap();
        let search = json
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["semantics"]["label"] == "launcher.search")
            .expect("launcher.search in exported JSON");
        assert_eq!(search["bounds"]["left"], 200);
        assert_eq!(search["bounds"]["top"], 140);
        assert_eq!(search["bounds"]["right"], 780);
        assert_eq!(search["bounds"]["bottom"], 194);
    }
}
