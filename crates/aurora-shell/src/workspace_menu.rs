//! B20 top-ribbon workspace context menu (`.ws-menu`) and inline rename
//! popover (`.ws-rename-pop`), laid out with `taffy` (`aurora_ui::flex`) and
//! rendered natively via `aurora_scene::Node`.
//!
//! Geometry and state match `Aurora_Design/aurora-studio/workspaces-v2.css`:
//! - `.ws-menu`: min-width 164, padding 5, radius 11, item height 30, radius 7,
//!   11.5 px / 500, anchored at `(chip_x, 36)`.
//! - `.ws-rename-pop`: width 244, padding 10×12, radius 12, input height 30,
//!   radius 7, 1.5 px `--accent` border, Save/Cancel height 26, anchored at `(chip_x, 36)`.

use aurora_common::settings::data::{MAX_WORKSPACE_NAME_CHARS, MAX_WORKSPACES, MIN_WORKSPACES};
use aurora_scene::{Label as SceneLabel, TextAlign};
use aurora_text::Movement;
use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MenuItem {
    Rename,
    Add,
    Delete,
}

pub(super) enum WorkspacePopupKind {
    Menu {
        selected: Option<usize>,
        keyboard_focus: bool,
        rows: Vec<(Region, MenuItem, bool)>,
    },
    Rename {
        input: TextInput,
        input_rect: Region,
        save_rect: Region,
        cancel_rect: Region,
    },
}

pub(super) struct WorkspacePopup {
    pub(super) surface: LayerSurface,
    pub(super) pool: SlotPool,
    pub(super) anim: Option<OrgAuroraSurfaceAnimV1>,
    pub(super) anchor_norm: (f64, f64),
    pub(super) closing: bool,
    pub(super) output: wl_output::WlOutput,
    pub(super) size: (u32, u32),
    pub(super) configured: bool,
    pub(super) workspace: u32,
    pub(super) anchor_x: i32,
    pub(super) card: Region,
    pub(super) kind: WorkspacePopupKind,
}

impl Shell {
    pub(super) fn workspace_popup_matches(&self, surface: &wl_surface::WlSurface) -> bool {
        self.workspace_popup
            .as_ref()
            .is_some_and(|p| p.surface.wl_surface() == surface)
    }

    pub(super) fn close_workspace_popup(&mut self) {
        let reduce = self.settings.reduce_motion;
        if let Some(popup) = self.workspace_popup.as_mut()
            && !reduce
            && !popup.closing
            && let Some(a) = popup.anim.as_ref()
        {
            popup.closing = true;
            popup
                .surface
                .set_keyboard_interactivity(KeyboardInteractivity::None);
            a.animate_transform(
                0.0,
                -4.0,
                0.94,
                0.94,
                popup.anchor_norm.0,
                popup.anchor_norm.1,
                AnimCurve::SpringSnappy,
                0,
            );
            a.animate_opacity(0.0, AnimCurve::EaseStandard, 120);
            popup.surface.commit();
            return;
        }
        if let Some(popup) = self.workspace_popup.take() {
            Self::destroy_surface_anim(popup.anim);
        }
    }

    pub(super) fn drop_workspace_popup_immediate(&mut self) {
        if let Some(popup) = self.workspace_popup.take() {
            Self::destroy_surface_anim(popup.anim);
        }
    }

    pub(super) fn open_workspace_menu(
        &mut self,
        workspace: u32,
        anchor_x: i32,
        output: &wl_output::WlOutput,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        self.close_app_menu();
        self.close_tray_menu();
        self.close_ime_menu();
        self.close_session_menu();
        self.close_calendar();
        self.close_dock_windows();
        self.close_workspace_popup();
        self.open_workspace_popup_surface(
            workspace,
            anchor_x,
            output,
            WorkspacePopupKind::Menu {
                selected: None,
                keyboard_focus: false,
                rows: Vec::new(),
            },
            qh,
        )
    }

    pub(super) fn open_workspace_rename(
        &mut self,
        workspace: u32,
        anchor_x: i32,
        output: &wl_output::WlOutput,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        self.close_workspace_popup();
        let mut input = TextInput::new().with_max_chars(MAX_WORKSPACE_NAME_CHARS);
        if let Some(existing) = self.workspace_names.get(workspace as usize)
            && !existing.is_empty()
        {
            input.insert_str(existing);
        }
        self.open_workspace_popup_surface(
            workspace,
            anchor_x,
            output,
            WorkspacePopupKind::Rename {
                input,
                input_rect: Region::new(0, 0, 0, 0),
                save_rect: Region::new(0, 0, 0, 0),
                cancel_rect: Region::new(0, 0, 0, 0),
            },
            qh,
        )
    }

    fn open_workspace_popup_surface(
        &mut self,
        workspace: u32,
        anchor_x: i32,
        output: &wl_output::WlOutput,
        kind: WorkspacePopupKind,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        // Opening a fresh popup replaces any closing animation immediately.
        self.drop_workspace_popup_immediate();
        let size = self
            .docks
            .iter()
            .find(|dock| &dock.output == output)
            .map_or(self.screen_size, |dock| dock.size);
        let wl = self.compositor_state.create_surface(qh);
        let surface = self.layer_shell.create_layer_surface(
            qh,
            wl,
            Layer::Overlay,
            Some("aurora-workspace-popup"),
            Some(output),
        );
        surface.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        surface.set_size(0, 0);
        surface.set_exclusive_zone(-1);
        surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        let anchor_norm = (
            (f64::from(anchor_x) / f64::from(size.0.max(1))).clamp(0.0, 1.0),
            (36.0 / f64::from(size.1.max(1))).clamp(0.0, 1.0),
        );
        let anim = (!self.settings.reduce_motion)
            .then(|| self.create_surface_anim(surface.wl_surface(), AnimTarget::WorkspacePopup, qh))
            .flatten();
        if let Some(a) = anim.as_ref() {
            a.set_from_transform(0.0, -4.0, 0.94, 0.94, anchor_norm.0, anchor_norm.1);
            a.set_from_opacity(0.0);
            a.animate_transform(
                0.0,
                0.0,
                1.0,
                1.0,
                anchor_norm.0,
                anchor_norm.1,
                AnimCurve::SpringSnappy,
                0,
            );
            a.animate_opacity(1.0, AnimCurve::EaseStandard, 120);
        }
        surface.commit();
        let pool = SlotPool::new((size.0 * size.1 * 4).max(4) as usize, &self.shm)
            .context("creating workspace popup pool")?;
        self.workspace_popup = Some(WorkspacePopup {
            surface,
            pool,
            anim,
            anchor_norm,
            closing: false,
            output: output.clone(),
            size,
            configured: false,
            workspace,
            anchor_x,
            card: Region::new(0, 0, 0, 0),
            kind,
        });
        Ok(())
    }

    pub(super) fn configure_workspace_popup(
        &mut self,
        surface: &wl_surface::WlSurface,
        new_size: (u32, u32),
    ) -> bool {
        let Some(popup) = self.workspace_popup.as_mut() else {
            return false;
        };
        if popup.surface.wl_surface() != surface {
            return false;
        }
        if new_size.0 > 0 && new_size.1 > 0 {
            popup.size = new_size;
        }
        popup.configured = true;
        if let Err(err) = self.draw_workspace_popup() {
            eprintln!("workspace popup draw failed: {err:#}");
        }
        true
    }

    pub(super) fn draw_workspace_popup(&mut self) -> Result<()> {
        let Some(popup) = self.workspace_popup.as_ref() else {
            return Ok(());
        };
        if !popup.configured || popup.size.0 == 0 || popup.size.1 == 0 {
            return Ok(());
        }
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let width = popup.size.0 as i32;
        let height = popup.size.1 as i32;
        let ws = popup.workspace;
        let ws_num = format!("{:02}", ws + 1);
        let ws_name = self
            .workspace_names
            .get(ws as usize)
            .cloned()
            .unwrap_or_default();
        let ws_count = self.workspace_count as usize;
        let ws_window_count = self.windows.iter().filter(|w| w.workspace == ws).count();
        let can_add = ws_count < MAX_WORKSPACES;
        let can_delete = ws_count > MIN_WORKSPACES;
        let target_num = format!("{:02}", ws.saturating_sub(1) + 1);
        let anchor_x = popup.anchor_x;

        let danger = if self.settings.dark {
            [0xFF, 0x6B, 0x6B, 0xFF]
        } else {
            [0xC9, 0x36, 0x36, 0xFF]
        };

        let root_el = match &popup.kind {
            WorkspacePopupKind::Menu {
                selected,
                keyboard_focus,
                ..
            } => {
                let card_w = 186;
                let card_h = 136;
                let x = anchor_x.clamp(8, (width - card_w - 8).max(8));
                let y = 36;
                let header_title = if ws_name.is_empty() {
                    l10n::one(l10n::Key::DockWorkspace, (ws + 1).to_string())
                } else {
                    ws_name.clone()
                };
                let add_hint = format!("{ws_count}/{MAX_WORKSPACES}");
                let del_hint = if ws_window_count > 0 && can_delete {
                    l10n::workspace_menu_move_hint(target_num.as_str())
                } else {
                    "Del".to_string()
                };
                let items = [
                    (
                        "ws.menu.rename",
                        l10n::t(l10n::Key::WorkspaceMenuRename),
                        "F2".to_string(),
                        true,
                        false,
                    ),
                    (
                        "ws.menu.add",
                        l10n::t(l10n::Key::WorkspaceMenuAdd),
                        add_hint,
                        can_add,
                        false,
                    ),
                    (
                        "ws.menu.delete",
                        l10n::t(l10n::Key::WorkspaceMenuDelete),
                        del_hint,
                        can_delete,
                        true,
                    ),
                ];

                let mut card = E::column()
                    .name("ws.card")
                    .size(card_w as f32, card_h as f32)
                    .p(5.0)
                    .gap(2.0)
                    .radius(11.0)
                    .bg(palette.launcher_bg.as_rgba())
                    .border(palette.glass_border.as_rgba(), 1.0)
                    .absolute()
                    .inset(Some(y as f32), None, None, Some(x as f32))
                    .child(
                        E::row()
                            .w_full()
                            .h(24.0)
                            .px(9.0)
                            .gap(6.0)
                            .align_items(LayoutAlignItems::CENTER)
                            .child(
                                E::label(
                                    SceneLabel::new(
                                        ws_num,
                                        TextStyle::new(9.5, 13.0, "JetBrains Mono")
                                            .weight(WEIGHT_LABEL),
                                    )
                                    .color(palette.accent.as_rgba())
                                    .single_line(),
                                )
                                .size(18.0, 14.0),
                            )
                            .child(
                                E::label(
                                    SceneLabel::new(
                                        header_title,
                                        TextStyle::new(10.0, 14.0, "Inter").weight(WEIGHT_LABEL),
                                    )
                                    .color(palette.tertiary.as_rgba())
                                    .single_line(),
                                )
                                .flex_1()
                                .h(14.0),
                            ),
                    );

                for (idx, (name, label, hint, enabled, is_danger)) in items.into_iter().enumerate()
                {
                    if idx == 2 {
                        card = card.child(
                            E::column()
                                .w_full()
                                .h(7.0)
                                .px(4.0)
                                .justify_content(LayoutJustify::CENTER)
                                .child(E::box_().w_full().h(1.0).bg(palette.hairline.as_rgba())),
                        );
                    }
                    let is_sel = enabled && *selected == Some(idx);
                    let fg = if !enabled {
                        dock::scale_alpha(palette.text.as_rgba(), 0.45)
                    } else if is_danger {
                        danger
                    } else {
                        palette.text.as_rgba()
                    };
                    let mut row = E::row()
                        .name(name)
                        .w_full()
                        .h(30.0)
                        .px(9.0)
                        .gap(8.0)
                        .radius(7.0)
                        .align_items(LayoutAlignItems::CENTER);
                    row.interactive = enabled;
                    if is_sel {
                        row = row.bg(if is_danger {
                            [0xFF, 0x6B, 0x6B, 36]
                        } else {
                            theme.card_hover()
                        });
                        if *keyboard_focus {
                            row = row.border(theme.focus, 1.5);
                        }
                    }
                    row = row
                        .child(
                            E::label(
                                SceneLabel::new(
                                    label,
                                    TextStyle::new(11.5, 16.0, "Inter").weight(WEIGHT_LABEL),
                                )
                                .color(fg)
                                .single_line()
                                .vertical_center(),
                            )
                            .flex_1()
                            .h(18.0),
                        )
                        .child(
                            E::label(
                                SceneLabel::new(hint, TextStyle::new(9.5, 13.0, "JetBrains Mono"))
                                    .color(palette.tertiary.as_rgba())
                                    .align(TextAlign::Right)
                                    .single_line()
                                    .vertical_center(),
                            )
                            .size(56.0, 14.0),
                        );
                    card = card.child(row);
                }

                E::box_().size(width as f32, height as f32).child(card)
            }
            WorkspacePopupKind::Rename { input, .. } => {
                let card_w = 244;
                let card_h = 114;
                let x = anchor_x.clamp(8, (width - card_w - 8).max(8));
                let y = 36;
                let title = l10n::workspace_rename_title(ws_num.as_str());
                let clear_hint = l10n::t(l10n::Key::WorkspaceRenameClearHint);
                let placeholder = l10n::workspace_rename_placeholder((ws + 1).to_string());
                let shown_text = if input.text().is_empty() {
                    placeholder
                } else {
                    format!("{}|", input.text())
                };
                let shown_color = if input.text().is_empty() {
                    palette.tertiary.as_rgba()
                } else {
                    palette.text.as_rgba()
                };
                let card = E::column()
                    .name("ws.card")
                    .size(card_w as f32, card_h as f32)
                    .padding(10.0, 12.0, 10.0, 12.0)
                    .gap(8.0)
                    .radius(12.0)
                    .bg(palette.launcher_bg.as_rgba())
                    .border(palette.glass_border.as_rgba(), 1.0)
                    .absolute()
                    .inset(Some(y as f32), None, None, Some(x as f32))
                    .child(
                        E::row()
                            .w_full()
                            .h(18.0)
                            .align_items(LayoutAlignItems::CENTER)
                            .child(
                                E::label(
                                    SceneLabel::new(
                                        title,
                                        TextStyle::new(11.0, 15.0, "Inter").weight(WEIGHT_LABEL),
                                    )
                                    .color(palette.text.as_rgba())
                                    .single_line(),
                                )
                                .flex_1()
                                .h(16.0),
                            )
                            .child(
                                E::label(
                                    SceneLabel::new(
                                        clear_hint,
                                        TextStyle::new(9.5, 13.0, "JetBrains Mono"),
                                    )
                                    .color(palette.tertiary.as_rgba())
                                    .align(TextAlign::Right)
                                    .single_line(),
                                )
                                .size(90.0, 14.0),
                            ),
                    )
                    .child(
                        E::row()
                            .name("ws.rename.input")
                            .w_full()
                            .h(30.0)
                            .px(9.0)
                            .radius(7.0)
                            .bg(theme.surface)
                            .border(palette.accent.as_rgba(), 1.5)
                            .align_items(LayoutAlignItems::CENTER)
                            .child(
                                E::label(
                                    SceneLabel::new(
                                        shown_text,
                                        TextStyle::new(12.0, 16.0, "Inter"),
                                    )
                                    .color(shown_color)
                                    .single_line()
                                    .vertical_center(),
                                )
                                .flex_1()
                                .h(18.0),
                            ),
                    )
                    .child(
                        E::row()
                            .w_full()
                            .h(26.0)
                            .gap(6.0)
                            .justify_content(LayoutJustify::END)
                            .align_items(LayoutAlignItems::CENTER)
                            .child(
                                E::row()
                                    .name("ws.rename.cancel")
                                    .size(56.0, 26.0)
                                    .radius(6.0)
                                    .bg(palette.card.as_rgba())
                                    .align_items(LayoutAlignItems::CENTER)
                                    .justify_content(LayoutJustify::CENTER)
                                    .interactive()
                                    .child(
                                        E::label(
                                            SceneLabel::new(
                                                l10n::t(l10n::Key::WorkspaceRenameCancel),
                                                TextStyle::new(11.0, 15.0, "Inter"),
                                            )
                                            .color(palette.secondary.as_rgba())
                                            .align(TextAlign::Center)
                                            .single_line()
                                            .vertical_center(),
                                        )
                                        .w_full()
                                        .h(16.0),
                                    ),
                            )
                            .child(
                                E::row()
                                    .name("ws.rename.save")
                                    .size(56.0, 26.0)
                                    .radius(6.0)
                                    .bg(palette.accent.as_rgba())
                                    .align_items(LayoutAlignItems::CENTER)
                                    .justify_content(LayoutJustify::CENTER)
                                    .interactive()
                                    .child(
                                        E::label(
                                            SceneLabel::new(
                                                l10n::t(l10n::Key::WorkspaceRenameSave),
                                                TextStyle::new(11.0, 15.0, "Inter")
                                                    .weight(WEIGHT_LABEL),
                                            )
                                            .color(theme.on_accent)
                                            .align(TextAlign::Center)
                                            .single_line()
                                            .vertical_center(),
                                        )
                                        .w_full()
                                        .h(16.0),
                                    ),
                            ),
                    );

                E::box_().size(width as f32, height as f32).child(card)
            }
        };

        let fonts = self.ribbon_text.engine();
        let laid = layout_to_scene(root_el, width, height, Some(fonts));
        let rect_of = |name: &str| {
            laid.rect(name)
                .map(|r| Region::new(r.left, r.top, r.width(), r.height()))
                .unwrap_or_else(|| Region::new(0, 0, 0, 0))
        };

        let popup = self
            .workspace_popup
            .as_mut()
            .expect("workspace popup exists");
        popup.card = rect_of("ws.card");
        match &mut popup.kind {
            WorkspacePopupKind::Menu { rows, .. } => {
                *rows = vec![
                    (rect_of("ws.menu.rename"), MenuItem::Rename, true),
                    (rect_of("ws.menu.add"), MenuItem::Add, can_add),
                    (rect_of("ws.menu.delete"), MenuItem::Delete, can_delete),
                ];
            }
            WorkspacePopupKind::Rename {
                input_rect,
                save_rect,
                cancel_rect,
                ..
            } => {
                *input_rect = rect_of("ws.rename.input");
                *save_rect = rect_of("ws.rename.save");
                *cancel_rect = rect_of("ws.rename.cancel");
            }
        }
        dock::submit_scene(
            &popup.surface,
            &mut popup.pool,
            fonts,
            &theme,
            &laid.root,
            (width, height),
            1.0,
        )
    }

    pub(super) fn workspace_popup_pointer(&mut self, event: &PointerEvent, qh: &QueueHandle<Self>) {
        let (x, y) = event.position;
        let Some(popup) = self.workspace_popup.as_mut() else {
            return;
        };
        match &mut popup.kind {
            WorkspacePopupKind::Menu {
                selected,
                keyboard_focus,
                rows,
            } => match &event.kind {
                PointerEventKind::Motion { .. } => {
                    let hovered = rows
                        .iter()
                        .position(|(r, _, enabled)| *enabled && r.contains(x, y));
                    if hovered != *selected {
                        *selected = hovered;
                        *keyboard_focus = false;
                        let _ = self.draw_workspace_popup();
                    }
                }
                PointerEventKind::Press { button: 0x110, .. } => {
                    let hit = rows
                        .iter()
                        .find(|(r, _, enabled)| *enabled && r.contains(x, y))
                        .map(|(_, item, _)| *item);
                    let inside = popup.card.contains(x, y);
                    let ws = popup.workspace;
                    let anchor_x = popup.anchor_x;
                    let output = popup.output.clone();
                    if let Some(item) = hit {
                        self.activate_workspace_menu_item(item, ws, anchor_x, &output, qh);
                    } else if !inside {
                        self.close_workspace_popup();
                    }
                }
                _ => {}
            },
            WorkspacePopupKind::Rename {
                input,
                save_rect,
                cancel_rect,
                ..
            } => {
                if let PointerEventKind::Press { button: 0x110, .. } = &event.kind {
                    if save_rect.contains(x, y) {
                        let ws = popup.workspace;
                        let name = input.text().to_string();
                        self.close_workspace_popup();
                        self.queue_command(ShellCommand::RenameWorkspace { index: ws, name });
                    } else if cancel_rect.contains(x, y) || !popup.card.contains(x, y) {
                        self.close_workspace_popup();
                    }
                }
            }
        }
    }

    pub(super) fn workspace_popup_key(&mut self, event: &KeyEvent, qh: &QueueHandle<Self>) -> bool {
        let Some(popup) = self.workspace_popup.as_mut() else {
            return false;
        };
        let ws = popup.workspace;
        let anchor_x = popup.anchor_x;
        let output = popup.output.clone();
        match &mut popup.kind {
            WorkspacePopupKind::Menu {
                selected,
                keyboard_focus,
                rows,
            } => {
                let enabled: Vec<usize> = rows
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, _, ok))| *ok)
                    .map(|(i, _)| i)
                    .collect();
                match event.keysym {
                    Keysym::Escape => self.close_workspace_popup(),
                    Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                        let idx = selected.or_else(|| enabled.first().copied());
                        if let Some(item) = idx.and_then(|i| rows.get(i)).map(|(_, it, _)| *it) {
                            self.activate_workspace_menu_item(item, ws, anchor_x, &output, qh);
                        }
                    }
                    Keysym::Up | Keysym::Down | Keysym::Tab | Keysym::ISO_Left_Tab
                        if !enabled.is_empty() =>
                    {
                        let backward = matches!(event.keysym, Keysym::Up | Keysym::ISO_Left_Tab)
                            || (event.keysym == Keysym::Tab && self.modifiers.shift);
                        let pos = selected
                            .and_then(|s| enabled.iter().position(|&i| i == s))
                            .unwrap_or(0);
                        let next = if backward {
                            (pos + enabled.len() - 1) % enabled.len()
                        } else {
                            (pos + 1) % enabled.len()
                        };
                        *selected = Some(enabled[next]);
                        *keyboard_focus = true;
                        let _ = self.draw_workspace_popup();
                    }
                    _ => {}
                }
            }
            WorkspacePopupKind::Rename { input, .. } => {
                let changed = match event.keysym {
                    Keysym::Escape => {
                        self.close_workspace_popup();
                        return true;
                    }
                    Keysym::Return | Keysym::KP_Enter => {
                        let name = input.text().to_string();
                        self.close_workspace_popup();
                        self.queue_command(ShellCommand::RenameWorkspace { index: ws, name });
                        return true;
                    }
                    Keysym::BackSpace => input.backspace(),
                    Keysym::Delete => input.delete_forward(),
                    Keysym::Left => {
                        input.move_caret(Movement::Left, self.modifiers.shift);
                        true
                    }
                    Keysym::Right => {
                        input.move_caret(Movement::Right, self.modifiers.shift);
                        true
                    }
                    Keysym::Home => {
                        input.move_caret(Movement::Home, self.modifiers.shift);
                        true
                    }
                    Keysym::End => {
                        input.move_caret(Movement::End, self.modifiers.shift);
                        true
                    }
                    Keysym::a | Keysym::A if self.modifiers.ctrl => {
                        input.select_all();
                        true
                    }
                    _ if !self.modifiers.ctrl && !self.modifiers.alt && !self.modifiers.logo => {
                        event.utf8.as_deref().is_some_and(|text| {
                            !text.is_empty()
                                && text.chars().all(|ch| !ch.is_control())
                                && input.insert_str(text)
                        })
                    }
                    _ => false,
                };
                if changed {
                    let _ = self.draw_workspace_popup();
                }
            }
        }
        true
    }

    fn activate_workspace_menu_item(
        &mut self,
        item: MenuItem,
        ws: u32,
        anchor_x: i32,
        output: &wl_output::WlOutput,
        qh: &QueueHandle<Self>,
    ) {
        match item {
            MenuItem::Rename => {
                if let Err(err) = self.open_workspace_rename(ws, anchor_x, output, qh) {
                    eprintln!("workspace rename popup failed: {err:#}");
                }
            }
            MenuItem::Add => {
                self.close_workspace_popup();
                self.queue_command(ShellCommand::AddWorkspace);
            }
            MenuItem::Delete => {
                self.close_workspace_popup();
                self.queue_command(ShellCommand::RemoveWorkspace { index: ws });
            }
        }
    }
}
