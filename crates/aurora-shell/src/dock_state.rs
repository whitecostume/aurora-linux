use super::*;

/// A click on the Dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DockAction {
    /// The launcher orb.
    Launcher,
    /// One of the pinned or running applications in the current Dock model.
    App(usize),
    Settings,
    Trash,
}

pub(super) struct AppMenu {
    pub(super) feedback: aurora_ui::Feedback,
    pub(super) surface: LayerSurface,
    pub(super) pool: SlotPool,
    pub(super) acrylic: Option<OrgAuroraAcrylicV1>,
    pub(super) id: String,
    pub(super) launcher: bool,
    pub(super) dock_source: Option<(wl_output::WlOutput, DockAction, Region)>,
    pub(super) removal: Option<String>,
    pub(super) quit: bool,
    pub(super) region: Region,
    pub(super) size: (u32, u32),
    pub(super) scale: f32,
    pub(super) selected: Option<usize>,
    pub(super) keyboard_focus: bool,
    pub(super) configured: bool,
}

impl AppMenu {
    pub(super) fn row_count(&self) -> usize {
        2 + usize::from(self.removal.is_some())
            + usize::from(self.has_develop())
            + usize::from(self.quit)
    }

    pub(super) fn has_develop(&self) -> bool {
        self.launcher && aurora_common::DEVELOPMENT_IMAGE
    }

    pub(super) fn quit_row(&self) -> Option<usize> {
        self.quit.then(|| self.row_count() - 1)
    }

    pub(super) fn row_y(&self, row: usize) -> i32 {
        let inset = chrome::APP_MENU_INSET;
        let row_h = chrome::app_menu_row_height(self.scale);
        let sep = if self.quit_row() == Some(row) {
            chrome::MENU_SEPARATOR_HEIGHT
        } else {
            0
        };
        self.region.y as i32 + inset + row as i32 * row_h + sep
    }

    pub(super) fn hit_row(&self, x: f64, y: f64) -> Option<usize> {
        let inset = f64::from(chrome::APP_MENU_INSET);
        if x < self.region.x + inset || x >= self.region.x + self.region.width - inset {
            return None;
        }
        let row_h = chrome::app_menu_row_height(self.scale);
        let yi = y as i32;
        (0..self.row_count()).find(|&row| {
            let top = self.row_y(row);
            (top..top + row_h).contains(&yi)
        })
    }
}

/// One .dock surface per wl_output. Pins and app status are shared, while
/// scroll position, hover and input regions belong to the local surface.
pub(super) struct Dock {
    pub(super) feedback: aurora_ui::Feedback,
    pub(super) output: wl_output::WlOutput,
    pub(super) output_index: u32,
    pub(super) size: (u32, u32),
    pub(super) surface: LayerSurface,
    pub(super) pool: SlotPool,
    pub(super) layout: chrome::DockLayout,
    pub(super) height: i32,
    pub(super) offset: usize,
    pub(super) acrylic: Option<OrgAuroraAcrylicV1>,
    pub(super) configured: bool,
    pub(super) input_enabled: bool,
    pub(super) reveal: Spring,
    pub(super) reveal_at: Option<Instant>,
    pub(super) auto_hidden: bool,
    pub(super) hover: Option<DockAction>,
    pub(super) regions: Vec<(Region, DockAction)>,
}

impl Dock {
    pub(super) fn at_reveal_edge(&self, edge: Option<(u32, i32)>) -> bool {
        // prototype.html .dock: the pill starts at dock_top and its contents
        // determine its height. Use the configured size after pins or scale change.
        edge.is_some_and(|(output, y)| {
            output == self.output_index
                && (METRICS.dock_top..METRICS.dock_top + self.height).contains(&y)
        })
    }
}

/// Decoded Dock icons by application name, at the two sizes the Dock draws.
///
/// A `None` is cached as well: a missing icon must not send the shell back to
/// the filesystem on every frame, and the initial-letter fallback is stable.
#[derive(Default)]
pub(super) struct DockIconCache {
    pub(super) entries: std::collections::HashMap<(&'static str, i32), Option<IconImage>>,
}

impl DockIconCache {
    pub(super) fn get(&self, name: &'static str, size: i32) -> Option<Option<IconImage>> {
        self.entries.get(&(name, size)).cloned()
    }

    pub(super) fn insert(&mut self, name: &'static str, size: i32, icon: Option<IconImage>) {
        self.entries.insert((name, size), icon);
    }
}

impl Shell {
    pub(super) fn add_dock(
        &mut self,
        output: &wl_output::WlOutput,
        output_index: u32,
        size: (u32, u32),
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        let layout = chrome::dock_layout(
            chrome::dock_capacity(size.1 as i32, true).min(self.dock_apps.len()),
            true,
        );
        let height = layout.height;
        let width = METRICS.dock_w + TOOLTIP_SPACE;
        let pool = SlotPool::new((width * height * 4) as usize, &self.shm)?;
        let surface = self.layer_shell.create_layer_surface(
            qh,
            self.compositor_state.create_surface(qh),
            Layer::Top,
            Some("aurora-dock"),
            Some(output),
        );
        // prototype.html .dock; the tooltip strip stays outside the input region.
        surface.set_anchor(Anchor::TOP | Anchor::LEFT);
        surface.set_size(width as u32, height as u32);
        surface.set_margin(METRICS.dock_top, 0, 0, METRICS.dock_left);
        surface.set_exclusive_zone(0);
        surface.set_keyboard_interactivity(KeyboardInteractivity::None);
        let input_enabled = !self.output_is_fullscreen(output);
        self.set_dock_input_region(&surface, height, input_enabled)?;
        surface.commit();
        self.docks.push(Dock {
            feedback: aurora_ui::Feedback::default(),
            output: output.clone(),
            output_index,
            size,
            surface,
            pool,
            height,
            layout,
            acrylic: None,
            configured: false,
            input_enabled,
            reveal: Spring::new(SpringConfig::SNAPPY, 1.0),
            reveal_at: None,
            auto_hidden: false,
            offset: 0,
            hover: None,
            regions: Vec::new(),
        });
        eprintln!("dock created for output {output_index}");
        Ok(())
    }

    pub(super) fn set_dock_input_region(
        &self,
        surface: &LayerSurface,
        height: i32,
        enabled: bool,
    ) -> Result<()> {
        let region = smithay_client_toolkit::compositor::Region::new(&self.compositor_state)?;
        if enabled {
            region.add(0, 0, METRICS.dock_w, height);
        }
        surface.set_input_region(Some(region.wl_region()));
        Ok(())
    }

    pub(super) fn dock_pins(settings: &Settings) -> Vec<String> {
        settings
            .dock_pins
            .clone()
            .unwrap_or_else(chrome::default_dock_pins)
    }

    pub(super) fn refresh_dock(&mut self) -> Result<()> {
        let mut apps = Self::dock_pins(&self.settings);
        // A removed game must disappear immediately, but keep the preference
        // so reinstalling it restores the pin at the same position.
        apps.retain(|id| !aurora_apps::steam::is_game_id(id) || self.apps.get(id).is_some());
        for window in &self.windows {
            let id = chrome::canonical_app_id(&window.app_id);
            let id = self
                .app_index(id)
                .map(|index| chrome::canonical_app_id(&self.apps.entries()[index].id))
                .unwrap_or(id);
            if !id.is_empty() && !apps.iter().any(|app| app.eq_ignore_ascii_case(id)) {
                apps.push(id.to_owned());
            }
        }
        // Keep unpinned background apps (alive via aurora-appd or SNI) on the
        // Dock until they actually quit (`docs/system-tray.md` §2).
        for bg_id in self.background_app_ids() {
            let id = chrome::canonical_app_id(&bg_id);
            let id = self
                .app_index(id)
                .map(|index| chrome::canonical_app_id(&self.apps.entries()[index].id))
                .unwrap_or(id);
            if !id.is_empty() && !apps.iter().any(|app| app.eq_ignore_ascii_case(id)) {
                apps.push(id.to_owned());
            }
        }
        let settings = apps
            .iter()
            .any(|id| id.eq_ignore_ascii_case(chrome::DOCK_SETTINGS_ID));
        apps.retain(|id| !id.eq_ignore_ascii_case(chrome::DOCK_SETTINGS_ID));
        if apps != self.dock_apps {
            for dock in &mut self.docks {
                dock.hover = None;
            }
            self.dock_apps = apps;
        }
        for index in 0..self.docks.len() {
            let dock = &self.docks[index];
            let capacity = chrome::dock_capacity(dock.size.1 as i32, settings);
            let count = capacity.min(self.dock_apps.len());
            let layout = chrome::dock_layout(count, settings);
            if layout.height != dock.layout.height {
                let height = layout.height;
                dock.surface
                    .set_size((METRICS.dock_w + TOOLTIP_SPACE) as u32, height as u32);
                self.set_dock_input_region(&dock.surface, height, dock.input_enabled)?;
                if let Some(acrylic) = &dock.acrylic {
                    acrylic.set_region(0.0, 0.0, f64::from(METRICS.dock_w), f64::from(height));
                }
                dock.surface.commit();
            }
            let dock = &mut self.docks[index];
            dock.offset = dock.offset.min(self.dock_apps.len() - count);
            dock.layout = layout;
        }
        self.publish_dock_targets();
        if self.app_menu.as_ref().is_some_and(|menu| menu.configured) {
            self.draw_app_menu()?;
        }
        Ok(())
    }

    /// Use the same window matching and visible cells as draw_dock.
    /// The icon centre stays fixed while the pointer lifts the artwork.
    fn publish_dock_targets(&mut self) {
        let mut targets = Vec::with_capacity(self.windows.len());
        for dock in &self.docks {
            let apps = dock
                .layout
                .apps
                .iter()
                .zip(self.dock_apps.iter().skip(dock.offset))
                .map(|(cell, id)| (cell, id.as_str()));
            let settings = (dock.layout.bottom.len() == 2)
                .then(|| (&dock.layout.bottom[0], chrome::DOCK_SETTINGS_ID));
            for (cell, id) in apps.chain(settings) {
                let icon = cell.icon.rect();
                for window in self
                    .app_windows(id)
                    .filter(|w| w.output == dock.output_index)
                {
                    targets.push(aurora_common::ipc::DockTarget {
                        id: window.id,
                        output: dock.output_index,
                        x: METRICS.dock_left + icon.center_x().round() as i32,
                        y: METRICS.dock_top + icon.center_y().round() as i32,
                    });
                }
            }
        }
        targets.sort_unstable_by_key(|entry| entry.id);
        if self.dock_targets != targets {
            self.dock_targets.clone_from(&targets);
            self.queue_command(ShellCommand::SetDockTargets { targets });
        }
    }

    pub(super) fn dock_app_name(&self, id: &str) -> String {
        if let Some(index) = self.app_index(id) {
            return self.apps.entries()[index].name.clone();
        }
        chrome::PINNED_APPS
            .iter()
            .find(|(app, _, _)| *app == id)
            .map_or_else(
                || chrome::app_display_name(id),
                |(_, name, _)| (*name).to_owned(),
            )
    }

    /// Draw the Dock: the launcher orb, the pinned apps with running dots, and
    /// The decoded icon for a Dock name at `size`, cached.
    pub(super) fn dock_icon(&mut self, name: &'static str, size: i32) -> Option<IconImage> {
        if let Some(cached) = self.dock_icons.get(name, size) {
            return cached;
        }
        let icon = aurora_apps::icon_for_size(name, &self.data_dirs, size)
            .and_then(|path| load_icon(&path, size));
        self.dock_icons.insert(name, size, icon.clone());
        icon
    }

    /// Track which Dock cell the pointer is over, redrawing only on change.
    pub(super) fn update_dock_hover(&mut self, index: usize, position: Option<(f64, f64)>) {
        let dock = &mut self.docks[index];
        let hover = position.and_then(|(x, y)| {
            dock.regions
                .iter()
                .find(|(region, _)| region.contains(x, y))
                .map(|(_, action)| *action)
        });
        if hover != dock.hover {
            dock.hover = hover;
            if let Err(err) = self.draw_dock(index) {
                eprintln!("dock redraw failed: {err:?}");
            }
        }
    }

    pub(super) fn dock_hover_label(&self, action: DockAction) -> Option<String> {
        Some(match action {
            DockAction::Launcher => l10n::t(l10n::Key::DockLauncher).to_owned(),
            DockAction::App(index) => {
                let id = self.dock_apps.get(index)?;
                let name = self.dock_app_name(id);
                if self.running_app(id).is_none() && self.is_background_app(id) {
                    l10n::one(l10n::Key::DockBackgroundRunning, &name)
                } else {
                    name
                }
            }
            DockAction::Settings => l10n::t(l10n::Key::DockSettings).to_owned(),
            DockAction::Trash => l10n::t(l10n::Key::DockTrash).to_owned(),
        })
    }

    pub(super) fn open_app_menu(
        &mut self,
        id: String,
        launcher: bool,
        x: i32,
        y: i32,
        dock_source: Option<(usize, DockAction, Region)>,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        self.close_app_menu();
        self.close_tray_menu();
        self.close_dock_windows();
        let dock = dock_source.map(|(index, _, _)| &self.docks[index]);
        let (output, size) = if let Some(dock) = dock {
            (Some(&dock.output), dock.size)
        } else if let Some(launcher) = &self.launcher {
            (launcher.output.as_ref(), (launcher.width, launcher.height))
        } else {
            (None, self.screen_size)
        };
        let dock_source = dock_source
            .map(|(index, action, region)| (self.docks[index].output.clone(), action, region));
        let removal = launcher.then(|| self.removable_launcher_ref(&id)).flatten();
        let quit = !launcher && (self.running_app(&id).is_some() || self.is_background_app(&id));
        let scale = if launcher {
            self.settings.text_size.factor()
        } else {
            1.0
        };
        let region = chrome::app_menu_region_with_separators(
            x,
            y,
            size.0 as i32,
            size.1 as i32,
            2 + usize::from(removal.is_some())
                + usize::from(launcher && aurora_common::DEVELOPMENT_IMAGE)
                + usize::from(quit),
            usize::from(quit),
            scale,
        );
        let pool = SlotPool::new(size.0 as usize * size.1 as usize * 4, &self.shm)?;
        let surface = self.layer_shell.create_layer_surface(
            qh,
            self.compositor_state.create_surface(qh),
            Layer::Overlay,
            Some("aurora-app-menu"),
            output,
        );
        surface.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT | Anchor::BOTTOM);
        surface.set_size(0, 0);
        surface.set_exclusive_zone(0);
        if !launcher {
            surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        }
        let acrylic = self.create_acrylic(
            surface.wl_surface(),
            qh,
            region.x,
            region.y,
            region.width,
            region.height,
            10.0,
        );
        surface.commit();
        self.app_menu = Some(AppMenu {
            feedback: aurora_ui::Feedback::default(),
            surface,
            pool,
            acrylic,
            id,
            launcher,
            dock_source,
            removal,
            quit,
            region,
            size,
            scale,
            selected: None,
            keyboard_focus: false,
            configured: false,
        });
        self.dirty = true;
        Ok(())
    }

    pub(super) fn close_app_menu(&mut self) {
        if let Some(menu) = self.app_menu.take() {
            Self::destroy_overlay_acrylic(menu.acrylic);
            for dock in &mut self.docks {
                dock.hover = None;
            }
            self.dirty = true;
        }
    }

    pub(super) fn app_menu_pointer(&mut self, event: &PointerEvent) {
        let Some(menu) = self.app_menu.as_mut() else {
            return;
        };
        let (x, y) = event.position;
        let row = menu.hit_row(x, y);
        match event.kind {
            PointerEventKind::Motion { .. } | PointerEventKind::Enter { .. }
                if menu.selected != row =>
            {
                menu.selected = row;
                menu.keyboard_focus = false;
                if let Err(error) = self.draw_app_menu() {
                    eprintln!("app menu draw failed: {error:?}");
                }
            }
            PointerEventKind::Press { button: 0x110, .. } => self.activate_app_menu(row),
            PointerEventKind::Press { .. } if row.is_none() => self.close_app_menu(),
            _ => {}
        }
    }

    pub(super) fn activate_app_menu(&mut self, row: Option<usize>) {
        let Some(menu) = self.app_menu.as_ref() else {
            return;
        };
        let (id, launcher) = (menu.id.clone(), menu.launcher);
        let removal = menu.removal.clone();
        let is_quit = menu.quit_row().is_some() && row == menu.quit_row();
        let develop = menu.has_develop() && row == Some(menu.row_count() - 1);
        self.close_app_menu();
        if is_quit {
            self.quit_app(&id);
            return;
        }
        if develop {
            if let Some(index) = self.app_index(&id) {
                Self::spawn_desktop(&self.apps.entries()[index], true);
                self.close_launcher();
            }
            return;
        }
        match row {
            Some(0) => {
                if launcher {
                    if let Some(index) = self.app_index(&id) {
                        self.launch_desktop(index);
                    } else {
                        self.launch_app_id(&id);
                    }
                } else {
                    self.spawn_app_id(&id);
                }
                if launcher {
                    self.close_launcher();
                }
            }
            Some(1) => {
                self.edit_settings(|settings| {
                    let mut pins = Self::dock_pins(settings);
                    if let Some(index) = pins.iter().position(|pin| pin.eq_ignore_ascii_case(&id)) {
                        pins.remove(index);
                        eprintln!("dock unpinned {id}");
                    } else {
                        eprintln!("dock pinned {id}");
                        pins.push(id);
                    }
                    settings.dock_pins = Some(pins);
                });
            }
            Some(2) if let Some(reference) = removal => {
                self.close_launcher();
                let program = std::env::current_exe()
                    .map(|path| path.with_file_name("aurora-store"))
                    .unwrap_or_else(|_| PathBuf::from("/usr/bin/aurora-store"));
                match session_app_command(&program)
                    .args(["--remove-ref", &reference])
                    .spawn()
                {
                    Ok(mut child) => {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                    Err(error) => eprintln!("could not open app removal: {error}"),
                }
            }
            _ => {}
        }
    }

    pub(super) fn removable_launcher_ref(&self, id: &str) -> Option<String> {
        use aurora_apps::{AppSource, store};
        let index = self.app_index(id)?;
        let entry = self.apps.entries().get(index)?;
        match &entry.source {
            AppSource::AppImage { path } => {
                let reference = format!("appimage/{}", path.file_stem()?.to_str()?);
                store::appimage_stem(&reference)?;
                Some(reference)
            }
            AppSource::Flatpak { app_id } => {
                let output = Command::new("flatpak")
                    .args(["info", "--user", "--show-ref", app_id])
                    .output()
                    .ok()?;
                output.status.success().then_some(())?;
                store::app_ref(std::str::from_utf8(&output.stdout).ok()?.trim())
            }
            _ => None,
        }
    }

    /// Run a Dock click.
    pub(super) fn activate_dock(
        &mut self,
        action: DockAction,
        index: usize,
        qh: &QueueHandle<Self>,
    ) {
        match action {
            DockAction::Launcher => {
                let output = self.docks[index].output.clone();
                if let Err(err) = self.toggle_launcher_on(OverlayMode::Apps, Some(output), qh) {
                    eprintln!("overlay toggle failed: {err:?}");
                }
            }
            DockAction::App(_) | DockAction::Settings => {
                if let Some(app_id) = self.dock_app_id(action).map(str::to_owned) {
                    if let Some(id) = self
                        .recent_app_windows(&app_id)
                        .first()
                        .map(|window| window.id)
                    {
                        self.queue_command(ShellCommand::Activate { id });
                    } else if let Some(sni_key) = self
                        .matching_sni_item_for_app(&app_id)
                        .map(|item| item.key.clone())
                        && let Some(handle) = &self.tray.handle
                    {
                        // Restore a tray-resident app directly via SNI Activate
                        // instead of spawning a second sandboxed instance.
                        if let Err(err) = handle.activate(&sni_key, 0, 0) {
                            eprintln!("SNI restore for {app_id} failed: {err:#}");
                            self.spawn_app_id(&app_id);
                        }
                    } else {
                        self.spawn_app_id(&app_id);
                    }
                }
            }
            DockAction::Trash => {
                // The file manager owns the trash; open it straight into the
                // trash view rather than spawning a second, divergent UI.
                self.launch_files(true);
            }
        }
    }
}
