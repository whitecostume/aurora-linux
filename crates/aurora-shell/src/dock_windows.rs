use super::*;

// prototype.html .dock-window-list and .dock-window-menu inherit .app-menu.
const EDGE: i32 = 4;
const MAX_ROWS: usize = 6;
const LEAVE_DELAY: Duration = Duration::from_millis(180);
const PANEL_RADIUS: f32 = 10.0;
const ROW_RADIUS: f32 = 6.0;
const LABEL_INSET: i32 = 8;
const LABEL_GAP: f32 = 4.0;

#[derive(PartialEq, Eq)]
struct WindowRow {
    id: u64,
    title: String,
    ordinal: Option<usize>,
}

impl WindowRow {
    fn from_windows(windows: Vec<&WindowInfo>, app_name: &str) -> Vec<Self> {
        let title = |window: &WindowInfo| {
            if window.title.trim().is_empty() {
                app_name.to_owned()
            } else {
                window.title.trim().to_owned()
            }
        };
        // The ordinal follows the stable window ID, so focusing another window
        // with the same title does not exchange their labels.
        let mut ids_by_title: std::collections::HashMap<String, Vec<u64>> =
            std::collections::HashMap::new();
        for window in &windows {
            ids_by_title
                .entry(title(window))
                .or_default()
                .push(window.id);
        }
        for ids in ids_by_title.values_mut() {
            ids.sort_unstable();
        }
        windows
            .into_iter()
            .map(|window| {
                let title = title(window);
                let ids = &ids_by_title[&title];
                Self {
                    id: window.id,
                    ordinal: (ids.len() > 1)
                        .then(|| ids.binary_search(&window.id).expect("row ID is present") + 1),
                    title,
                }
            })
            .collect()
    }
}

struct WindowPanel {
    surface: LayerSurface,
    acrylic: Option<OrgAuroraAcrylicV1>,
    pool: SlotPool,
    region: Region,
    configured: bool,
}

impl Drop for WindowPanel {
    fn drop(&mut self) {
        Shell::destroy_overlay_acrylic(self.acrylic.take());
    }
}

pub(super) struct DockWindows {
    app_id: String,
    output: wl_output::WlOutput,
    action: DockAction,
    cell: Region,
    size: (u32, u32),
    rows: Vec<WindowRow>,
    rows_dirty: bool,
    list: WindowPanel,
    close: Option<(u64, WindowPanel)>,
    offset: usize,
    selected: Option<usize>,
    keyboard: bool,
    keyboard_selection: bool,
    close_hover: bool,
    leave_at: Option<Instant>,
}

impl DockWindows {
    fn visible_rows(&self) -> usize {
        self.rows.len().min(MAX_ROWS)
    }

    pub(super) fn leave_delay(&self, now: Instant) -> Option<Duration> {
        self.leave_at
            .map(|deadline| deadline.saturating_duration_since(now))
    }

    pub(super) fn on_output(&self, output: &wl_output::WlOutput) -> bool {
        &self.output == output
    }

    pub(super) fn matches(&self, surface: &wl_surface::WlSurface) -> bool {
        self.list.surface.wl_surface() == surface
            || self
                .close
                .as_ref()
                .is_some_and(|(_, panel)| panel.surface.wl_surface() == surface)
    }
}

fn menu_region(size: (u32, u32), x: i32, y: i32, rows: usize) -> Region {
    let width = chrome::APP_MENU_WIDTH.min((size.0 as i32 - 2 * EDGE).max(1));
    let height = 2 * chrome::APP_MENU_INSET + rows as i32 * chrome::APP_MENU_ROW_HEIGHT;
    Region::new(
        x.clamp(EDGE, (size.0 as i32 - width - EDGE).max(EDGE)),
        y.clamp(EDGE, (size.1 as i32 - height - EDGE).max(EDGE)),
        width,
        height,
    )
}

pub(super) fn cell_right(cell: Region) -> i32 {
    // The Dock accepts clicks across its width. The visual .dock-app is 44 px
    // (40 px for the bottom group), centered within the 62 px Dock.
    (cell.x + (cell.width + cell.height) / 2.0).round() as i32
}

fn list_region(size: (u32, u32), cell: Region, count: usize) -> Region {
    menu_region(
        size,
        METRICS.dock_left + cell_right(cell) + EDGE,
        METRICS.dock_top + cell.y as i32,
        count.min(MAX_ROWS),
    )
}

fn close_region(size: (u32, u32), list: Region, row: usize) -> Region {
    let right = (list.x + list.width) as i32 + EDGE;
    let left = list.x as i32 - EDGE - list.width as i32;
    let x = if right + list.width as i32 + EDGE <= size.0 as i32 {
        right
    } else {
        left
    };
    let y = list.y as i32 + chrome::APP_MENU_INSET + row as i32 * chrome::APP_MENU_ROW_HEIGHT;
    menu_region(size, x, y, 1)
}

fn recent_window_key(window: &WindowInfo) -> (usize, bool) {
    (window.mru_rank.unwrap_or(usize::MAX), !window.active)
}

impl Shell {
    pub(super) fn recent_app_windows(&self, app_id: &str) -> Vec<&WindowInfo> {
        let mut windows: Vec<_> = self.app_windows(app_id).collect();
        windows.sort_by_key(|window| recent_window_key(window));
        windows
    }

    fn dock_window_rows(&self, app_id: &str) -> Vec<WindowRow> {
        WindowRow::from_windows(self.recent_app_windows(app_id), &self.dock_app_name(app_id))
    }

    pub(super) fn dock_app_id(&self, action: DockAction) -> Option<&str> {
        match action {
            DockAction::App(index) => self.dock_apps.get(index).map(String::as_str),
            DockAction::Settings => Some(chrome::DOCK_SETTINGS_ID),
            _ => None,
        }
    }

    fn new_window_panel(
        &self,
        output: &wl_output::WlOutput,
        region: Region,
        name: &str,
        keyboard: bool,
        qh: &QueueHandle<Self>,
    ) -> Result<WindowPanel> {
        let pool = SlotPool::new((region.width * region.height * 4.0) as usize, &self.shm)?;
        let surface = self.layer_shell.create_layer_surface(
            qh,
            self.compositor_state.create_surface(qh),
            Layer::Overlay,
            Some(name),
            Some(output),
        );
        surface.set_anchor(Anchor::TOP | Anchor::LEFT);
        surface.set_margin(region.y as i32, 0, 0, region.x as i32);
        surface.set_exclusive_zone(0);
        surface.set_size(region.width as u32, region.height as u32);
        if keyboard {
            surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        }
        let acrylic = self.create_acrylic(
            surface.wl_surface(),
            qh,
            0.0,
            0.0,
            region.width,
            region.height,
            f64::from(PANEL_RADIUS),
        );
        surface.commit();
        Ok(WindowPanel {
            surface,
            acrylic,
            pool,
            region,
            configured: false,
        })
    }

    pub(super) fn dock_windows_on(&self, output: &wl_output::WlOutput) -> bool {
        self.dock_windows
            .as_ref()
            .is_some_and(|menu| menu.on_output(output))
    }

    pub(super) fn close_dock_windows(&mut self) {
        if self.dock_windows.take().is_some() {
            self.dirty = true;
        }
    }

    pub(super) fn leave_dock_windows(&mut self) {
        if let Some(menu) = self.dock_windows.as_mut() {
            menu.leave_at = Some(Instant::now() + LEAVE_DELAY);
        }
    }

    pub(super) fn dock_window_hover(
        &mut self,
        dock_index: usize,
        position: Option<(f64, f64)>,
        qh: &QueueHandle<Self>,
    ) {
        self.update_dock_hover(dock_index, position);
        let Some((x, y)) = position else {
            let dock = &self.docks[dock_index];
            if self
                .dock_windows
                .as_ref()
                .is_some_and(|menu| menu.output == dock.output)
            {
                self.leave_dock_windows();
            }
            return;
        };
        let dock = &self.docks[dock_index];
        let Some((cell, action)) = dock
            .regions
            .iter()
            .find(|(region, _)| region.contains(x, y))
            .copied()
        else {
            self.leave_dock_windows();
            return;
        };
        if self
            .dock_windows
            .as_ref()
            .is_some_and(|menu| menu.output == dock.output && menu.action == action)
        {
            if let Some(menu) = self.dock_windows.as_mut() {
                menu.leave_at = None;
            }
            return;
        }
        self.close_dock_windows();
        if let Err(error) = self.open_dock_windows(dock_index, action, cell, false, qh) {
            eprintln!("could not open Dock window list: {error:?}");
        }
    }

    pub(super) fn open_dock_windows(
        &mut self,
        dock_index: usize,
        action: DockAction,
        cell: Region,
        keyboard: bool,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        let Some(app_id) = self.dock_app_id(action).map(str::to_owned) else {
            return Ok(());
        };
        let rows = self.dock_window_rows(&app_id);
        let dock = &self.docks[dock_index];
        if rows.is_empty()
            || self.clip_locked
            || self
                .fullscreen
                .as_ref()
                .is_some_and(|window| window.output == dock.output_index)
            || self.app_menu.is_some()
            || self.launcher.is_some()
            || self.drawer.is_some()
            || self.session_menu.is_some()
        {
            return Ok(());
        }
        let size = dock.size;
        let output = dock.output.clone();
        let region = list_region(size, cell, rows.len());
        let list =
            self.new_window_panel(&output, region, "aurora-dock-window-list", keyboard, qh)?;
        self.dock_windows = Some(DockWindows {
            app_id,
            output,
            action,
            cell,
            size,
            rows,
            rows_dirty: false,
            list,
            close: None,
            offset: 0,
            selected: keyboard.then_some(0),
            keyboard,
            keyboard_selection: keyboard,
            close_hover: false,
            leave_at: None,
        });
        self.dirty = true;
        Ok(())
    }

    pub(super) fn invalidate_dock_window_rows(&mut self) {
        if let Some(menu) = self.dock_windows.as_mut() {
            menu.rows_dirty = true;
        }
    }

    pub(super) fn tick_dock_windows(&mut self, now: Instant, qh: &QueueHandle<Self>) -> Result<()> {
        let Some(menu) = self.dock_windows.as_ref() else {
            return Ok(());
        };
        let valid_source = self.docks.iter().any(|dock| {
            dock.output == menu.output
                && self
                    .fullscreen
                    .as_ref()
                    .is_none_or(|window| window.output != dock.output_index)
                && dock.size == menu.size
                && dock.regions.iter().any(|(cell, action)| {
                    *cell == menu.cell
                        && *action == menu.action
                        && self.dock_app_id(*action) == Some(menu.app_id.as_str())
                })
        });
        if !valid_source
            || self.clip_locked
            || self.launcher.is_some()
            || self.drawer.is_some()
            || self.app_menu.is_some()
            || self.session_menu.is_some()
            || menu.leave_at.is_some_and(|leave_at| now >= leave_at)
        {
            self.close_dock_windows();
            return Ok(());
        }
        if !menu.rows_dirty {
            return Ok(());
        }
        let rows = self.dock_window_rows(&menu.app_id);
        if let Some(menu) = self.dock_windows.as_mut() {
            menu.rows_dirty = false;
        }
        let Some(menu) = self.dock_windows.as_ref() else {
            return Ok(());
        };
        if rows.is_empty() {
            self.close_dock_windows();
        } else if rows != menu.rows {
            let region = list_region(menu.size, menu.cell, rows.len());
            let panel = if region == menu.list.region {
                None
            } else {
                Some(self.new_window_panel(
                    &menu.output,
                    region,
                    "aurora-dock-window-list",
                    menu.keyboard,
                    qh,
                )?)
            };
            if let Some(menu) = self.dock_windows.as_mut() {
                menu.close = None;
                menu.rows = rows;
                menu.offset = menu.offset.min(menu.rows.len() - menu.visible_rows());
                menu.selected = menu.keyboard.then_some(menu.offset);
                if let Some(panel) = panel {
                    menu.list = panel;
                }
            }
            self.dirty = true;
        }
        Ok(())
    }

    pub(super) fn configure_dock_windows(&mut self, surface: &wl_surface::WlSurface) -> bool {
        let Some(menu) = self
            .dock_windows
            .as_mut()
            .filter(|menu| menu.matches(surface))
        else {
            return false;
        };
        if menu.list.surface.wl_surface() == surface {
            menu.list.configured = true;
        } else if let Some((_, panel)) = menu.close.as_mut() {
            panel.configured = true;
        }
        self.redraw_dock_windows();
        true
    }

    fn redraw_dock_windows(&mut self) {
        if let Err(error) = self.draw_dock_windows() {
            eprintln!("could not draw Dock window menu: {error:?}");
        }
    }

    pub(super) fn draw_dock_windows(&mut self) -> Result<()> {
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let tint = acrylic_tint(&self.settings);
        let opaque = self.settings.opaque_panels();
        let Some(menu) = self.dock_windows.as_mut() else {
            return Ok(());
        };
        let selected = menu.selected.map(|index| menu.rows[index].id);
        let target = menu.close.as_ref().map(|(id, _)| *id);
        let visible = menu.visible_rows();
        let rows = menu.rows.iter().skip(menu.offset).take(visible).map(|row| {
            (
                row.title.as_str(),
                row.ordinal,
                selected == Some(row.id) || target == Some(row.id),
                menu.keyboard_selection && menu.close.is_none() && selected == Some(row.id),
            )
        });
        Self::paint_window_panel(
            &mut self.text,
            &mut menu.list,
            &palette,
            &theme,
            tint,
            opaque,
            rows,
            "dock.windows",
        )?;
        if let Some((_, panel)) = menu.close.as_mut() {
            let close = i18n::t(TextKey::LauncherClose);
            Self::paint_window_panel(
                &mut self.text,
                panel,
                &palette,
                &theme,
                tint,
                opaque,
                [(
                    close,
                    None,
                    menu.keyboard_selection || menu.close_hover,
                    menu.keyboard_selection,
                )],
                "dock.window-close",
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_window_panel<'a>(
        text: &mut TextRenderer,
        panel: &mut WindowPanel,
        palette: &ShellPalette,
        theme: &aurora_common::theme::Theme,
        tint: (f64, f64, f64, f64),
        opaque: bool,
        rows: impl IntoIterator<Item = (&'a str, Option<usize>, bool, bool)>,
        name: &str,
    ) -> Result<()> {
        if !panel.configured {
            return Ok(());
        }
        let (w, h) = (panel.region.width as i32, panel.region.height as i32);
        let mut canvas = Canvas::new_transparent(w, h);
        canvas.fill_rounded_rect(
            0.0,
            0.0,
            w as f32,
            h as f32,
            PANEL_RADIUS,
            palette.launcher_bg,
        );
        canvas.stroke_rounded_rect(
            0.0,
            0.0,
            w as f32,
            h as f32,
            PANEL_RADIUS,
            palette.glass_border,
        );
        dump_region(name, panel.region);
        let inset = chrome::APP_MENU_INSET;
        let row_h = chrome::APP_MENU_ROW_HEIGHT;
        let row_w = (w - 2 * inset).max(1);
        let style = TextStyle::new(11.0, 16.0, "Inter");
        for (index, (title, ordinal, selected, keyboard)) in rows.into_iter().enumerate() {
            let top = inset + index as i32 * row_h;
            dump_region(
                &format!("{name}.row"),
                Region::new(
                    panel.region.x as i32 + inset,
                    panel.region.y as i32 + top,
                    row_w,
                    row_h,
                ),
            );
            let color = if selected {
                let accent = palette.accent;
                canvas.fill_rounded_rect(
                    inset as f32,
                    top as f32,
                    row_w as f32,
                    row_h as f32,
                    ROW_RADIUS,
                    TextColor::rgba(accent.r(), accent.g(), accent.b(), 36),
                );
                if keyboard {
                    let [r, g, b, a] = theme.focus;
                    for pad in [0.0, 1.0] {
                        canvas.stroke_rounded_rect(
                            inset as f32 + pad,
                            top as f32 + pad,
                            row_w as f32 - 2.0 * pad,
                            row_h as f32 - 2.0 * pad,
                            ROW_RADIUS - pad,
                            TextColor::rgba(r, g, b, a),
                        );
                    }
                }
                accent
            } else {
                palette.text
            };
            let x = inset + LABEL_INSET;
            let y = top + (row_h - style.line_height.ceil() as i32) / 2;
            let width = (row_w - 2 * LABEL_INSET).max(1) as f32;
            let mut title_width = width;
            let ordinal = ordinal.map(|ordinal| format!("({ordinal})"));
            if let Some(ordinal) = ordinal.as_deref() {
                let ordinal_width = text.measure_styled(ordinal, style).ceil();
                title_width = (width - ordinal_width - LABEL_GAP).max(1.0);
                let offset = text.measure_styled(title, style).ceil().min(title_width) + LABEL_GAP;
                let bitmap = text.rasterize_styled(ordinal, style, color.as_rgba(), ordinal_width);
                canvas.blend_bitmap(&bitmap, x + offset as i32, y);
            }
            let bitmap = text.rasterize_styled(title, style, color.as_rgba(), title_width);
            canvas.blend_bitmap(&bitmap, x, y);
        }
        if let Some(acrylic) = &panel.acrylic {
            acrylic.set_tint(tint.0, tint.1, tint.2, tint.3);
            acrylic.set_enabled(i32::from(!opaque));
        }
        Self::submit_pixels(&panel.surface, &mut panel.pool, w, h, canvas, 1.0)
    }

    fn open_window_close(&mut self, index: usize, qh: &QueueHandle<Self>) -> Result<()> {
        let Some(menu) = self.dock_windows.as_ref() else {
            return Ok(());
        };
        let id = menu.rows[index].id;
        let region = close_region(menu.size, menu.list.region, index - menu.offset);
        let close =
            self.new_window_panel(&menu.output, region, "aurora-dock-window-close", true, qh)?;
        if let Some(menu) = self.dock_windows.as_mut() {
            menu.close = Some((id, close));
            menu.close_hover = false;
            menu.leave_at = None;
        }
        self.draw_dock_windows()
    }

    fn activate_dock_window(&mut self, index: usize) {
        if let Some(id) = self
            .dock_windows
            .as_ref()
            .and_then(|menu| menu.rows.get(index))
            .map(|row| row.id)
        {
            self.close_dock_windows();
            self.queue_command(ShellCommand::Activate { id });
        }
    }

    fn close_dock_window(&mut self) {
        if let Some((id, _)) = self
            .dock_windows
            .as_mut()
            .and_then(|menu| menu.close.take())
        {
            self.queue_command(ShellCommand::Close { id });
            if let Some(menu) = self.dock_windows.as_mut().filter(|menu| menu.keyboard) {
                menu.keyboard_selection = true;
                menu.list.surface.commit();
            } else {
                self.leave_dock_windows();
            }
            self.redraw_dock_windows();
        }
    }

    pub(super) fn dock_windows_pointer(&mut self, event: &PointerEvent, qh: &QueueHandle<Self>) {
        let Some(menu) = self.dock_windows.as_mut() else {
            return;
        };
        let in_list = menu.list.surface.wl_surface() == &event.surface;
        let (x, y) = event.position;
        let inset = f64::from(chrome::APP_MENU_INSET);
        let row_h = f64::from(chrome::APP_MENU_ROW_HEIGHT);
        let panel = if in_list {
            &menu.list
        } else if let Some((_, panel)) = menu.close.as_ref() {
            panel
        } else {
            return;
        };
        let row = (x >= inset
            && x < panel.region.width - inset
            && y >= inset
            && y < panel.region.height - inset)
            .then(|| ((y - inset) / row_h) as usize);
        match event.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                menu.leave_at = None;
                let keyboard_selection = std::mem::take(&mut menu.keyboard_selection);
                let selected = row.filter(|_| in_list).map(|row| menu.offset + row);
                let close_hover = !in_list && row.is_some();
                if menu.selected != selected
                    || menu.close_hover != close_hover
                    || keyboard_selection
                {
                    menu.selected = selected;
                    menu.close_hover = close_hover;
                    self.redraw_dock_windows();
                }
            }
            PointerEventKind::Leave { .. } => {
                menu.leave_at = Some(Instant::now() + LEAVE_DELAY);
                menu.close_hover = false;
                if !menu.keyboard_selection {
                    menu.selected = None;
                }
                self.redraw_dock_windows();
            }
            PointerEventKind::Axis { vertical, .. } if in_list => {
                let steps = if vertical.discrete == 0 {
                    vertical.absolute.signum() as i32
                } else {
                    vertical.discrete
                };
                if steps != 0 {
                    menu.close = None;
                    menu.offset = menu
                        .offset
                        .saturating_add_signed(steps as isize)
                        .min(menu.rows.len() - menu.visible_rows());
                    menu.selected = row.map(|row| menu.offset + row);
                    self.redraw_dock_windows();
                }
            }
            PointerEventKind::Press { button: 0x110, .. } if row.is_some() => {
                if in_list {
                    let index = menu.offset + row.unwrap_or_default();
                    self.activate_dock_window(index);
                } else {
                    self.close_dock_window();
                }
            }
            PointerEventKind::Press { button: 0x111, .. } if in_list && row.is_some() => {
                let index = menu.offset + row.unwrap_or_default();
                if let Err(error) = self.open_window_close(index, qh) {
                    eprintln!("could not open Dock window close menu: {error:?}");
                }
            }
            _ => {}
        }
    }

    pub(super) fn dock_windows_key(&mut self, keysym: Keysym, qh: &QueueHandle<Self>) -> bool {
        let Some(menu) = self
            .dock_windows
            .as_mut()
            .filter(|menu| menu.keyboard || menu.close.is_some())
        else {
            return false;
        };
        let selected = menu.selected.unwrap_or(menu.offset);
        if let Some((id, _)) = menu.close.as_ref() {
            match keysym {
                Keysym::Return | Keysym::KP_Enter => self.close_dock_window(),
                Keysym::Escape | Keysym::Left => {
                    let row = menu.rows.iter().position(|row| row.id == *id);
                    menu.close = None;
                    menu.selected = row;
                    menu.keyboard_selection = menu.keyboard;
                    if menu.keyboard {
                        // Destroying the exclusive submenu restores app focus.
                        // Commit the list to reacquire the previous menu focus.
                        menu.list.surface.commit();
                    }
                    self.redraw_dock_windows();
                }
                _ => {}
            }
            return true;
        }
        menu.keyboard_selection = true;
        menu.leave_at = None;
        match keysym {
            Keysym::Escape | Keysym::Tab | Keysym::ISO_Left_Tab => self.close_dock_windows(),
            Keysym::Return | Keysym::KP_Enter => self.activate_dock_window(selected),
            Keysym::Right | Keysym::Menu => {
                if let Err(error) = self.open_window_close(selected, qh) {
                    eprintln!("could not open Dock window close menu: {error:?}");
                }
            }
            Keysym::Up | Keysym::Down | Keysym::Home | Keysym::End => {
                let count = menu.rows.len();
                let next = match keysym {
                    Keysym::Up => (selected + count - 1) % count,
                    Keysym::Down => (selected + 1) % count,
                    Keysym::Home => 0,
                    _ => count - 1,
                };
                menu.selected = Some(next);
                menu.offset = menu
                    .offset
                    .clamp((next + 1).saturating_sub(menu.visible_rows()), next);
                self.redraw_dock_windows();
            }
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, title: &str, rank: Option<usize>) -> WindowInfo {
        WindowInfo {
            id,
            title: title.to_owned(),
            app_id: "org.aurora.Files".to_owned(),
            workspace: 0,
            output: 0,
            active: false,
            minimized: false,
            mru_rank: rank,
        }
    }

    #[test]
    fn ranks_minimized_windows_across_workspaces_and_outputs() {
        let mut latest = window(2, "Downloads", Some(0));
        latest.minimized = true;
        latest.workspace = 1;
        latest.output = 1;
        let older = window(1, "Home", Some(2));
        let mut legacy_active = window(3, "Projects", None);
        legacy_active.active = true;
        let legacy_inactive = window(4, "Documents", None);
        let mut windows = [&legacy_inactive, &older, &legacy_active, &latest];
        windows.sort_by_key(|window| recent_window_key(window));
        assert_eq!(windows.map(|window| window.id), [2, 1, 3, 4]);
    }

    #[test]
    fn duplicate_ordinals_follow_window_ids_and_empty_titles_use_the_app_name() {
        let older = window(1, "Projects", Some(1));
        let latest = window(2, "Projects", Some(0));
        let no_title = window(3, " ", Some(2));
        let rows = WindowRow::from_windows(vec![&latest, &older, &no_title], "Files");
        assert_eq!(rows[0].ordinal, Some(2));
        assert_eq!(rows[1].ordinal, Some(1));
        assert_eq!(rows[2].title, "Files");
        assert_eq!(rows[2].ordinal, None);
    }

    #[test]
    fn geometry_matches_the_studio_dock_window_menu() {
        let cell = chrome::dock_layout(1, true).apps[0].region;
        let size = (1440, 900);
        let list = list_region(size, cell, 3);
        assert_eq!(list, Region::new(71, 144, 172, 94));
        assert_eq!(close_region(size, list, 1), Region::new(247, 177, 172, 38));

        let list = list_region((800, 600), Region::new(0, 500, 62, 44), 10);
        assert_eq!(list, Region::new(71, 418, 172, 178));
        assert_eq!(
            close_region((800, 600), Region::new(500, 400, 172, 178), 5),
            Region::new(324, 545, 172, 38),
        );
    }
}
