use super::*;

/// A click on the ribbon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RibbonAction {
    Workspace(u32),
    Search,
    Overview,
    TrayItem(usize),
    TrayOverflow,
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
    pub(super) configured: bool,
    /// Click targets on this ribbon.
    pub(super) regions: Vec<(Region, RibbonAction)>,
    /// Workspace chip hit areas. Kept separate from `regions` because the
    /// overview also switches workspaces and reads this list.
    workspace_regions: Vec<(Region, u32)>,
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
        let surface = self.compositor_state.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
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
            configured: false,
            regions: Vec::new(),
            workspace_regions: Vec::new(),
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
            .unwrap_or_default();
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
        let clock_width =
            self.ribbon_text
                .width(&mut self.text, &clock, clock_style, palette.secondary);
        let mut layout = ribbon_layout(
            width,
            self.workspace_count,
            workspace,
            self.ribbon_text
                .width(&mut self.text, &app_name, app_style, palette.text),
            clock_width,
            chrome::ai_label_slot(
                scale,
                self.ribbon_text
                    .width(&mut self.text, "AI", ai_style, palette.text),
            ),
        );
        let tray_cap = chrome::app_tray_inline_cap(width);
        let overflow_count = self.tray.items.len().saturating_sub(tray_cap);
        let overflow_label = (overflow_count > 0).then(|| format!("+{overflow_count}"));
        let overflow_style =
            TextStyle::new(9.5 * scale, 12.0 * scale, "JetBrains Mono").weight(WEIGHT_LABEL);
        let overflow_label_width = overflow_label.as_deref().map_or(0, |label| {
            self.ribbon_text
                .width(&mut self.text, label, overflow_style, palette.secondary)
        });
        let tray_layout = chrome::app_tray_layout(
            width,
            layout.clock.x as i32,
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
        // Keep a long window title clear of the third-party tray just as it
        // clears the clock when the tray is empty.
        if !tray_layout.items.is_empty() {
            let max_app_w =
                (tray_layout.left_edge - layout.app_name.x as i32 - 2 * 24 - 3 * 9).max(0);
            if layout.app_name.width as i32 > max_app_w {
                layout.app_name.width = f64::from(max_app_w);
                layout.search.x = layout.app_name.x + layout.app_name.width + 9.0;
                layout.overview.x = layout.search.x + 24.0 + 9.0;
            }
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
        let mut pixels = vec![0; width as usize * height as usize * 4];
        let mut surface = ribbon_canvas::surface(&mut pixels, width, height)?;
        let mut canvas = ribbon_canvas::RibbonCanvas {
            target: surface.canvas(),
        };
        let mut ribbon_regions: Vec<(Region, RibbonAction)> = Vec::new();
        let mut workspace_regions: Vec<(Region, u32)> = Vec::new();

        // The design's gradient runs from rgba(8,13,16,.88) at the top to .42
        // at the bottom, over a 22 px blur. The blur is the compositor's
        // acrylic; the gradient is ours. Omit the opaque backing whenever
        // compositor acrylic is active and transparency is allowed so wallpaper
        // light bleeds through the topbar glass cleanly.
        let translucent = self.ribbons[index].acrylic.is_some() && !self.settings.opaque_panels();
        if !translucent {
            let base = if theme.dark {
                [0x04u8, 0x07, 0x0A]
            } else {
                [0xF2u8, 0xF6, 0xF4]
            };
            canvas.fill(
                Region::new(0, 0, width, height),
                0.,
                TextColor::rgba(base[0], base[1], base[2], 255),
            );
        }
        let (top, bottom) = chrome::ribbon_gradient(&theme);
        canvas.gradient(Region::new(0, 0, width, height), 0., 180., [top, bottom]);
        if aurora_text::LayoutDump::from_env().enabled() {
            println!(
                "ribbon surface backend={}",
                self.ribbon_text.backend_label()
            );
        }
        // The hairline along the bottom edge is what makes the ribbon read as
        // a separate band from the wallpaper.
        canvas.fill(Region::new(0, height - 1, width, 1), 0., palette.hairline);
        self.ribbon_text.draw(
            &mut self.text,
            &mut canvas,
            "clock",
            &clock,
            clock_style,
            palette.secondary,
            clock_line,
            false,
        );

        // Workspace chips: the number in mono 9.5, the active one carrying a
        // 4 px accent dot before it. The design's active chip is a 6 px-radius
        // card with a hairline inset. Only the active chip carries a dot.
        for (index, region) in layout.chips.iter().enumerate() {
            let number = index + 1;
            // The compositor sends a 0-based index; the chip
            // shows the 1-based label. Comparing the label instead would
            // highlight the wrong chip for every workspace.
            let active = index as u32 == workspace;
            if active {
                canvas.fill(*region, 6., palette.card);
                // .ws-chip.on inset hairline and ::before accent dot.
                canvas.outline(*region, 6., palette.hairline.as_rgba());
                canvas.fill(
                    Region::new(region.x as i32 + 6, region.y as i32 + 8, 4, 4),
                    2.,
                    palette.accent,
                );
            }
            let color = if active {
                palette.text
            } else {
                palette.tertiary
            };
            // With the dot present the number starts after it (6 + 4 + 4 px
            // gap); without one it is centred in the chip.
            let number_text = number.to_string();
            let number_width =
                self.ribbon_text
                    .width(&mut self.text, &number_text, number_style, color);
            let number_x = if active {
                region.x as i32 + 14
            } else {
                region.x as i32 + (region.width as i32 - number_width) / 2
            };
            self.ribbon_text.draw(
                &mut self.text,
                &mut canvas,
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
            workspace_regions.push((*region, index as u32));
            ribbon_regions.push((*region, RibbonAction::Workspace(index as u32)));
        }

        if layout.app_name.width > 0.0 {
            let mut region = layout.app_name;
            region.y = line_y(app_style) as f64;
            self.ribbon_text.draw(
                &mut self.text,
                &mut canvas,
                "app",
                &app_name,
                app_style,
                palette.text,
                region,
                false,
            );
        }

        // Search and overview, drawn as glyph buttons because the icon theme's
        // 13 px SVGs have no raster at that size — the 16 px PNGs do.
        for (region, action, glyph) in [
            (layout.search, RibbonAction::Search, "search"),
            (layout.overview, RibbonAction::Overview, "grid"),
        ] {
            // .tb-tool is transparent until hovered.
            canvas.icon(self.dock_icon(glyph, 16), region, palette.tertiary, 13.);
            ribbon_regions.push((region, action));
        }

        let dump = aurora_text::LayoutDump::from_env();
        dump.rect("ribbon.clock", layout.clock.rect());
        dump.rect("ribbon.ai", layout.ai.rect());
        dump.rect("ribbon.clock.line", clock_line.rect());
        dump.rect("ribbon.app", layout.app_name.rect());
        dump.rect("ribbon.overview", layout.overview.rect());

        // Third-party SNI tray (`.app-tray`, `.tray-app`, `.tray-overflow`, `.app-tray-sep`).
        for (slot, region) in tray_layout.items.iter().enumerate() {
            let expanded = active_tray_key.as_deref() == tray_keys.get(slot).map(String::as_str);
            if expanded {
                let a = palette.accent;
                canvas.fill(*region, 5., TextColor::rgba(a.r(), a.g(), a.b(), 36));
                canvas.outline(*region, 5., [a.r(), a.g(), a.b(), 107]);
            }
            if let Some(Some(image)) = tray_icons.get(slot) {
                canvas.color_icon(image, *region, 16., 4.);
            } else {
                let title = tray_titles.get(slot).map_or("?", String::as_str);
                let tint = TILE_TINTS[icon_tint(title)];
                let icon_box = Region::new(
                    region.x as i32 + (region.width as i32 - 16) / 2,
                    region.y as i32 + (region.height as i32 - 16) / 2,
                    16,
                    16,
                );
                canvas.fill(icon_box, 4., TextColor::rgba(tint.0, tint.1, tint.2, 255));
            }
            dump.rect(&format!("ribbon.tray.{slot}"), region.rect());
            ribbon_regions.push((*region, RibbonAction::TrayItem(slot)));
        }
        if let (Some(overflow), Some(label)) = (tray_layout.overflow, overflow_label.as_deref()) {
            let color = if overflow_open {
                let a = palette.accent;
                canvas.fill(overflow, 5., TextColor::rgba(a.r(), a.g(), a.b(), 36));
                canvas.outline(overflow, 5., [a.r(), a.g(), a.b(), 107]);
                palette.accent
            } else {
                palette.secondary
            };
            self.ribbon_text.draw(
                &mut self.text,
                &mut canvas,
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
            canvas.fill(sep, 0., palette.hairline);
        }

        ribbon_regions.push((layout.clock, RibbonAction::Clock));

        let ai = layout.ai;
        // prototype.html .ai-chip uses its own two stops across accents.
        canvas.gradient(ai, 6., 120., [[64, 110, 255, 41], [139, 92, 246, 51]]);
        canvas.outline(ai, 6., [139, 92, 246, 71]);
        // .ai-chip: 7 px inset, 11 px sparkle and a 5 px gap before AI.
        let sparkle = Region::new(ai.x as i32 + 7, ai.y as i32, 11, ai.height as i32);
        canvas.icon(
            self.status_icon("sparkle", 11),
            sparkle,
            TextColor::rgba(155, 123, 255, 255),
            11.,
        );
        self.ribbon_text.draw(
            &mut self.text,
            &mut canvas,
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
            canvas.icon(self.dock_icon(name, 16), region, tint, 13.5);
            ribbon_regions.push((region, action));
        }

        // The unread badge counts the same history the drawer's notification
        // tab does, so marking everything read clears both. `min(9)` keeps a
        // two-digit count from overflowing the 11 px badge; the exact number
        // is in the drawer.
        let unread = self.history.unread().min(9);
        if unread > 0 {
            let diameter = (11.0 * scale).round();
            let badge = Region::from_floats(
                layout.bell.x + layout.bell.width - 1.0 - f64::from(diameter),
                layout.bell.y + 2.0,
                diameter.into(),
                diameter.into(),
            );
            canvas.fill(
                Region::from_floats(
                    badge.x - 1.5,
                    badge.y - 1.5,
                    badge.width + 3.,
                    badge.height + 3.,
                ),
                diameter * 0.5 + 1.5,
                if theme.dark {
                    TextColor::rgba(8, 13, 16, 230)
                } else {
                    TextColor::rgba(255, 255, 255, 255)
                },
            );
            canvas.fill(badge, diameter * 0.5, palette.accent);
            self.ribbon_text.draw(
                &mut self.text,
                &mut canvas,
                "badge",
                &unread.to_string(),
                TextStyle::new(7.0 * scale, 9.0 * scale, "Inter").weight(WEIGHT_STRONG),
                palette.on_accent,
                badge,
                true,
            );
        }

        // The avatar is the design's gradient disc with the user's initial.
        let avatar = layout.avatar;
        canvas.gradient(
            avatar,
            12.,
            135.,
            [[74, 123, 255, 255], [34, 197, 138, 255]],
        );
        let initial = self
            .user_name()
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "A".to_string());
        self.ribbon_text.draw(
            &mut self.text,
            &mut canvas,
            "avatar",
            &initial,
            TextStyle::new(9.5 * scale, 12.0 * scale, "Inter").weight(WEIGHT_STRONG),
            TextColor::rgba(255, 255, 255, 255),
            avatar,
            true,
        );
        // .user-btn includes the chevron and padding in its hit target.
        canvas.icon(
            self.status_icon("chevron", 10),
            Region::new(avatar.x as i32 + 29, 11, 10, 10),
            palette.tertiary,
            10.,
        );
        ribbon_regions.push((
            Region::new(avatar.x as i32 - 1, 3, 44, 26),
            RibbonAction::Avatar,
        ));

        // The fade applies to the fullscreen output only: the design keeps the
        // other screens' ribbons up while one app is fullscreen.
        let fade = self.chrome_opacity(&self.ribbons[index].output);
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
                canvas.fill(effect.bounds, radius, tint);
            }
            if effect.scale < 1.0 {
                presses.push(effect);
            }
        }
        drop(surface);
        for effect in presses {
            aurora_text::shrink_region(
                &mut pixels,
                width,
                height,
                effect.bounds.rect(),
                effect.scale,
            );
        }
        let (buffer, dst) = ribbon
            .pool
            .create_buffer(width, height, width * 4, wl_shm::Format::Argb8888)
            .context("creating ribbon buffer")?;
        // Skia and wl_shm both use premultiplied BGRA. Fade all four channels together.
        if fade >= 1.0 {
            dst.copy_from_slice(&pixels);
        } else {
            for (to, from) in dst.iter_mut().zip(pixels) {
                *to = (from as f32 * fade).round() as u8;
            }
        }
        ribbon
            .surface
            .wl_surface()
            .damage_buffer(0, 0, width, height);
        buffer
            .attach_to(ribbon.surface.wl_surface())
            .context("attaching ribbon buffer")?;
        ribbon.surface.commit();
        Ok(())
    }

    pub(super) fn activate_ribbon(
        &mut self,
        action: RibbonAction,
        region: Region,
        index: usize,
        qh: &QueueHandle<Self>,
    ) {
        match action {
            RibbonAction::TrayItem(slot) => {
                if let Some(key) = self.tray.items.get(slot).map(|item| item.key.clone()) {
                    let output = self.ribbons[index].output.clone();
                    let anchor_right_x = (region.x + region.width).round() as i32;
                    let cx = (region.x + region.width * 0.5).round() as i32;
                    let cy = (region.y + region.height * 0.5).round() as i32;
                    self.activate_tray_item(&key, cx, cy, &output, anchor_right_x, qh);
                }
            }
            RibbonAction::TrayOverflow => {
                let output = self.ribbons[index].output.clone();
                let width = self.ribbons[index].width.max(1) as i32;
                let cap = chrome::app_tray_inline_cap(width);
                let anchor_right_x = (region.x + region.width).round() as i32;
                if let Err(err) = self.open_tray_overflow(&output, anchor_right_x, cap, qh) {
                    eprintln!("could not open tray overflow: {err:#}");
                }
            }
            RibbonAction::Workspace(workspace) => {
                let output = Some(self.output_index(&self.ribbons[index].output));
                self.queue_command(ShellCommand::SwitchWorkspace {
                    index: workspace,
                    output,
                });
            }
            RibbonAction::Search => {
                let output = self.ribbons[index].output.clone();
                if let Err(err) = self.toggle_launcher_on(OverlayMode::Apps, Some(output), qh) {
                    eprintln!("overlay toggle failed: {err:?}");
                }
            }
            RibbonAction::Overview => {
                let output = Some(self.output_index(&self.ribbons[index].output));
                self.queue_command(ShellCommand::ToggleOverview { output });
            }
            RibbonAction::Ai => {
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
                    self.close_calendar();
                } else if let Err(err) = self.open_calendar(qh) {
                    eprintln!("calendar open failed: {err:?}");
                }
            }
            RibbonAction::Wifi | RibbonAction::Volume | RibbonAction::Battery => {
                if let Err(err) = self.open_drawer(chrome::DrawerTab::Quick, qh) {
                    eprintln!("drawer open failed: {err:?}");
                }
            }
            RibbonAction::Notifications => {
                if let Err(err) = self.open_drawer(chrome::DrawerTab::Notifications, qh) {
                    eprintln!("drawer open failed: {err:?}");
                }
            }
            RibbonAction::Avatar => {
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
