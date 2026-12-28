//! Skia + `aurora-scene` rendering for the Smart Centre drawer (AI assistant,
//! Notifications, Quick Settings) and the AI permission approval modal.

use super::dock::{
    IdGen, alpha_mask_icon, orb_gradient, push_control_highlight, push_dashed_rounded_rect,
    region_rect, rgba_icon, submit_with_effects,
};
use super::*;

use aurora_scene::{
    Fill, GradientStop, Label as SceneLabel, Node as SceneNode, Rect as SceneRect, Semantics,
    Stroke, TextAlign,
};

fn ai_card_border_gradient(high_contrast: bool, hairline: [u8; 4]) -> Fill {
    if high_contrast {
        Fill::Solid(hairline)
    } else {
        Fill::LinearGradient {
            angle_deg: 90.0,
            stops: vec![
                GradientStop::new(0.0, [0x40, 0x6E, 0xFF, 150]),
                GradientStop::new(1.0, [0x22, 0xC5, 0x8A, 150]),
            ],
        }
    }
}

fn ai_send_gradient() -> Fill {
    Fill::LinearGradient {
        angle_deg: 90.0,
        stops: vec![
            GradientStop::new(0.0, [0x40, 0x6E, 0xFF, 255]),
            GradientStop::new(1.0, [0x8B, 0x5C, 0xF6, 255]),
        ],
    }
}

fn ai_progress_orb_gradient() -> Fill {
    Fill::LinearGradient {
        angle_deg: 135.0,
        stops: vec![
            GradientStop::new(0.0, [0x7C, 0x5E, 0xF7, 255]),
            GradientStop::new(1.0, [0x46, 0x67, 0xF0, 255]),
        ],
    }
}

impl Shell {
    /// Push a tinted 16 px system icon node into `parent` at `cell`.
    fn push_system_icon(
        &mut self,
        parent: &mut SceneNode,
        ids: &mut IdGen,
        name: &'static str,
        cell: Region,
        tint: [u8; 4],
    ) {
        let Some(image) = self.dock_icon(name, 16) else {
            return;
        };
        let mut node = SceneNode::new(ids.next(), region_rect(cell));
        node.image = Some(alpha_mask_icon(&image, tint));
        parent.children.push(node);
    }

    /// Push a tinted status glyph centred inside `cell` at `size`×`size`.
    pub(super) fn push_status_icon(
        &mut self,
        parent: &mut SceneNode,
        ids: &mut IdGen,
        name: &'static str,
        cell: Region,
        size: i32,
        tint: [u8; 4],
    ) {
        let Some(image) = self.status_icon(name, size) else {
            return;
        };
        let ix = cell.x.round() as i32 + (cell.width.round() as i32 - size) / 2;
        let iy = cell.y.round() as i32 + (cell.height.round() as i32 - size) / 2;
        let mut node = SceneNode::new(ids.next(), SceneRect::xywh(ix, iy, size, size));
        node.image = Some(alpha_mask_icon(&image, tint));
        parent.children.push(node);
    }

    /// Paint the Smart Centre drawer via `aurora-scene` + Skia.
    pub(super) fn draw_drawer(&mut self) -> Result<()> {
        self.dnd_switch.begin_frame(self.settings.reduce_motion);
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let Some(drawer) = self.drawer.as_ref() else {
            return Ok(());
        };
        if !drawer.configured {
            return Ok(());
        }
        let (width, height) = (drawer.width.max(1) as i32, drawer.height.max(1) as i32);
        let tab = drawer.tab;
        let appear = drawer.appear.position().clamp(0.0, 1.0);
        let slide = ((1.0 - appear) * 26.0).round() as i32;
        let quick = tab == chrome::DrawerTab::Quick;
        let notifications = tab == chrome::DrawerTab::Notifications;
        let scale = self.settings.text_size.factor();
        let focus = drawer.focus;
        let mut body_scroll = drawer.scrollable.scroll;
        let pointer = drawer.pointer;
        let layout = chrome::drawer_layout(width, height, scale);
        let mut chrome_regions: Vec<(Region, DrawerAction)> = Vec::new();
        let mut pane_regions: Vec<(Region, DrawerAction)> = Vec::new();

        let mut ids = IdGen(2);
        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, width, height));
        root.semantics = Some(Semantics {
            role: "complementary".into(),
            label: "smart-centre".into(),
            disabled: false,
        });

        // Panel background + left hairline border shifted by `slide`.
        let mut panel_bg = SceneNode::new(ids.next(), SceneRect::xywh(slide, 0, width, height));
        panel_bg.fill = Some(Fill::Solid(palette.launcher_bg.as_rgba()));
        root.children.push(panel_bg);

        let mut left_border = SceneNode::new(ids.next(), SceneRect::xywh(slide, 0, 1, height));
        left_border.fill = Some(Fill::Solid(palette.glass_border.as_rgba()));
        root.children.push(left_border);

        let shift = |region: Region| {
            Region::from_floats(
                region.x + slide as f64,
                region.y,
                region.width,
                region.height,
            )
        };

        // Header: orb, title + subtitle, close button.
        let orb = shift(layout.orb);
        let mut orb_node = SceneNode::new(ids.next(), region_rect(orb));
        orb_node.radius = 9.0;
        orb_node.fill = Some(orb_gradient());
        if let Some(icon) = self.dock_icon("aurora", 16) {
            let mut glyph = SceneNode::new(ids.next(), SceneRect::xywh(6, 6, 16, 16));
            glyph.image = Some(alpha_mask_icon(&icon, [255, 255, 255, 255]));
            orb_node.children.push(glyph);
        }
        root.children.push(orb_node);

        let mut title_n = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                layout.title.x as i32 + slide,
                layout.title.y as i32,
                layout.title.width.round().max(1.0) as i32,
                (16.0 * scale).ceil() as i32,
            ),
        );
        title_n.label = Some(
            SceneLabel::new(
                l10n::t(l10n::Key::DrawerTitle),
                TextStyle::new(12.5 * scale, 16.0 * scale, "Inter").weight(WEIGHT_TITLE),
            )
            .color(palette.text.as_rgba())
            .single_line(),
        );
        root.children.push(title_n);

        let mut sub_n = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                layout.subtitle.x as i32 + slide,
                layout.subtitle.y as i32,
                layout.subtitle.width.round().max(1.0) as i32,
                (11.0 * scale).ceil() as i32,
            ),
        );
        sub_n.label = Some(
            SceneLabel::new(
                l10n::t(l10n::Key::DrawerSubtitle),
                TextStyle::new(8.5 * scale, 11.0 * scale, "Inter"),
            )
            .color(palette.tertiary.as_rgba())
            .single_line(),
        );
        root.children.push(sub_n);

        let close = shift(layout.close);
        let mut close_n = SceneNode::new(ids.next(), region_rect(close));
        close_n.radius = 6.0;
        close_n.interactive = true;
        if scale == 1.0 {
            close_n.fill = Some(Fill::Solid(palette.button_dim.as_rgba()));
        }
        close_n.label = Some(
            SceneLabel::new("×", TextStyle::new(15.0, 17.0, "Inter"))
                .color(palette.secondary.as_rgba())
                .align(TextAlign::Center)
                .single_line()
                .vertical_center(),
        );
        root.children.push(close_n);
        chrome_regions.push((close, DrawerAction::Close));

        // Tab strip with matched-geometry SNAPPY sliding capsule (UF35).
        let track = shift(layout.track);
        let mut track_n = SceneNode::new(ids.next(), region_rect(track));
        track_n.radius = 8.0;
        track_n.fill = Some(Fill::Solid(palette.card.as_rgba()));
        root.children.push(track_n);

        let active_tab_index = chrome::DrawerTab::CHOICES
            .iter()
            .position(|candidate| *candidate == tab)
            .unwrap_or(0);
        if let Some(active_region) = layout.tabs.get(active_tab_index) {
            let target = aurora_motion::RectSample::new(
                active_region.x as f32,
                active_region.y as f32,
                active_region.width as f32,
                active_region.height as f32,
                6.0,
            );
            let sample = if let Some(drawer) = self.drawer.as_mut() {
                match drawer.tab_capsule.as_mut() {
                    Some(capsule) => {
                        if self.settings.reduce_motion {
                            capsule.snap_to(target);
                        } else if capsule.target() != target {
                            capsule.set_target(target);
                        }
                        capsule.value()
                    }
                    None => {
                        drawer.tab_capsule =
                            Some(aurora_motion::SpringRect::new(SpringConfig::SNAPPY, target));
                        target
                    }
                }
            } else {
                target
            };
            let mut pill = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    sample.x.round() as i32 + slide,
                    sample.y.round() as i32,
                    sample.width.round().max(1.0) as i32,
                    sample.height.round().max(1.0) as i32,
                ),
            );
            pill.radius = sample.radius;
            pill.fill = Some(Fill::Solid(palette.launcher_bg.as_rgba()));
            root.children.push(pill);
        }

        let unread = self.history.unread();
        for (index, region) in layout.tabs.iter().enumerate() {
            let region = shift(*region);
            let active = index == active_tab_index;
            let label = chrome::DrawerTab::CHOICES[index].label();
            let style = TextStyle::new(9.5 * scale, 12.0 * scale, "Inter").weight(if active {
                WEIGHT_LABEL
            } else {
                WEIGHT_BODY
            });
            let badge = (index == 1 && unread > 0).then(|| unread.to_string());
            let badge_style =
                TextStyle::new(7.0 * scale, 10.0 * scale, "Inter").weight(TextWeight::BOLD);
            let badge_h = chrome::drawer_px(12, scale);
            let fonts = self.ribbon_text.engine();
            let badge_w = badge.as_ref().map_or(0, |count| {
                (fonts.measure_styled(count, badge_style).ceil() as i32 + 6).max(badge_h)
            });
            let badge_space = badge_w + 5 * i32::from(badge.is_some());
            let label_limit = (region.width as i32 - badge_space).max(1);
            let text_width = (fonts.measure_styled(&label, style).ceil() as i32).min(label_limit);
            let text_x = region.x as i32 + (region.width as i32 - text_width - badge_space) / 2;

            let mut lbl = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    text_x,
                    region.y as i32,
                    label_limit,
                    region.height.round() as i32,
                ),
            );
            lbl.label = Some(
                SceneLabel::new(&label, style)
                    .color(if active {
                        palette.text.as_rgba()
                    } else {
                        palette.tertiary.as_rgba()
                    })
                    .single_line()
                    .vertical_center(),
            );
            root.children.push(lbl);

            if let Some(count) = badge {
                let bx = text_x + text_width + 5;
                let by = region.y as i32 + (region.height as i32 - badge_h) / 2;
                let mut badge_n =
                    SceneNode::new(ids.next(), SceneRect::xywh(bx, by, badge_w, badge_h));
                badge_n.radius = badge_h as f32 / 2.0;
                badge_n.fill = Some(Fill::Solid(palette.accent.as_rgba()));
                badge_n.label = Some(
                    SceneLabel::new(&count, badge_style)
                        .color(palette.on_accent.as_rgba())
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                );
                root.children.push(badge_n);
                if notifications {
                    dump_region("notifications.badge", Region::new(bx, by, badge_w, badge_h));
                }
            }
            chrome_regions.push((region, DrawerAction::Tab(index)));
        }

        // Active pane.
        let pane = shift(layout.pane);
        let mut ai_ime_rect: Option<[i32; 4]> = None;
        let body_content = match tab {
            chrome::DrawerTab::Ai => {
                let inset = i32::from(scale > 1.0);
                let pane = Region::new(
                    pane.x as i32 + inset,
                    pane.y as i32,
                    pane.width as i32 - inset,
                    pane.height as i32,
                );
                let footer_height = chrome::drawer_px(30, scale);
                let footer_y = height - chrome::DRAWER_BOTTOM_PAD - footer_height;
                let viewport_height =
                    (footer_y - pane.y as i32 - chrome::drawer_px(10, scale)).max(0);
                let viewport =
                    Region::from_floats(pane.x, pane.y, pane.width, f64::from(viewport_height));
                let content_pane =
                    Region::from_floats(pane.x, pane.y - f64::from(body_scroll), pane.width, 0.0);
                let footer = Region::new(pane.x as i32, footer_y, pane.width as i32, footer_height);

                let mut clip_node = SceneNode::new(ids.next(), region_rect(viewport));
                clip_node.clip_children = true;
                // Child coordinates inside `clip_node` are relative to `viewport.x, viewport.y`,
                // so wrap a translated container at `(-viewport.x, -viewport.y)` to keep all
                // existing drawer-space layout & `dump_region` coordinates unchanged!
                let mut content_layer = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(
                        -(viewport.x.round() as i32),
                        -(viewport.y.round() as i32),
                        width + viewport.x.round() as i32,
                        height + viewport.y.round() as i32 + body_scroll.max(0) + 2000,
                    ),
                );
                let mut controls = Vec::new();
                let bottom = self.paint_drawer_ai(
                    &mut content_layer,
                    &mut ids,
                    content_pane,
                    &palette,
                    &mut controls,
                    scale,
                    &mut ai_ime_rect,
                );
                let max_scroll = (bottom - content_pane.y as i32 - viewport_height).max(0);
                let focused = controls.iter().find(|(_, action)| Some(*action) == focus);
                let mut scroll = body_scroll.min(max_scroll);
                let mut revised_focus = focus;
                if let Some((region, action)) = focused {
                    let reveal = match action {
                        DrawerAction::AiUndo => Region::from_floats(
                            region.x,
                            region.y - f64::from(chrome::drawer_px(4, scale)),
                            region.width,
                            f64::from(chrome::drawer_px(chrome::DRAWER_HISTORY_H, scale)),
                        ),
                        DrawerAction::AiPrompt(index) if *index >= ai_suggestions().len() => {
                            Region::from_floats(
                                region.x,
                                region.y,
                                region.width,
                                region.height + f64::from(chrome::drawer_px(9, scale)),
                            )
                        }
                        DrawerAction::AiCancelRun | DrawerAction::AiBackgroundRun => {
                            Region::from_floats(
                                region.x,
                                region.y,
                                region.width,
                                region.height + f64::from(chrome::drawer_px(14, scale)),
                            )
                        }
                        _ => *region,
                    };
                    scroll = drawer_reveal(reveal, viewport, body_scroll, max_scroll);
                } else if focus.is_some_and(|action| {
                    !matches!(
                        action,
                        DrawerAction::Close | DrawerAction::Tab(_) | DrawerAction::AiShowHistory
                    )
                }) {
                    revised_focus = Some(DrawerAction::AiFocus);
                    scroll = 0;
                }
                if scroll != body_scroll || focus != revised_focus {
                    let drawer = self.drawer.as_mut().expect("drawer is open");
                    drawer.focus = revised_focus;
                    drawer.scrollable.scroll = scroll;
                    return self.draw_drawer();
                }
                if let Some((region, action)) = focused {
                    self.push_drawer_focus_ring(
                        &mut content_layer,
                        &mut ids,
                        *region,
                        *action,
                        &palette,
                    );
                    dump_region("ai.focus", *region);
                    if aurora_text::LayoutDump::from_env().enabled() {
                        eprintln!("ai focus {action:?} scroll={body_scroll}");
                    }
                }
                clip_node.children.push(content_layer);
                root.children.push(clip_node);
                self.paint_ai_footer(
                    &mut root,
                    &mut ids,
                    footer,
                    &palette,
                    &mut pane_regions,
                    scale,
                );
                dump_region("ai.viewport", viewport);
                dump_region("ai.footer", footer);
                DrawerScrollContent {
                    viewport,
                    max_scroll,
                    tracks: None,
                    controls,
                }
            }
            chrome::DrawerTab::Notifications => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_secs());
                let mut groups = [Vec::new(), Vec::new()];
                for (index, notice) in self.history.notices.iter().enumerate().rev() {
                    groups[usize::from(!notice.is_recent(now))].push(index);
                }
                let layout = chrome::notification_layout(
                    pane,
                    height,
                    scale,
                    groups.each_ref().map(Vec::len),
                    body_scroll,
                );
                let viewport = layout.viewport;
                let content = DrawerScrollContent {
                    viewport,
                    max_scroll: layout.max_scroll,
                    tracks: None,
                    controls: notification_controls(&layout, &groups, scale),
                };
                let focused = content
                    .controls
                    .iter()
                    .find(|(_, action)| Some(*action) == focus);
                if let Some((region, action)) = focused {
                    let whole_row = if let DrawerAction::DismissNotice(index) = action {
                        content
                            .controls
                            .iter()
                            .find_map(|(row, action)| {
                                (*action == DrawerAction::Notice(*index)).then_some(*row)
                            })
                            .unwrap_or(*region)
                    } else {
                        *region
                    };
                    body_scroll =
                        drawer_reveal(whole_row, viewport, layout.scroll, layout.max_scroll);
                    if body_scroll != layout.scroll {
                        self.drawer
                            .as_mut()
                            .expect("drawer is open")
                            .scrollable
                            .scroll = body_scroll;
                        return self.draw_drawer();
                    }
                } else {
                    body_scroll = layout.scroll;
                }
                let mut clip_node = SceneNode::new(ids.next(), region_rect(viewport));
                clip_node.clip_children = layout.max_scroll > 0;
                let mut body_layer = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(
                        -(viewport.x.round() as i32),
                        -(viewport.y.round() as i32),
                        width + viewport.x.round() as i32,
                        height + viewport.y.round() as i32 + body_scroll.max(0) + 2000,
                    ),
                );
                self.paint_drawer_notifications(
                    &mut body_layer,
                    &mut ids,
                    &layout,
                    &groups,
                    &palette,
                    NotificationPaint {
                        scale,
                        now,
                        focus,
                        pointer,
                    },
                );
                if let Some((region, action)) = focused {
                    self.push_drawer_focus_ring(
                        &mut body_layer,
                        &mut ids,
                        *region,
                        *action,
                        &palette,
                    );
                    dump_region("notifications.focus", *region);
                    if aurora_text::LayoutDump::from_env().enabled() {
                        eprintln!("notifications focus {action:?} scroll={body_scroll}");
                    }
                }
                clip_node.children.push(body_layer);
                root.children.push(clip_node);
                self.paint_notification_footer(
                    &mut root,
                    &mut ids,
                    layout.footer,
                    &palette,
                    &mut pane_regions,
                    scale,
                );
                dump_region("notifications.viewport", viewport);
                dump_region("notifications.footer", layout.footer);
                content
            }
            chrome::DrawerTab::Quick => {
                let layout = chrome::quick_layout(
                    pane,
                    height,
                    scale,
                    self.media.snapshot.is_some(),
                    body_scroll,
                );
                let viewport = layout.viewport;
                body_scroll = layout.scroll;
                let mut body = Vec::new();
                let mut clip_node = SceneNode::new(ids.next(), region_rect(viewport));
                clip_node.clip_children = layout.max_scroll > 0;
                let mut body_layer = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(
                        -(viewport.x.round() as i32),
                        -(viewport.y.round() as i32),
                        width + viewport.x.round() as i32,
                        height + viewport.y.round() as i32 + body_scroll.max(0) + 2000,
                    ),
                );
                self.paint_drawer_quick(
                    &mut body_layer,
                    &mut ids,
                    &layout,
                    &palette,
                    &mut body,
                    scale,
                );
                if let Some((region, action)) =
                    body.iter().find(|(_, action)| Some(*action) == focus)
                {
                    let scroll = drawer_reveal(*region, viewport, body_scroll, layout.max_scroll);
                    if scroll != body_scroll {
                        self.drawer
                            .as_mut()
                            .expect("drawer is open")
                            .scrollable
                            .scroll = scroll;
                        return self.draw_drawer();
                    }
                    self.push_drawer_focus_ring(
                        &mut body_layer,
                        &mut ids,
                        *region,
                        *action,
                        &palette,
                    );
                    if aurora_text::LayoutDump::from_env().enabled() {
                        eprintln!("quick focus {action:?} scroll={body_scroll}");
                        dump_region("quick.focus", *region);
                    }
                }
                clip_node.children.push(body_layer);
                root.children.push(clip_node);
                self.paint_quick_footer(
                    &mut root,
                    &mut ids,
                    layout.footer,
                    &palette,
                    &mut pane_regions,
                    scale,
                );
                dump_region("quick.viewport", viewport);
                dump_region("quick.footer", layout.footer);
                DrawerScrollContent {
                    viewport,
                    max_scroll: layout.max_scroll,
                    tracks: Some(layout.tracks),
                    controls: body,
                }
            }
        };

        if let Some((region, action)) = chrome_regions
            .iter()
            .chain(&pane_regions)
            .find(|(_, action)| Some(*action) == focus)
        {
            self.push_drawer_focus_ring(&mut root, &mut ids, *region, *action, &palette);
            if aurora_text::LayoutDump::from_env().enabled() {
                if quick {
                    eprintln!("quick focus {action:?} scroll={body_scroll}");
                    dump_region("quick.focus", *region);
                } else if notifications {
                    eprintln!("notifications focus {action:?} scroll={body_scroll}");
                    dump_region("notifications.focus", *region);
                } else {
                    eprintln!("ai focus {action:?} scroll={body_scroll}");
                    dump_region("ai.focus", *region);
                }
            }
        }

        let fonts = self.ribbon_text.engine();
        let Some(drawer) = self.drawer.as_mut() else {
            return Ok(());
        };
        // The .q-tile:hover tint and the press transform share clipped hit regions.
        // Use Feedback's translucent Hover::Tint rather than opaque theme.card_hover(),
        // because this node sits on top of the painted tile/button content.
        let effects = {
            let fixed = chrome_regions
                .iter()
                .chain(&pane_regions)
                .map(|(r, a)| (*r, a));
            let scrolling = body_content
                .controls
                .iter()
                .rev()
                .map(|(r, a)| (r.clipped(body_content.viewport), a));
            let controls = fixed.chain(scrolling).filter_map(|(r, action)| {
                let radius = match action {
                    DrawerAction::Slider(_) | DrawerAction::AiFocus | DrawerAction::Notice(_) => {
                        return None;
                    }
                    DrawerAction::Dnd if !quick => 8.0,
                    DrawerAction::Switch(_)
                    | DrawerAction::Dnd
                    | DrawerAction::Dark
                    | DrawerAction::Miracast
                        if quick =>
                    {
                        QUICK_TILE_RADIUS
                    }
                    DrawerAction::QuickConnection(_) => 7.0,
                    DrawerAction::Media(MediaControl::PlayPause) => r.width as f32 * 0.5,
                    DrawerAction::Media(_) => 5.0,
                    DrawerAction::OpenSettings | DrawerAction::Lock => 8.0,
                    DrawerAction::DismissNotice(_) | DrawerAction::ClearAll => 5.0,
                    DrawerAction::AiSend => 7.0,
                    DrawerAction::AiShowHistory => 9.0,
                    _ => 6.0,
                };
                Some(r.rounded(radius))
            });
            let mut presses = Vec::new();
            for effect in drawer.feedback.effects(&theme, controls) {
                if let Some((radius, tint)) = effect.tint
                    && tint.as_rgba()[3] > 0
                {
                    let mut ov = SceneNode::new(ids.next(), region_rect(effect.bounds));
                    ov.radius = radius;
                    ov.fill = Some(Fill::Solid(tint.as_rgba()));
                    root.children.push(ov);
                }
                if effect.scale < 1.0 {
                    presses.push(effect);
                }
            }
            presses
        };
        if let Some(acrylic) = &drawer.acrylic {
            acrylic.set_region(
                f64::from(slide),
                0.0,
                f64::from(width - slide),
                f64::from(height),
            );
            acrylic.set_enabled(i32::from(
                !self.settings.opaque_panels()
                    && appear > 0.0
                    && (acrylic.version() >= 2 || appear == 1.0),
            ));
            if acrylic.version() >= 2 {
                acrylic.set_opacity(f64::from(appear));
            }
        }
        if quick
            && aurora_text::LayoutDump::from_env().enabled()
            && appear == 1.0
            && !drawer.feedback.animating()
            && let Some((tile, _)) = body_content
                .controls
                .iter()
                .find(|(_, action)| *action == DrawerAction::Dnd)
        {
            eprintln!(
                "quick feedback dark={} accent={} reduce_motion={} reduce_transparency={} dnd_hover={}",
                self.settings.dark,
                self.settings.accent,
                self.settings.reduce_motion,
                self.settings.reduce_transparency,
                drawer.feedback.opacity(tile.clipped(body_content.viewport)) > 0.,
            );
        }
        if self.dnd_switch.animating() {
            drawer.feedback.request_frame();
        }
        drawer.chrome_regions = chrome_regions;
        drawer.pane_regions = pane_regions;
        drawer.scrollable.data = Some(body_content);
        drawer.scrollable.scroll = body_scroll;
        self.search_ime.sync_ai(drawer, &self.ai, ai_ime_rect);
        submit_with_effects(
            &drawer.surface,
            &mut drawer.pool,
            fonts,
            &theme,
            &root,
            (width, height),
            appear,
            effects.into_iter(),
        )
    }

    fn push_drawer_focus_ring(
        &self,
        parent: &mut SceneNode,
        ids: &mut IdGen,
        region: Region,
        action: DrawerAction,
        palette: &ShellPalette,
    ) {
        let theme_focus = aurora_common::theme::Theme::from(&self.settings).focus;
        let radius = match action {
            DrawerAction::Dnd
                if self
                    .drawer
                    .as_ref()
                    .is_some_and(|drawer| drawer.tab == chrome::DrawerTab::Notifications) =>
            {
                8.0
            }
            DrawerAction::Switch(_)
            | DrawerAction::Dnd
            | DrawerAction::Dark
            | DrawerAction::Miracast => QUICK_TILE_RADIUS,
            DrawerAction::Slider(_) => 2.0,
            DrawerAction::QuickConnection(_) => 7.0,
            DrawerAction::Media(_) => 5.0,
            DrawerAction::OpenSettings | DrawerAction::Lock => 8.0,
            DrawerAction::Notice(_) => 8.0,
            DrawerAction::DismissNotice(_) | DrawerAction::ClearAll => 5.0,
            DrawerAction::AiFocus => 10.0,
            DrawerAction::AiSend => 7.0,
            DrawerAction::AiShowHistory => 9.0,
            _ => 6.0,
        };
        let focus = if action == DrawerAction::AiSend {
            [255, 255, 255, 255]
        } else if self.settings.high_contrast {
            palette.text.as_rgba()
        } else {
            theme_focus
        };
        if action == DrawerAction::Media(MediaControl::PlayPause) {
            let inset = Region::from_floats(
                region.x + 2.0,
                region.y + 2.0,
                region.width - 4.0,
                region.height - 4.0,
            );
            push_control_highlight(
                parent,
                ids,
                region_rect(inset),
                inset.width as f32 * 0.5,
                false,
                true,
                palette.win.as_rgba(),
                palette.card.as_rgba(),
            );
        } else {
            push_control_highlight(
                parent,
                ids,
                region_rect(region),
                radius,
                false,
                true,
                focus,
                palette.card.as_rgba(),
            );
        }
    }

    /// Paint the scrollable AI content into `parent` and return its bottom in drawer coordinates.
    #[allow(clippy::too_many_arguments)]
    fn paint_drawer_ai(
        &mut self,
        parent: &mut SceneNode,
        ids: &mut IdGen,
        pane: Region,
        palette: &ShellPalette,
        regions: &mut Vec<(Region, DrawerAction)>,
        scale: f32,
        ime_rect: &mut Option<[i32; 4]>,
    ) -> i32 {
        let (x, y, width) = (pane.x as i32, pane.y as i32, pane.width as i32);
        let accent = palette.accent;
        let px = |value| chrome::drawer_px(value, scale);
        let style = |size, line| TextStyle::new(size * scale, line * scale, "Inter");
        let focused = self
            .drawer
            .as_ref()
            .is_some_and(|drawer| drawer.focus == Some(DrawerAction::AiFocus));

        let pad = px(11);
        let title_y = y + pad;
        let input = Region::new(x + pad, title_y + px(28) + px(9), width - 2 * pad, px(44));
        let chips_y = input.y as i32 + px(44) + px(8);
        let (chips, chips_bottom) = self.ai_chip_regions(
            Region::new(x + pad, chips_y, width - 2 * pad, 0),
            ai_suggestions().map(aurora_i18n::ai_chip_label),
            AiChipStyle::Suggestion,
            scale,
        );
        let note_y = chips_bottom + px(8);
        let card = Region::new(x, y, width, note_y + px(10) + pad - y);
        dump_region("ai.card", card);

        let mut border_node = SceneNode::new(ids.next(), region_rect(card));
        border_node.radius = 14.0;
        border_node.fill = Some(ai_card_border_gradient(
            self.settings.high_contrast,
            palette.hairline.as_rgba(),
        ));
        parent.children.push(border_node);

        let [lr, lg, lb, _] = palette.launcher_bg.as_rgba();
        let mut inner_card = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                card.x as i32 + 1,
                card.y as i32 + 1,
                card.width as i32 - 2,
                card.height as i32 - 2,
            ),
        );
        inner_card.radius = 13.0;
        inner_card.fill = Some(Fill::Solid([lr, lg, lb, 255]));
        parent.children.push(inner_card);

        // Title row: 28 px orb + greeting + subtitle.
        let orb = Region::new(x + pad, title_y, px(28), px(28));
        let mut orb_n = SceneNode::new(ids.next(), region_rect(orb));
        orb_n.radius = 9.0;
        orb_n.fill = Some(orb_gradient());
        if let Some(icon) = self.dock_icon("aurora", 16) {
            let mut glyph =
                SceneNode::new(ids.next(), SceneRect::xywh(px(7), px(7), px(14), px(14)));
            glyph.image = Some(alpha_mask_icon(&icon, [255, 255, 255, 255]));
            orb_n.children.push(glyph);
        }
        parent.children.push(orb_n);

        let title_x = x + pad + px(28) + px(8);
        let title_w = (x + width - pad - title_x).max(1);
        let mut greet = SceneNode::new(
            ids.next(),
            SceneRect::xywh(title_x, title_y, title_w, px(14)),
        );
        greet.label = Some(
            SceneLabel::new(
                l10n::t(l10n::Key::AiGreeting),
                style(10.5, 14.0).weight(WEIGHT_TITLE),
            )
            .color(palette.text.as_rgba())
            .single_line(),
        );
        parent.children.push(greet);

        let mut quest = SceneNode::new(
            ids.next(),
            SceneRect::xywh(title_x, title_y + px(15), title_w, px(11)),
        );
        quest.label = Some(
            SceneLabel::new(l10n::t(l10n::Key::AiQuestion), style(8.5, 11.0))
                .color(palette.tertiary.as_rgba())
                .single_line(),
        );
        parent.children.push(quest);

        // 44 px input with gradient send button.
        dump_region("ai.input", input);
        let mut input_box = SceneNode::new(ids.next(), region_rect(input));
        input_box.radius = 10.0;
        input_box.fill = Some(Fill::Solid(palette.card.as_rgba()));
        input_box.stroke = Some(Stroke::new(palette.hairline.as_rgba(), 1.0));
        parent.children.push(input_box);

        let text_x = input.x as i32 + px(10);
        let send_size = px(26);
        let send_x = (input.x + input.width) as i32 - px(8) - send_size;
        let text_rect = InputRect::new(
            text_x,
            input.y as i32 + (px(44) - px(14)) / 2,
            (send_x - px(7) - text_x).max(1),
            px(14),
        );
        let input_style = InputStyle {
            font_size: 9.5 * scale,
            line_height: 14.0 * scale,
            family: "Inter",
            text: palette.text,
            placeholder: palette.tertiary,
            background: TextColor::rgba(0, 0, 0, 0),
            border: TextColor::rgba(0, 0, 0, 0),
            accent,
            radius: 0.0,
            padding: 0.0,
        };
        let active_ime = focused
            && self.ai.modal.is_none()
            && self
                .drawer
                .as_ref()
                .is_some_and(|drawer| self.search_ime.is_entered(drawer.surface.wl_surface()));
        let placeholder = l10n::t(l10n::Key::AiPlaceholder);
        let (caret_x, show_caret) = self.search_ime.push_scene_field(
            parent,
            ids,
            self.ribbon_text.engine_mut(),
            &mut self.ai.input,
            text_rect,
            &input_style,
            active_ime,
            &placeholder,
            "ai.input",
        );
        let clamped_caret = caret_x.clamp(
            text_rect.x,
            (text_rect.x + text_rect.width - 2).max(text_rect.x),
        );
        if focused && show_caret {
            let mut caret = SceneNode::new(
                ids.next(),
                SceneRect::xywh(clamped_caret, text_rect.y + px(2), 2, px(10).max(1)),
            );
            caret.fill = Some(Fill::Solid(palette.text.as_rgba()));
            parent.children.push(caret);
        }
        if focused {
            *ime_rect = Some([clamped_caret, text_rect.y, 1, text_rect.height.max(1)]);
        }

        let send = Region::new(
            send_x,
            input.y as i32 + (px(44) - send_size) / 2,
            send_size,
            send_size,
        );
        let mut send_n = SceneNode::new(ids.next(), region_rect(send));
        send_n.radius = 7.0;
        send_n.interactive = true;
        send_n.fill = Some(ai_send_gradient());
        let arrow_size = px(12);
        if let Some(icon) = self.dock_icon("arrow-right", 16) {
            let mut arrow = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    (send_size - arrow_size) / 2,
                    (send_size - arrow_size) / 2,
                    arrow_size,
                    arrow_size,
                ),
            );
            arrow.image = Some(alpha_mask_icon(&icon, [255, 255, 255, 255]));
            send_n.children.push(arrow);
        }
        parent.children.push(send_n);
        regions.push((input, DrawerAction::AiFocus));
        regions.push((send, DrawerAction::AiSend));

        self.paint_ai_chips(parent, ids, &chips, palette, AiChipStyle::Suggestion, scale);
        regions.extend(
            chips
                .iter()
                .enumerate()
                .map(|(index, (region, _))| (*region, DrawerAction::AiPrompt(index))),
        );

        self.push_system_icon(
            parent,
            ids,
            "shield",
            Region::new(x + pad, note_y, px(10), px(10)),
            accent.as_rgba(),
        );
        let mut note_n = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                x + pad + px(13),
                note_y,
                (width - 2 * pad - px(13)).max(1),
                px(10),
            ),
        );
        note_n.label = Some(
            SceneLabel::new(l10n::t(l10n::Key::AiPreviewNote), style(8.0, 10.0))
                .color(palette.tertiary.as_rgba())
                .single_line(),
        );
        parent.children.push(note_n);

        let mut next_y = (card.y + card.height) as i32 + px(10);

        // Error or active progress card.
        if let Some(error) = self.ai.error.clone() {
            let detail_style = style(8.5, 11.0);
            let detail_w = (width - 2 * px(10)).max(1);
            let raw_h = self.ribbon_text.engine().measure_wrapped_styled(
                &error,
                detail_style,
                detail_w as f32,
            );
            let lines = ((raw_h as f32 / detail_style.line_height).ceil() as i32).clamp(1, 4);
            let error_height = (px(26) + px(11) * lines + px(9)).max(px(58));
            let error_card = Region::new(x, next_y, width, error_height);
            dump_region("ai.error", error_card);
            let mut ec = SceneNode::new(ids.next(), region_rect(error_card));
            ec.radius = 10.0;
            ec.fill = Some(Fill::Solid(palette.card.as_rgba()));
            ec.stroke = Some(Stroke::new(palette.hairline.as_rgba(), 1.0));
            parent.children.push(ec);

            let mut eh = SceneNode::new(
                ids.next(),
                SceneRect::xywh(x + px(10), next_y + px(9), detail_w, px(12)),
            );
            eh.label = Some(
                SceneLabel::new(
                    l10n::t(l10n::Key::AiErrorHeading),
                    style(9.5, 12.0).weight(WEIGHT_LABEL),
                )
                .color(palette.danger.as_rgba())
                .single_line(),
            );
            parent.children.push(eh);

            let mut ed = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    x + px(10),
                    next_y + px(26),
                    detail_w,
                    (px(11) * lines).max(1),
                ),
            );
            ed.label = Some(
                SceneLabel::new(error, detail_style)
                    .color(palette.tertiary.as_rgba())
                    .max_lines(4),
            );
            parent.children.push(ed);
            next_y += error_height + px(10);
        } else if let Some((summary, count_line, completed, current, ratio)) = self
            .ai
            .run
            .as_ref()
            .filter(|run| !run.background)
            .map(|run| {
                let count_line = if run.is_move_plan() {
                    l10n::two(l10n::Key::AiMoveCount, run.done, run.total)
                } else {
                    l10n::three(
                        l10n::Key::AiStepsDone,
                        run.done,
                        run.total,
                        run.completed_detail()
                            .map(str::to_string)
                            .unwrap_or_else(|| l10n::t(l10n::Key::AiPreparing)),
                    )
                };
                let ratio = if run.total == 0 {
                    0.0
                } else {
                    (run.done as f32 / run.total as f32).clamp(0.0, 1.0)
                };
                (
                    run.plan.summary.clone(),
                    count_line,
                    run.completed_detail().map(str::to_string),
                    run.current_detail(),
                    ratio,
                )
            })
        {
            let layout = chrome::ai_progress_layout(pane, next_y, scale);
            dump_region("ai.progress", layout.card);
            let mut pc = SceneNode::new(ids.next(), region_rect(layout.card));
            pc.radius = 10.0;
            pc.fill = Some(Fill::Solid(palette.card.as_rgba()));
            pc.stroke = Some(Stroke::new(palette.hairline.as_rgba(), 1.0));
            parent.children.push(pc);

            let mut porb = SceneNode::new(ids.next(), region_rect(layout.orb));
            porb.radius = 6.0;
            porb.fill = Some(ai_progress_orb_gradient());
            parent.children.push(porb);

            let mut ph = SceneNode::new(ids.next(), region_rect(layout.heading));
            ph.label = Some(
                SceneLabel::new(
                    l10n::one(l10n::Key::AiRunning, summary),
                    style(9.5, 12.0).weight(WEIGHT_LABEL),
                )
                .color(palette.text.as_rgba())
                .single_line(),
            );
            parent.children.push(ph);

            let mut pct = SceneNode::new(ids.next(), region_rect(layout.count));
            pct.label = Some(
                SceneLabel::new(count_line, style(8.5, 11.0))
                    .color(palette.tertiary.as_rgba())
                    .single_line(),
            );
            parent.children.push(pct);

            let mut bar_bg = SceneNode::new(ids.next(), region_rect(layout.bar));
            bar_bg.radius = 2.0;
            bar_bg.fill = Some(Fill::Solid(palette.hairline.as_rgba()));
            parent.children.push(bar_bg);
            if ratio > 0.0 {
                let mut bar_fg = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(
                        layout.bar.x as i32,
                        layout.bar.y as i32,
                        (layout.bar.width as f32 * ratio).round().max(1.0) as i32,
                        layout.bar.height as i32,
                    ),
                );
                bar_fg.radius = 2.0;
                bar_fg.fill = Some(Fill::Solid(accent.as_rgba()));
                parent.children.push(bar_fg);
            }

            if let Some(completed) = completed {
                self.push_system_icon(
                    parent,
                    ids,
                    "check",
                    layout.completed_icon,
                    accent.as_rgba(),
                );
                let mut cl = SceneNode::new(ids.next(), region_rect(layout.completed));
                cl.label = Some(
                    SceneLabel::new(completed, style(8.5, 14.0))
                        .color(palette.secondary.as_rgba())
                        .single_line(),
                );
                parent.children.push(cl);
            }
            if let Some(current) = current {
                for dot in 0..3 {
                    let mut dn = SceneNode::new(
                        ids.next(),
                        SceneRect::xywh(
                            (layout.current_icon.x as f32 + dot as f32 * 4.0 * scale).round()
                                as i32,
                            (layout.current_icon.y as f32 + 8.0 * scale).round() as i32,
                            2,
                            2,
                        ),
                    );
                    dn.radius = 1.0;
                    dn.fill = Some(Fill::Solid(accent.as_rgba()));
                    parent.children.push(dn);
                }
                let mut cur = SceneNode::new(ids.next(), region_rect(layout.current));
                cur.label = Some(
                    SceneLabel::new(current, style(8.5, 14.0))
                        .color(palette.secondary.as_rgba())
                        .single_line(),
                );
                parent.children.push(cur);
            }

            let button_style = style(8.5, 11.0).weight(WEIGHT_LABEL);
            for (button, label, action) in [
                (
                    layout.cancel,
                    l10n::t(l10n::Key::AiUndo),
                    DrawerAction::AiCancelRun,
                ),
                (
                    layout.background,
                    l10n::t(l10n::Key::AiRunBackground),
                    DrawerAction::AiBackgroundRun,
                ),
            ] {
                let mut bn = SceneNode::new(ids.next(), region_rect(button));
                bn.radius = 8.0;
                bn.interactive = true;
                bn.fill = Some(Fill::Solid(palette.card.as_rgba()));
                bn.stroke = Some(Stroke::new(palette.hairline.as_rgba(), 1.0));
                bn.label = Some(
                    SceneLabel::new(label, button_style)
                        .color(accent.as_rgba())
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                );
                parent.children.push(bn);
                regions.push((button, action));
            }
            next_y += px(chrome::AI_PROGRESS_H) + px(chrome::AI_PROGRESS_GAP);
        }

        // History section.
        let section_y = next_y + px(15);
        let mut h_lbl = SceneNode::new(ids.next(), SceneRect::xywh(x + 2, section_y, 200, px(13)));
        h_lbl.label = Some(
            SceneLabel::new(
                l10n::t(l10n::Key::AiRecent),
                style(10.0, 13.0).weight(WEIGHT_TITLE),
            )
            .color(palette.text.as_rgba())
            .single_line(),
        );
        parent.children.push(h_lbl);

        let count_text = if self.ai.show_all_history {
            l10n::t(l10n::Key::CategoryAll)
        } else {
            aurora_i18n::common::today()
        };
        let count_style = style(8.5, 13.0);
        let count_width = self
            .ribbon_text
            .engine()
            .measure_styled(&count_text, count_style)
            .ceil() as i32;
        let mut c_lbl = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                x + width - count_width - 2,
                section_y,
                count_width + 2,
                px(13),
            ),
        );
        c_lbl.label = Some(
            SceneLabel::new(count_text, count_style)
                .color(palette.tertiary.as_rgba())
                .single_line(),
        );
        parent.children.push(c_lbl);

        let limit = if self.ai.show_all_history { 8 } else { 3 };
        let rows: Vec<AiHistoryEntry> = self.ai.history.iter().take(limit).cloned().collect();
        let mut row_y = section_y + px(13) + px(7);
        if rows.is_empty() {
            let mut emp = SceneNode::new(
                ids.next(),
                SceneRect::xywh(x + 2, row_y + px(4), (width - 4).max(1), px(12)),
            );
            emp.label = Some(
                SceneLabel::new(l10n::t(l10n::Key::AiEmpty), style(8.5, 12.0))
                    .color(palette.tertiary.as_rgba())
                    .single_line(),
            );
            parent.children.push(emp);
            dump_region(
                "ai.history.empty",
                Region::new(x + 2, row_y, width - 4, px(26)),
            );
            row_y += px(26);
        }

        let undo_plan_id = self.ai_undo_row().map(|entry| entry.plan_id.clone());
        for (index, entry) in rows.iter().enumerate() {
            let row_height = px(chrome::DRAWER_HISTORY_H);
            let row = Region::new(x + 2, row_y, width - 4, row_height);
            if aurora_text::LayoutDump::from_env().enabled() {
                dump_region(&format!("ai.history.row.{index}"), row);
            }
            let undo = undo_plan_id.as_deref() == Some(entry.plan_id.as_str());
            let meta = if undo {
                l10n::t(l10n::Key::AiUndo).to_owned()
            } else {
                ai_age_label(entry.time)
            };
            let meta_style = if undo {
                style(8.5, 10.0).weight(WEIGHT_LABEL)
            } else {
                style(7.5, 10.0)
            };
            let meta_width = (self
                .ribbon_text
                .engine()
                .measure_styled(&meta, meta_style)
                .ceil() as i32
                + 2)
            .min(px(80));
            let meta_x = (row.x + row.width) as i32 - meta_width - px(4);
            let text_x = row.x as i32 + px(20);
            let text_width = (meta_x - px(8) - text_x).max(1);
            self.push_system_icon(
                parent,
                ids,
                "check",
                Region::new(
                    row.x as i32 + px(4),
                    row_y + (row_height - px(12)) / 2,
                    px(12),
                    px(12),
                ),
                accent.as_rgba(),
            );
            let text_y = row_y + (row_height - px(24)) / 2;
            let mut rt = SceneNode::new(
                ids.next(),
                SceneRect::xywh(text_x, text_y, text_width, px(12)),
            );
            rt.label = Some(
                SceneLabel::new(&entry.summary, style(9.5, 12.0).weight(WEIGHT_LABEL))
                    .color(palette.text.as_rgba())
                    .single_line(),
            );
            parent.children.push(rt);

            let detail_text = if entry.detail.is_empty() {
                &entry.status
            } else {
                &entry.detail
            };
            let mut rd = SceneNode::new(
                ids.next(),
                SceneRect::xywh(text_x, text_y + px(13), text_width, px(11)),
            );
            rd.label = Some(
                SceneLabel::new(detail_text, style(8.0, 11.0))
                    .color(palette.tertiary.as_rgba())
                    .single_line(),
            );
            parent.children.push(rd);

            let mut rm = SceneNode::new(
                ids.next(),
                SceneRect::xywh(meta_x, row_y + px(6), meta_width.max(1), px(10)),
            );
            rm.label = Some(
                SceneLabel::new(meta, meta_style)
                    .color(if undo {
                        accent.as_rgba()
                    } else {
                        palette.tertiary.as_rgba()
                    })
                    .single_line(),
            );
            parent.children.push(rm);
            if undo {
                let button = Region::new(
                    meta_x - px(4),
                    row_y + px(4),
                    meta_width + 2 * px(4),
                    px(18),
                );
                regions.push((button, DrawerAction::AiUndo));
            }
            row_y += row_height;
        }

        // Context card.
        if !self.ai.show_all_history {
            let context_section = row_y + px(15);
            let mut ch = SceneNode::new(
                ids.next(),
                SceneRect::xywh(x + 2, context_section, 200, px(13)),
            );
            ch.label = Some(
                SceneLabel::new(
                    l10n::t(l10n::Key::AiContext),
                    style(10.0, 13.0).weight(WEIGHT_TITLE),
                )
                .color(palette.text.as_rgba())
                .single_line(),
            );
            parent.children.push(ch);

            let focused_win = self
                .windows
                .iter()
                .find(|window| Some(window.id) == self.active)
                .map(|window| {
                    (
                        if window.title.is_empty() {
                            chrome::app_display_name(&window.app_id)
                        } else {
                            window.title.clone()
                        },
                        chrome::app_display_name(&window.app_id),
                        window.app_id.clone(),
                    )
                });
            let (ctx_title, ctx_sub, ctx_app) = focused_win.unwrap_or_else(|| {
                (
                    l10n::t(l10n::Key::AiDesktop).to_string(),
                    l10n::t(l10n::Key::AiNoFocusedWindow).to_string(),
                    String::new(),
                )
            });
            let context_top = context_section + px(13) + px(7);
            let context_left = x + px(10);
            let context_title_y = context_top + px(9);
            let (chips, chips_bottom) = self.ai_chip_regions(
                Region::new(
                    context_left,
                    context_title_y + px(28) + px(1),
                    width - 2 * px(10),
                    0,
                ),
                ai_context_prompts().map(aurora_i18n::ai_chip_label),
                AiChipStyle::Context,
                scale,
            );
            row_y = chips_bottom + px(9);
            let context = Region::new(x, context_top, width, row_y - context_top);
            dump_region("ai.context", context);

            let mut cc = SceneNode::new(ids.next(), region_rect(context));
            cc.radius = 11.0;
            cc.fill = Some(Fill::Solid(palette.card.as_rgba()));
            cc.stroke = Some(Stroke::new(palette.hairline.as_rgba(), 1.0));
            parent.children.push(cc);

            let side = px(24);
            let tile = Region::new(
                context_left,
                context_title_y + (px(28) - side) / 2,
                side,
                side,
            );
            let entry_index = self
                .apps
                .entries()
                .iter()
                .position(|entry| entry.id == ctx_app);
            let icon = entry_index.and_then(|index| self.app_icon(LauncherAction::Desktop(index)));
            let mut tile_n = SceneNode::new(ids.next(), region_rect(tile));
            tile_n.radius = 7.0;
            match icon {
                Some(img) => {
                    tile_n.image = Some(rgba_icon(&img));
                }
                None => {
                    tile_n.fill = Some(Fill::Solid(palette.accent.as_rgba()));
                    let initial = ctx_title
                        .chars()
                        .next()
                        .unwrap_or('A')
                        .to_uppercase()
                        .to_string();
                    tile_n.label = Some(
                        SceneLabel::new(initial, style(10.0, 12.0).weight(WEIGHT_LABEL))
                            .color(palette.on_accent.as_rgba())
                            .align(TextAlign::Center)
                            .single_line()
                            .vertical_center(),
                    );
                }
            }
            parent.children.push(tile_n);

            let context_text_x = context_left + side + px(9);
            let context_text_w = (x + width - px(10) - context_text_x).max(1);
            let mut ct = SceneNode::new(
                ids.next(),
                SceneRect::xywh(context_text_x, context_title_y, context_text_w, px(12)),
            );
            ct.label = Some(
                SceneLabel::new(&ctx_title, style(9.5, 12.0).weight(WEIGHT_LABEL))
                    .color(palette.text.as_rgba())
                    .single_line(),
            );
            parent.children.push(ct);

            let mut cs = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    context_text_x,
                    context_title_y + px(13),
                    context_text_w,
                    px(11),
                ),
            );
            cs.label = Some(
                SceneLabel::new(&ctx_sub, style(8.0, 11.0))
                    .color(palette.tertiary.as_rgba())
                    .single_line(),
            );
            parent.children.push(cs);

            self.paint_ai_chips(parent, ids, &chips, palette, AiChipStyle::Context, scale);
            regions.extend(chips.iter().enumerate().map(|(index, (region, _))| {
                (
                    *region,
                    DrawerAction::AiPrompt(ai_suggestions().len() + index),
                )
            }));
        }
        row_y
    }

    fn paint_ai_footer(
        &mut self,
        parent: &mut SceneNode,
        ids: &mut IdGen,
        foot: Region,
        palette: &ShellPalette,
        regions: &mut Vec<(Region, DrawerAction)>,
        scale: f32,
    ) {
        use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_with_ids};
        let px = |value| chrome::drawer_px(value, scale);
        let label = if self.ai.show_all_history {
            l10n::t(l10n::Key::AiHideHistory)
        } else {
            l10n::t(l10n::Key::AiShowHistory)
        };
        let label_style = TextStyle::new(9.5 * scale, 14.0 * scale, "Inter").weight(WEIGHT_LABEL);
        let max_label_width = (foot.width as i32 - px(20) - 8).max(1);
        let label_width = (self
            .ribbon_text
            .engine()
            .measure_styled(&label, label_style)
            .ceil() as i32)
            .min(max_label_width);
        let clock_icon = self.dock_icon("clock", 16);
        let mut btn = E::row()
            .size(foot.width as f32, foot.height as f32)
            .radius(9.0)
            .bg(palette.card.as_rgba())
            .border(palette.hairline.as_rgba(), 1.0)
            .gap(px(8) as f32)
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .interactive();
        if let Some(img) = clock_icon {
            btn = btn.child(
                E::image(alpha_mask_icon(&img, palette.secondary.as_rgba()))
                    .size(px(12) as f32, px(12) as f32)
                    .flex_shrink(0.0),
            );
        }
        btn = btn.child(
            E::label(
                SceneLabel::new(label, label_style)
                    .color(palette.secondary.as_rgba())
                    .single_line()
                    .vertical_center(),
            )
            .size((label_width + 2).max(1) as f32, foot.height as f32)
            .flex_shrink(0.0),
        );
        let mut ui_ids = aurora_ui::scene::IdGen(ids.0);
        let mut node = layout_with_ids(
            btn,
            foot.width as i32,
            foot.height as i32,
            Some(self.ribbon_text.engine()),
            &mut ui_ids,
        )
        .root;
        ids.0 = ui_ids.0;
        node.bounds = region_rect(foot);
        parent.children.push(node);
        regions.push((foot, DrawerAction::AiShowHistory));
    }

    fn ai_chip_regions(
        &mut self,
        area: Region,
        labels: [String; 3],
        kind: AiChipStyle,
        scale: f32,
    ) -> ([(Region, String); 3], i32) {
        use aurora_ui::flex::{Element as E, layout_to_scene};
        let px = |value| chrome::drawer_px(value, scale);
        let (height, pad, font, _) = kind.metrics();
        let style = TextStyle::new(font * scale, 11.0 * scale, "Inter");
        let left = area.x as i32;
        let top = area.y as i32;
        let area_w = (area.width as i32).max(1);
        let height = px(height);
        let gap = px(4);
        let fonts = self.ribbon_text.engine();
        let mut row = E::row().w(area_w as f32).wrap().gap(gap as f32);
        for (i, label) in labels.iter().enumerate() {
            let width =
                (fonts.measure_styled(label, style).ceil() as i32 + 2 * px(pad)).min(area_w);
            row = row.child(
                E::box_()
                    .name(format!("c.{i}"))
                    .size(width as f32, height as f32)
                    .flex_shrink(0.0),
            );
        }
        let tree = layout_to_scene(row, area_w, 1, None);
        let mut bottom = top + height;
        let mut idx = 0usize;
        let chips = labels.map(|label| {
            let b = tree.rect(&format!("c.{idx}")).unwrap();
            idx += 1;
            let region = Region::new(left + b.left, top + b.top, b.width(), b.height());
            bottom = bottom.max(top + b.bottom);
            (region, label)
        });
        (chips, bottom)
    }

    fn paint_ai_chips(
        &mut self,
        parent: &mut SceneNode,
        ids: &mut IdGen,
        chips: &[(Region, String); 3],
        palette: &ShellPalette,
        kind: AiChipStyle,
        scale: f32,
    ) {
        let (_, pad, font, radius) = kind.metrics();
        let pad = chrome::drawer_px(pad, scale);
        let style = TextStyle::new(font * scale, 11.0 * scale, "Inter");
        for (region, label) in chips {
            let mut chip = SceneNode::new(ids.next(), region_rect(*region));
            chip.radius = radius;
            chip.interactive = true;
            chip.fill = Some(Fill::Solid(palette.card.as_rgba()));
            chip.stroke = Some(Stroke::new(palette.hairline.as_rgba(), 1.0));
            let mut lbl = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    pad,
                    0,
                    (region.width as i32 - 2 * pad).max(1),
                    region.height as i32,
                ),
            );
            lbl.label = Some(
                SceneLabel::new(label, style)
                    .color(palette.secondary.as_rgba())
                    .single_line()
                    .vertical_center(),
            );
            chip.children.push(lbl);
            parent.children.push(chip);
        }
    }

    fn paint_drawer_notifications(
        &mut self,
        parent: &mut SceneNode,
        ids: &mut IdGen,
        layout: &chrome::NotificationLayout,
        groups: &[Vec<usize>; 2],
        palette: &ShellPalette,
        paint: NotificationPaint,
    ) {
        let scale = paint.scale;
        let dnd = layout.dnd;
        let (x, y, width, height) = (
            dnd.x as i32,
            dnd.y as i32,
            dnd.width as i32,
            dnd.height as i32,
        );
        dump_region("notifications.dnd", dnd);
        let mut dnd_card = SceneNode::new(ids.next(), region_rect(dnd));
        dnd_card.radius = 8.0;
        dnd_card.fill = Some(Fill::Solid(palette.card.as_rgba()));
        parent.children.push(dnd_card);

        let title_line = chrome::drawer_px(13, scale);
        let detail_line = chrome::drawer_px(11, scale);
        let label_y = y + (height - title_line - detail_line - 1) / 2;
        let label_width = (width - 44).max(1);
        let mut dnd_t = SceneNode::new(
            ids.next(),
            SceneRect::xywh(x + 5, label_y, label_width, title_line),
        );
        dnd_t.label = Some(
            SceneLabel::new(
                l10n::t(l10n::Key::NotificationsDnd),
                TextStyle::new(9.5 * scale, 13.0 * scale, "Inter").weight(WEIGHT_LABEL),
            )
            .color(palette.text.as_rgba())
            .single_line(),
        );
        parent.children.push(dnd_t);

        let mut dnd_d = SceneNode::new(
            ids.next(),
            SceneRect::xywh(x + 5, label_y + title_line + 1, label_width, detail_line),
        );
        dnd_d.label = Some(
            SceneLabel::new(
                l10n::t(l10n::Key::NotificationsDndDetail),
                TextStyle::new(8.0 * scale, 11.0 * scale, "Inter"),
            )
            .color(palette.tertiary.as_rgba())
            .single_line(),
        );
        parent.children.push(dnd_d);

        let switch_x = x + width - 31;
        let switch_y = y + (height - 15) / 2;
        let mut sw = SceneNode::new(ids.next(), SceneRect::xywh(switch_x, switch_y, 26, 15));
        sw.radius = 8.0;
        sw.fill = Some(Fill::Solid(if self.dnd {
            palette.accent.as_rgba()
        } else {
            palette.button.as_rgba()
        }));
        if self.settings.high_contrast && !self.dnd {
            sw.stroke = Some(Stroke::new(palette.text.as_rgba(), 1.0));
        }
        parent.children.push(sw);

        let position = self.dnd_switch.position((), self.dnd);
        let knob_x =
            aurora_ui::switch_thumb(Region::new(switch_x, switch_y, 26, 15), 11, 2, position)
                .x
                .round() as i32;
        let mut knob = SceneNode::new(ids.next(), SceneRect::xywh(knob_x, switch_y + 2, 11, 11));
        knob.radius = 5.5;
        knob.fill = Some(Fill::Solid([255, 255, 255, 255]));
        if self.settings.high_contrast && !self.settings.dark {
            knob.stroke = Some(Stroke::new(palette.text.as_rgba(), 1.0));
        }
        parent.children.push(knob);

        for (group, indices) in groups.iter().enumerate() {
            let Some(heading) = layout.headings[group] else {
                continue;
            };
            let (name, label) = match (group, layout.empty.is_some()) {
                (_, true) => ("empty", l10n::t(l10n::Key::DrawerNotifications)),
                (0, false) => ("today", aurora_i18n::common::today()),
                _ => ("earlier", l10n::t(l10n::Key::NotificationsEarlier)),
            };
            dump_region(&format!("notifications.section.{name}"), heading);
            let unread = indices
                .iter()
                .filter(|index| !self.history.notices[**index].read)
                .count();
            let meta = if layout.empty.is_some() {
                l10n::notifications_count(0)
            } else if unread > 0 {
                l10n::one(l10n::Key::NotificationsUnread, unread)
            } else {
                String::new()
            };
            let label_style =
                TextStyle::new(10.0 * scale, 13.0 * scale, "Inter").weight(WEIGHT_TITLE);
            let meta_style = TextStyle::new(8.5 * scale, 13.0 * scale, "Inter");
            let meta_width = self
                .ribbon_text
                .engine()
                .measure_styled(&meta, meta_style)
                .ceil() as i32;
            let mut lh = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    heading.x as i32,
                    heading.y as i32,
                    (heading.width as i32 - meta_width - 8).max(1),
                    chrome::drawer_px(13, scale),
                ),
            );
            lh.label = Some(
                SceneLabel::new(label, label_style)
                    .color(palette.text.as_rgba())
                    .single_line(),
            );
            parent.children.push(lh);
            if !meta.is_empty() {
                let mut rh = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(
                        (heading.x + heading.width) as i32 - meta_width,
                        heading.y as i32,
                        meta_width.max(1),
                        chrome::drawer_px(13, scale),
                    ),
                );
                rh.label = Some(
                    SceneLabel::new(meta, meta_style)
                        .color(palette.tertiary.as_rgba())
                        .single_line(),
                );
                parent.children.push(rh);
            }
            for (&row, &index) in layout.rows[group].iter().zip(indices) {
                if row.y < layout.viewport.y + layout.viewport.height
                    && row.y + row.height > layout.viewport.y
                {
                    self.paint_notification_row(
                        parent,
                        ids,
                        row,
                        index,
                        palette,
                        layout.viewport,
                        paint,
                    );
                }
            }
        }

        if let Some(empty) = layout.empty {
            dump_region("notifications.empty", empty);
            let center = (empty.x + empty.width / 2.0) as i32;
            let ey = empty.y as i32 + 26;
            self.push_status_icon(
                parent,
                ids,
                "bell",
                Region::new(center - 11, ey, 22, 22),
                22,
                palette.tertiary.as_rgba(),
            );
            let title_y = ey + 28;
            for (label_key, st, color, ly, lh) in [
                (
                    l10n::Key::NotificationsEmpty,
                    TextStyle::new(9.5 * scale, 13.0 * scale, "Inter").weight(WEIGHT_LABEL),
                    palette.secondary.as_rgba(),
                    title_y,
                    title_line,
                ),
                (
                    l10n::Key::NotificationsEmptyDetail,
                    TextStyle::new(8.0 * scale, 11.0 * scale, "Inter"),
                    palette.tertiary.as_rgba(),
                    title_y + title_line + 4,
                    detail_line,
                ),
            ] {
                let mut ln = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(empty.x as i32, ly, empty.width as i32, lh),
                );
                ln.label = Some(
                    SceneLabel::new(l10n::t(label_key), st)
                        .color(color)
                        .align(TextAlign::Center)
                        .single_line(),
                );
                parent.children.push(ln);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_notification_row(
        &mut self,
        parent: &mut SceneNode,
        ids: &mut IdGen,
        row: Region,
        index: usize,
        palette: &ShellPalette,
        viewport: Region,
        paint: NotificationPaint,
    ) {
        let scale = paint.scale;
        let (x, y, height) = (row.x as i32, row.y as i32, row.height as i32);
        let notice = self.history.notices[index].clone();
        let unread = !notice.read;
        let hovered = paint
            .pointer
            .is_some_and(|(px, py)| viewport.contains(px, py) && row.contains(px, py));
        let focused = matches!(paint.focus, Some(DrawerAction::Notice(i) | DrawerAction::DismissNotice(i)) if i == index);
        let [ar, ag, ab, _] = palette.accent.as_rgba();
        if unread || hovered {
            let mut bg = SceneNode::new(ids.next(), region_rect(row));
            bg.radius = 8.0;
            bg.fill = Some(Fill::Solid(if hovered {
                palette.card.as_rgba()
            } else {
                [ar, ag, ab, 15]
            }));
            parent.children.push(bg);
        }
        let icon = notice_icon(&notice.app);
        let body = if notice.body.is_empty() {
            notice.app.as_str()
        } else {
            notice.body.as_str()
        };
        let stamp = notice.stamp(paint.now);

        let text_x = x + 50;
        let stamp_width = chrome::drawer_px(40, scale);
        let dismiss = notification_dismiss_region(row, scale);
        let text_width = (dismiss.x as i32 - 8 - stamp_width - text_x).max(1);
        let title_style = TextStyle::new(9.5 * scale, 12.0 * scale, "Inter").weight(WEIGHT_LABEL);
        let body_style = TextStyle::new(8.5 * scale, 11.0 * scale, "Inter");
        let max_lines = if scale > 1.0 { 2 } else { 1 };
        let fonts = self.ribbon_text.engine();
        let title_lines =
            ((fonts.measure_wrapped_styled(&notice.title, title_style, text_width as f32) as f32
                / title_style.line_height)
                .ceil() as usize)
                .clamp(1, max_lines);
        let body_lines = ((fonts.measure_wrapped_styled(body, body_style, text_width as f32) as f32
            / body_style.line_height)
            .ceil() as usize)
            .clamp(1, max_lines);
        let title_h = (title_lines as f32 * title_style.line_height).round() as i32;
        let body_h = (body_lines as f32 * body_style.line_height).round() as i32;
        let text_y = y + (height - title_h - body_h - 2) / 2;

        if unread {
            let dot_y = text_y + chrome::drawer_px(6, scale) - 2;
            let mut dot = SceneNode::new(ids.next(), SceneRect::xywh(text_x - 9, dot_y, 4, 4));
            dot.radius = 2.0;
            dot.fill = Some(Fill::Solid(if self.settings.high_contrast {
                palette.text.as_rgba()
            } else {
                palette.accent.as_rgba()
            }));
            parent.children.push(dot);
        }

        let mut tn = SceneNode::new(
            ids.next(),
            SceneRect::xywh(text_x, text_y, text_width, title_h.max(1)),
        );
        tn.label = Some(
            SceneLabel::new(&notice.title, title_style)
                .color(palette.text.as_rgba())
                .max_lines(max_lines),
        );
        parent.children.push(tn);

        let mut bn = SceneNode::new(
            ids.next(),
            SceneRect::xywh(text_x, text_y + title_h + 2, text_width, body_h.max(1)),
        );
        bn.label = Some(
            SceneLabel::new(body, body_style)
                .color(palette.tertiary.as_rgba())
                .max_lines(max_lines),
        );
        parent.children.push(bn);

        let stamp_style = TextStyle::new(7.5 * scale, 10.0 * scale, "Inter").tabular(true);
        let rendered_width = fonts.measure_styled(&stamp, stamp_style).ceil() as i32;
        let mut sn = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                dismiss.x as i32 - 8 - rendered_width,
                y + 4,
                rendered_width.max(1),
                chrome::drawer_px(10, scale),
            ),
        );
        sn.label = Some(
            SceneLabel::new(&stamp, stamp_style)
                .color(palette.tertiary.as_rgba())
                .single_line(),
        );
        parent.children.push(sn);

        let tile = Region::new(x + 5, y + (height - 28) / 2, 28, 28);
        if let Some(image) = (icon != "bell").then(|| self.dock_icon(icon, 28)).flatten() {
            let mut ic = SceneNode::new(ids.next(), region_rect(tile));
            ic.radius = 8.0;
            ic.image = Some(rgba_icon(&image));
            parent.children.push(ic);
        } else {
            let mut bg = SceneNode::new(ids.next(), region_rect(tile));
            bg.radius = 8.0;
            bg.fill = Some(Fill::Solid(palette.card.as_rgba()));
            parent.children.push(bg);
            push_dashed_rounded_rect(parent, ids, tile, 8.0, palette.hairline.as_rgba());
            self.push_status_icon(parent, ids, "bell", tile, 14, palette.tertiary.as_rgba());
        }
        if hovered || focused {
            self.push_status_icon(
                parent,
                ids,
                "close",
                dismiss,
                12,
                palette.tertiary.as_rgba(),
            );
        }
        dump_region(&format!("notifications.row.{index}"), row);
        dump_region(&format!("notifications.dismiss.{index}"), dismiss);
        if aurora_text::LayoutDump::from_env().enabled() {
            eprintln!("notifications lines index={index} title={title_lines} body={body_lines}");
        }
    }

    fn paint_notification_footer(
        &mut self,
        parent: &mut SceneNode,
        ids: &mut IdGen,
        footer: Region,
        palette: &ShellPalette,
        controls: &mut Vec<(Region, DrawerAction)>,
        scale: f32,
    ) {
        use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_with_ids};
        let (x, y, w, h) = (
            footer.x as i32,
            footer.y as i32,
            footer.width as i32,
            footer.height as i32,
        );
        let clear_label = l10n::t(l10n::Key::NotificationsClearAll);
        let clear_style = TextStyle::new(8.5 * scale, 11.0 * scale, "Inter");
        let clear_w = self
            .ribbon_text
            .engine()
            .measure_styled(&clear_label, clear_style)
            .ceil() as i32;
        let clear_h = chrome::drawer_px(22, scale);
        let enabled = !self.history.notices.is_empty();
        let mut clear_color = palette.tertiary.as_rgba();
        if !enabled {
            let background = palette.launcher_bg.as_rgba();
            for (channel, surface) in clear_color[..3].iter_mut().zip(background) {
                *channel = (u16::from(*channel) + u16::from(surface)).div_ceil(2) as u8;
            }
        }
        let settings_label = l10n::t(l10n::Key::NotificationsSettings);
        let settings_style = TextStyle::new(10.0 * scale, 13.0 * scale, "Inter");
        let settings_w = self
            .ribbon_text
            .engine()
            .measure_styled(&settings_label, settings_style)
            .ceil() as i32;
        let settings_icon = self.status_icon("settings", 12);

        let mut clear_btn = E::label(
            SceneLabel::new(&clear_label, clear_style)
                .color(clear_color)
                .align(TextAlign::Center)
                .single_line()
                .vertical_center(),
        )
        .name("nf.clear")
        .size((clear_w + 12) as f32, clear_h as f32)
        .radius(5.0);
        clear_btn.interactive = enabled;

        let mut settings_btn = E::row()
            .name("nf.settings")
            .size((settings_w + 41) as f32, h as f32)
            .px(12.0)
            .gap(5.0)
            .radius(8.0)
            .bg(palette.card.as_rgba())
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .interactive();
        if let Some(img) = settings_icon {
            settings_btn = settings_btn.child(
                E::image(alpha_mask_icon(&img, palette.secondary.as_rgba()))
                    .size(12.0, 12.0)
                    .flex_shrink(0.0),
            );
        }
        settings_btn = settings_btn.child(
            E::label(
                SceneLabel::new(&settings_label, settings_style)
                    .color(palette.secondary.as_rgba())
                    .single_line()
                    .vertical_center(),
            )
            .size(settings_w.max(1) as f32, h as f32)
            .flex_shrink(0.0),
        );

        let row = E::row()
            .size(w as f32, h as f32)
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::SPACE_BETWEEN)
            .child(clear_btn)
            .child(settings_btn);
        let mut ui_ids = aurora_ui::scene::IdGen(ids.0);
        let out = layout_with_ids(row, w, h, Some(self.ribbon_text.engine()), &mut ui_ids);
        ids.0 = ui_ids.0;
        if enabled && let Some(r) = out.rect("nf.clear") {
            controls.push((
                Region::new(x + r.left, y + r.top, r.width(), r.height()),
                DrawerAction::ClearAll,
            ));
        }
        if let Some(r) = out.rect("nf.settings") {
            controls.push((
                Region::new(x + r.left, y + r.top, r.width(), r.height()),
                DrawerAction::OpenSettings,
            ));
        }
        let mut node = out.root;
        node.bounds = region_rect(footer);
        parent.children.push(node);
    }

    /// Paint the Quick Settings pane (6 tiles, 2 sliders, media card, connections).
    fn paint_drawer_quick(
        &mut self,
        parent: &mut SceneNode,
        ids: &mut IdGen,
        layout: &chrome::QuickLayout,
        palette: &ShellPalette,
        regions: &mut Vec<(Region, DrawerAction)>,
        scale: f32,
    ) {
        let pane = layout.body;
        let (x, width) = (pane.x as i32, pane.width as i32);
        let px = |size| chrome::drawer_px(size, scale);
        use quick_settings::Control;

        let network = self.network_summary();
        let bluetooth = self.bluetooth_summary();
        let accessory_accent = palette.accent;
        let dark = self.settings.dark;

        let tiles = chrome::drawer_tiles(pane, 6, scale);
        let switches = [
            (
                "wifi",
                "Wi-Fi".to_string(),
                self.quick_settings.powered(Control::Wifi),
                Some(DrawerAction::Switch(Control::Wifi)),
            ),
            (
                "bt",
                l10n::t(l10n::Key::QuickBluetooth),
                self.quick_settings.powered(Control::Bluetooth),
                Some(DrawerAction::Switch(Control::Bluetooth)),
            ),
            (
                "dnd",
                l10n::t(l10n::Key::QuickDnd),
                Some(self.dnd),
                Some(DrawerAction::Dnd),
            ),
            (
                "moon",
                l10n::t(l10n::Key::QuickDark),
                Some(dark),
                Some(DrawerAction::Dark),
            ),
            (
                "cast",
                l10n::t(l10n::Key::QuickCast),
                std::path::Path::new(quick_settings::MIRACAST_PROGRAM)
                    .is_file()
                    .then(|| self.quick_settings.wifi_direct())
                    .flatten()
                    .map(|connected| {
                        connected && self.running_app(quick_settings::MIRACAST_APP_ID).is_some()
                    }),
                Some(DrawerAction::Miracast),
            ),
            (
                "battery",
                l10n::t(l10n::Key::QuickPowerSaving),
                self.quick_settings.powered(Control::PowerSaver),
                Some(DrawerAction::Switch(Control::PowerSaver)),
            ),
        ];
        // `.q-tile` cards laid out internally with `taffy` Flex.
        use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_with_ids};
        let tile_label = TextStyle::new(9.0 * scale, 12.0 * scale, "Inter").weight(TextWeight(550));
        for (tile, (glyph, title, state, action)) in tiles.iter().zip(switches) {
            if aurora_text::LayoutDump::from_env().enabled() {
                dump_region(&format!("quick.tile.{glyph}"), *tile);
            }
            let active = state.unwrap_or(false);
            let tint = |c: [u8; 4]| {
                if state.is_none() {
                    [c[0], c[1], c[2], (u16::from(c[3]) * 2 / 5) as u8]
                } else {
                    c
                }
            };
            let bg_color = if active {
                [
                    accessory_accent.r(),
                    accessory_accent.g(),
                    accessory_accent.b(),
                    36,
                ]
            } else {
                palette.card.as_rgba()
            };
            let well_bg = if active {
                palette.accent.as_rgba()
            } else {
                tint(if dark {
                    [255, 255, 255, 18]
                } else {
                    [11, 26, 22, 13]
                })
            };
            let icon_tint = if active {
                palette.on_accent.as_rgba()
            } else {
                tint(palette.secondary.as_rgba())
            };
            let mut well = E::row()
                .size(26.0, 26.0)
                .radius(7.0)
                .bg(well_bg)
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .flex_shrink(0.0);
            if let Some(img) = self.dock_icon(glyph, 16) {
                well = well.child(E::image(alpha_mask_icon(&img, icon_tint)).size(13.0, 13.0));
            }
            let mut tile_el = E::column()
                .size(tile.width as f32, tile.height as f32)
                .px(4.0)
                .gap(px(4) as f32)
                .radius(QUICK_TILE_RADIUS)
                .bg(tint(bg_color))
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .child(well)
                .child(
                    E::label(
                        SceneLabel::new(&title, tile_label)
                            .color(if active {
                                palette.text.as_rgba()
                            } else {
                                tint(palette.secondary.as_rgba())
                            })
                            .align(TextAlign::Center)
                            .single_line(),
                    )
                    .w_full()
                    .h(px(12) as f32),
                );
            tile_el.interactive = state.is_some();
            if active {
                tile_el = tile_el.border(
                    [
                        accessory_accent.r(),
                        accessory_accent.g(),
                        accessory_accent.b(),
                        107,
                    ],
                    1.0,
                );
            }
            let mut ui_ids = aurora_ui::scene::IdGen(ids.0);
            let mut node = layout_with_ids(
                tile_el,
                tile.width as i32,
                tile.height as i32,
                Some(self.ribbon_text.engine()),
                &mut ui_ids,
            )
            .root;
            ids.0 = ui_ids.0;
            node.bounds = region_rect(*tile);
            parent.children.push(node);
            if state.is_some()
                && let Some(action) = action
            {
                regions.push((*tile, action));
            }
        }

        // Brightness and Volume sliders.
        let volume = self.volume_cache.state();
        let brightness = self.brightness_cache.state().map(|device| device.percent());
        let levels = [
            (SliderKind::Brightness, brightness, "brightness"),
            (SliderKind::Volume, volume.map(|v| v.volume), "volume"),
        ];
        for (row, (kind, level, glyph)) in levels.into_iter().enumerate() {
            let shown = self
                .slider_drag
                .as_ref()
                .filter(|drag| drag.kind == kind)
                .map(|drag| drag.last)
                .or(level);
            let row_h = px(chrome::SLIDER_ROW_H);
            let track = layout.tracks[row];
            let row_y = track.y as i32 - (row_h - chrome::SLIDER_TRACK_H) / 2;
            if aurora_text::LayoutDump::from_env().enabled() {
                dump_region(&format!("quick.slider.{glyph}"), track);
            }
            self.push_system_icon(
                parent,
                ids,
                glyph,
                Region::new(x + 3, row_y + (row_h - 13) / 2, 13, 13),
                if level.is_some() {
                    palette.secondary.as_rgba()
                } else {
                    palette.tertiary.as_rgba()
                },
            );

            let mut trk = SceneNode::new(ids.next(), region_rect(track));
            trk.radius = 2.0;
            trk.fill = Some(Fill::Solid([140, 150, 165, 61]));
            parent.children.push(trk);

            if let Some(percent) = shown {
                let thumb_x = chrome::slider_thumb_x(track, percent);
                let fill_w = (thumb_x - track.x).round() as i32;
                if fill_w > 0 {
                    let mut fl = SceneNode::new(
                        ids.next(),
                        SceneRect::xywh(
                            track.x as i32,
                            track.y as i32,
                            fill_w,
                            track.height as i32,
                        ),
                    );
                    fl.radius = 2.0;
                    fl.fill = Some(Fill::Solid(palette.accent.as_rgba()));
                    parent.children.push(fl);
                }
                let thumb = chrome::SLIDER_THUMB;
                let thumb_left = (thumb_x - f64::from(thumb) * 0.5).round() as i32;
                let thumb_top = (track.y - (f64::from(thumb) - track.height) * 0.5).round() as i32;
                let mut th = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(thumb_left, thumb_top, thumb, thumb),
                );
                th.radius = thumb as f32 * 0.5;
                th.fill = Some(Fill::Solid([255, 255, 255, 255]));
                if self.settings.high_contrast {
                    // .slider input::-webkit-slider-thumb: the 1px high-contrast shadow sits outside the white disc.
                    let mut edge = SceneNode::new(
                        ids.next(),
                        SceneRect::xywh(thumb_left - 1, thumb_top - 1, thumb + 2, thumb + 2),
                    );
                    edge.radius = th.radius + 1.0;
                    edge.fill = Some(Fill::Solid(palette.text.as_rgba()));
                    parent.children.push(edge);
                } else if !dark {
                    th.stroke = Some(Stroke::new(palette.tertiary.as_rgba(), 1.0));
                }
                parent.children.push(th);
            }

            let value_text = match shown {
                Some(percent) => format!("{percent}%"),
                None => "—".to_string(),
            };
            let value_style = TextStyle::new(8.5 * scale, 11.0 * scale, "Inter").tabular(true);
            let value_w = px(chrome::SLIDER_VALUE_W);
            let mut vn = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    (track.x + track.width) as i32 + chrome::SLIDER_VALUE_GAP,
                    row_y,
                    value_w,
                    row_h,
                ),
            );
            vn.label = Some(
                SceneLabel::new(value_text, value_style)
                    .color(palette.tertiary.as_rgba())
                    .align(TextAlign::Right)
                    .single_line()
                    .vertical_center(),
            );
            parent.children.push(vn);

            if level.is_some() {
                regions.push((
                    Region::new(x, row_y, width, row_h),
                    DrawerAction::Slider(kind),
                ));
            }
        }

        // Media card.
        let snapshot = self.media.snapshot.clone();
        let art = self.media.art.clone();
        let media = layout.media;
        let (media_y, media_h) = (media.y as i32, media.height as i32);
        dump_region("quick.media", media);

        if let Some(snapshot) = snapshot.as_ref() {
            let mut mc = SceneNode::new(ids.next(), region_rect(media));
            mc.radius = chrome::MEDIA_RADIUS;
            mc.fill = Some(Fill::Solid(palette.card.as_rgba()));
            mc.stroke = Some(Stroke::new(palette.hairline.as_rgba(), 1.0));
            parent.children.push(mc);

            let album = chrome::media_album(media);
            let mut alb = SceneNode::new(ids.next(), region_rect(album));
            alb.radius = chrome::MEDIA_ALBUM_RADIUS;
            if let Some(art) = art.as_ref() {
                alb.image = Some(rgba_icon(art));
            } else {
                alb.fill = Some(orb_gradient());
            }
            parent.children.push(alb);

            let controls = chrome::media_controls(media, scale);
            let text_x = media.x as i32
                + chrome::MEDIA_BORDER
                + chrome::MEDIA_PAD
                + chrome::MEDIA_ALBUM
                + chrome::MEDIA_PAD;
            let text_width = (controls[0].x - f64::from(text_x) - 9.0).max(1.0) as i32;
            let text_y = media_y + (media_h - px(12) - px(11) - 1) / 2;
            let mut mt = SceneNode::new(
                ids.next(),
                SceneRect::xywh(text_x, text_y, text_width, px(12)),
            );
            mt.label = Some(
                SceneLabel::new(
                    &snapshot.title,
                    TextStyle::new(9.5 * scale, 12.0 * scale, "Inter").weight(WEIGHT_LABEL),
                )
                .color(palette.text.as_rgba())
                .single_line(),
            );
            parent.children.push(mt);

            let mut ms = SceneNode::new(
                ids.next(),
                SceneRect::xywh(text_x, text_y + px(12) + 1, text_width, px(11)),
            );
            ms.label = Some(
                SceneLabel::new(
                    snapshot.subtitle(),
                    TextStyle::new(8.0 * scale, 11.0 * scale, "Inter"),
                )
                .color(palette.tertiary.as_rgba())
                .single_line(),
            );
            parent.children.push(ms);

            if snapshot.can_raise {
                let raise_w = (controls[0].x - media.x - 4.0).max(1.0);
                regions.push((
                    Region::from_floats(media.x, media.y, raise_w, media.height),
                    DrawerAction::MediaRaise,
                ));
            }

            let actions = [
                MediaControl::Previous,
                MediaControl::PlayPause,
                MediaControl::Next,
            ];
            let glyphs = [("prev", false), ("play", true), ("next", false)];
            let playing = snapshot.status == aurora_mpris::PlaybackStatus::Playing;
            for (index, (button, (glyph, is_play))) in
                controls.iter().zip(glyphs.iter()).enumerate()
            {
                let action = actions[index];
                let allowed = snapshot.allows(action);
                if *is_play {
                    let mut circle = SceneNode::new(ids.next(), region_rect(*button));
                    circle.radius = button.width as f32 * 0.5;
                    circle.fill = Some(Fill::Solid(if allowed {
                        palette.text.as_rgba()
                    } else {
                        palette.button.as_rgba()
                    }));
                    parent.children.push(circle);
                    let glyph = if playing { "pause" } else { "play" };
                    self.push_status_icon(
                        parent,
                        ids,
                        glyph,
                        *button,
                        9,
                        if allowed {
                            palette.win.as_rgba()
                        } else {
                            palette.tertiary.as_rgba()
                        },
                    );
                } else {
                    self.push_status_icon(
                        parent,
                        ids,
                        glyph,
                        *button,
                        11,
                        if allowed {
                            palette.secondary.as_rgba()
                        } else {
                            palette.tertiary.as_rgba()
                        },
                    );
                }
                if allowed {
                    regions.push((*button, DrawerAction::Media(action)));
                }
            }
        } else {
            push_dashed_rounded_rect(
                parent,
                ids,
                media,
                chrome::MEDIA_EMPTY_RADIUS,
                palette.hairline.as_rgba(),
            );
            let icon = chrome::media_empty_icon(media);
            let mut well = SceneNode::new(ids.next(), region_rect(icon));
            well.radius = chrome::MEDIA_EMPTY_ICON_RADIUS;
            well.fill = Some(Fill::Solid(palette.card.as_rgba()));
            parent.children.push(well);
            self.push_status_icon(
                parent,
                ids,
                "music",
                icon,
                chrome::MEDIA_EMPTY_GLYPH,
                palette.tertiary.as_rgba(),
            );
            let text_x = media.x as i32 + chrome::MEDIA_EMPTY_TEXT_X;
            let text_y = media_y + (media_h - 2 * px(11) - 1) / 2;
            let text_width =
                (media.width - f64::from(chrome::MEDIA_EMPTY_TEXT_X) - 11.0).max(40.0) as i32;
            let mut et = SceneNode::new(
                ids.next(),
                SceneRect::xywh(text_x, text_y, text_width, px(11)),
            );
            et.label = Some(
                SceneLabel::new(
                    l10n::t(l10n::Key::QuickMediaEmpty),
                    TextStyle::new(8.5 * scale, 11.0 * scale, "Inter").weight(WEIGHT_LABEL),
                )
                .color(palette.secondary.as_rgba())
                .single_line(),
            );
            parent.children.push(et);
            let mut eb = SceneNode::new(
                ids.next(),
                SceneRect::xywh(text_x, text_y + px(11) + 1, text_width, px(11)),
            );
            eb.label = Some(
                SceneLabel::new(
                    aurora_i18n::common::lock_no_player(),
                    TextStyle::new(8.5 * scale, 11.0 * scale, "Inter"),
                )
                .color(palette.tertiary.as_rgba())
                .single_line(),
            );
            parent.children.push(eb);
        }

        // Connection section.
        let connections_y = layout.connections_heading;
        let mut ch = SceneNode::new(
            ids.next(),
            SceneRect::xywh(x + 2, connections_y, (width as f32 * 0.38) as i32, px(13)),
        );
        ch.label = Some(
            SceneLabel::new(
                l10n::t(l10n::Key::DrawerConnections),
                TextStyle::new(10.0 * scale, 13.0 * scale, "Inter").weight(WEIGHT_TITLE),
            )
            .color(palette.text.as_rgba())
            .single_line(),
        );
        parent.children.push(ch);

        let note_style = TextStyle::new(8.5 * scale, 13.0 * scale, "Inter");
        let note_width = self
            .ribbon_text
            .engine()
            .measure_styled(&network, note_style)
            .ceil()
            .min(width as f32 * 0.6) as i32;
        let mut cn = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                x + width - note_width - 2,
                connections_y,
                note_width.max(1),
                px(13),
            ),
        );
        cn.label = Some(
            SceneLabel::new(&network, note_style)
                .color(palette.tertiary.as_rgba())
                .single_line(),
        );
        parent.children.push(cn);

        let connected = !network.starts_with("Offline");
        let connection_rows = [
            (
                "monitor",
                network.clone(),
                if connected {
                    l10n::one(l10n::Key::Connected, &network)
                } else {
                    l10n::t(l10n::Key::WifiOffline).to_string()
                },
                if connected {
                    l10n::t(l10n::Key::DrawerStable)
                } else {
                    l10n::t(l10n::Key::NotConnected)
                },
            ),
            (
                "bt",
                l10n::t(l10n::Key::QuickBluetooth).to_string(),
                bluetooth
                    .clone()
                    .unwrap_or_else(|| l10n::t(l10n::Key::NoBluetoothDevice).to_string()),
                if self.quick_settings.powered(Control::Bluetooth) == Some(true) {
                    aurora_i18n::common::on()
                } else {
                    aurora_i18n::common::off()
                },
            ),
        ];
        for (index, (glyph, title, detail, right)) in connection_rows.iter().enumerate() {
            let row = layout.connections[index];
            let row_h = row.height as i32;
            let tile = Region::new(row.x as i32 + 4, row.y as i32 + (row_h - 24) / 2, 24, 24);
            let mut tn = SceneNode::new(ids.next(), region_rect(tile));
            tn.radius = 7.0;
            tn.fill = Some(Fill::Solid(palette.card.as_rgba()));
            parent.children.push(tn);
            self.push_system_icon(
                parent,
                ids,
                glyph,
                Region::new(tile.x as i32 + 5, tile.y as i32 + 5, 14, 14),
                palette.secondary.as_rgba(),
            );
            let right_style = TextStyle::new(7.5 * scale, 10.0 * scale, "Inter");
            let right_width = self
                .ribbon_text
                .engine()
                .measure_styled(right, right_style)
                .ceil()
                .min(row.width as f32 * 0.4) as i32;
            let text_width = (row.width as i32 - 36 - right_width - 10).max(1);
            let text_y = row.y as i32 + (row_h - px(12) - px(11) - 1) / 2;
            let mut t_lbl = SceneNode::new(
                ids.next(),
                SceneRect::xywh(row.x as i32 + 36, text_y, text_width, px(12)),
            );
            t_lbl.label = Some(
                SceneLabel::new(
                    title,
                    TextStyle::new(9.5 * scale, 12.0 * scale, "Inter").weight(WEIGHT_LABEL),
                )
                .color(palette.text.as_rgba())
                .single_line(),
            );
            parent.children.push(t_lbl);

            let mut d_lbl = SceneNode::new(
                ids.next(),
                SceneRect::xywh(row.x as i32 + 36, text_y + px(12) + 1, text_width, px(11)),
            );
            d_lbl.label = Some(
                SceneLabel::new(detail, TextStyle::new(8.0 * scale, 11.0 * scale, "Inter"))
                    .color(palette.tertiary.as_rgba())
                    .single_line(),
            );
            parent.children.push(d_lbl);

            let mut r_lbl = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    (row.x + row.width) as i32 - right_width - 2,
                    row.y as i32 + px(7),
                    (right_width + 2).max(1),
                    px(10),
                ),
            );
            r_lbl.label = Some(
                SceneLabel::new(right, right_style)
                    .color(palette.tertiary.as_rgba())
                    .single_line(),
            );
            parent.children.push(r_lbl);

            regions.push((row, DrawerAction::QuickConnection(index)));
            if aurora_text::LayoutDump::from_env().enabled() {
                dump_region(&format!("quick.connection.{index}"), row);
            }
        }

        // UF41: compact PipeWire output device switcher & microphone mute row
        // below the connection entries (zero shift to sliders or media card).
        if let Some(audio) = self.quick_settings.audio.clone()
            && (!audio.sinks.is_empty() || !audio.sources.is_empty())
        {
            let row_y = (layout.connections[1].y + layout.connections[1].height) as i32 + px(6);
            let row_h = px(32);
            let gap = 6;
            let has_mic = !audio.sources.is_empty();
            let mic_w = if has_mic { px(96) } else { 0 };
            let out_w = (width - if has_mic { mic_w + gap } else { 0 }).max(1);

            if let Some(sink) = audio.default_sink() {
                let out_rect = Region::new(x, row_y, out_w, row_h);
                let mut bg = SceneNode::new(ids.next(), region_rect(out_rect))
                    .with_name("quick.audio.output")
                    .with_interactive(true)
                    .with_cursor(aurora_scene::CursorHint::Pointer);
                bg.radius = 7.0;
                bg.fill = Some(Fill::Solid(palette.card.as_rgba()));
                bg.stroke = Some(Stroke::new(palette.hairline.as_rgba(), 1.0));
                parent.children.push(bg);
                self.push_system_icon(
                    parent,
                    ids,
                    "volume",
                    Region::new(x + 8, row_y + (row_h - 13) / 2, 13, 13),
                    palette.secondary.as_rgba(),
                );
                let mut lbl = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(x + 26, row_y, (out_w - 34).max(1), row_h),
                );
                lbl.label = Some(
                    SceneLabel::new(
                        &sink.description,
                        TextStyle::new(8.5 * scale, 11.0 * scale, "Inter").weight(WEIGHT_LABEL),
                    )
                    .color(palette.text.as_rgba())
                    .single_line()
                    .vertical_center(),
                );
                parent.children.push(lbl);
                let action = if audio.sinks.len() > 1 {
                    DrawerAction::Switch(quick_settings::Control::CycleOutput)
                } else {
                    DrawerAction::OpenSettings
                };
                regions.push((out_rect, action));
            }

            if let Some(source) = audio.default_source() {
                let mic_x = x + out_w + gap;
                let mic_rect = Region::new(mic_x, row_y, mic_w, row_h);
                let mic_live = !audio.active_mic_apps.is_empty();
                let mut bg = SceneNode::new(ids.next(), region_rect(mic_rect))
                    .with_name("quick.audio.mic")
                    .with_interactive(true)
                    .with_cursor(aurora_scene::CursorHint::Pointer);
                bg.radius = 7.0;
                bg.fill = Some(Fill::Solid(if source.muted {
                    palette.button.as_rgba()
                } else if mic_live {
                    [0xF5, 0x9E, 0x0B, 42]
                } else {
                    palette.card.as_rgba()
                }));
                bg.stroke = Some(Stroke::new(
                    if mic_live && !source.muted {
                        [0xF5, 0x9E, 0x0B, 140]
                    } else {
                        palette.hairline.as_rgba()
                    },
                    1.0,
                ));
                parent.children.push(bg);
                let mic_text = if source.muted {
                    aurora_i18n::common::t(aurora_i18n::common::Key::AudioMuted)
                } else {
                    format!("{}%", source.volume)
                };
                let mut lbl = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(mic_x + 8, row_y, (mic_w - 16).max(1), row_h),
                );
                lbl.label = Some(
                    SceneLabel::new(
                        mic_text,
                        TextStyle::new(8.5 * scale, 11.0 * scale, "Inter")
                            .weight(WEIGHT_LABEL)
                            .tabular(true),
                    )
                    .color(if mic_live && !source.muted {
                        [0xF5, 0x9E, 0x0B, 255]
                    } else if source.muted {
                        palette.tertiary.as_rgba()
                    } else {
                        palette.text.as_rgba()
                    })
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
                );
                parent.children.push(lbl);
                regions.push((
                    mic_rect,
                    DrawerAction::Switch(quick_settings::Control::MicMute),
                ));
            }
        }
    }

    fn paint_quick_footer(
        &mut self,
        parent: &mut SceneNode,
        ids: &mut IdGen,
        footer: Region,
        palette: &ShellPalette,
        regions: &mut Vec<(Region, DrawerAction)>,
        scale: f32,
    ) {
        use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_with_ids};
        let (x, y, width, height) = (
            footer.x as i32,
            footer.y as i32,
            footer.width as i32,
            footer.height as i32,
        );
        let style = TextStyle::new(10.0 * scale, 13.0 * scale, "Inter");
        let items = [
            (
                "qf.0",
                "settings",
                l10n::t(l10n::Key::QuickAllSettings),
                DrawerAction::OpenSettings,
            ),
            (
                "qf.1",
                "lock",
                l10n::t(l10n::Key::QuickLock),
                DrawerAction::Lock,
            ),
        ];
        let mut row = E::row().size(width as f32, height as f32).gap(6.0);
        for (name, glyph, title, _) in &items {
            let text_w = self
                .ribbon_text
                .engine()
                .measure_styled(title, style)
                .ceil()
                .min(((width - 6) as f32 * 0.5 - 25.0).max(1.0));
            let mut btn = E::row()
                .name(*name)
                .flex_1()
                .h_full()
                .gap(5.0)
                .radius(8.0)
                .bg(palette.card.as_rgba())
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .interactive();
            if let Some(img) = self.dock_icon(glyph, 16) {
                btn = btn.child(
                    E::image(alpha_mask_icon(&img, palette.secondary.as_rgba()))
                        .size(12.0, 12.0)
                        .flex_shrink(0.0),
                );
            }
            btn = btn.child(
                E::label(
                    SceneLabel::new(title, style)
                        .color(palette.text.as_rgba())
                        .single_line()
                        .vertical_center(),
                )
                .size((text_w + 2.0).max(1.0), height as f32)
                .flex_shrink(0.0),
            );
            row = row.child(btn);
        }
        let mut ui_ids = aurora_ui::scene::IdGen(ids.0);
        let out = layout_with_ids(
            row,
            width,
            height,
            Some(self.ribbon_text.engine()),
            &mut ui_ids,
        );
        ids.0 = ui_ids.0;
        for (name, _, _, action) in &items {
            if let Some(r) = out.rect(name) {
                regions.push((
                    Region::new(x + r.left, y + r.top, r.width(), r.height()),
                    *action,
                ));
            }
        }
        let mut node = out.root;
        node.bounds = region_rect(footer);
        parent.children.push(node);
    }

    /// Paint the AI permission approval modal via `taffy` Flex -> `aurora-scene` + Skia.
    pub(super) fn draw_ai_modal(&mut self) -> Result<()> {
        use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};
        let Some(modal) = self.ai.modal.as_ref() else {
            return Ok(());
        };
        let (width, height) = (modal.width as i32, modal.height as i32);
        if let Some(blur) = &modal.acrylic {
            blur.set_region(0., 0., f64::from(width), f64::from(height));
            blur.set_enabled(i32::from(!self.settings.opaque_panels()));
        }
        let card = modal.card;
        let focus = modal.focus;
        let plan = modal.plan.clone();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let palette = self.palette();
        let accent = palette.accent;

        // Pre-resolve icons before borrowing `self.ribbon_text`.
        let orb_icon = self.dock_icon("aurora", 16);
        let shield_icon = self.dock_icon("shield", 16);
        let check_icon = self.dock_icon("check", 16);
        let step_icons: Vec<Option<IconImage>> = plan
            .steps
            .iter()
            .map(|step| {
                let icon_name = match step.icon.as_str() {
                    "search" => "search",
                    "folder" => "folder",
                    "arrow-right" => "arrow-right",
                    "download" => "download",
                    "shield" => "shield",
                    "image" => "image",
                    "monitor" => "monitor",
                    _ => "settings",
                };
                self.dock_icon(icon_name, 16)
            })
            .collect();

        let fonts = self.ribbon_text.engine();
        let mut orb = E::row()
            .size(32.0, 32.0)
            .radius(10.0)
            .fill(orb_gradient())
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .flex_shrink(0.0);
        if let Some(icon) = orb_icon {
            orb =
                orb.child(E::image(alpha_mask_icon(&icon, [255, 255, 255, 255])).size(16.0, 16.0));
        }

        let mut close_btn = E::label(
            SceneLabel::new("×", TextStyle::new(15.0, 17.0, "Inter"))
                .color(palette.secondary.as_rgba())
                .align(TextAlign::Center)
                .single_line()
                .vertical_center(),
        )
        .name("modal.close")
        .size(24.0, 24.0)
        .radius(6.0)
        .bg(palette.button_dim.as_rgba())
        .interactive()
        .flex_shrink(0.0);
        if focus == AiModalAction::Close {
            close_btn = close_btn.border(theme.focus, 2.0);
        }

        let header = E::row()
            .w_full()
            .gap(10.0)
            .align_items(LayoutAlignItems::CENTER)
            .child(orb)
            .child(
                E::column()
                    .flex_1()
                    .min_w(1.0)
                    .gap(1.0)
                    .child(
                        E::label(
                            SceneLabel::new(
                                l10n::t(l10n::Key::AiModalTitle),
                                TextStyle::new(13.0, 17.0, "Inter").weight(WEIGHT_TITLE),
                            )
                            .color(palette.text.as_rgba())
                            .single_line(),
                        )
                        .w_full()
                        .h(17.0),
                    )
                    .child(
                        E::label(
                            SceneLabel::new(
                                l10n::t(l10n::Key::AiModalSubtitle),
                                TextStyle::new(9.0, 12.0, "Inter"),
                            )
                            .color(palette.tertiary.as_rgba())
                            .single_line(),
                        )
                        .w_full()
                        .h(12.0),
                    ),
            )
            .child(close_btn);

        let prompt_box = E::row()
            .w_full()
            .h(32.0)
            .px(11.0)
            .margin(10.0, 0.0, 0.0, 0.0)
            .radius(9.0)
            .bg(palette.card.as_rgba())
            .border(palette.hairline.as_rgba(), 1.0)
            .align_items(LayoutAlignItems::CENTER)
            .child(
                E::label(
                    SceneLabel::new(&plan.prompt, TextStyle::new(10.5, 16.0, "Inter"))
                        .color(palette.secondary.as_rgba())
                        .single_line()
                        .vertical_center(),
                )
                .flex_1()
                .min_w(1.0)
                .h_full(),
            );

        let scope_style = TextStyle::new(8.0, 11.0, "Inter");
        let mut steps_col = E::column().w_full().margin(10.0, 0.0, 0.0, 0.0);
        for (step, icon_img) in plan.steps.iter().zip(step_icons.iter()) {
            let scope_w = fonts
                .measure_styled(&step.scope, scope_style)
                .ceil()
                .max(1.0);
            let mut step_row = E::row()
                .w_full()
                .h(34.0)
                .gap(8.0)
                .align_items(LayoutAlignItems::CENTER);
            if let Some(img) = icon_img {
                step_row = step_row.child(
                    E::image(alpha_mask_icon(img, accent.as_rgba()))
                        .size(12.0, 12.0)
                        .flex_shrink(0.0),
                );
            } else {
                step_row = step_row.child(E::box_().size(12.0, 12.0).flex_shrink(0.0));
            }
            step_row = step_row
                .child(
                    E::label(
                        SceneLabel::new(&step.label, TextStyle::new(9.5, 14.0, "Inter"))
                            .color(palette.secondary.as_rgba())
                            .single_line(),
                    )
                    .flex_1()
                    .min_w(120.0)
                    .h(14.0),
                )
                .child(
                    E::label(
                        SceneLabel::new(&step.scope, scope_style)
                            .color(palette.tertiary.as_rgba())
                            .single_line(),
                    )
                    .size(scope_w, 11.0)
                    .flex_shrink(0.0),
                );
            steps_col = steps_col.child(step_row);
        }

        let mut note_row = E::row()
            .w_full()
            .h(12.0)
            .gap(5.0)
            .margin(9.0, 0.0, 0.0, 0.0)
            .align_items(LayoutAlignItems::CENTER);
        if let Some(img) = shield_icon {
            note_row = note_row.child(
                E::image(alpha_mask_icon(&img, accent.as_rgba()))
                    .size(11.0, 11.0)
                    .flex_shrink(0.0),
            );
        }
        note_row = note_row.child(
            E::label(
                SceneLabel::new(
                    l10n::t(ai_modal_scope_key(&plan)),
                    TextStyle::new(8.5, 12.0, "Inter"),
                )
                .color(palette.tertiary.as_rgba())
                .single_line(),
            )
            .flex_1()
            .min_w(1.0)
            .h(12.0),
        );

        let allow_style = TextStyle::new(10.0, 14.0, "Inter").weight(WEIGHT_LABEL);
        let allow_text = l10n::t(l10n::Key::AiAllow);
        let allow_text_w = fonts.measure_styled(&allow_text, allow_style).ceil();
        let mut allow_btn = E::row()
            .name("modal.allow")
            .size(allow_text_w + 42.0, 30.0)
            .padding(0.0, 10.0, 0.0, 10.0)
            .gap(6.0)
            .radius(8.0)
            .bg(accent.as_rgba())
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .interactive()
            .flex_shrink(0.0);
        if focus == AiModalAction::Allow {
            allow_btn = allow_btn.border(palette.on_accent.as_rgba(), 2.0);
        }
        if let Some(img) = check_icon {
            allow_btn = allow_btn.child(
                E::image(alpha_mask_icon(&img, palette.on_accent.as_rgba()))
                    .size(12.0, 12.0)
                    .flex_shrink(0.0),
            );
        }
        allow_btn = allow_btn.child(
            E::label(
                SceneLabel::new(allow_text, allow_style)
                    .color(palette.on_accent.as_rgba())
                    .single_line()
                    .vertical_center(),
            )
            .size(allow_text_w + 4.0, 30.0)
            .flex_shrink(0.0),
        );

        let cancel_style = TextStyle::new(10.0, 14.0, "Inter");
        let cancel_text = l10n::t(l10n::Key::AiCancel);
        let cancel_w = fonts.measure_styled(&cancel_text, cancel_style).ceil() + 24.0;
        let mut cancel_btn = E::label(
            SceneLabel::new(cancel_text, cancel_style)
                .color(palette.secondary.as_rgba())
                .align(TextAlign::Center)
                .single_line()
                .vertical_center(),
        )
        .name("modal.cancel")
        .size(cancel_w, 30.0)
        .radius(8.0)
        .bg(palette.card.as_rgba())
        .interactive()
        .flex_shrink(0.0);
        if focus == AiModalAction::Cancel {
            cancel_btn = cancel_btn.border(theme.focus, 2.0);
        }

        let foot = E::row()
            .w_full()
            .margin(14.0, 0.0, 0.0, 0.0)
            .gap(7.0)
            .justify_content(LayoutJustify::END)
            .child(cancel_btn)
            .child(allow_btn);

        let card_el = E::column()
            .size(card.width as f32, card.height as f32)
            .p(18.0)
            .radius(20.0)
            .bg(theme.glass_strong)
            .border(palette.glass_border.as_rgba(), 1.0)
            .absolute()
            .inset(Some(card.y as f32), None, None, Some(card.x as f32))
            .child(header)
            .child(prompt_box)
            .child(steps_col)
            .child(note_row)
            .child(foot);

        let root_el = E::box_()
            .size(width as f32, height as f32)
            .bg([0x02, 0x05, 0x06, 0x80])
            .relative()
            .semantics(Semantics {
                role: "alertdialog".into(),
                label: "ai-modal".into(),
                disabled: false,
            })
            .child(card_el);

        let out = layout_to_scene(root_el, width, height, Some(fonts));
        let mut regions = Vec::new();
        for (name, action) in [
            ("modal.close", AiModalAction::Close),
            ("modal.allow", AiModalAction::Allow),
            ("modal.cancel", AiModalAction::Cancel),
        ] {
            if let Some(r) = out.rect(name) {
                let reg = Region::new(r.left, r.top, r.width(), r.height());
                if action == focus {
                    dump_region("ai.modal.focus", reg);
                    if aurora_text::LayoutDump::from_env().enabled() {
                        eprintln!("ai modal focus {focus:?}");
                    }
                }
                regions.push((reg, action));
            }
        }

        let Some(modal) = self.ai.modal.as_mut() else {
            return Ok(());
        };
        modal.regions = regions;
        submit_with_effects(
            &modal.surface,
            &mut modal.pool,
            fonts,
            &theme,
            &out.root,
            (width, height),
            1.0,
            modal
                .feedback
                .effects(&theme, modal.regions.iter().map(|(r, _)| r.custom())),
        )
    }
}
