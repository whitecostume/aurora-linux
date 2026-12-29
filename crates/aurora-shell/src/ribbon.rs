use super::*;

/// A click on the ribbon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RibbonAction {
    Workspace(u32),
    Search,
    Overview,
    TrayItem(usize),
    TrayOverflow,
    StopRecording,
    Ime,
    Clock,
    Ai,
    Wifi,
    Volume,
    Battery,
    Notifications,
    Avatar,
}

/// One 32 px top ribbon, one per output.
///
/// Each ribbon owns its surface, buffer pool, acrylic
/// backdrop and hit regions, so pointer routing and the redraw of one output
/// never touch another's.
pub(super) struct Ribbon {
    pub(super) feedback: aurora_ui::Feedback,
    /// The output this ribbon is anchored to, so a pointer event can be
    /// matched back to it.
    pub(super) output: wl_output::WlOutput,
    /// The compositor's index for work-area and workspace messages.
    pub(super) output_index: u32,
    pub(super) surface: LayerSurface,
    pub(super) pool: SlotPool,
    pub(super) width: u32,
    pub(super) acrylic: Option<OrgAuroraAcrylicV1>,
    pub(super) anim: Option<OrgAuroraSurfaceAnimV1>,
    pub(super) auto_hidden: bool,
    pub(super) revealed: bool,
    pub(super) reveal_at: Option<Instant>,
    pub(super) configured: bool,
    /// Click targets on this ribbon.
    pub(super) regions: Vec<(Region, RibbonAction)>,
    /// Workspace chip hit areas. Kept separate from `regions` because the
    /// overview also switches workspaces and reads this list.
    workspace_regions: Vec<(Region, u32)>,
    /// Matched-geometry sliding capsule for the active workspace chip
    /// (`Motion Spec v2` §4.2: `SNAPPY` `SpringRect`).
    pub(super) ws_capsule: Option<aurora_motion::SpringRect>,
}

impl Drop for Ribbon {
    fn drop(&mut self) {
        Shell::destroy_surface_anim(self.anim.take());
    }
}

impl Ribbon {
    pub(super) fn capsule_animating(&self) -> bool {
        self.ws_capsule
            .as_ref()
            .is_some_and(|capsule| !capsule.is_settled())
    }

    pub(super) fn tick_capsule(&mut self, dt: f32, reduce_motion: bool) -> bool {
        let Some(capsule) = self.ws_capsule.as_mut() else {
            return false;
        };
        if capsule.is_settled() {
            return false;
        }
        if reduce_motion {
            let target = capsule.target();
            capsule.snap_to(target);
        } else {
            capsule.step(dt);
        }
        true
    }
}

impl Shell {
    /// Create this output's ribbon the first time the output is seen.
    pub(super) fn ensure_ribbon(&mut self, output: &wl_output::WlOutput, qh: &QueueHandle<Self>) {
        if self.ribbons.iter().any(|ribbon| &ribbon.output == output) {
            return;
        }
        let index = self.output_index(output);
        match self.add_ribbon(output, index, qh) {
            Ok(()) => eprintln!("ribbon created for output {index}"),
            Err(err) => eprintln!("could not create the ribbon for output {index}: {err:?}"),
        }
    }

    /// Build one ribbon on `output`.
    ///
    /// A layer surface with `None` as its output lets the compositor choose,
    /// which is always the primary; passing the output object is what puts a
    /// ribbon on a secondary screen.
    pub(super) fn add_ribbon(
        &mut self,
        output: &wl_output::WlOutput,
        index: u32,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        let layer = self.create_layer_surface(
            qh,
            Layer::Top,
            Some(if index == 0 {
                "aurora-ribbon"
            } else {
                "aurora-ribbon-secondary"
            }),
            Some(output),
        );
        layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
        layer.set_size(0, METRICS.topbar_h as u32);
        layer.set_exclusive_zone(METRICS.topbar_h);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let anim = self.create_surface_anim(layer.wl_surface(), AnimTarget::Ribbon, qh);
        layer.commit();
        let pool = SlotPool::new(
            (RIBBON_FALLBACK_WIDTH * METRICS.topbar_h as u32 * 4) as usize,
            &self.shm,
        )
        .context("creating ribbon shm pool")?;
        self.ribbons.push(Ribbon {
            feedback: aurora_ui::Feedback::default(),
            output: output.clone(),
            output_index: index,
            surface: layer,
            pool,
            width: RIBBON_FALLBACK_WIDTH,
            acrylic: None,
            anim,
            auto_hidden: false,
            revealed: true,
            reveal_at: None,
            configured: false,
            regions: Vec::new(),
            workspace_regions: Vec::new(),
            ws_capsule: None,
        });
        self.chrome_input_enabled.push(true);
        Ok(())
    }

    /// Draw one output's 32 px ribbon: workspace chips, the focused
    /// application's name, search and overview, then the status group.
    pub(super) fn draw_ribbon(&mut self, index: usize) -> Result<()> {
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        // Copy the two values out before any `&mut self` call: the drawing
        // helpers below all need `&mut self`.
        let Some((width, output)) = self.ribbons.get(index).map(|ribbon| {
            (
                ribbon.width.max(1) as i32,
                self.output_index(&ribbon.output),
            )
        }) else {
            return Ok(());
        };
        let height = METRICS.topbar_h;
        let workspace = self.workspace_on(output);
        // The focused window's name. `app_display_name` is the same answer the
        // rest of the shell uses; an empty title falls back to it.
        let app_name = self
            .windows
            .iter()
            .rev()
            .filter(|window| {
                window.output == output && window.workspace == workspace && !window.minimized
            })
            .min_by_key(|window| !window.active)
            .map(|window| {
                if window.title.is_empty() {
                    chrome::app_display_name(&window.app_id)
                } else {
                    window.title.clone()
                }
            })
            .unwrap_or_else(|| {
                if output == 0 && self.desktop.is_some() {
                    l10n::t(l10n::Key::AiDesktop)
                } else {
                    String::new()
                }
            });
        // prototype.html .ws-chip, .c-app, .c-time and .ai-chip share the
        // fixed 32 px ribbon. Scale line boxes, keeping controls stationary.
        let scale = self.settings.text_size.factor();
        let number_style = TextStyle::new(9.5 * scale, 12.0 * scale, "JetBrains Mono");
        let app_style = TextStyle::new(11.5 * scale, 16.0 * scale, "Inter").weight(WEIGHT_LABEL);
        let clock_style = chrome::clock_style(scale);
        let ai_style = chrome::ai_style(scale);
        let now = chrono::Local::now();
        let date = aurora_i18n::month_day(
            now.month(),
            now.day(),
            now.weekday().num_days_from_monday() as usize,
        );
        let clock = format!("{date} · {}", now.format("%H:%M"));
        #[cfg(feature = "skia-clock-test")]
        let clock = std::env::var("AURORA_TEST_CLOCK").unwrap_or(clock);
        let clock_width = self
            .ribbon_text
            .width(&clock, clock_style, palette.secondary);
        let name_style = TextStyle::new(10.0 * scale, 14.0 * scale, "Inter").weight(WEIGHT_LABEL);
        let ws_count = self.workspace_count.clamp(1, 9) as usize;
        let compact_chips = ws_count >= 7 || width < 1000;
        let chip_widths: Vec<i32> = (0..ws_count)
            .map(|i| {
                let active = i as u32 == workspace;
                let name = self
                    .workspace_names
                    .get(i)
                    .map(String::as_str)
                    .unwrap_or("");
                let name_w = if name.is_empty() {
                    0
                } else {
                    self.ribbon_text.width(name, name_style, palette.text)
                };
                chrome::workspace_chip_width(active, name_w, compact_chips)
            })
            .collect();
        let mut layout = chrome::ribbon_layout_with_chip_widths(
            width,
            &chip_widths,
            self.ribbon_text.width(&app_name, app_style, palette.text),
            clock_width,
            chrome::ai_label_slot(scale, self.ribbon_text.width("AI", ai_style, palette.text)),
        );
        // `.ime-ribbon-pill` (ime-v2.css): height 22, padding 0 8, gap 5,
        // radius 6, margin-right 4 (6 px total before clock with `.c-right` gap 2).
        let ime_lang = self.ime_status.lang_label.clone();
        let ime_net = self.ime_status.net_active;
        let ime_open = self.ime_popup.as_ref().is_some_and(|p| !p.closing);
        let ime_lang_style =
            TextStyle::new(11.0 * scale, 15.0 * scale, "Inter").weight(aurora_text::WEIGHT_LABEL);
        let ime_net_style =
            TextStyle::new(9.0 * scale, 12.0 * scale, "Inter").weight(aurora_text::WEIGHT_STRONG);
        let ime_lang_w = self
            .ribbon_text
            .width(&ime_lang, ime_lang_style, palette.text)
            .max(10);
        let ime_net_w = if ime_net {
            (self.ribbon_text.width("NET", ime_net_style, palette.text) + 10).max(28)
        } else {
            0
        };
        let ime_pill_w = (8 + ime_lang_w + if ime_net { 5 + ime_net_w } else { 0 } + 8).max(26);
        let ime_pill_h = 22;
        let ime_pill_y = (height - ime_pill_h) / 2;
        let ime_pill_x = (layout.clock.x as i32 - 6 - ime_pill_w).max(8);
        let ime_pill = Region::new(ime_pill_x, ime_pill_y, ime_pill_w, ime_pill_h);

        let tray_cap = chrome::app_tray_inline_cap(width);
        let overflow_count = self.tray.items.len().saturating_sub(tray_cap);
        let overflow_label = (overflow_count > 0).then(|| format!("+{overflow_count}"));
        let overflow_style =
            TextStyle::new(9.5 * scale, 12.0 * scale, "JetBrains Mono").weight(WEIGHT_LABEL);
        let overflow_label_width = overflow_label.as_deref().map_or(0, |label| {
            self.ribbon_text
                .width(label, overflow_style, palette.secondary)
        });
        let tray_layout = chrome::app_tray_layout(
            width,
            ime_pill_x,
            self.tray.items.len(),
            overflow_label_width,
        );
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!(
                "layout name=ribbon.clock x={} y={} w={} h={}",
                layout.clock.x as i32,
                layout.clock.y as i32,
                layout.clock.width as i32,
                layout.clock.height as i32,
            );
            eprintln!(
                "layout name=ribbon.ime x={} y={} w={} h={}",
                ime_pill.x as i32, ime_pill.y as i32, ime_pill.width as i32, ime_pill.height as i32,
            );
            for (i, region) in tray_layout.items.iter().enumerate() {
                eprintln!(
                    "layout name=ribbon.tray.item.{i} x={} y={} w={} h={}",
                    region.x as i32, region.y as i32, region.width as i32, region.height as i32,
                );
            }
            if let Some(region) = tray_layout.overflow {
                eprintln!(
                    "layout name=ribbon.tray.overflow x={} y={} w={} h={}",
                    region.x as i32, region.y as i32, region.width as i32, region.height as i32,
                );
            }
            if let Some(region) = tray_layout.separator {
                eprintln!(
                    "layout name=ribbon.tray.sep x={} y={} w={} h={}",
                    region.x as i32, region.y as i32, region.width as i32, region.height as i32,
                );
            }
        }
        // Keep a long window title clear of the third-party tray and IME pill.
        let right_boundary = tray_layout.left_edge;
        let max_app_w = (right_boundary - layout.app_name.x as i32 - 2 * 24 - 3 * 9).max(0);
        if layout.app_name.width as i32 > max_app_w {
            layout.app_name.width = f64::from(max_app_w);
            layout.search.x = layout.app_name.x + layout.app_name.width + 9.0;
            layout.overview.x = layout.search.x + 24.0 + 9.0;
        }
        let tray_icons: Vec<Option<IconImage>> = self
            .tray
            .items
            .iter()
            .take(tray_layout.items.len())
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .map(|item| self.tray_icon_for_item(&item))
            .collect();
        let tray_titles: Vec<String> = self
            .tray
            .items
            .iter()
            .take(tray_layout.items.len())
            .map(|item| item.title.clone())
            .collect();
        let tray_keys: Vec<String> = self
            .tray
            .items
            .iter()
            .take(tray_layout.items.len())
            .map(|item| item.key.clone())
            .collect();
        let active_tray_key = self.tray.active_item_key().map(str::to_owned);
        let overflow_open = self.tray.overflow_open();
        let line_y = |style: TextStyle| (height - style.line_height.ceil() as i32) / 2;
        let clock_line = chrome::clock_line(layout.clock, height, clock_style);
        let mut ribbon_regions: Vec<(Region, RibbonAction)> = Vec::new();
        let mut workspace_regions: Vec<(Region, u32)> = Vec::new();

        use aurora_scene::{
            CursorHint, Fill, GradientStop, Label as SceneLabel, Node as SceneNode,
            Rect as SceneRect, Semantics, Stroke, TextAlign,
        };
        use dock::{IdGen, alpha_mask_icon, region_rect, rgba_icon};

        let mut ids = IdGen(2);
        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, width, height));
        root.semantics = Some(Semantics::new("banner", "ribbon"));

        let backend_label = self.ribbon_text.backend_label();
        let dump_enabled = aurora_text::LayoutDump::from_env().enabled();
        let push_label = |parent: &mut SceneNode,
                          ids: &mut IdGen,
                          role: &str,
                          text: &str,
                          style: TextStyle,
                          color: TextColor,
                          bounds: Region,
                          center: bool| {
            if dump_enabled {
                println!(
                    "ribbon {role} backend={backend_label} width={}",
                    bounds.width as f32
                );
            }
            let mut node = SceneNode::new(ids.next(), region_rect(bounds));
            let mut lbl = SceneLabel::new(text, style)
                .color(color.as_rgba())
                .single_line();
            if center {
                lbl = lbl.align(TextAlign::Center).vertical_center();
            }
            node.label = Some(lbl);
            parent.children.push(node);
        };
        let push_mask_icon = |parent: &mut SceneNode,
                              ids: &mut IdGen,
                              image: Option<IconImage>,
                              cell: Region,
                              tint: TextColor,
                              size: f32| {
            let Some(image) = image else { return };
            let x = (cell.x as f32 + (cell.width as f32 - size) * 0.5).round() as i32;
            let y = (cell.y as f32 + (cell.height as f32 - size) * 0.5).round() as i32;
            let sz = size.round().max(1.0) as i32;
            let mut node = SceneNode::new(ids.next(), SceneRect::xywh(x, y, sz, sz));
            node.image = Some(alpha_mask_icon(&image, tint.as_rgba()));
            parent.children.push(node);
        };

        // The design's gradient runs from rgba(8,13,16,.88) at the top to .42
        // at the bottom, over a 22 px blur. The blur is the compositor's
        // acrylic; the gradient is ours.
        let translucent = self.ribbons[index].acrylic.is_some() && !self.settings.opaque_panels();
        if !translucent {
            let base = if theme.dark {
                [0x04u8, 0x07, 0x0A, 255]
            } else {
                [0xF2u8, 0xF6, 0xF4, 255]
            };
            let mut bg = SceneNode::new(ids.next(), SceneRect::xywh(0, 0, width, height));
            bg.fill = Some(Fill::Solid(base));
            root.children.push(bg);
        }
        let (top, bottom) = chrome::ribbon_gradient(&theme);
        let mut grad = SceneNode::new(ids.next(), SceneRect::xywh(0, 0, width, height));
        grad.fill = Some(Fill::LinearGradient {
            angle_deg: 180.0,
            stops: vec![GradientStop::new(0.0, top), GradientStop::new(1.0, bottom)],
        });
        root.children.push(grad);
        if aurora_text::LayoutDump::from_env().enabled() {
            println!(
                "ribbon surface backend={}",
                self.ribbon_text.backend_label()
            );
        }
        // Bottom 1 px hairline.
        let mut hairline = SceneNode::new(ids.next(), SceneRect::xywh(0, height - 1, width, 1));
        hairline.fill = Some(Fill::Solid(palette.hairline.as_rgba()));
        root.children.push(hairline);

        // Clock button (interactive hand cursor).
        let mut clock_hit = SceneNode::new(ids.next(), region_rect(layout.clock))
            .with_name("ribbon.clock")
            .with_interactive(true)
            .with_cursor(CursorHint::Pointer)
            .with_semantics(Semantics::new("button", clock.clone()));
        clock_hit.radius = 6.0;
        root.children.push(clock_hit);
        push_label(
            &mut root,
            &mut ids,
            "clock",
            &clock,
            clock_style,
            palette.secondary,
            clock_line,
            false,
        );

        // Workspace chips (B20: optional custom name with compact fallback).
        // UF35: slide the active workspace capsule smoothly with SNAPPY SpringRect.
        let active_capsule = layout.chips.get(workspace as usize).map(|active_region| {
            let target = aurora_motion::RectSample::new(
                active_region.x as f32,
                active_region.y as f32,
                active_region.width as f32,
                active_region.height as f32,
                6.0,
            );
            let ribbon = &mut self.ribbons[index];
            let sample = match ribbon.ws_capsule.as_mut() {
                Some(capsule) => {
                    if self.settings.reduce_motion {
                        capsule.snap_to(target);
                    } else if capsule.target() != target {
                        capsule.set_target(target);
                    }
                    capsule.value()
                }
                None => {
                    ribbon.ws_capsule =
                        Some(aurora_motion::SpringRect::new(SpringConfig::SNAPPY, target));
                    target
                }
            };
            let sliding = ribbon.capsule_animating();
            (sample, sliding)
        });
        let capsule_sliding = active_capsule.is_some_and(|(_, sliding)| sliding);
        if let Some((sample, true)) = active_capsule {
            let mut pill = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    sample.x.round() as i32,
                    sample.y.round() as i32,
                    sample.width.round().max(1.0) as i32,
                    sample.height.round().max(1.0) as i32,
                ),
            );
            pill.radius = sample.radius;
            pill.fill = Some(Fill::Solid(palette.card.as_rgba()));
            pill.stroke = Some(Stroke::new(palette.hairline.as_rgba(), 1.0));
            let mut dot = SceneNode::new(ids.next(), SceneRect::xywh(6, 8, 4, 4));
            dot.fill = Some(Fill::Solid(palette.accent.as_rgba()));
            dot.radius = 2.0;
            pill.children.push(dot);
            root.children.push(pill);
        }
        for (ws_index, region) in layout.chips.iter().enumerate() {
            let number = ws_index + 1;
            let active = ws_index as u32 == workspace;
            let ws_name = self
                .workspace_names
                .get(ws_index)
                .map(String::as_str)
                .unwrap_or("");
            let show_name = !ws_name.is_empty() && (!compact_chips || active);
            let mut chip = SceneNode::new(ids.next(), region_rect(*region))
                .with_name(format!("ribbon.ws.{number}"))
                .with_interactive(true)
                .with_cursor(CursorHint::Pointer)
                .with_semantics(Semantics::new(
                    "tab",
                    if ws_name.is_empty() {
                        number.to_string()
                    } else {
                        format!("{number} {ws_name}")
                    },
                ));
            chip.radius = 6.0;
            if active && !capsule_sliding {
                chip.fill = Some(Fill::Solid(palette.card.as_rgba()));
                chip.stroke = Some(Stroke::new(palette.hairline.as_rgba(), 1.0));
                let mut dot = SceneNode::new(ids.next(), SceneRect::xywh(6, 8, 4, 4));
                dot.fill = Some(Fill::Solid(palette.accent.as_rgba()));
                dot.radius = 2.0;
                chip.children.push(dot);
            }
            root.children.push(chip);
            let color = if active {
                palette.text
            } else {
                palette.tertiary
            };
            let number_text = number.to_string();
            let number_width = self.ribbon_text.width(&number_text, number_style, color);
            let number_x = if active {
                region.x as i32 + 14
            } else if show_name {
                region.x as i32 + 7
            } else {
                region.x as i32 + (region.width as i32 - number_width) / 2
            };
            push_label(
                &mut root,
                &mut ids,
                "workspace",
                &number_text,
                number_style,
                color,
                Region::new(
                    number_x,
                    line_y(number_style),
                    14,
                    number_style.line_height.ceil() as i32,
                ),
                false,
            );
            if show_name {
                let name_x = number_x + number_width + 4;
                let max_name_w = (region.x as i32 + region.width as i32 - 6 - name_x).max(8);
                push_label(
                    &mut root,
                    &mut ids,
                    "workspace.name",
                    ws_name,
                    name_style,
                    color,
                    Region::new(
                        name_x,
                        line_y(name_style),
                        max_name_w,
                        name_style.line_height.ceil() as i32,
                    ),
                    false,
                );
            }
            workspace_regions.push((*region, ws_index as u32));
            ribbon_regions.push((*region, RibbonAction::Workspace(ws_index as u32)));
        }

        if layout.app_name.width > 0.0 {
            let mut region = layout.app_name;
            region.y = line_y(app_style) as f64;
            push_label(
                &mut root,
                &mut ids,
                "app",
                &app_name,
                app_style,
                palette.text,
                region,
                false,
            );
        }

        // Search and overview buttons.
        for (region, action, glyph, target_name) in [
            (
                layout.search,
                RibbonAction::Search,
                "search",
                "ribbon.search",
            ),
            (
                layout.overview,
                RibbonAction::Overview,
                "grid",
                "ribbon.overview",
            ),
        ] {
            let mut btn = SceneNode::new(ids.next(), region_rect(region))
                .with_name(target_name)
                .with_interactive(true)
                .with_cursor(CursorHint::Pointer)
                .with_semantics(Semantics::new("button", glyph));
            btn.radius = 6.0;
            root.children.push(btn);
            push_mask_icon(
                &mut root,
                &mut ids,
                self.dock_icon(glyph, 16),
                region,
                palette.tertiary,
                13.0,
            );
            ribbon_regions.push((region, action));
        }

        let dump = aurora_text::LayoutDump::from_env();
        dump.rect("ribbon.clock", layout.clock.rect());
        dump.rect("ribbon.ai", layout.ai.rect());
        dump.rect("ribbon.clock.line", clock_line.rect());
        dump.rect("ribbon.app", layout.app_name.rect());
        dump.rect("ribbon.overview", layout.overview.rect());

        // Third-party SNI tray.
        for (slot, region) in tray_layout.items.iter().enumerate() {
            let expanded = active_tray_key.as_deref() == tray_keys.get(slot).map(String::as_str);
            let mut item_node = SceneNode::new(ids.next(), region_rect(*region))
                .with_name(format!("ribbon.tray.{slot}"))
                .with_interactive(true)
                .with_cursor(CursorHint::Pointer)
                .with_semantics(Semantics::new(
                    "button",
                    tray_titles.get(slot).map_or("tray", String::as_str),
                ));
            item_node.radius = 5.0;
            if expanded {
                let a = palette.accent;
                item_node.fill = Some(Fill::Solid([a.r(), a.g(), a.b(), 36]));
                item_node.stroke = Some(Stroke::new([a.r(), a.g(), a.b(), 107], 1.0));
            }
            let ix = ((region.width as i32) - 16) / 2;
            let iy = ((region.height as i32) - 16) / 2;
            let mut icon_node = SceneNode::new(ids.next(), SceneRect::xywh(ix, iy, 16, 16));
            icon_node.radius = 4.0;
            if let Some(Some(image)) = tray_icons.get(slot) {
                icon_node.image = Some(rgba_icon(image));
            } else {
                let title = tray_titles.get(slot).map_or("?", String::as_str);
                let tint = TILE_TINTS[icon_tint(title)];
                icon_node.fill = Some(Fill::Solid([tint.0, tint.1, tint.2, 255]));
            }
            item_node.children.push(icon_node);
            root.children.push(item_node);
            dump.rect(&format!("ribbon.tray.{slot}"), region.rect());
            ribbon_regions.push((*region, RibbonAction::TrayItem(slot)));
        }
        if let (Some(overflow), Some(label)) = (tray_layout.overflow, overflow_label.as_deref()) {
            let mut ov = SceneNode::new(ids.next(), region_rect(overflow))
                .with_name("ribbon.tray.overflow")
                .with_interactive(true)
                .with_cursor(CursorHint::Pointer)
                .with_semantics(Semantics::new("button", label));
            ov.radius = 5.0;
            let color = if overflow_open {
                let a = palette.accent;
                ov.fill = Some(Fill::Solid([a.r(), a.g(), a.b(), 36]));
                ov.stroke = Some(Stroke::new([a.r(), a.g(), a.b(), 107], 1.0));
                palette.accent
            } else {
                palette.secondary
            };
            root.children.push(ov);
            push_label(
                &mut root,
                &mut ids,
                "tray-overflow",
                label,
                overflow_style,
                color,
                overflow,
                true,
            );
            dump.rect("ribbon.tray.overflow", overflow.rect());
            ribbon_regions.push((overflow, RibbonAction::TrayOverflow));
        }
        if let Some(sep) = tray_layout.separator {
            let mut sep_node = SceneNode::new(ids.next(), region_rect(sep));
            sep_node.fill = Some(Fill::Solid(palette.hairline.as_rgba()));
            root.children.push(sep_node);
        }

        ribbon_regions.push((layout.clock, RibbonAction::Clock));

        // UF22 · `.ime-ribbon-pill` + optional amber `.ime-ribbon-net` badge
        // (ime-v2.css): clickable input-method indicator immediately left of
        // the clock.
        let mut ime_node = SceneNode::new(ids.next(), region_rect(ime_pill))
            .with_name("ribbon.ime")
            .with_interactive(true)
            .with_cursor(CursorHint::Pointer)
            .with_semantics(Semantics::new("button", ime_lang.clone()));
        ime_node.radius = 6.0;
        if ime_open {
            let a = palette.accent;
            ime_node.fill = Some(Fill::Solid([a.r(), a.g(), a.b(), 36]));
            ime_node.stroke = Some(Stroke::new([a.r(), a.g(), a.b(), 107], 1.0));
        } else {
            ime_node.fill = Some(Fill::Solid(palette.card.as_rgba()));
        }
        root.children.push(ime_node);
        let lang_bounds = if ime_net {
            Region::new(ime_pill_x + 8, ime_pill_y, ime_lang_w, ime_pill_h)
        } else {
            ime_pill
        };
        push_label(
            &mut root,
            &mut ids,
            "ime-lang",
            &ime_lang,
            ime_lang_style,
            if ime_open {
                palette.accent
            } else {
                palette.text
            },
            lang_bounds,
            true,
        );
        dump.rect("ribbon.ime", ime_pill.rect());
        ribbon_regions.push((ime_pill, RibbonAction::Ime));

        // UF46: live screen-recording timer capsule (`.rec-pill`, screenshot-v1.html).
        if let Some(rec) = self.recording.as_ref() {
            let elapsed = rec.elapsed_text();
            let rec_style =
                TextStyle::new(10.0 * scale, 13.0 * scale, "JetBrains Mono").weight(WEIGHT_STRONG);
            let time_w =
                self.ribbon_text
                    .width(&elapsed, rec_style, TextColor::rgba(255, 255, 255, 255));
            let pill_h = 22;
            let pill_w = 7 + 7 + 6 + time_w + 6 + 9 + 8;
            let pill_x = (ime_pill_x - pill_w - 8)
                .max((layout.overview.x + layout.overview.width) as i32 + 8);
            let pill_y = (height - pill_h) / 2;
            let rec_region = Region::new(pill_x, pill_y, pill_w, pill_h);
            let rec_bg = if theme.dark {
                [0xFF, 0x45, 0x3A, 255]
            } else {
                [0xD9, 0x2D, 0x20, 255]
            };
            let mut pill = SceneNode::new(ids.next(), region_rect(rec_region))
                .with_name("ribbon.recording")
                .with_interactive(true)
                .with_cursor(CursorHint::Pointer)
                .with_semantics(Semantics::new("button", "recording"));
            pill.radius = 11.0;
            pill.fill = Some(Fill::Solid(rec_bg));
            // Pulsing white dot (`7×7`).
            let mut dot = SceneNode::new(ids.next(), SceneRect::xywh(7, (pill_h - 7) / 2, 7, 7));
            dot.radius = 3.5;
            dot.fill = Some(Fill::Solid([255, 255, 255, 255]));
            pill.children.push(dot);
            // Stop square (`9×9`, radius `2`).
            let mut stop = SceneNode::new(
                ids.next(),
                SceneRect::xywh(pill_w - 8 - 9, (pill_h - 9) / 2, 9, 9),
            );
            stop.radius = 2.0;
            stop.fill = Some(Fill::Solid([255, 255, 255, 235]));
            pill.children.push(stop);
            root.children.push(pill);
            push_label(
                &mut root,
                &mut ids,
                "recording.timer",
                &elapsed,
                rec_style,
                TextColor::rgba(255, 255, 255, 255),
                Region::new(pill_x + 20, pill_y, time_w + 4, pill_h),
                true,
            );
            dump.rect("ribbon.recording", rec_region.rect());
            ribbon_regions.push((rec_region, RibbonAction::StopRecording));
        }

        if ime_net {
            let badge_h = 16;
            let badge_x = ime_pill_x + 8 + ime_lang_w + 5;
            let badge_y = (height - badge_h) / 2;
            let (bg, border, fg) = if theme.dark {
                (
                    [0xF5, 0xB9, 0x4C, 51],
                    [0xF5, 0xB9, 0x4C, 140],
                    TextColor::rgba(0xF5, 0xB9, 0x4C, 255),
                )
            } else {
                (
                    [0xB4, 0x6C, 0x0C, 36],
                    [0xB4, 0x6C, 0x0C, 115],
                    TextColor::rgba(0x9C, 0x5B, 0x08, 255),
                )
            };
            let mut net_node = SceneNode::new(
                ids.next(),
                SceneRect::xywh(badge_x, badge_y, ime_net_w, badge_h),
            )
            .with_name("ribbon.ime.net")
            .with_semantics(Semantics::new("status", "NET"));
            net_node.fill = Some(Fill::Solid(bg));
            net_node.stroke = Some(Stroke::new(border, 1.0));
            net_node.radius = 4.0;
            root.children.push(net_node);
            push_label(
                &mut root,
                &mut ids,
                "ime-net",
                "NET",
                ime_net_style,
                fg,
                Region::new(badge_x, badge_y, ime_net_w, badge_h),
                true,
            );
            dump.rect(
                "ribbon.ime.net",
                aurora_text::Rect::new(
                    badge_x as f32,
                    badge_y as f32,
                    ime_net_w as f32,
                    badge_h as f32,
                ),
            );
        }

        // AI chip.
        let ai = layout.ai;
        let mut ai_node = SceneNode::new(ids.next(), region_rect(ai))
            .with_name("ribbon.ai")
            .with_interactive(true)
            .with_cursor(CursorHint::Pointer)
            .with_semantics(Semantics::new("button", "AI"));
        ai_node.radius = 6.0;
        ai_node.fill = Some(Fill::LinearGradient {
            angle_deg: 120.0,
            stops: vec![
                GradientStop::new(0.0, [64, 110, 255, 41]),
                GradientStop::new(1.0, [139, 92, 246, 51]),
            ],
        });
        ai_node.stroke = Some(Stroke::new([139, 92, 246, 71], 1.0));
        root.children.push(ai_node);
        let sparkle = Region::new(ai.x as i32 + 7, ai.y as i32, 11, ai.height as i32);
        push_mask_icon(
            &mut root,
            &mut ids,
            self.status_icon("sparkle", 11),
            sparkle,
            TextColor::rgba(155, 123, 255, 255),
            11.0,
        );
        push_label(
            &mut root,
            &mut ids,
            "ai",
            "AI",
            ai_style,
            palette.text,
            Region::new(
                ai.x as i32 + 23,
                line_y(ai_style),
                ai.width as i32 - 30,
                ai_style.line_height.ceil() as i32,
            ),
            false,
        );
        ribbon_regions.push((layout.ai, RibbonAction::Ai));

        let wifi_tint = if self.network_summary().starts_with("Offline") {
            palette.tertiary
        } else {
            palette.secondary
        };
        for (region, name, tint, action) in [
            (layout.wifi, "wifi", wifi_tint, RibbonAction::Wifi),
            (
                layout.volume,
                "volume",
                palette.secondary,
                RibbonAction::Volume,
            ),
            (
                layout.battery,
                "battery",
                palette.secondary,
                RibbonAction::Battery,
            ),
            (
                layout.bell,
                "bell",
                palette.secondary,
                RibbonAction::Notifications,
            ),
        ] {
            let mut btn = SceneNode::new(ids.next(), region_rect(region))
                .with_name(format!("ribbon.{name}"))
                .with_interactive(true)
                .with_cursor(CursorHint::Pointer)
                .with_semantics(Semantics::new("button", name));
            btn.radius = 6.0;
            root.children.push(btn);
            push_mask_icon(
                &mut root,
                &mut ids,
                self.dock_icon(name, 16),
                region,
                tint,
                13.5,
            );
            ribbon_regions.push((region, action));
        }

        // UF40: play the Aurora login chord once on the shell's first presented
        // ribbon frame (non-blocking through the resident PipeWire mixer).
        if !self.startup_sound_played {
            self.startup_sound_played = true;
            self.play_sound(aurora_common::ipc::SoundEvent::DesktopLogin, None);
        }

        // UF41: microphone privacy indicator dot on the volume control whenever
        // an application holds an active PipeWire audio capture stream.
        if let Some(mic_apps) = self
            .quick_settings
            .audio
            .as_ref()
            .map(|a| &a.active_mic_apps)
            .filter(|apps| !apps.is_empty())
        {
            let diameter = (7.0 * scale).round();
            let dot = Region::from_floats(
                layout.volume.x + layout.volume.width - 2.0 - f64::from(diameter),
                layout.volume.y + 3.0,
                diameter.into(),
                diameter.into(),
            );
            let mut halo = SceneNode::new(
                ids.next(),
                region_rect(Region::from_floats(
                    dot.x - 1.5,
                    dot.y - 1.5,
                    dot.width + 3.0,
                    dot.height + 3.0,
                )),
            );
            halo.radius = diameter * 0.5 + 1.5;
            halo.fill = Some(Fill::Solid(if theme.dark {
                [8, 13, 16, 235]
            } else {
                [255, 255, 255, 255]
            }));
            root.children.push(halo);
            let mut pill = SceneNode::new(ids.next(), region_rect(dot))
                .with_name("ribbon.mic.privacy")
                .with_semantics(Semantics::new("status", mic_apps.join(", ")));
            pill.radius = diameter * 0.5;
            // Warm amber privacy indicator (#F59E0B) visible on both dark & light ribbons.
            pill.fill = Some(Fill::Solid([0xF5, 0x9E, 0x0B, 255]));
            root.children.push(pill);
            dump.rect("ribbon.mic.privacy", dot.rect());
        }

        // Unread notification badge.
        let unread = self.history.unread().min(9);
        if unread > 0 {
            let diameter = (11.0 * scale).round();
            let badge = Region::from_floats(
                layout.bell.x + layout.bell.width - 1.0 - f64::from(diameter),
                layout.bell.y + 2.0,
                diameter.into(),
                diameter.into(),
            );
            let mut halo = SceneNode::new(
                ids.next(),
                region_rect(Region::from_floats(
                    badge.x - 1.5,
                    badge.y - 1.5,
                    badge.width + 3.,
                    badge.height + 3.,
                )),
            );
            halo.radius = diameter * 0.5 + 1.5;
            halo.fill = Some(Fill::Solid(if theme.dark {
                [8, 13, 16, 230]
            } else {
                [255, 255, 255, 255]
            }));
            root.children.push(halo);
            let mut pill = SceneNode::new(ids.next(), region_rect(badge));
            pill.radius = diameter * 0.5;
            pill.fill = Some(Fill::Solid(palette.accent.as_rgba()));
            root.children.push(pill);
            push_label(
                &mut root,
                &mut ids,
                "badge",
                &unread.to_string(),
                TextStyle::new(7.0 * scale, 9.0 * scale, "Inter").weight(WEIGHT_STRONG),
                palette.on_accent,
                badge,
                true,
            );
        }

        // Avatar button + chevron.
        let avatar_hit_region = Region::new(layout.avatar.x as i32 - 1, 3, 44, 26);
        let mut avatar_btn = SceneNode::new(ids.next(), region_rect(avatar_hit_region))
            .with_name("ribbon.avatar")
            .with_interactive(true)
            .with_cursor(CursorHint::Pointer)
            .with_semantics(Semantics::new("button", "account"));
        avatar_btn.radius = 6.0;
        root.children.push(avatar_btn);

        let avatar = layout.avatar;
        let mut av_disc = SceneNode::new(ids.next(), region_rect(avatar));
        av_disc.radius = 12.0;
        av_disc.fill = Some(Fill::LinearGradient {
            angle_deg: 135.0,
            stops: vec![
                GradientStop::new(0.0, [74, 123, 255, 255]),
                GradientStop::new(1.0, [34, 197, 138, 255]),
            ],
        });
        root.children.push(av_disc);
        let initial = self
            .user_name()
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "A".to_string());
        push_label(
            &mut root,
            &mut ids,
            "avatar",
            &initial,
            TextStyle::new(9.5 * scale, 12.0 * scale, "Inter").weight(WEIGHT_STRONG),
            TextColor::rgba(255, 255, 255, 255),
            avatar,
            true,
        );
        push_mask_icon(
            &mut root,
            &mut ids,
            self.status_icon("chevron", 10),
            Region::new(avatar.x as i32 + 29, 11, 10, 10),
            palette.tertiary,
            10.0,
        );
        ribbon_regions.push((avatar_hit_region, RibbonAction::Avatar));

        // Fullscreen fade + auto-hide fallback when surface_anim is absent.
        let hidden_fallback = self.ribbons[index].auto_hidden
            && !self.ribbons[index].revealed
            && self.ribbons[index].anim.is_none();
        let fade = if hidden_fallback {
            0.0
        } else {
            self.chrome_opacity(&self.ribbons[index].output)
        };
        let fonts = self.ribbon_text.engine();
        let Some(ribbon) = self.ribbons.get_mut(index) else {
            return Ok(());
        };
        ribbon.regions = ribbon_regions;
        ribbon.workspace_regions = workspace_regions;
        let controls = ribbon
            .regions
            .iter()
            .map(|(r, _)| r.rounded(6.))
            .chain(ribbon.workspace_regions.iter().map(|(r, _)| r.rounded(6.)));
        let mut presses = Vec::new();
        for effect in ribbon.feedback.effects(&theme, controls) {
            if let Some((radius, tint)) = effect.tint {
                let mut tint_node = SceneNode::new(ids.next(), region_rect(effect.bounds));
                tint_node.radius = radius;
                tint_node.fill = Some(Fill::Solid(tint.as_rgba()));
                root.children.push(tint_node);
            }
            if effect.scale < 1.0 {
                presses.push(effect);
            }
        }
        dock::submit_with_effects(
            &ribbon.surface,
            &mut ribbon.pool,
            fonts,
            &theme,
            &root,
            (width, height),
            fade,
            presses.into_iter(),
        )
    }

    pub(super) fn activate_ribbon(
        &mut self,
        action: RibbonAction,
        region: Region,
        index: usize,
        qh: &QueueHandle<Self>,
    ) {
        use aurora_common::ipc::SoundEvent;
        match action {
            RibbonAction::TrayItem(slot) => {
                self.play_sound(SoundEvent::ButtonClick, None);
                if let Some(key) = self.tray.items.get(slot).map(|item| item.key.clone()) {
                    let output = self.ribbons[index].output.clone();
                    let anchor_right_x = (region.x + region.width).round() as i32;
                    let cx = (region.x + region.width * 0.5).round() as i32;
                    let cy = (region.y + region.height * 0.5).round() as i32;
                    self.activate_tray_item(&key, cx, cy, &output, anchor_right_x, qh);
                }
            }
            RibbonAction::TrayOverflow => {
                self.play_sound(SoundEvent::MenuOpen, None);
                let output = self.ribbons[index].output.clone();
                let width = self.ribbons[index].width.max(1) as i32;
                let cap = chrome::app_tray_inline_cap(width);
                let anchor_right_x = (region.x + region.width).round() as i32;
                if let Err(err) = self.open_tray_overflow(&output, anchor_right_x, cap, qh) {
                    eprintln!("could not open tray overflow: {err:#}");
                }
            }
            RibbonAction::StopRecording => {
                self.play_sound(SoundEvent::ButtonClick, None);
                self.stop_recording();
            }
            RibbonAction::Ime => {
                self.play_sound(
                    if self.ime_popup.is_some() {
                        SoundEvent::MenuClose
                    } else {
                        SoundEvent::MenuOpen
                    },
                    None,
                );
                let output = self.ribbons[index].output.clone();
                let anchor_right_x = (region.x + region.width).round() as i32;
                if let Err(err) = self.toggle_ime_menu(&output, anchor_right_x, qh) {
                    eprintln!("could not open IME menu: {err:#}");
                }
            }
            RibbonAction::Workspace(workspace) => {
                self.play_sound(SoundEvent::ButtonClick, None);
                let output = Some(self.output_index(&self.ribbons[index].output));
                self.queue_command(ShellCommand::SwitchWorkspace {
                    index: workspace,
                    output,
                });
            }
            RibbonAction::Search => {
                self.play_sound(SoundEvent::ButtonClick, None);
                let output = self.ribbons[index].output.clone();
                if let Err(err) = self.toggle_launcher_on(OverlayMode::Apps, Some(output), qh) {
                    eprintln!("overlay toggle failed: {err:?}");
                }
            }
            RibbonAction::Overview => {
                self.play_sound(SoundEvent::ButtonClick, None);
                let output = Some(self.output_index(&self.ribbons[index].output));
                self.queue_command(ShellCommand::ToggleOverview { output });
            }
            RibbonAction::Ai => {
                self.play_sound(SoundEvent::MenuOpen, None);
                if let Err(err) = self.open_drawer(chrome::DrawerTab::Ai, qh) {
                    eprintln!("drawer open failed: {err:?}");
                }
            }
            RibbonAction::Clock => {
                // The design sends the clock to the calendar popover, not to a
                // drawer page: `.cal` is its own 324 px surface under the
                // clock.
                if self
                    .calendar
                    .as_ref()
                    .is_some_and(|calendar| !calendar.closing)
                {
                    self.play_sound(SoundEvent::MenuClose, None);
                    self.close_calendar();
                } else {
                    self.play_sound(SoundEvent::MenuOpen, None);
                    if let Err(err) = self.open_calendar(qh) {
                        eprintln!("calendar open failed: {err:?}");
                    }
                }
            }
            RibbonAction::Wifi | RibbonAction::Volume | RibbonAction::Battery => {
                self.play_sound(SoundEvent::MenuOpen, None);
                if let Err(err) = self.open_drawer(chrome::DrawerTab::Quick, qh) {
                    eprintln!("drawer open failed: {err:?}");
                }
            }
            RibbonAction::Notifications => {
                self.play_sound(SoundEvent::MenuOpen, None);
                if let Err(err) = self.open_drawer(chrome::DrawerTab::Notifications, qh) {
                    eprintln!("drawer open failed: {err:?}");
                }
            }
            RibbonAction::Avatar => {
                self.play_sound(SoundEvent::MenuOpen, None);
                let output = self.ribbons[index].output.clone();
                if let Err(err) = self.open_session_menu(&output, qh) {
                    eprintln!("session menu failed: {err:?}");
                }
            }
        }
    }

    // --- clipboard popover --------------------------------------------------

    /// Redraw every ribbon (used after a theme change).
    pub(super) fn draw_ribbon_all(&mut self) -> Result<()> {
        let indices: Vec<usize> = (0..self.ribbons.len()).collect();
        for index in indices {
            self.draw_ribbon(index)?;
        }
        Ok(())
    }

    // --- fullscreen -------------------------------------------------------
}
