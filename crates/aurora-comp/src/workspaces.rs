//! Dynamic workspace lifecycle (B20), overview B20 chrome/interaction, and
//! multi-output focus restoration helpers.
//!
//! Confirmed rules (`Aurora_Design/aurora-studio/docs/workspaces-v2.md`):
//! - Global `1..=9` workspaces with optional user names (max 24 chars),
//!   persisted to `$XDG_DATA_HOME/aurora/workspaces.json`.
//! - Each output independently tracks its active workspace index.
//! - Minimum 1 workspace; deleting workspace `i` migrates every window (Wayland
//!   and X11, including minimized, across all outputs) to `max(i - 1, 0)`,
//!   shifts workspaces `> i` down by one, and switches/focuses affected outputs
//!   without a confirmation modal.

use aurora_common::settings::data::{
    MAX_WORKSPACE_NAME_CHARS, MAX_WORKSPACES, MIN_WORKSPACES, WorkspaceList,
    normalize_workspace_name,
};
use aurora_text::{Movement, TextInput};
use smithay::input::keyboard::KeysymHandle;

use super::*;

/// Persistent and transient B20 workspace + overview state owned by [`App`].
pub(super) struct OverviewText {
    pub(super) title: TextBitmap,
    pub(super) footer: TextBitmap,
    pub(super) add_label: TextBitmap,
    pub(super) count_label: TextBitmap,
    pub(super) feedback: Option<TextBitmap>,
    pub(super) rename_text: Option<TextBitmap>,
    pub(super) columns: Vec<TextBitmap>,
}

/// The GPU side of [`OverviewText`], uploaded once per rasterization.
pub(super) struct OverviewTextures {
    pub(super) title: GlesTexture,
    pub(super) footer: GlesTexture,
    pub(super) add_label: GlesTexture,
    pub(super) count_label: GlesTexture,
    pub(super) feedback: Option<GlesTexture>,
    pub(super) rename_text: Option<GlesTexture>,
    pub(super) columns: Vec<GlesTexture>,
}

pub(super) struct WorkspacesState {
    pub(super) names: Vec<String>,
    /// Keyboard-focused column inside the overview (works on empty columns too).
    pub(super) overview_focused_col: usize,
    /// Active inline column rename: `(column_index, editor)`.
    pub(super) overview_renaming: Option<(usize, TextInput)>,
    /// Non-blocking status cue shown in the overview footer after add/rename/delete.
    pub(super) overview_feedback: Option<String>,
    /// Last click timestamp/column on an overview header for double-click rename.
    pub(super) last_header_click: Option<(usize, Instant)>,
}

impl WorkspacesState {
    pub(super) fn load() -> Self {
        let names = WorkspaceList::snapshot().normalized_names();
        Self {
            names,
            overview_focused_col: 0,
            overview_renaming: None,
            overview_feedback: None,
            last_header_click: None,
        }
    }
}

/// Pure workspace removal index math, shared by compositor runtime and unit tests.
///
/// Removing workspace `removed` from a list of `count` workspaces (`count > 1`):
/// - Returns `target = removed.saturating_sub(1)`.
/// - Every workspace index `w` maps via `remap_workspace_after_remove(w, removed)`.
pub(super) fn remap_workspace_after_remove(workspace: u32, removed: u32) -> u32 {
    if workspace == removed {
        removed.saturating_sub(1)
    } else if workspace > removed {
        workspace - 1
    } else {
        workspace
    }
}

/// Format a 1-based workspace display label (`01` or `01 (Name)`).
fn format_ws_ref(index: u32, name: &str) -> String {
    let num = format!("{:02}", index + 1);
    if name.is_empty() {
        num
    } else {
        format!("{num} ({name})")
    }
}

impl App {
    pub(super) fn workspace_names(&self) -> &[String] {
        &self.workspaces.names
    }

    pub(super) fn apply_workspace_shell_command(&mut self, command: ShellCommand) {
        match command {
            ShellCommand::MoveWindowToWorkspace { id, index } => {
                let ws = index.min(self.workspace_count.saturating_sub(1));
                self.move_window_by_id_to_workspace(id, ws);
            }
            ShellCommand::AddWorkspace => {
                let _ = self.add_workspace();
            }
            ShellCommand::RemoveWorkspace { index } => {
                let _ = self.remove_workspace(index);
            }
            ShellCommand::RenameWorkspace { index, name } => {
                let _ = self.rename_workspace(index, &name);
            }
            _ => {}
        }
    }

    pub(super) fn persist_workspaces(&self) {
        if let Err(err) = WorkspaceList::save_names(&self.workspaces.names) {
            warn!(%err, "could not persist workspaces.json");
        }
    }

    /// Append a new unnamed workspace (up to [`MAX_WORKSPACES`]).
    pub(super) fn add_workspace(&mut self) -> Option<u32> {
        if self.locked || self.workspaces.names.len() >= MAX_WORKSPACES {
            return None;
        }
        self.workspaces.names.push(String::new());
        let index = (self.workspaces.names.len() - 1) as u32;
        self.workspace_count = self.workspaces.names.len() as u32;
        self.workspaces.overview_focused_col = index as usize;
        let num = format!("{:02}", index + 1);
        self.workspaces.overview_feedback = Some(l10n::comp_overview_added_for(
            self.settings.language,
            num.as_str(),
        ));
        info!(index, count = self.workspace_count, "added workspace");
        self.persist_workspaces();
        self.send_shell_event(ShellEvent::WorkspaceChanged {
            index: self.active_workspace(self.workspace_input_output()),
            count: self.workspace_count,
        });
        if self.overview {
            self.rasterize_overview_text();
        }
        self.shell_dirty = true;
        self.note_scene_change();
        Some(index)
    }

    /// Rename workspace `index` (trimmed, capped at 24 chars; empty clears custom name).
    pub(super) fn rename_workspace(&mut self, index: u32, raw_name: &str) -> bool {
        let Some(slot) = self.workspaces.names.get_mut(index as usize) else {
            return false;
        };
        let normalized = normalize_workspace_name(raw_name);
        if *slot == normalized {
            return false;
        }
        *slot = normalized.clone();
        let num = format!("{:02}", index + 1);
        self.workspaces.overview_feedback = Some(if normalized.is_empty() {
            l10n::comp_overview_name_cleared_for(self.settings.language, num.as_str())
        } else {
            l10n::comp_overview_renamed_for(
                self.settings.language,
                num.as_str(),
                normalized.as_str(),
            )
        });
        info!(index, name = %normalized, "renamed workspace");
        self.persist_workspaces();
        if self.overview {
            self.rasterize_overview_text();
        }
        self.shell_dirty = true;
        self.note_scene_change();
        true
    }

    /// Delete workspace `index` (enforcing min 1 workspace).
    ///
    /// Moves all windows (Wayland & X11, including minimized, across all outputs)
    /// from `index` to `target = max(index - 1, 0)`, shifts workspaces `> index`
    /// down by 1, adjusts every output's active workspace, and restores focus on
    /// outputs that were viewing the deleted workspace.
    pub(super) fn remove_workspace(&mut self, index: u32) -> bool {
        if self.locked || self.workspaces.names.len() <= MIN_WORKSPACES {
            return false;
        }
        let idx = index as usize;
        if idx >= self.workspaces.names.len() {
            return false;
        }
        let removed_name = self.workspaces.names.remove(idx);
        self.workspace_count = self.workspaces.names.len() as u32;
        let target = index.saturating_sub(1);

        // Cancel any inline rename pointing at or past the removed column.
        self.workspaces.overview_renaming = None;
        self.overview_drag = None;

        // Track fullscreen collisions: if `target` already owns a fullscreen
        // window on an output, a fullscreen window migrated from `index` leaves
        // fullscreen so the output never hosts two conflicting fullscreen frames.
        let mut target_has_fullscreen: HashSet<usize> = self
            .windows
            .iter()
            .filter(|w| w.workspace == target && w.fullscreen())
            .map(|w| w.output)
            .collect();

        let mut moved_windows: usize = 0;
        let mut unfullscreen_indices: Vec<usize> = Vec::new();
        for (win_i, window) in self.windows.iter_mut().enumerate() {
            let old_ws = window.workspace;
            let new_ws = remap_workspace_after_remove(old_ws, index);
            if old_ws == index {
                moved_windows += 1;
                if window.fullscreen() && !target_has_fullscreen.insert(window.output) {
                    unfullscreen_indices.push(win_i);
                }
            }
            window.workspace = new_ws;
        }
        for win_i in unfullscreen_indices {
            self.set_fullscreen(win_i, false);
        }

        // Shift X11 override-redirect popups and disconnected monitor memory.
        for popup in &mut self.x11_popups {
            popup.workspace = remap_workspace_after_remove(popup.workspace, index);
        }
        for saved_ws in self.disconnected_workspaces.values_mut() {
            *saved_ws = remap_workspace_after_remove(*saved_ws, index);
        }

        // Adjust each output's active workspace independently.
        let mut outputs_to_refocus = Vec::new();
        let active_output = self.active_window().map(|w| w.output);
        for (out_i, output) in self.layout.outputs.iter_mut().enumerate() {
            let old_ws = output.workspace;
            let new_ws = remap_workspace_after_remove(old_ws, index);
            if old_ws == index {
                outputs_to_refocus.push(out_i);
            }
            output.workspace = new_ws;
            output.workspace_transition = None;
        }
        self.workspace_gesture = None;
        self.cancel_touchpad_gestures();

        self.workspaces.overview_focused_col =
            (target as usize).min(self.workspaces.names.len() - 1);

        let removed_ref = format_ws_ref(index, &removed_name);
        let target_name = self
            .workspaces
            .names
            .get(target as usize)
            .map(String::as_str)
            .unwrap_or("");
        let target_ref = format_ws_ref(target, target_name);
        self.workspaces.overview_feedback = Some(if moved_windows > 0 {
            l10n::bundle().format_for(
                self.settings.language,
                "comp-overview-deleted-moved",
                None,
                &[
                    ("removed", aurora_i18n::Arg::from(removed_ref.as_str())),
                    ("count", aurora_i18n::Arg::from(moved_windows as i64)),
                    ("target", aurora_i18n::Arg::from(target_ref.as_str())),
                ],
            )
        } else {
            l10n::comp_overview_deleted_for(self.settings.language, removed_ref.as_str())
        });

        info!(
            removed = index,
            target,
            moved_windows,
            count = self.workspace_count,
            "removed workspace"
        );

        self.persist_workspaces();
        self.persist_all_windows();
        self.update_workspace_projection();
        self.sync_x11_stack();

        // Restore focus on affected outputs without stealing focus from an
        // unrelated monitor that still holds the active window.
        for out_i in outputs_to_refocus {
            if active_output.is_none() || active_output == Some(out_i) {
                self.focus_workspace(out_i);
            }
        }

        self.send_shell_event(ShellEvent::WorkspaceChanged {
            index: self.active_workspace(self.workspace_input_output()),
            count: self.workspace_count,
        });
        if self.overview {
            self.rasterize_overview_text();
        }
        self.shell_dirty = true;
        self.note_scene_change();
        true
    }

    /// Start inline renaming of an overview column (`0..workspace_count`).
    pub(super) fn start_overview_rename(&mut self, column: usize) {
        if column >= self.workspaces.names.len() {
            return;
        }
        let mut input = TextInput::new().with_max_chars(MAX_WORKSPACE_NAME_CHARS);
        let existing = self.workspaces.names[column].clone();
        if !existing.is_empty() {
            input.insert_str(&existing);
        }
        self.workspaces.overview_focused_col = column;
        self.workspaces.overview_renaming = Some((column, input));
        self.rasterize_overview_text();
        self.note_scene_change();
    }

    pub(super) fn commit_overview_rename(&mut self) {
        let Some((col, input)) = self.workspaces.overview_renaming.take() else {
            return;
        };
        let text = input.text().to_string();
        if !self.rename_workspace(col as u32, &text) {
            self.rasterize_overview_text();
            self.note_scene_change();
        }
    }

    pub(super) fn cancel_overview_rename(&mut self) {
        if self.workspaces.overview_renaming.take().is_some() {
            self.rasterize_overview_text();
            self.note_scene_change();
        }
    }

    /// Keyboard navigation in overview across all columns (including empty ones)
    /// and window thumbnails, plus F2 rename, Delete remove, `+`/Ctrl+N add, and 1–9 jump.
    pub(super) fn handle_overview_key(
        &mut self,
        code: u32,
        mods: smithay::input::keyboard::ModifiersState,
        keysym: KeysymHandle<'_>,
    ) {
        // Inline rename consumes all typing until Enter or Escape.
        if let Some((_, input)) = self.workspaces.overview_renaming.as_mut() {
            let changed = match code {
                9 => {
                    self.cancel_overview_rename();
                    return;
                }
                36 | 104 => {
                    self.commit_overview_rename();
                    return;
                }
                22 => input.backspace(),
                119 => input.delete_forward(),
                113 => {
                    input.move_caret(Movement::Left, mods.shift);
                    true
                }
                114 => {
                    input.move_caret(Movement::Right, mods.shift);
                    true
                }
                110 => {
                    input.move_caret(Movement::Home, mods.shift);
                    true
                }
                115 => {
                    input.move_caret(Movement::End, mods.shift);
                    true
                }
                _ if mods.ctrl && code == 38 => {
                    input.select_all();
                    true
                }
                _ if !mods.ctrl && !mods.alt && !mods.logo => {
                    if let Some(ch) = keysym.modified_sym().key_char()
                        && !ch.is_control()
                    {
                        let mut buf = [0u8; 4];
                        input.insert_str(ch.encode_utf8(&mut buf))
                    } else {
                        false
                    }
                }
                _ => false,
            };
            if changed {
                self.rasterize_overview_text();
                self.note_scene_change();
            }
            return;
        }

        let count = self.workspaces.names.len();
        match code {
            // Escape closes overview and restores focus on its output.
            9 => {
                let output = self.overview_output;
                self.toggle_overview_on(output);
                self.focus_workspace(output);
            }
            // Enter activates selected window card in focused column, or switches to column.
            36 | 104 => self.activate_overview_column_or_card(),
            // F2 starts inline rename on the focused column.
            68 => self.start_overview_rename(self.workspaces.overview_focused_col),
            // Delete / BackSpace removes the focused workspace (min 1).
            119 | 22 => {
                let col = self.workspaces.overview_focused_col as u32;
                self.remove_workspace(col);
            }
            // '+' / '=' / Numpad '+' or Ctrl+N adds a new workspace.
            21 | 86 => {
                self.add_workspace();
            }
            57 if mods.ctrl => {
                self.add_workspace();
            }
            // Direct 1..=9 workspace jump.
            10..=18 => {
                let target = code - 10;
                if target < self.workspace_count {
                    let output = self.overview_output;
                    self.switch_workspace_on(output, target);
                    self.overview = false;
                    self.overview_progress.set_target(0.0);
                    if self.settings.reduce_motion {
                        self.overview_progress.snap_to(0.0);
                    }
                    self.overview_drag = None;
                    self.overview_text = None;
                    self.workspaces.overview_renaming = None;
                }
            }
            // Left / Right move across columns (covering empty columns too).
            113 => self.move_overview_column(-1, count),
            114 => self.move_overview_column(1, count),
            // Up / Down cycle cards within the focused column (or move across rows in 2-row grid).
            111 => self.move_overview_vertical(-1),
            116 => self.move_overview_vertical(1),
            _ => {}
        }
    }

    fn move_overview_column(&mut self, delta: i32, count: usize) {
        if count == 0 {
            return;
        }
        let next =
            (self.workspaces.overview_focused_col as i32 + delta).rem_euclid(count as i32) as usize;
        self.workspaces.overview_focused_col = next;
        let cards = self.overview_cards();
        if let Some(slot) = cards.iter().position(|c| c.column == next) {
            self.overview_selected = slot;
        }
        self.note_scene_change();
    }

    fn move_overview_vertical(&mut self, delta: i32) {
        let col = self.workspaces.overview_focused_col;
        let cards = self.overview_cards();
        let col_cards: Vec<usize> = cards
            .iter()
            .enumerate()
            .filter(|(_, c)| c.column == col)
            .map(|(i, _)| i)
            .collect();
        if col_cards.len() > 1 {
            let pos = col_cards
                .iter()
                .position(|&i| i == self.overview_selected)
                .unwrap_or(0) as i32;
            let next_pos = pos + delta;
            if next_pos >= 0 && (next_pos as usize) < col_cards.len() {
                self.overview_selected = col_cards[next_pos as usize];
                self.note_scene_change();
                return;
            }
        }
        // In a 2-row grid (5..=9 workspaces), Up/Down jumps between rows.
        let layout = self.overview_layout();
        if layout.rows == 2 {
            let count = self.workspaces.names.len();
            let target = col as i32 + delta * layout.cols as i32;
            if target >= 0 && (target as usize) < count {
                self.workspaces.overview_focused_col = target as usize;
                if let Some(slot) = cards.iter().position(|c| c.column == target as usize) {
                    self.overview_selected = slot;
                }
                self.note_scene_change();
            }
        } else if !cards.is_empty() {
            self.move_overview_selection(delta);
            if let Some(card) = cards.get(self.overview_selected) {
                self.workspaces.overview_focused_col = card.column;
            }
            self.note_scene_change();
        }
    }

    fn activate_overview_column_or_card(&mut self) {
        let col = self.workspaces.overview_focused_col;
        let cards = self.overview_cards();
        if let Some(card) = cards.get(self.overview_selected)
            && card.column == col
        {
            self.activate_overview_selection();
            return;
        }
        if let Some(slot) = cards.iter().position(|c| c.column == col) {
            self.overview_selected = slot;
            self.activate_overview_selection();
            return;
        }
        // Focused column is empty: switch to it and close overview.
        let output = self.overview_output;
        self.switch_workspace_on(output, col as u32);
        self.overview = false;
        self.overview_progress.set_target(0.0);
        if self.settings.reduce_motion {
            self.overview_progress.snap_to(0.0);
        }
        self.overview_drag = None;
        self.overview_text = None;
        self.workspaces.overview_renaming = None;
        self.note_scene_change();
    }

    /// Pointer button handler while overview is open (covers B20 add/rename/delete
    /// controls, double-click header rename, drag-and-drop, and column switch).
    pub(super) fn handle_overview_button(
        &mut self,
        location: Point<f64, Logical>,
        state: ButtonState,
    ) {
        let layout = self.overview_layout();
        match state {
            ButtonState::Pressed => {
                // Commit an active inline rename when clicking outside its input box.
                if let Some((renaming_col, _)) = &self.workspaces.overview_renaming {
                    let in_input = layout
                        .columns
                        .get(*renaming_col)
                        .is_some_and(|c| c.rename_input.contains(location.x, location.y));
                    if in_input {
                        return;
                    }
                    self.commit_overview_rename();
                }

                if overview::add_button_at(&layout, location.x, location.y) {
                    self.add_workspace();
                    return;
                }
                if let Some(col) = overview::delete_button_at(&layout, location.x, location.y) {
                    self.remove_workspace(col as u32);
                    return;
                }
                if let Some(col) = overview::rename_button_at(&layout, location.x, location.y) {
                    self.start_overview_rename(col);
                    return;
                }
                if let Some(col) = overview::header_at(&layout, location.x, location.y) {
                    let now = Instant::now();
                    if let Some((prev_col, prev_at)) = self.workspaces.last_header_click
                        && prev_col == col
                        && now.duration_since(prev_at) <= Duration::from_millis(400)
                    {
                        self.workspaces.last_header_click = None;
                        self.start_overview_rename(col);
                        return;
                    }
                    self.workspaces.last_header_click = Some((col, now));
                }

                if let Some(slot) = self.overview_card_at(location) {
                    self.overview_selected = slot;
                    let card = self.overview_cards().into_iter().nth(slot);
                    if let Some(card) = card {
                        self.workspaces.overview_focused_col = card.column;
                        let offset = Point::from((
                            location.x - f64::from(card.card.loc.x),
                            location.y - f64::from(card.card.loc.y),
                        ));
                        self.overview_drag = Some(OverviewDrag {
                            id: card.id,
                            column: card.column,
                            offset,
                            at: location,
                            moved: false,
                        });
                    }
                } else if let Some(column) = self.overview_column_at(location) {
                    self.workspaces.overview_focused_col = column;
                    self.switch_workspace_on(self.overview_output, column as u32);
                    self.overview = false;
                    self.overview_progress.set_target(0.0);
                    if self.settings.reduce_motion {
                        self.overview_progress.snap_to(0.0);
                    }
                    self.overview_text = None;
                } else {
                    let output = self.overview_output;
                    self.toggle_overview_on(output);
                    self.focus_workspace(output);
                }
            }
            ButtonState::Released => {
                if let Some(drag) = self.overview_drag.take() {
                    if drag.moved {
                        if let Some(target) = self.overview_column_at(location) {
                            self.workspaces.overview_focused_col = target;
                            self.move_window_by_id_to_workspace(drag.id, target as u32);
                        }
                    } else {
                        self.activate_overview_selection();
                    }
                }
            }
        }
    }

    /// Restore keyboard and clipboard/data-device focus when an exclusive layer
    /// surface (launcher, context menu, dialog) closes.
    pub(super) fn restore_focus_after_layer(&mut self, layer_output: usize) {
        let serial = self.next_serial();
        let keyboard = self.keyboard.clone();
        // Verify `self.active` is still mapped, visible on its output's active
        // workspace, and not minimized before handing focus back to it.
        let valid_active = self.active.as_ref().and_then(|surface| {
            self.windows
                .iter()
                .find(|w| {
                    w.surface() == surface
                        && w.listed()
                        && !w.minimized()
                        && w.workspace == self.active_workspace(w.output)
                })
                .map(|_| surface.clone())
        });
        if let Some(active) = valid_active {
            keyboard.set_focus(self, Some(active.clone()), serial);
            set_data_device_focus(&self.display_handle, &self.seat, active.client());
        } else {
            let output = layer_output.min(self.layout.outputs.len().saturating_sub(1));
            self.focus_workspace(output);
        }
    }

    /// Rasterize all B20 overview text bitmaps (title, add button, N/9 counter,
    /// per-column numbered/named labels, optional inline rename draft, and footer/feedback).
    pub(super) fn rasterize_overview_text_impl(&mut self) {
        let color = if self.settings.dark {
            [0xDC, 0xE1, 0xEE, 0xFF]
        } else {
            [0x1B, 0x1E, 0x26, 0xFF]
        };
        let muted = if self.settings.dark {
            [0x72, 0x87, 0x7F, 0xFF]
        } else {
            [0x5C, 0x62, 0x70, 0xFF]
        };
        let lang = self.settings.language;
        let title_str = l10n::text(lang, l10n::Key::CompOverviewTitle);
        let footer_str = l10n::text(lang, l10n::Key::CompOverviewFooter);
        let add_str = l10n::text(lang, l10n::Key::CompOverviewAdd);
        let count_str = format!("{} / {}", self.workspace_count, MAX_WORKSPACES);

        let title = self
            .text_renderer
            .rasterize(&title_str, 14.0, 18.0, "Inter", color, 200.0);
        let footer = self
            .text_renderer
            .rasterize(&footer_str, 8.5, 11.0, "Inter", muted, 460.0);
        let add_color = if self.workspace_count as usize >= MAX_WORKSPACES {
            muted
        } else {
            color
        };
        let add_label = self
            .text_renderer
            .rasterize(&add_str, 10.5, 14.0, "Inter", add_color, 110.0);
        let count_label =
            self.text_renderer
                .rasterize(&count_str, 9.5, 13.0, "JetBrains Mono", muted, 48.0);
        let feedback = self.workspaces.overview_feedback.as_ref().map(|msg| {
            self.text_renderer
                .rasterize(msg, 9.5, 13.0, "Inter", color, 420.0)
        });
        let rename_text = self
            .workspaces
            .overview_renaming
            .as_ref()
            .map(|(_, input)| {
                let preview = format!("{}|", input.text());
                self.text_renderer
                    .rasterize(&preview, 10.5, 14.0, "Inter", color, 220.0)
            });

        let counts = self.overview_counts();
        let active = self.active_workspace(self.overview_output);
        let col_count = self.workspace_count as usize;
        let columns = (0..col_count)
            .map(|index| {
                let count = counts.get(index).copied().unwrap_or(0);
                let status = if index as u32 == active {
                    l10n::text(lang, l10n::Key::CompOverviewCurrent)
                } else if count == 0 {
                    l10n::text(lang, l10n::Key::CompOverviewEmpty)
                } else {
                    l10n::comp_overview_window_count_for(lang, count as i64)
                };
                let name = self
                    .workspaces
                    .names
                    .get(index)
                    .map(String::as_str)
                    .unwrap_or("");
                let label = if name.is_empty() {
                    format!("{:02}  {status}", index + 1)
                } else {
                    format!("{:02} {name}  {status}", index + 1)
                };
                let col_color = if index as u32 == active { color } else { muted };
                self.text_renderer
                    .rasterize(&label, 9.5, 12.0, "Inter", col_color, 210.0)
            })
            .collect();

        self.overview_text = Some(OverviewText {
            title,
            footer,
            add_label,
            count_label,
            feedback,
            rename_text,
            columns,
        });
        self.overview_textures = None;
    }
}

/// Draw the B20 overview chrome additions (add button, counter, column action
/// buttons, keyboard focus ring, inline rename box, and footer feedback pill).
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_overview_b20_chrome(
    frame: &mut GlesFrame<'_, '_>,
    state: &App,
    layout: &overview::Layout,
    text: Option<&OverviewTextures>,
    scale: f64,
    progress: f32,
    accent: Color32F,
    damage: &[Rectangle<i32, Physical>],
) -> anyhow::Result<()> {
    let logical = |rect: overview::Rect| {
        Rectangle::new(
            Point::from((rect.x, rect.y)),
            Size::from((rect.width, rect.height)),
        )
    };
    let can_add = (state.workspace_count as usize) < MAX_WORKSPACES;
    let can_delete = (state.workspace_count as usize) > MIN_WORKSPACES;
    let focused_col = state.workspaces.overview_focused_col;
    let renaming_col = state.workspaces.overview_renaming.as_ref().map(|(c, _)| *c);

    // Top-right "+ New workspace" button box.
    let add_fill = if can_add {
        premul(1.0, 1.0, 1.0, 0.08 * progress)
    } else {
        premul(1.0, 1.0, 1.0, 0.03 * progress)
    };
    frame
        .draw_solid(
            logical(layout.add_button).to_physical_precise_round(scale),
            damage,
            add_fill,
        )
        .map_err(|err| anyhow::anyhow!("drawing add workspace button: {err:?}"))?;

    // Per-column B20 controls: keyboard focus outline, rename/delete affordances, inline input.
    for (index, column) in layout.columns.iter().enumerate() {
        // Keyboard focus ring (2 px accent around focused column, including empty ones).
        if index == focused_col {
            let r = column.rect;
            let ring = premul(accent.r(), accent.g(), accent.b(), 0.85 * progress);
            for border in [
                Rectangle::new(
                    Point::from((r.x - 2, r.y - 2)),
                    Size::from((r.width + 4, 2)),
                ),
                Rectangle::new(
                    Point::from((r.x - 2, r.y + r.height)),
                    Size::from((r.width + 4, 2)),
                ),
                Rectangle::new(Point::from((r.x - 2, r.y)), Size::from((2, r.height))),
                Rectangle::new(Point::from((r.x + r.width, r.y)), Size::from((2, r.height))),
            ] {
                frame
                    .draw_solid(border.to_physical_precise_round(scale), damage, ring)
                    .map_err(|err| anyhow::anyhow!("drawing overview focus ring: {err:?}"))?;
            }
        }

        if renaming_col == Some(index) {
            // Inline rename box: solid window bg + 2 px accent border.
            let ir = column.rename_input;
            let bg = if state.settings.dark {
                premul(0.05, 0.07, 0.09, 0.96 * progress)
            } else {
                premul(1.0, 1.0, 1.0, 0.98 * progress)
            };
            frame
                .draw_solid(logical(ir).to_physical_precise_round(scale), damage, bg)
                .map_err(|err| anyhow::anyhow!("drawing rename box: {err:?}"))?;
            let border = premul(accent.r(), accent.g(), accent.b(), 0.95 * progress);
            for edge in [
                Rectangle::new(Point::from((ir.x, ir.y)), Size::from((ir.width, 2))),
                Rectangle::new(
                    Point::from((ir.x, ir.y + ir.height - 2)),
                    Size::from((ir.width, 2)),
                ),
                Rectangle::new(Point::from((ir.x, ir.y)), Size::from((2, ir.height))),
                Rectangle::new(
                    Point::from((ir.x + ir.width - 2, ir.y)),
                    Size::from((2, ir.height)),
                ),
            ] {
                frame
                    .draw_solid(edge.to_physical_precise_round(scale), damage, border)
                    .map_err(|err| anyhow::anyhow!("drawing rename border: {err:?}"))?;
            }
            if let Some(tex) = text.and_then(|t| t.rename_text.as_ref()) {
                frame
                    .render_texture_at(
                        tex,
                        Point::<i32, Logical>::from((
                            ir.x + 6,
                            ir.y + (ir.height - tex.height() as i32) / 2,
                        ))
                        .to_physical_precise_round(scale),
                        scale.ceil() as i32,
                        1.0,
                        Transform::Normal,
                        damage,
                        &[],
                        progress,
                    )
                    .map_err(|err| anyhow::anyhow!("drawing rename text: {err:?}"))?;
            }
        } else {
            // Subtle rename & delete button pills in column header with crisp glyphs.
            let btn_alpha = if index == focused_col { 0.14 } else { 0.07 };
            let rb = column.rename_button;
            frame
                .draw_solid(
                    logical(rb).to_physical_precise_round(scale),
                    damage,
                    premul(1.0, 1.0, 1.0, btn_alpha * progress),
                )
                .map_err(|err| anyhow::anyhow!("drawing rename button: {err:?}"))?;
            let glyph_fg = premul(
                0.85,
                0.90,
                0.88,
                (if index == focused_col { 0.85 } else { 0.55 }) * progress,
            );
            // Minimalist pencil / rename glyph: diagonal nib + baseline bar.
            let (rx, ry) = (rb.x + 6, rb.y + 6);
            for step in 0..6 {
                frame
                    .draw_solid(
                        Rectangle::new(Point::from((rx + 7 - step, ry + step)), Size::from((2, 2)))
                            .to_physical_precise_round(scale),
                        damage,
                        glyph_fg,
                    )
                    .map_err(|err| anyhow::anyhow!("drawing rename glyph: {err:?}"))?;
            }
            frame
                .draw_solid(
                    Rectangle::new(Point::from((rx, ry + 8)), Size::from((9, 1)))
                        .to_physical_precise_round(scale),
                    damage,
                    glyph_fg,
                )
                .map_err(|err| anyhow::anyhow!("drawing rename underline: {err:?}"))?;

            let db = column.delete_button;
            let del_bg = if can_delete {
                premul(1.0, 0.42, 0.42, (btn_alpha * 1.1) * progress)
            } else {
                premul(1.0, 1.0, 1.0, 0.03 * progress)
            };
            frame
                .draw_solid(logical(db).to_physical_precise_round(scale), damage, del_bg)
                .map_err(|err| anyhow::anyhow!("drawing delete button: {err:?}"))?;
            let del_fg = if can_delete {
                premul(
                    1.0,
                    0.52,
                    0.52,
                    (if index == focused_col { 0.92 } else { 0.65 }) * progress,
                )
            } else {
                premul(0.7, 0.75, 0.73, 0.25 * progress)
            };
            let (dx, dy) = (db.x + 7, db.y + 7);
            for step in 0..7 {
                for px in [dx + step, dx + 6 - step] {
                    frame
                        .draw_solid(
                            Rectangle::new(Point::from((px, dy + step)), Size::from((2, 2)))
                                .to_physical_precise_round(scale),
                            damage,
                            del_fg,
                        )
                        .map_err(|err| anyhow::anyhow!("drawing delete glyph: {err:?}"))?;
                }
            }
        }
    }

    // Text overlays for add button, counter, and optional feedback pill.
    if let Some(text) = text {
        let draw_tex = |frame: &mut GlesFrame<'_, '_>,
                        tex: &GlesTexture,
                        x: i32,
                        y: i32|
         -> anyhow::Result<()> {
            frame
                .render_texture_at(
                    tex,
                    Point::<i32, Logical>::from((x, y)).to_physical_precise_round(scale),
                    scale.ceil() as i32,
                    1.0,
                    Transform::Normal,
                    damage,
                    &[],
                    progress,
                )
                .map_err(|err| anyhow::anyhow!("drawing overview chrome text: {err:?}"))
        };
        draw_tex(
            frame,
            &text.add_label,
            layout.add_button.x + 10,
            layout.add_button.y + (layout.add_button.height - text.add_label.height() as i32) / 2,
        )?;
        draw_tex(
            frame,
            &text.count_label,
            layout.add_button.x - 42,
            layout.add_button.y + (layout.add_button.height - text.count_label.height() as i32) / 2,
        )?;
        if let Some(fb) = text.feedback.as_ref() {
            let fx = layout.footer.x + 360;
            let fy = layout.footer.y - 2;
            let pill = Rectangle::new(
                Point::from((fx - 8, fy - 2)),
                Size::from((fb.width() as i32 + 16, fb.height() as i32 + 6)),
            );
            frame
                .draw_solid(
                    pill.to_physical_precise_round(scale),
                    damage,
                    premul(accent.r(), accent.g(), accent.b(), 0.16 * progress),
                )
                .map_err(|err| anyhow::anyhow!("drawing overview feedback pill: {err:?}"))?;
            draw_tex(frame, fb, fx, fy + 1)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_workspace_remaps_windows_and_outputs_per_b20_rules() {
        // Removing workspace 2 (index 1) moves its windows to 0 and shifts 2,3 -> 1,2.
        assert_eq!(remap_workspace_after_remove(0, 1), 0);
        assert_eq!(remap_workspace_after_remove(1, 1), 0);
        assert_eq!(remap_workspace_after_remove(2, 1), 1);
        assert_eq!(remap_workspace_after_remove(3, 1), 2);
        // Removing workspace 1 (index 0) keeps its windows on new index 0 and shifts 1.. -> 0..
        assert_eq!(remap_workspace_after_remove(0, 0), 0);
        assert_eq!(remap_workspace_after_remove(1, 0), 0);
        assert_eq!(remap_workspace_after_remove(2, 0), 1);
    }

    #[test]
    fn workspace_reference_label_includes_name_only_when_present() {
        assert_eq!(format_ws_ref(0, ""), "01");
        assert_eq!(format_ws_ref(1, "Design"), "02 (Design)");
    }
}
