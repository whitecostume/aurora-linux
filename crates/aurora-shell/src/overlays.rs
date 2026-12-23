//! Skia + `aurora-scene` rendering for Shell transient overlays:
//! notification toasts, volume/brightness OSD, clipboard history popover,
//! and the Alt+Tab / window-switcher overlay.

use super::dock::{
    IdGen, alpha_mask_icon, orb_gradient, push_control_highlight, region_rect, submit_scene,
    submit_with_effects,
};
use super::*;

use aurora_scene::{
    Fill, Label as SceneLabel, Node as SceneNode, Rect as SceneRect, Semantics, Stroke, TextAlign,
};

impl Shell {
    /// Draw a single notification toast card via `aurora-scene` + Skia.
    pub(super) fn draw_toast(&mut self, index: usize) -> Result<()> {
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let backdrop = acrylic_tint(&self.settings);
        let Some(toast) = self.toasts.get_mut(index) else {
            return Ok(());
        };
        if !toast.configured {
            return Ok(());
        }
        let width = toast.width.max(1) as i32;
        let height = toast.height.max(1) as i32;
        let card_height = toast.card_height;
        let title = toast.title.clone();
        let body = toast.body.clone();
        let icon_key: &'static str = {
            let raw = if !toast.icon.is_empty() {
                toast.icon.as_str()
            } else if !toast.app_id.is_empty() {
                chrome::canonical_app_id(&toast.app_id)
                    .rsplit('.')
                    .next()
                    .unwrap_or("aurora")
            } else {
                "aurora"
            };
            match raw.to_ascii_lowercase().as_str() {
                "files" => "files",
                "terminal" | "term" => "terminal",
                "editor" => "editor",
                "store" => "store",
                "settings" => "settings",
                "calendar" => "calendar",
                "browser" | "chromium" => "browser",
                "photos" | "loupe" => "photos",
                _ => "aurora",
            }
        };
        let action_buttons: Vec<(Region, String)> = toast
            .action_regions
            .iter()
            .zip(toast.actions.iter())
            .map(|((r, _), act)| (*r, act.label.clone()))
            .collect();
        let close = toast.close;
        let life = toast.life_step.clamp(0, TOAST_LIFE_STEPS);
        let opacity = toast.appear.position().clamp(0.0, 1.0);
        let has_acrylic = toast.acrylic.is_some();
        toast.feedback.sample(theme.reduce_motion);
        let close_hover = toast.feedback.opacity(close);

        let mut ids = IdGen(2);
        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, width, height));
        root.semantics = Some(Semantics {
            role: "status".into(),
            label: "toast".into(),
            disabled: false,
        });

        // Soft shadow ring around the card.
        for step in 0..TOAST_SHADOW {
            let inset = step;
            let alpha = (4 + step * 4).clamp(4, 28) as u8;
            let mut sh = SceneNode::new(
                ids.next(),
                SceneRect::xywh(inset, inset, width - inset * 2, height - inset * 2),
            );
            sh.radius = chrome::TOAST_RADIUS + (TOAST_SHADOW - step) as f32;
            sh.fill = Some(Fill::Solid([0, 0, 0, alpha]));
            root.children.push(sh);
        }

        let card_y = TOAST_SHADOW;
        let mut card = SceneNode::new(
            ids.next(),
            SceneRect::xywh(TOAST_SHADOW, card_y, chrome::TOAST_W, card_height),
        );
        card.radius = chrome::TOAST_RADIUS;
        card.fill = Some(Fill::Solid(palette.launcher_bg.as_rgba()));
        card.stroke = Some(Stroke::new(palette.glass_border.as_rgba(), 1.0));
        root.children.push(card);

        // Aurora gradient icon badge + white star glyph.
        let icon_x = TOAST_SHADOW + chrome::TOAST_PAD;
        let icon_y = card_y + chrome::TOAST_PAD;
        let mut badge = SceneNode::new(
            ids.next(),
            SceneRect::xywh(icon_x, icon_y, chrome::TOAST_ICON, chrome::TOAST_ICON),
        );
        badge.radius = chrome::TOAST_ICON_RADIUS;
        badge.fill = Some(orb_gradient());
        let icon_bitmap = self
            .dock_icon(icon_key, 16)
            .or_else(|| self.dock_icon("aurora", 16));
        if let Some(icon) = icon_bitmap {
            let gx = (chrome::TOAST_ICON - 16) / 2;
            let gy = (chrome::TOAST_ICON - 16) / 2;
            let mut glyph = SceneNode::new(ids.next(), SceneRect::xywh(gx, gy, 16, 16));
            glyph.image = Some(alpha_mask_icon(&icon, [255, 255, 255, 255]));
            badge.children.push(glyph);
        }
        root.children.push(badge);

        // Title + wrapped body (max 2 lines).
        let text_left = TOAST_SHADOW + chrome::TOAST_PAD + chrome::TOAST_ICON + 9;
        let text_width = (close.x as i32 - text_left - 6).max(1);
        let mut title_n = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                text_left,
                card_y + chrome::TOAST_PAD - 1,
                text_width,
                TOAST_TITLE_LINE.ceil() as i32,
            ),
        );
        title_n.label = Some(
            SceneLabel::new(
                &title,
                TextStyle::new(TOAST_TITLE_FONT, TOAST_TITLE_LINE, "Inter").weight(WEIGHT_STRONG),
            )
            .color(palette.text.as_rgba())
            .single_line(),
        );
        root.children.push(title_n);

        if !body.is_empty() {
            let mut body_n = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    text_left,
                    card_y + chrome::TOAST_PAD + chrome::TOAST_TITLE_H,
                    text_width,
                    (TOAST_BODY_LINE * 2.0).ceil() as i32,
                ),
            );
            body_n.label = Some(
                SceneLabel::new(
                    &body,
                    TextStyle::new(TOAST_BODY_FONT, TOAST_BODY_LINE, "Inter"),
                )
                .color(palette.secondary.as_rgba())
                .max_lines(2),
            );
            root.children.push(body_n);
        }

        // Close button (`×`).
        let mut close_n = SceneNode::new(ids.next(), region_rect(close));
        close_n.radius = 4.0;
        close_n.interactive = true;
        if close_hover > 0.01 {
            close_n.fill = Some(Fill::Solid(theme.card_hover()));
        }
        close_n.label = Some(
            SceneLabel::new("×", TextStyle::new(13.0, 15.0, "Inter"))
                .color(palette.tertiary.as_rgba())
                .align(TextAlign::Center)
                .single_line()
                .vertical_center(),
        );
        root.children.push(close_n);
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            dump_region(
                "toast.card",
                Region::new(TOAST_SHADOW, card_y, chrome::TOAST_W, card_height),
            );
            dump_region("toast.close", close);
        }

        // Action buttons (B16) when supplied by the sender.
        for (btn_region, btn_label) in &action_buttons {
            let mut btn = SceneNode::new(ids.next(), region_rect(*btn_region));
            btn.radius = 5.0;
            btn.fill = Some(Fill::Solid(theme.accent_soft));
            btn.stroke = Some(Stroke::new(theme.accent, 1.0));
            btn.interactive = true;
            btn.cursor = aurora_scene::CursorHint::Pointer;
            btn.label = Some(
                SceneLabel::new(
                    btn_label,
                    TextStyle::new(9.5, 13.0, "Inter").weight(WEIGHT_LABEL),
                )
                .color(palette.text.as_rgba())
                .align(TextAlign::Center)
                .single_line()
                .vertical_center(),
            );
            root.children.push(btn);
        }

        // Countdown bar pinned to bottom of card.
        let track_w = chrome::TOAST_W - 2 * chrome::TOAST_PAD;
        let bar_x = TOAST_SHADOW + chrome::TOAST_PAD;
        let bar_y = card_y + card_height - chrome::TOAST_LIFE_H;
        let mut track = SceneNode::new(
            ids.next(),
            SceneRect::xywh(bar_x, bar_y, track_w, chrome::TOAST_LIFE_H),
        );
        track.radius = 1.0;
        track.fill = Some(Fill::Solid(palette.button_dim.as_rgba()));
        root.children.push(track);

        let life_w = (track_w as f32 * life as f32 / TOAST_LIFE_STEPS as f32).round() as i32;
        if life_w > 0 {
            let mut bar = SceneNode::new(
                ids.next(),
                SceneRect::xywh(bar_x, bar_y, life_w, chrome::TOAST_LIFE_H),
            );
            bar.radius = 1.0;
            bar.fill = Some(Fill::Solid(palette.accent.as_rgba()));
            root.children.push(bar);
        }

        if has_acrylic && let Some(acrylic) = self.toasts[index].acrylic.as_ref() {
            acrylic.set_region(
                TOAST_SHADOW as f64,
                card_y as f64,
                chrome::TOAST_W as f64,
                card_height as f64,
            );
            let (r, g, b, a) = backdrop;
            acrylic.set_tint(r, g, b, a);
            acrylic.set_enabled(i32::from(!self.settings.opaque_panels()));
        }

        let fonts = self.ribbon_text.engine();
        let Some(toast) = self.toasts.get_mut(index) else {
            return Ok(());
        };
        submit_with_effects(
            &toast.surface,
            &mut toast.pool,
            fonts,
            &theme,
            &root,
            (width, height),
            opacity,
            toast.feedback.effects(&theme, [close.background()]),
        )
    }

    /// Draw the volume/brightness/mute OSD capsule via `aurora-scene` + Skia.
    pub(super) fn draw_osd(&mut self) -> Result<()> {
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let Some(osd) = self.osd.as_ref() else {
            return Ok(());
        };
        let width = osd.width.max(1) as i32;
        let height = osd.height.max(1) as i32;
        let kind = osd.kind.clone();
        let value = osd.value.min(100);
        let opacity = osd.appear.position().clamp(0.0, 1.0);

        let mut ids = IdGen(2);
        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, width, height));
        root.semantics = Some(Semantics {
            role: "status".into(),
            label: "osd".into(),
            disabled: false,
        });

        let mut shadow = SceneNode::new(ids.next(), SceneRect::xywh(2, 2, width - 4, height - 4));
        shadow.radius = 20.0;
        shadow.fill = Some(Fill::Solid([0, 0, 0, 80]));
        root.children.push(shadow);

        let mut card = SceneNode::new(ids.next(), SceneRect::xywh(4, 4, width - 8, height - 8));
        card.radius = 18.0;
        card.fill = Some(Fill::Solid(palette.launcher_bg.as_rgba()));
        root.children.push(card);

        let (icon_name, fallback_glyph, label) = match kind.as_str() {
            "brightness" => ("brightness", "☀", l10n::t(l10n::Key::Brightness)),
            "mute" => ("volume", "×", l10n::t(l10n::Key::Muted)),
            _ => ("volume", "●", l10n::t(l10n::Key::Volume)),
        };
        if let Some(icon) = self.status_icon(icon_name, 20) {
            let mut ic = SceneNode::new(ids.next(), SceneRect::xywh(20, 20, 20, 20));
            let tint = if kind == "mute" {
                palette.tertiary.as_rgba()
            } else {
                palette.text.as_rgba()
            };
            ic.image = Some(alpha_mask_icon(&icon, tint));
            root.children.push(ic);
        } else {
            let mut ic = SceneNode::new(ids.next(), SceneRect::xywh(20, 18, 24, 24));
            ic.label = Some(
                SceneLabel::new(fallback_glyph, TextStyle::new(18.0, 22.0, "Inter"))
                    .color(palette.text.as_rgba())
                    .single_line()
                    .vertical_center(),
            );
            root.children.push(ic);
        }

        let mut lbl = SceneNode::new(
            ids.next(),
            SceneRect::xywh(56, 18, (width - 120).max(1), 18),
        );
        lbl.label = Some(
            SceneLabel::new(
                label,
                TextStyle::new(13.0, 18.0, "Inter").weight(WEIGHT_LABEL),
            )
            .color(palette.text.as_rgba())
            .single_line(),
        );
        root.children.push(lbl);

        let value_label = if kind == "mute" {
            "—".to_string()
        } else {
            format!("{value}%")
        };
        let mut val_n = SceneNode::new(ids.next(), SceneRect::xywh(width - 84, 18, 64, 18));
        val_n.label = Some(
            SceneLabel::new(value_label, TextStyle::new(13.0, 18.0, "Inter"))
                .color(palette.secondary.as_rgba())
                .align(TextAlign::Right)
                .single_line(),
        );
        root.children.push(val_n);

        // Level track at (56, 44, width - 76, 8) — verified by `scripts/test-osd.sh`.
        let track_x = 56;
        let track_w = (width - 76).max(1);
        let mut track = SceneNode::new(ids.next(), SceneRect::xywh(track_x, 44, track_w, 8));
        track.radius = 4.0;
        track.fill = Some(Fill::Solid(palette.search_bg.as_rgba()));
        root.children.push(track);

        if kind != "mute" && value > 0 {
            let filled = (track_w as f32 * (value as f32 / 100.0)).round() as i32;
            if filled > 0 {
                let mut bar = SceneNode::new(ids.next(), SceneRect::xywh(track_x, 44, filled, 8));
                bar.radius = 4.0;
                bar.fill = Some(Fill::Solid(palette.accent.as_rgba()));
                root.children.push(bar);
            }
        }

        let fonts = self.ribbon_text.engine();
        let Some(osd) = self.osd.as_mut() else {
            return Ok(());
        };
        // Studio §8.2 moves the whole OSD up 10 px, including its backdrop.
        osd.surface
            .set_margin(0, 0, 96 - ((1.0 - opacity) * 10.0).round() as i32, 0);
        submit_scene(
            &osd.surface,
            &mut osd.pool,
            fonts,
            &theme,
            &root,
            (width, height),
            opacity,
        )
    }

    /// Paint the launcher overlay: fullscreen app grid (`launcher.rs`) or
    /// Alt+Tab window switcher via `aurora-scene` + Skia.
    pub(super) fn draw_launcher(&mut self) -> Result<()> {
        if !self.launcher.as_ref().is_some_and(|l| {
            l.mode == OverlayMode::Apps && l.focus == LauncherFocus::Search && !l.closing
        }) {
            self.search_ime.disable();
        }
        aurora_common::profile_scope!("shell.launcher");
        if self
            .launcher
            .as_ref()
            .is_some_and(|launcher| launcher.mode == OverlayMode::Apps)
        {
            return self.draw_app_grid();
        }
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let output = self
            .launcher
            .as_ref()
            .and_then(|launcher| launcher.output.as_ref())
            .map_or(0, |output| self.output_index(output));
        let workspace = self.workspace_on(output);
        let Some(launcher) = self.launcher.as_ref() else {
            return Ok(());
        };
        let width = launcher.width.max(1) as i32;
        let height = launcher.height.max(1) as i32;
        let close = launcher.close;
        let opacity = launcher.appear.position().clamp(0.0, 1.0);
        let mut selected_idx = launcher.selected;

        let mut ids = IdGen(2);
        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, width, height));
        let mut card = SceneNode::new(ids.next(), SceneRect::xywh(0, 0, width, height));
        card.radius = 20.0;
        card.fill = Some(Fill::Solid(palette.launcher_bg.as_rgba()));
        root.children.push(card);

        let mut bar = SceneNode::new(ids.next(), SceneRect::xywh(24, 0, 48, 2));
        bar.radius = 1.0;
        bar.fill = Some(Fill::Solid(palette.accent.as_rgba()));
        root.children.push(bar);

        let mut heading = SceneNode::new(ids.next(), SceneRect::xywh(24, 24, 300, 24));
        heading.label = Some(
            SceneLabel::new(
                "Switch windows",
                TextStyle::new(18.0, 24.0, "Inter").weight(WEIGHT_TITLE),
            )
            .color(palette.text.as_rgba())
            .single_line(),
        );
        root.children.push(heading);

        let mut close_btn = SceneNode::new(ids.next(), region_rect(close));
        close_btn.radius = 8.0;
        close_btn.fill = Some(Fill::Solid(palette.button.as_rgba()));
        close_btn.label = Some(
            SceneLabel::new("×", TextStyle::new(16.0, 18.0, "Inter"))
                .color(palette.secondary.as_rgba())
                .align(TextAlign::Center)
                .single_line()
                .vertical_center(),
        );
        root.children.push(close_btn);

        let windows: Vec<_> = self
            .windows
            .iter()
            .filter(|window| window.output == output && window.workspace == workspace)
            .take(3)
            .cloned()
            .collect();
        let mut buttons = Vec::new();
        if windows.is_empty() {
            let mut empty = SceneNode::new(
                ids.next(),
                SceneRect::xywh(24, 140, (width - 48).max(1), 20),
            );
            empty.label = Some(
                SceneLabel::new(
                    "No windows on this workspace",
                    TextStyle::new(14.0, 20.0, "Inter"),
                )
                .color(palette.secondary.as_rgba()),
            );
            root.children.push(empty);
        } else {
            selected_idx = selected_idx.min(windows.len() - 1);
            for (index, window) in windows.iter().enumerate() {
                let x = 24;
                let y = 80 + index as i32 * 88;
                let selected = index == selected_idx;
                let active = Some(window.id) == self.active;
                let tile = Region::new(x, y, 472, 76);

                if active {
                    let mut active_line =
                        SceneNode::new(ids.next(), SceneRect::xywh(x + 16, 46, 440, 2));
                    active_line.radius = 1.0;
                    active_line.fill = Some(Fill::Solid([
                        palette.accent.r(),
                        palette.accent.g(),
                        palette.accent.b(),
                        220,
                    ]));
                    root.children.push(active_line);
                }

                let mut row = SceneNode::new(ids.next(), region_rect(tile));
                row.radius = 14.0;
                row.interactive = true;
                row.fill = Some(Fill::Solid(if selected {
                    [
                        palette.accent.r(),
                        palette.accent.g(),
                        palette.accent.b(),
                        48,
                    ]
                } else {
                    palette.card.as_rgba()
                }));

                let mut badge = SceneNode::new(ids.next(), SceneRect::xywh(16, 16, 44, 44));
                badge.radius = 12.0;
                badge.fill = Some(Fill::Solid([
                    palette.accent.r(),
                    palette.accent.g(),
                    palette.accent.b(),
                    90,
                ]));
                badge.label = Some(
                    SceneLabel::new("W", TextStyle::new(18.0, 22.0, "Inter"))
                        .color(palette.text.as_rgba())
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                );
                row.children.push(badge);

                let title_text = if window.title.is_empty() {
                    window.app_id.as_str()
                } else {
                    window.title.as_str()
                };
                let mut t_node = SceneNode::new(ids.next(), SceneRect::xywh(76, 16, 360, 20));
                t_node.label = Some(
                    SceneLabel::new(
                        title_text,
                        TextStyle::new(15.0, 20.0, "Inter").weight(WEIGHT_TITLE),
                    )
                    .color(palette.text.as_rgba())
                    .single_line(),
                );
                row.children.push(t_node);

                let subtitle = if window.minimized {
                    "Minimized".to_string()
                } else {
                    window.app_id.clone()
                };
                let mut s_node = SceneNode::new(ids.next(), SceneRect::xywh(76, 42, 360, 16));
                s_node.label = Some(
                    SceneLabel::new(subtitle, TextStyle::new(12.0, 16.0, "Inter"))
                        .color(palette.secondary.as_rgba())
                        .single_line(),
                );
                row.children.push(s_node);

                root.children.push(row);
                buttons.push((tile, LauncherAction::Window(window.id)));
            }
        }

        let fonts = self.ribbon_text.engine();
        let Some(launcher) = self.launcher.as_mut() else {
            return Ok(());
        };
        launcher.selected = selected_idx;
        launcher.buttons = buttons;
        submit_with_effects(
            &launcher.surface,
            &mut launcher.pool,
            fonts,
            &theme,
            &root,
            (width, height),
            opacity,
            launcher
                .feedback
                .effects(&theme, launcher.buttons.iter().map(|(r, _)| r.custom())),
        )
    }

    /// Paint the clipboard history popover via `aurora-scene` + Skia.
    pub(super) fn draw_clipboard(&mut self) -> Result<()> {
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let Some(popover) = self.clip_popover.as_ref() else {
            return Ok(());
        };
        if !popover.configured {
            return Ok(());
        }
        let width = popover.width.max(1) as i32;
        let height = popover.height.max(1) as i32;
        let appear = popover.appear.position().clamp(0.0, 1.0);
        if let Some(acrylic) = &popover.acrylic {
            acrylic.set_region(0.0, 0.0, width.into(), height.into());
            acrylic.set_tint(0.0, 0.0, 0.0, 0.0);
            acrylic.set_opacity(f64::from(appear));
            acrylic.set_enabled(i32::from(!self.settings.opaque_panels()));
        }
        let scale = self.settings.text_size.factor();
        let scaled = |value| (value as f32 * scale).round() as i32;
        let style = |font, line| TextStyle::new(font * scale, line * scale, "Inter");
        let large = scale > 1.0;
        let focus_color = if self.settings.high_contrast {
            theme.focus
        } else {
            palette.accent.as_rgba()
        };
        let focus = popover.focus;
        let hover = popover.hover;
        let recording = self.settings.clipboard_history;
        let copying = self.clip_status == Some(l10n::Key::ClipboardCopying);
        let available = self.clip_restore.is_some();
        let card_w =
            ((CLIP_W.min((width - 32).max(1)) as f32) * (0.98 + 0.02 * appear)).round() as i32;
        let inset = scaled(CLIP_PAD) + 1;
        let inner = (card_w - 2 * inset).max(1);
        let heading_x = 26 + scaled(9);
        let title_style = style(12.0, 17.0).weight(WEIGHT_TITLE);
        let caption_style = style(8.5, 12.0);
        let note_style = style(9.0, 13.0);
        let action_gap = scaled(2);
        let action_pad = scaled(7);
        let action_h = scaled(20);

        let fonts = self.ribbon_text.engine();
        let buttons = [
            (
                ClipAction::Clear,
                l10n::Key::ClipboardClear,
                recording && !copying && !self.clipboard.is_empty(),
            ),
            (
                ClipAction::Disable,
                l10n::Key::ClipboardDisable,
                recording && !copying,
            ),
        ]
        .map(|(action, key, enabled)| {
            let label = l10n::t(key);
            let btn_w = fonts.measure_styled(&label, caption_style).ceil() as i32 + 2 * action_pad;
            (action, label, enabled, btn_w)
        });
        let actions_width = buttons[0].3 + buttons[1].3 + action_gap;
        let stacked = large && inner - heading_x - scaled(9) - actions_width < scaled(112);
        let heading_w = if !large {
            255
        } else {
            (inner
                - heading_x
                - if stacked {
                    0
                } else {
                    actions_width + scaled(9)
                })
            .max(1)
        };
        let title = l10n::t(l10n::Key::ClipboardTitle);
        let note = l10n::t(l10n::Key::ClipboardNote);
        let title_h = fonts.measure_wrapped_styled(&title, title_style, heading_w as f32);
        let caption_h = fonts.measure_wrapped_styled(&note, caption_style, heading_w as f32);
        let heading_content = (title_h + 1 + caption_h).max(26);
        let heading_h = if large {
            heading_content + scaled(10) + if stacked { scaled(9) + action_h } else { 0 }
        } else {
            CLIP_HEAD
        };
        let actions_y = if stacked {
            heading_content + scaled(9)
        } else {
            (heading_content - action_h) / 2
        };
        let privacy = l10n::t(l10n::Key::ClipboardPrivacy);
        let privacy_w = (inner - 17).max(1);
        let privacy_h = fonts.measure_wrapped_styled(&privacy, note_style, privacy_w as f32);
        let status_w = (inner - 2 * scaled(8)).max(1);
        let status_h = self.clip_status.map_or(0, |status| {
            let text_h =
                fonts.measure_wrapped_styled(&l10n::t(status), note_style, status_w as f32);
            text_h + scaled(12) + 2
        });
        let foot_h = CLIP_FOOT - 13 + privacy_h + if status_h > 0 { status_h + 8 } else { 0 };
        let empty = l10n::t(if recording {
            l10n::Key::ClipboardEmpty
        } else {
            l10n::Key::ClipboardOff
        });
        let empty_style = style(10.0, 15.0);
        let empty_h = fonts.measure_wrapped_styled(
            &empty,
            empty_style,
            (inner - 2 * scaled(8)).max(1) as f32,
        );
        let row_h = scaled(CLIP_ROW);
        let available_rows =
            ((height - 32 - 2 * inset - heading_h - foot_h) / row_h).max(1) as usize;
        let visible = available_rows.min(CLIP_VISIBLE);
        let body_h = if !recording {
            if large { empty_h + scaled(59) } else { 74 }
        } else if self.clipboard.is_empty() {
            scaled(64)
        } else {
            self.clipboard.len().min(visible) as i32 * row_h
        };
        let card_h = 2 * inset + heading_h + body_h + foot_h;
        let last_first = self.clipboard.len().saturating_sub(visible);
        let mut first = popover.first.min(last_first);
        if let Some(ClipAction::Entry(index)) = focus {
            first = first
                .clamp(index.saturating_sub(visible - 1), index)
                .min(last_first);
        }

        // Pre-fetch icons before holding borrows of `self.ribbon_text`.
        let clipboard_icon = self.dock_icon("clipboard", 16);
        let shield_icon = self.dock_icon("shield", 16);
        let row_icons = ["clipboard", "browser", "folder", "terminal", "image"]
            .map(|name| self.status_icon(name, 15));

        let fonts = self.ribbon_text.engine();
        let mut ids = IdGen(2);
        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, width, height));
        root.semantics = Some(Semantics {
            role: "dialog".into(),
            label: "clipboard".into(),
            disabled: false,
        });

        // `.scrim` background wash.
        let scrim_rgba = if self.settings.dark {
            [2, 5, 6, 133]
        } else {
            [232, 240, 236, 153]
        };
        root.fill = Some(Fill::Solid(scrim_rgba));

        let x = (width - card_w) / 2;
        let y = (height - card_h) / 2;
        dump_region("clipboard.card", Region::new(x, y, card_w, card_h));

        // Shadow layers under card.
        for (index, alpha) in [(3_i32, 24u8), (2, 40), (1, 60)] {
            let mut sh = SceneNode::new(
                ids.next(),
                SceneRect::xywh(x - index, y + index * 3, card_w + index * 2, card_h + index),
            );
            sh.radius = CLIP_RADIUS + index as f32;
            sh.fill = Some(Fill::Solid([0, 0, 0, alpha]));
            root.children.push(sh);
        }

        let mut card = SceneNode::new(ids.next(), SceneRect::xywh(x, y, card_w, card_h));
        card.radius = CLIP_RADIUS;
        card.fill = Some(Fill::Solid(palette.launcher_bg.as_rgba()));
        card.stroke = Some(Stroke::new(palette.glass_border.as_rgba(), 1.0));
        root.children.push(card);

        let head_top = y + inset;
        dump_region(
            "clipboard.heading",
            Region::new(x + inset + heading_x, head_top, heading_w, heading_content),
        );
        let orb_x = x + inset;
        let orb_y = head_top + (heading_content - 26) / 2;
        let mut orb = SceneNode::new(ids.next(), SceneRect::xywh(orb_x, orb_y, 26, 26));
        orb.radius = 8.0;
        orb.fill = Some(orb_gradient());
        if let Some(icon) = clipboard_icon {
            let mut glyph = SceneNode::new(ids.next(), SceneRect::xywh(6, 6, 14, 14));
            glyph.image = Some(alpha_mask_icon(&icon, [255, 255, 255, 255]));
            orb.children.push(glyph);
        }
        root.children.push(orb);

        let mut title_n = SceneNode::new(
            ids.next(),
            SceneRect::xywh(x + inset + heading_x, head_top, heading_w, title_h.max(1)),
        );
        title_n.label = Some(SceneLabel::new(&title, title_style).color(palette.text.as_rgba()));
        root.children.push(title_n);

        let mut note_n = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                x + inset + heading_x,
                head_top + title_h + 1,
                heading_w,
                caption_h.max(1),
            ),
        );
        note_n.label =
            Some(SceneLabel::new(&note, caption_style).color(palette.tertiary.as_rgba()));
        root.children.push(note_n);

        let mut right = x + card_w - inset;
        let mut clear = Region::new(0, 0, 0, 0);
        let mut disable = clear;
        let mut enable = clear;
        for ((action, label, enabled, button_width), hit) in
            buttons.into_iter().zip([&mut clear, &mut disable])
        {
            let button_width = button_width.min(inner / 2);
            right -= button_width;
            let top = head_top + actions_y;
            let region = Region::new(right, top, button_width, action_h);
            if action == ClipAction::Disable {
                dump_region("clipboard.actions", region);
            }
            if enabled {
                *hit = region;
                push_control_highlight(
                    &mut root,
                    &mut ids,
                    region_rect(region),
                    5.0,
                    hover == Some(action),
                    focus == Some(action),
                    focus_color,
                    palette.card.as_rgba(),
                );
            }
            let mut lbl = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    right + action_pad,
                    top,
                    (button_width - 2 * action_pad).max(1),
                    action_h,
                ),
            );
            lbl.label = Some(
                SceneLabel::new(label, caption_style)
                    .color(if enabled {
                        palette.tertiary.as_rgba()
                    } else {
                        clip_disabled(palette.tertiary).as_rgba()
                    })
                    .single_line()
                    .vertical_center(),
            );
            root.children.push(lbl);
            right -= action_gap;
        }

        // Rows or empty/off state.
        let list_top = head_top + heading_h;
        let now = aurora_clipboard::now();
        let mut rows = Vec::new();
        if !recording || self.clipboard.is_empty() {
            let text_w = fonts.measure_styled(&empty, empty_style).ceil() as i32;
            let left = ((inner - text_w) / 2).max(scaled(8));
            let empty_y = list_top
                + if recording {
                    (body_h - empty_h) / 2
                } else {
                    scaled(10)
                };
            let mut empty_n = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    x + inset + left,
                    empty_y,
                    (inner - left - scaled(8)).max(1),
                    empty_h.max(1),
                ),
            );
            empty_n.label =
                Some(SceneLabel::new(&empty, empty_style).color(palette.secondary.as_rgba()));
            root.children.push(empty_n);
        }
        if !recording {
            let label = l10n::t(l10n::Key::ClipboardEnable);
            let btn_style = style(10.5, 15.0).weight(WEIGHT_LABEL);
            let text_w = fonts.measure_styled(&label, btn_style).ceil() as i32;
            let button_w = (text_w + 2 * scaled(10)).min(inner);
            let left = x + (card_w - button_w) / 2;
            let top = list_top + empty_h + scaled(19);
            let button_h = scaled(30);
            let region = Region::new(left, top, button_w, button_h);
            if available {
                enable = region;
                if focus == Some(ClipAction::Enable) {
                    let mut ring = SceneNode::new(
                        ids.next(),
                        SceneRect::xywh(left - 4, top - 4, button_w + 8, button_h + 8),
                    );
                    ring.radius = 11.0;
                    ring.stroke = Some(Stroke::new(focus_color, 2.0));
                    root.children.push(ring);
                }
            }
            let mut btn = SceneNode::new(ids.next(), region_rect(region));
            btn.radius = 7.0;
            btn.interactive = available;
            btn.fill = Some(Fill::Solid(if available {
                palette.accent.as_rgba()
            } else {
                palette.button_dim.as_rgba()
            }));
            btn.label = Some(
                SceneLabel::new(label, btn_style)
                    .color(if available {
                        palette.on_accent.as_rgba()
                    } else {
                        palette.tertiary.as_rgba()
                    })
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            );
            root.children.push(btn);
        }

        for (index, entry) in self
            .clipboard
            .entries()
            .iter()
            .skip(first)
            .take(if recording { visible } else { 0 })
            .enumerate()
        {
            let row = Region::new(x + inset, list_top + index as i32 * row_h, inner, row_h);
            dump_region("clipboard.row", row);
            rows.push(row);
            let action = ClipAction::Entry(index + first);
            let interactive = available && !copying;
            push_control_highlight(
                &mut root,
                &mut ids,
                region_rect(row),
                8.0,
                interactive && hover == Some(action),
                interactive && focus == Some(action),
                focus_color,
                palette.card.as_rgba(),
            );
            let kind = entry.kind();
            let icon = match kind {
                aurora_clipboard::Kind::Text => &row_icons[0],
                aurora_clipboard::Kind::Link => &row_icons[1],
                aurora_clipboard::Kind::Path => &row_icons[2],
                aurora_clipboard::Kind::Command => &row_icons[3],
                aurora_clipboard::Kind::Image => &row_icons[4],
            };
            let icon_color = if interactive {
                palette.secondary.as_rgba()
            } else {
                clip_disabled(palette.secondary).as_rgba()
            };
            if let Some(image) = icon {
                let mut ic = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(
                        row.x as i32 + scaled(8) + 5,
                        row.y as i32 + (row_h - 15) / 2,
                        15,
                        15,
                    ),
                );
                ic.image = Some(alpha_mask_icon(image, icon_color));
                root.children.push(ic);
            }
            let text_x = scaled(8) + 26 + scaled(9);
            let text_y = (row_h - scaled(28)) / 2;
            let text_w = (inner - text_x - scaled(17)).clamp(1, 330);
            let mut prev_n = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    row.x as i32 + text_x,
                    row.y as i32 + text_y,
                    text_w,
                    scaled(14).max(1),
                ),
            );
            prev_n.label = Some(
                SceneLabel::new(entry.preview(), style(10.0, 14.0).weight(WEIGHT_LABEL))
                    .color(if interactive {
                        palette.text.as_rgba()
                    } else {
                        clip_disabled(palette.text).as_rgba()
                    })
                    .single_line(),
            );
            root.children.push(prev_n);

            let meta = format!(
                "{} · {}",
                clip_kind_label(kind),
                aurora_i18n::relative_time(now.saturating_sub(entry.at))
            );
            let mut meta_n = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    row.x as i32 + text_x,
                    row.y as i32 + text_y + scaled(16),
                    text_w,
                    scaled(12).max(1),
                ),
            );
            meta_n.label = Some(
                SceneLabel::new(meta, caption_style)
                    .color(palette.tertiary.as_rgba())
                    .single_line(),
            );
            root.children.push(meta_n);

            if index + first < CLIP_VISIBLE {
                let hint = (index + first + 1).to_string();
                let hint_style = TextStyle::new(7.5 * scale, 11.0 * scale, "JetBrains Mono");
                let hint_w = fonts.measure_styled(&hint, hint_style).ceil() as i32;
                let mut hint_n = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(
                        row.x as i32 + row.width as i32 - hint_w - 12,
                        row.y as i32 + (row_h - scaled(11)) / 2,
                        (hint_w + 4).max(1),
                        scaled(11).max(1),
                    ),
                );
                hint_n.label = Some(
                    SceneLabel::new(hint, hint_style)
                        .color(palette.tertiary.as_rgba())
                        .single_line(),
                );
                root.children.push(hint_n);
            }
        }

        // Footer note & optional status banner.
        let foot_y = y + card_h - inset - privacy_h;
        if let Some(status) = self.clip_status {
            let status_y = foot_y - status_h - 8;
            let mut banner = SceneNode::new(
                ids.next(),
                SceneRect::xywh(x + inset, status_y, inner, status_h),
            );
            banner.radius = 6.0;
            banner.fill = Some(Fill::Solid(palette.button_dim.as_rgba()));
            let mut b_lbl = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    scaled(8),
                    scaled(6),
                    status_w,
                    (status_h - scaled(12)).max(1),
                ),
            );
            b_lbl.label = Some(SceneLabel::new(l10n::t(status), note_style).color(
                if status == l10n::Key::ClipboardCopying {
                    palette.secondary.as_rgba()
                } else {
                    palette.danger.as_rgba()
                },
            ));
            banner.children.push(b_lbl);
            root.children.push(banner);
        }
        if let Some(icon) = shield_icon {
            let mut sh_ic =
                SceneNode::new(ids.next(), SceneRect::xywh(x + inset, foot_y + 1, 11, 11));
            sh_ic.image = Some(alpha_mask_icon(&icon, palette.accent.as_rgba()));
            root.children.push(sh_ic);
        }
        let mut priv_n = SceneNode::new(
            ids.next(),
            SceneRect::xywh(x + inset + 17, foot_y, privacy_w, privacy_h.max(1)),
        );
        priv_n.label =
            Some(SceneLabel::new(&privacy, note_style).color(palette.tertiary.as_rgba()));
        root.children.push(priv_n);

        if let Some(action) = focus
            && std::env::var_os("AURORA_LAYOUT_DUMP").is_some()
        {
            let region = match action {
                ClipAction::Entry(index) => index
                    .checked_sub(first)
                    .and_then(|index| rows.get(index).copied()),
                ClipAction::Enable => Some(enable),
                ClipAction::Disable => Some(disable),
                ClipAction::Clear => Some(clear),
            };
            if let Some(region) = region {
                dump_region(&format!("clipboard.focus.{action:?}"), region);
            }
        }

        let Some(popover) = self.clip_popover.as_mut() else {
            return Ok(());
        };
        popover.rows = if available && !copying {
            rows
        } else {
            Vec::new()
        };
        popover.clear = clear;
        popover.enable = enable;
        popover.disable = disable;
        popover.first = first;
        popover.visible = visible;
        popover.card = Region::new(x, y, card_w, card_h);
        submit_with_effects(
            &popover.surface,
            &mut popover.pool,
            fonts,
            &theme,
            &root,
            (width, height),
            appear,
            popover.feedback.effects(
                &theme,
                popover
                    .rows
                    .iter()
                    .copied()
                    .chain([popover.clear, popover.enable, popover.disable])
                    .map(|r| r.custom()),
            ),
        )?;
        // A scene test may stop the shell mid-draw. The footer marks the end
        // of this layout dump once its buffer has been committed.
        dump_region(
            "clipboard.footer",
            Region::new(x + inset, foot_y, inner, privacy_h),
        );
        Ok(())
    }
}
