//! Skia + `aurora-scene` rendering for Shell transient overlays:
//! notification toasts, volume/brightness OSD, clipboard history popover,
//! and the Alt+Tab / window-switcher overlay, laid out via `aurora_ui::flex` (`taffy`).

use super::dock::{alpha_mask_icon, orb_gradient, submit_scene, submit_with_effects};
use super::*;

use aurora_scene::{CursorHint, Label as SceneLabel, Semantics, TextAlign};
use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};

impl Shell {
    /// Draw a single notification toast card via `taffy` Flex -> `aurora-scene` + Skia.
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
        let thumbnail = toast.thumbnail.clone();
        let close = toast.close;
        let life = toast.life_step.clamp(0, TOAST_LIFE_STEPS);
        let opacity = toast.appear.position().clamp(0.0, 1.0);
        let has_acrylic = toast.acrylic.is_some();
        toast.feedback.sample(theme.reduce_motion);
        let close_hover = toast.feedback.opacity(close);

        let icon_bitmap = self
            .dock_icon(icon_key, 16)
            .or_else(|| self.dock_icon("aurora", 16));

        let mut root_el = E::box_()
            .size(width as f32, height as f32)
            .relative()
            .semantics(Semantics {
                role: "status".into(),
                label: "toast".into(),
                disabled: false,
            });

        // Soft shadow ring around the card.
        for step in 0..TOAST_SHADOW {
            let inset = step;
            let alpha = (4 + step * 4).clamp(4, 28) as u8;
            root_el = root_el.child(
                E::box_()
                    .size((width - inset * 2) as f32, (height - inset * 2) as f32)
                    .radius(chrome::TOAST_RADIUS + (TOAST_SHADOW - step) as f32)
                    .bg([0, 0, 0, alpha])
                    .absolute()
                    .inset(Some(inset as f32), None, None, Some(inset as f32)),
            );
        }

        // Screenshot 64×44 rounded thumbnail (UF46) or Aurora gradient icon badge.
        let badge = if let Some(thumb) = thumbnail {
            E::box_()
                .size(64.0, 44.0)
                .radius(7.0)
                .border(palette.glass_border.as_rgba(), 1.0)
                .clip()
                .flex_shrink(0.0)
                .child(E::image(thumb).size(64.0, 44.0))
        } else {
            let mut b = E::row()
                .size(chrome::TOAST_ICON as f32, chrome::TOAST_ICON as f32)
                .radius(chrome::TOAST_ICON_RADIUS)
                .fill(orb_gradient())
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .flex_shrink(0.0);
            if let Some(icon) = icon_bitmap {
                b = b
                    .child(E::image(alpha_mask_icon(&icon, [255, 255, 255, 255])).size(16.0, 16.0));
            }
            b
        };

        let mut text_col = E::column().flex_1().min_w(1.0).child(
            E::label(
                SceneLabel::new(
                    &title,
                    TextStyle::new(TOAST_TITLE_FONT, TOAST_TITLE_LINE, "Inter")
                        .weight(WEIGHT_STRONG),
                )
                .color(palette.text.as_rgba())
                .single_line(),
            )
            .w_full()
            .h(TOAST_TITLE_LINE.ceil()),
        );
        if !body.is_empty() {
            text_col = text_col.child(
                E::label(
                    SceneLabel::new(
                        &body,
                        TextStyle::new(TOAST_BODY_FONT, TOAST_BODY_LINE, "Inter"),
                    )
                    .color(palette.secondary.as_rgba())
                    .max_lines(2),
                )
                .w_full()
                .h((TOAST_BODY_LINE * 2.0).ceil())
                .margin(1.0, 0.0, 0.0, 0.0),
            );
        }

        let mut close_btn = E::label(
            SceneLabel::new("×", TextStyle::new(13.0, 15.0, "Inter"))
                .color(palette.tertiary.as_rgba())
                .align(TextAlign::Center)
                .single_line()
                .vertical_center(),
        )
        .name("toast.close")
        .size(chrome::TOAST_CLOSE as f32, chrome::TOAST_CLOSE as f32)
        .radius(4.0)
        .interactive()
        .flex_shrink(0.0);
        if close_hover > 0.01 {
            close_btn = close_btn.bg(theme.card_hover());
        }

        let top_row = E::row()
            .w_full()
            .gap(9.0)
            .align_items(LayoutAlignItems::START)
            .child(badge)
            .child(text_col)
            .child(close_btn);

        let track_w = chrome::TOAST_W - 2 * chrome::TOAST_PAD;
        let life_w = (track_w as f32 * life as f32 / TOAST_LIFE_STEPS as f32).round() as i32;
        let mut life_track = E::row()
            .w_full()
            .h(chrome::TOAST_LIFE_H as f32)
            .radius(1.0)
            .bg(palette.button_dim.as_rgba())
            .flex_shrink(0.0);
        if life_w > 0 {
            life_track = life_track.child(
                E::box_()
                    .size(life_w as f32, chrome::TOAST_LIFE_H as f32)
                    .radius(1.0)
                    .bg(palette.accent.as_rgba()),
            );
        }

        let card_y = TOAST_SHADOW;
        let mut card = E::column()
            .name("toast.card")
            .size(chrome::TOAST_W as f32, card_height as f32)
            .padding(
                chrome::TOAST_PAD as f32,
                chrome::TOAST_PAD as f32,
                0.0,
                chrome::TOAST_PAD as f32,
            )
            .radius(chrome::TOAST_RADIUS)
            .bg(palette.launcher_bg.as_rgba())
            .border(palette.glass_border.as_rgba(), 1.0)
            .relative()
            .absolute()
            .inset(Some(card_y as f32), None, None, Some(TOAST_SHADOW as f32))
            .child(top_row)
            .child(E::spacer())
            .child(life_track);

        // Action buttons (B16) when supplied by the sender.
        for (btn_region, btn_label) in &action_buttons {
            card = card.child(
                E::label(
                    SceneLabel::new(
                        btn_label,
                        TextStyle::new(9.5, 13.0, "Inter").weight(WEIGHT_LABEL),
                    )
                    .color(palette.text.as_rgba())
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
                )
                .size(btn_region.width as f32, btn_region.height as f32)
                .radius(5.0)
                .bg(theme.accent_soft)
                .border(theme.accent, 1.0)
                .interactive()
                .cursor(CursorHint::Pointer)
                .absolute()
                .inset(
                    Some((btn_region.y as i32 - card_y) as f32),
                    None,
                    None,
                    Some((btn_region.x as i32 - TOAST_SHADOW) as f32),
                ),
            );
        }

        root_el = root_el.child(card);
        let fonts = self.ribbon_text.engine();
        let out = layout_to_scene(root_el, width, height, Some(fonts));

        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            dump_region(
                "toast.card",
                Region::new(TOAST_SHADOW, card_y, chrome::TOAST_W, card_height),
            );
            dump_region("toast.close", close);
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

        let Some(toast) = self.toasts.get_mut(index) else {
            return Ok(());
        };
        submit_with_effects(
            &toast.surface,
            &mut toast.pool,
            fonts,
            &theme,
            &out.root,
            (width, height),
            opacity,
            toast.feedback.effects(&theme, [close.background()]),
        )
    }

    /// Draw the volume/brightness/mute OSD capsule via `taffy` Flex -> `aurora-scene` + Skia.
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
        let smooth_value = osd.display_value.position().clamp(0.0, 100.0);
        let opacity = osd.appear.position().clamp(0.0, 1.0);

        let (icon_name, fallback_glyph, label) = match kind.as_str() {
            "brightness" => ("brightness", "☀", l10n::t(l10n::Key::Brightness)),
            "mute" => ("volume", "×", l10n::t(l10n::Key::Muted)),
            _ => ("volume", "●", l10n::t(l10n::Key::Volume)),
        };
        let icon_el = if let Some(icon) = self.status_icon(icon_name, 20) {
            let tint = if kind == "mute" {
                palette.tertiary.as_rgba()
            } else {
                palette.text.as_rgba()
            };
            E::image(alpha_mask_icon(&icon, tint))
                .size(20.0, 20.0)
                .margin(16.0, 0.0, 0.0, 0.0)
                .flex_shrink(0.0)
        } else {
            E::label(
                SceneLabel::new(fallback_glyph, TextStyle::new(18.0, 22.0, "Inter"))
                    .color(palette.text.as_rgba())
                    .single_line()
                    .vertical_center(),
            )
            .size(20.0, 24.0)
            .margin(14.0, 0.0, 0.0, 0.0)
            .flex_shrink(0.0)
        };

        let value_label = if kind == "mute" {
            "—".to_string()
        } else {
            format!("{value}%")
        };
        let track_w = (width - 76).max(1);
        let mut track = E::row()
            .w_full()
            .h(8.0)
            .radius(4.0)
            .bg(palette.search_bg.as_rgba())
            .margin(8.0, 0.0, 0.0, 0.0);
        if kind != "mute" && smooth_value > 0.0 {
            let filled = (track_w as f32 * (smooth_value / 100.0)).round() as i32;
            if filled > 0 {
                track = track.child(
                    E::box_()
                        .size(filled as f32, 8.0)
                        .radius(4.0)
                        .bg(palette.accent.as_rgba()),
                );
            }
        }

        // Level track lands at (56, 44, width - 76, 8) — verified by `scripts/test-osd.sh`.
        let right_col = E::column()
            .flex_1()
            .min_w(1.0)
            .margin(14.0, 0.0, 0.0, 16.0)
            .child(
                E::row()
                    .w_full()
                    .h(18.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .child(
                        E::label(
                            SceneLabel::new(
                                label,
                                TextStyle::new(13.0, 18.0, "Inter").weight(WEIGHT_LABEL),
                            )
                            .color(palette.text.as_rgba())
                            .single_line(),
                        )
                        .flex_1()
                        .min_w(1.0)
                        .h(18.0),
                    )
                    .child(
                        E::label(
                            SceneLabel::new(value_label, TextStyle::new(13.0, 18.0, "Inter"))
                                .color(palette.secondary.as_rgba())
                                .align(TextAlign::Right)
                                .single_line(),
                        )
                        .size(64.0, 18.0)
                        .flex_shrink(0.0),
                    ),
            )
            .child(track);

        let card = E::row()
            .size((width - 8) as f32, (height - 8) as f32)
            .padding(0.0, 16.0, 0.0, 16.0)
            .radius(18.0)
            .bg(palette.launcher_bg.as_rgba())
            .absolute()
            .inset(Some(4.0), None, None, Some(4.0))
            .child(icon_el)
            .child(right_col);

        let root_el = E::box_()
            .size(width as f32, height as f32)
            .relative()
            .semantics(Semantics {
                role: "status".into(),
                label: "osd".into(),
                disabled: false,
            })
            .child(
                E::box_()
                    .size((width - 4) as f32, (height - 4) as f32)
                    .radius(20.0)
                    .bg([0, 0, 0, 80])
                    .absolute()
                    .inset(Some(2.0), None, None, Some(2.0)),
            )
            .child(card);

        let fonts = self.ribbon_text.engine();
        let out = layout_to_scene(root_el, width, height, Some(fonts));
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
            &out.root,
            (width, height),
            opacity,
        )
    }

    /// Paint the launcher overlay: fullscreen app grid (`launcher.rs`) or
    /// Alt+Tab window switcher via `taffy` Flex -> `aurora-scene` + Skia.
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

        let windows: Vec<_> = self
            .windows
            .iter()
            .filter(|window| window.output == output && window.workspace == workspace)
            .take(3)
            .cloned()
            .collect();

        let mut card = E::column()
            .size(width as f32, height as f32)
            .padding(0.0, 24.0, 24.0, 24.0)
            .radius(20.0)
            .bg(palette.launcher_bg.as_rgba())
            .relative()
            .child(
                E::box_()
                    .size(48.0, 2.0)
                    .radius(1.0)
                    .bg(palette.accent.as_rgba()),
            )
            .child(
                E::row()
                    .w_full()
                    .h(24.0)
                    .margin(22.0, 0.0, 0.0, 0.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .child(
                        E::label(
                            SceneLabel::new(
                                "Switch windows",
                                TextStyle::new(18.0, 24.0, "Inter").weight(WEIGHT_TITLE),
                            )
                            .color(palette.text.as_rgba())
                            .single_line(),
                        )
                        .size(300.0, 24.0),
                    ),
            )
            .child(
                E::label(
                    SceneLabel::new("×", TextStyle::new(16.0, 18.0, "Inter"))
                        .color(palette.secondary.as_rgba())
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                )
                .size(close.width as f32, close.height as f32)
                .radius(8.0)
                .bg(palette.button.as_rgba())
                .absolute()
                .inset(Some(close.y as f32), None, None, Some(close.x as f32)),
            );

        if windows.is_empty() {
            card = card.child(
                E::label(
                    SceneLabel::new(
                        "No windows on this workspace",
                        TextStyle::new(14.0, 20.0, "Inter"),
                    )
                    .color(palette.secondary.as_rgba()),
                )
                .w_full()
                .h(20.0)
                .margin(92.0, 0.0, 0.0, 0.0),
            );
        } else {
            selected_idx = selected_idx.min(windows.len() - 1);
            let mut list = E::column().w_full().gap(12.0).margin(32.0, 0.0, 0.0, 0.0);
            for (index, window) in windows.iter().enumerate() {
                let selected = index == selected_idx;
                let active = Some(window.id) == self.active;
                if active {
                    card = card.child(
                        E::box_()
                            .size(440.0, 2.0)
                            .radius(1.0)
                            .bg([
                                palette.accent.r(),
                                palette.accent.g(),
                                palette.accent.b(),
                                220,
                            ])
                            .absolute()
                            .inset(Some(46.0), None, None, Some(40.0)),
                    );
                }
                let title_text = if window.title.is_empty() {
                    window.app_id.as_str()
                } else {
                    window.title.as_str()
                };
                let subtitle = if window.minimized {
                    "Minimized".to_string()
                } else {
                    window.app_id.clone()
                };
                let row = E::row()
                    .name(format!("sw.win.{index}"))
                    .size(472.0, 76.0)
                    .p(16.0)
                    .gap(16.0)
                    .radius(14.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .interactive()
                    .bg(if selected {
                        [
                            palette.accent.r(),
                            palette.accent.g(),
                            palette.accent.b(),
                            48,
                        ]
                    } else {
                        palette.card.as_rgba()
                    })
                    .child(
                        E::label(
                            SceneLabel::new("W", TextStyle::new(18.0, 22.0, "Inter"))
                                .color(palette.text.as_rgba())
                                .align(TextAlign::Center)
                                .single_line()
                                .vertical_center(),
                        )
                        .size(44.0, 44.0)
                        .radius(12.0)
                        .bg([
                            palette.accent.r(),
                            palette.accent.g(),
                            palette.accent.b(),
                            90,
                        ])
                        .flex_shrink(0.0),
                    )
                    .child(
                        E::column()
                            .flex_1()
                            .min_w(1.0)
                            .gap(6.0)
                            .child(
                                E::label(
                                    SceneLabel::new(
                                        title_text,
                                        TextStyle::new(15.0, 20.0, "Inter").weight(WEIGHT_TITLE),
                                    )
                                    .color(palette.text.as_rgba())
                                    .single_line(),
                                )
                                .w_full()
                                .h(20.0),
                            )
                            .child(
                                E::label(
                                    SceneLabel::new(subtitle, TextStyle::new(12.0, 16.0, "Inter"))
                                        .color(palette.secondary.as_rgba())
                                        .single_line(),
                                )
                                .w_full()
                                .h(16.0),
                            ),
                    );
                list = list.child(row);
            }
            card = card.child(list);
        }

        let fonts = self.ribbon_text.engine();
        let out = layout_to_scene(card, width, height, Some(fonts));
        let buttons: Vec<(Region, LauncherAction)> = windows
            .iter()
            .enumerate()
            .filter_map(|(i, w)| {
                out.rect(&format!("sw.win.{i}")).map(|r| {
                    (
                        Region::new(r.left, r.top, r.width(), r.height()),
                        LauncherAction::Window(w.id),
                    )
                })
            })
            .collect();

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
            &out.root,
            (width, height),
            opacity,
            launcher
                .feedback
                .effects(&theme, launcher.buttons.iter().map(|(r, _)| r.custom())),
        )
    }

    /// Paint the clipboard history popover via `taffy` Flex -> `aurora-scene` + Skia.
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
            let btn_w = (fonts.measure_styled(&label, caption_style).ceil() as i32
                + 2 * action_pad)
                .min(inner / 2);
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
        let scrim_rgba = if self.settings.dark {
            [2, 5, 6, 133]
        } else {
            [232, 240, 236, 153]
        };
        let x = (width - card_w) / 2;
        let y = (height - card_h) / 2;

        // `.clip-head` built with `taffy` Flex (row or stacked column when large).
        let mut orb = E::row()
            .size(26.0, 26.0)
            .radius(8.0)
            .fill(orb_gradient())
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .flex_shrink(0.0);
        if let Some(icon) = clipboard_icon {
            orb =
                orb.child(E::image(alpha_mask_icon(&icon, [255, 255, 255, 255])).size(14.0, 14.0));
        }
        let heading_col = E::column()
            .name("clipboard.heading")
            .size(heading_w as f32, heading_content as f32)
            .flex_shrink(0.0)
            .child(
                E::label(SceneLabel::new(&title, title_style).color(palette.text.as_rgba()))
                    .w_full()
                    .h(title_h.max(1) as f32),
            )
            .child(
                E::label(SceneLabel::new(&note, caption_style).color(palette.tertiary.as_rgba()))
                    .w_full()
                    .h(caption_h.max(1) as f32)
                    .margin(1.0, 0.0, 0.0, 0.0),
            );

        // Action buttons laid out left-to-right: Disable then Clear (matching original right-to-left loop).
        let make_action_btn = |(action, label, enabled, btn_w): (ClipAction, String, bool, i32)| {
            let mut btn = E::label(
                SceneLabel::new(label, caption_style)
                    .color(if enabled {
                        palette.tertiary.as_rgba()
                    } else {
                        clip_disabled(palette.tertiary).as_rgba()
                    })
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            )
            .name(if action == ClipAction::Clear {
                "clip.clear"
            } else {
                "clip.disable"
            })
            .size(btn_w as f32, action_h as f32)
            .radius(5.0)
            .flex_shrink(0.0);
            btn.interactive = enabled;
            if enabled && hover == Some(action) {
                btn = btn.bg(palette.card.as_rgba());
            }
            if enabled && focus == Some(action) {
                btn = btn.border(focus_color, 2.0);
            }
            btn
        };
        let actions_row = E::row()
            .gap(action_gap as f32)
            .justify_content(LayoutJustify::END)
            .flex_shrink(0.0)
            .child(make_action_btn(buttons[1].clone()))
            .child(make_action_btn(buttons[0].clone()));

        let head_el = if stacked {
            E::column()
                .w_full()
                .h(heading_h as f32)
                .child(
                    E::row()
                        .w_full()
                        .h(heading_content as f32)
                        .gap(scaled(9) as f32)
                        .align_items(LayoutAlignItems::CENTER)
                        .child(orb)
                        .child(heading_col),
                )
                .child(
                    E::row()
                        .w_full()
                        .justify_content(LayoutJustify::END)
                        .margin(scaled(9) as f32, 0.0, 0.0, 0.0)
                        .child(actions_row),
                )
        } else {
            E::row()
                .w_full()
                .h(heading_h as f32)
                .padding(0.0, 0.0, (heading_h - heading_content).max(0) as f32, 0.0)
                .align_items(LayoutAlignItems::CENTER)
                .child(orb)
                .child(heading_col.margin(0.0, 0.0, 0.0, scaled(9) as f32))
                .child(E::spacer())
                .child(actions_row)
        };

        // Body: rows or empty/off state via `taffy` Flex.
        let now = aurora_clipboard::now();
        let visible_entries: Vec<&aurora_clipboard::Entry> = self
            .clipboard
            .entries()
            .iter()
            .skip(first)
            .take(if recording { visible } else { 0 })
            .collect();
        let mut body_el = E::column().w_full().h(body_h as f32).flex_shrink(0.0);
        if !recording || self.clipboard.is_empty() {
            let empty_lbl = E::label(
                SceneLabel::new(&empty, empty_style)
                    .color(palette.secondary.as_rgba())
                    .align(TextAlign::Center),
            )
            .w((inner - 2 * scaled(8)).max(1) as f32)
            .h(empty_h.max(1) as f32);
            if recording {
                body_el = body_el
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(LayoutJustify::CENTER)
                    .child(empty_lbl);
            } else {
                let label = l10n::t(l10n::Key::ClipboardEnable);
                let btn_style = style(10.5, 15.0).weight(WEIGHT_LABEL);
                let text_w = fonts.measure_styled(&label, btn_style).ceil() as i32;
                let button_w = (text_w + 2 * scaled(10)).min(inner);
                let button_h = scaled(30);
                let mut btn = E::label(
                    SceneLabel::new(label, btn_style)
                        .color(if available {
                            palette.on_accent.as_rgba()
                        } else {
                            palette.tertiary.as_rgba()
                        })
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                )
                .name("clip.enable")
                .size(button_w as f32, button_h as f32)
                .radius(7.0)
                .bg(if available {
                    palette.accent.as_rgba()
                } else {
                    palette.button_dim.as_rgba()
                });
                btn.interactive = available;
                // `.clip-off { padding: 10px 8px; gap: 9px }` — ring adds 4 px padding.
                let mut ring = E::row().padding(4.0, 4.0, 4.0, 4.0).radius(11.0).margin(
                    (scaled(9) - 4).max(0) as f32,
                    0.0,
                    0.0,
                    0.0,
                );
                if available && focus == Some(ClipAction::Enable) {
                    ring = ring.border(focus_color, 2.0);
                }
                body_el = body_el
                    .align_items(LayoutAlignItems::CENTER)
                    .padding(scaled(10) as f32, 0.0, 0.0, 0.0)
                    .child(empty_lbl)
                    .child(ring.child(btn));
            }
        } else {
            for (index, entry) in visible_entries.iter().enumerate() {
                let action = ClipAction::Entry(index + first);
                let interactive = available && !copying;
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
                let mut icon_slot = E::row()
                    .size(26.0, 26.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(LayoutJustify::CENTER)
                    .flex_shrink(0.0);
                if let Some(image) = icon {
                    icon_slot = icon_slot
                        .child(E::image(alpha_mask_icon(image, icon_color)).size(15.0, 15.0));
                }
                let meta = format!(
                    "{} · {}",
                    clip_kind_label(kind),
                    aurora_i18n::relative_time(now.saturating_sub(entry.at))
                );
                let text_col = E::column()
                    .flex_1()
                    .min_w(1.0)
                    .max_w(330.0)
                    .gap(scaled(2) as f32)
                    .child(
                        E::label(
                            SceneLabel::new(
                                entry.preview(),
                                style(10.0, 14.0).weight(WEIGHT_LABEL),
                            )
                            .color(if interactive {
                                palette.text.as_rgba()
                            } else {
                                clip_disabled(palette.text).as_rgba()
                            })
                            .single_line(),
                        )
                        .w_full()
                        .h(scaled(14).max(1) as f32),
                    )
                    .child(
                        E::label(
                            SceneLabel::new(meta, caption_style)
                                .color(palette.tertiary.as_rgba())
                                .single_line(),
                        )
                        .w_full()
                        .h(scaled(12).max(1) as f32),
                    );
                let mut row_el = E::row()
                    .name(format!("clip.row.{index}"))
                    .w_full()
                    .h(row_h as f32)
                    .padding(0.0, 12.0, 0.0, scaled(8) as f32)
                    .gap(scaled(9) as f32)
                    .radius(8.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .child(icon_slot)
                    .child(text_col);
                row_el.interactive = interactive;
                if interactive && hover == Some(action) {
                    row_el = row_el.bg(palette.card.as_rgba());
                }
                if interactive && focus == Some(action) {
                    row_el = row_el.border(focus_color, 2.0);
                }
                if index + first < CLIP_VISIBLE {
                    let hint = (index + first + 1).to_string();
                    let hint_style = TextStyle::new(7.5 * scale, 11.0 * scale, "JetBrains Mono");
                    let hint_w = fonts.measure_styled(&hint, hint_style).ceil();
                    row_el = row_el.child(
                        E::label(
                            SceneLabel::new(hint, hint_style)
                                .color(palette.tertiary.as_rgba())
                                .align(TextAlign::Right)
                                .single_line(),
                        )
                        .size((hint_w + 4.0).max(1.0), scaled(11).max(1) as f32)
                        .flex_shrink(0.0),
                    );
                }
                body_el = body_el.child(row_el);
            }
        }

        // Footer note & optional status banner via `taffy` Flex.
        let mut foot_el = E::column()
            .w_full()
            .flex_1()
            .justify_content(LayoutJustify::END);
        if let Some(status) = self.clip_status {
            foot_el = foot_el.child(
                E::row()
                    .w_full()
                    .h(status_h as f32)
                    .padding(
                        scaled(6) as f32,
                        scaled(8) as f32,
                        scaled(6) as f32,
                        scaled(8) as f32,
                    )
                    .margin(0.0, 0.0, 8.0, 0.0)
                    .radius(6.0)
                    .bg(palette.button_dim.as_rgba())
                    .child(
                        E::label(SceneLabel::new(l10n::t(status), note_style).color(
                            if status == l10n::Key::ClipboardCopying {
                                palette.secondary.as_rgba()
                            } else {
                                palette.danger.as_rgba()
                            },
                        ))
                        .flex_1()
                        .min_w(1.0)
                        .h((status_h - scaled(12)).max(1) as f32),
                    ),
            );
        }
        let mut privacy_row = E::row()
            .name("clipboard.footer")
            .w_full()
            .h(privacy_h.max(1) as f32)
            .gap(6.0)
            .align_items(LayoutAlignItems::START);
        if let Some(icon) = shield_icon {
            privacy_row = privacy_row.child(
                E::image(alpha_mask_icon(&icon, palette.accent.as_rgba()))
                    .size(11.0, 11.0)
                    .margin(1.0, 0.0, 0.0, 0.0)
                    .flex_shrink(0.0),
            );
        } else {
            privacy_row = privacy_row.child(E::box_().size(11.0, 11.0).flex_shrink(0.0));
        }
        privacy_row = privacy_row.child(
            E::label(SceneLabel::new(&privacy, note_style).color(palette.tertiary.as_rgba()))
                .flex_1()
                .min_w(1.0)
                .h(privacy_h.max(1) as f32),
        );
        foot_el = foot_el.child(privacy_row);

        let card_el = E::column()
            .name("clipboard.card")
            .size(card_w as f32, card_h as f32)
            .p(inset as f32)
            .radius(CLIP_RADIUS)
            .bg(palette.launcher_bg.as_rgba())
            .border(palette.glass_border.as_rgba(), 1.0)
            .absolute()
            .inset(Some(y as f32), None, None, Some(x as f32))
            .child(head_el)
            .child(body_el)
            .child(foot_el);

        let mut root_el = E::box_()
            .size(width as f32, height as f32)
            .bg(scrim_rgba)
            .relative()
            .semantics(Semantics {
                role: "dialog".into(),
                label: "clipboard".into(),
                disabled: false,
            });
        // Shadow layers under card.
        for (index, alpha) in [(3_i32, 24u8), (2, 40), (1, 60)] {
            root_el = root_el.child(
                E::box_()
                    .size((card_w + index * 2) as f32, (card_h + index) as f32)
                    .radius(CLIP_RADIUS + index as f32)
                    .bg([0, 0, 0, alpha])
                    .absolute()
                    .inset(
                        Some((y + index * 3) as f32),
                        None,
                        None,
                        Some((x - index) as f32),
                    ),
            );
        }
        root_el = root_el.child(card_el);

        let out = layout_to_scene(root_el, width, height, Some(fonts));
        let to_reg = |name: &str| {
            out.rect(name)
                .map(|r| Region::new(r.left, r.top, r.width(), r.height()))
        };
        let card_reg =
            to_reg("clipboard.card").unwrap_or_else(|| Region::new(x, y, card_w, card_h));
        dump_region("clipboard.card", card_reg);
        if let Some(h) = to_reg("clipboard.heading") {
            dump_region("clipboard.heading", h);
        }
        if let Some(d) = to_reg("clip.disable") {
            dump_region("clipboard.actions", d);
        }
        let clear = if buttons[0].2 {
            to_reg("clip.clear").unwrap_or_else(|| Region::new(0, 0, 0, 0))
        } else {
            Region::new(0, 0, 0, 0)
        };
        let disable = if buttons[1].2 {
            to_reg("clip.disable").unwrap_or_else(|| Region::new(0, 0, 0, 0))
        } else {
            Region::new(0, 0, 0, 0)
        };
        let enable = if !recording && available {
            to_reg("clip.enable").unwrap_or_else(|| Region::new(0, 0, 0, 0))
        } else {
            Region::new(0, 0, 0, 0)
        };
        let mut rows = Vec::with_capacity(visible_entries.len());
        for index in 0..visible_entries.len() {
            if let Some(row) = to_reg(&format!("clip.row.{index}")) {
                dump_region("clipboard.row", row);
                rows.push(row);
            }
        }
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

        let footer_reg = to_reg("clipboard.footer").unwrap_or_else(|| {
            Region::new(x + inset, y + card_h - inset - privacy_h, inner, privacy_h)
        });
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
        popover.card = card_reg;
        submit_with_effects(
            &popover.surface,
            &mut popover.pool,
            fonts,
            &theme,
            &out.root,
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
        dump_region("clipboard.footer", footer_reg);
        Ok(())
    }
}
