use super::*;

#[derive(Clone)]
pub(super) enum LauncherAction {
    /// A registry entry, by index into `Registry::entries`.
    ///
    /// This is the only way to launch an application now: the launcher lists
    /// whatever the registry found, and the Dock resolves a pinned id to an
    /// index first. There are no hardcoded Terminal/Files rows any more.
    Desktop(usize),
    Settings,
    /// A settings page, by index into `aurora_common::pages::PAGES`. Opens
    /// `aurora-settings --<flag>` so the window starts on the matched page.
    SettingPage(usize),
    /// A file found by global search. Opened through `aurora-open`, like a
    /// recent card.
    OpenFile(PathBuf),
    Window(u64),
    /// Grid paging. The value is the direction (-1 / +1).
    Page(i32),
    /// A category chip, by index into `Category::CHOICES`.
    Category(usize),
    /// A recent card, by index into the shell's `recent_items`.
    Recent(usize),
    /// The "hand this to Aurora AI" card.
    AskAi,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OverlayMode {
    Apps,
    Windows,
}

/// One application as the launcher shows it.
///
/// A flattened view of `AppEntry`: the shell paints it, but the index back into
/// the registry is what launching needs.
pub(super) struct LauncherResult {
    pub(super) index: usize,
    pub(super) name: String,
    pub(super) tile_index: u8,
    pub(super) initial: String,
}

/// The launcher chip label for a category, in the current language.
///
/// `aurora_apps` owns what a category contains; the words are the shell's
/// because they are interface text, not code.
pub(super) fn category_label(category: Category) -> String {
    match category {
        Category::All => l10n::t(l10n::Key::CategoryAll),
        Category::Frequent => l10n::t(l10n::Key::CategoryFrequent),
        Category::Productivity => l10n::t(l10n::Key::CategoryProductivity),
        Category::Creative => l10n::t(l10n::Key::CategoryCreative),
        Category::System => l10n::t(l10n::Key::CategorySystem),
    }
}

/// The section heading over a group of search hits.
pub(super) fn source_label(source: aurora_search::Source) -> String {
    match source {
        aurora_search::Source::App => l10n::t(l10n::Key::SourceApps),
        aurora_search::Source::Setting => l10n::t(l10n::Key::SourceSettings),
        aurora_search::Source::File => l10n::t(l10n::Key::SourceFiles),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LauncherFocus {
    Search,
    Category(usize),
    Recent(usize),
    Result,
    Page(i32),
}

/// The launcher action a search hit activates.
pub(super) fn search_action(hit: &aurora_search::Hit) -> LauncherAction {
    match &hit.target {
        aurora_search::Target::App(index) => LauncherAction::Desktop(*index),
        aurora_search::Target::Setting(index) => LauncherAction::SettingPage(*index),
        aurora_search::Target::File(path) => LauncherAction::OpenFile(path.clone()),
    }
}

pub(super) struct Launcher {
    pub(super) feedback: aurora_ui::Feedback,
    pub(super) output: Option<wl_output::WlOutput>,
    pub(super) surface: LayerSurface,
    pub(super) pool: SlotPool,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) buttons: Vec<(Region, LauncherAction)>,
    pub(super) close: Region,
    pub(super) search_region: Region,
    /// The search field is the shared text widget, so the launcher gets a
    /// caret, selection and clipboard editing like every other field.
    pub(super) search: TextInput,
    pub(super) focus: LauncherFocus,
    pub(super) selected: usize,
    pub(super) offset: usize,
    /// Which category chip is active.
    pub(super) category: Category,
    /// Global-search sections for the current query and chip. Empty while the
    /// search field is empty, where the design's application grid is shown.
    pub(super) hits: Vec<aurora_search::Group>,
    /// The query and chip `hits` was built for, so typing does not rebuild the
    /// list on every frame.
    hits_query: String,
    pub(super) hits_category: Option<Category>,
    /// The file half of the search, scanned on the first multi-character
    /// query. Rebuilt on every launcher open.
    file_index: Option<aurora_search::FileIndex>,
    pub(super) mode: OverlayMode,
    pub(super) acrylic: Option<OrgAuroraAcrylicV1>,
    pub(super) anim: Option<OrgAuroraSurfaceAnimV1>,
    pub(super) appear: Spring,
    /// Layered stagger reveal elapsed time for search bar + grid (`Stagger(16 ms, cap 100 ms)`).
    pub(super) stagger_elapsed: f32,
    pub(super) stagger_active: bool,
    pub(super) closing: bool,
    pub(super) scene_cache: Option<launcher::LauncherSceneCache>,
}

/// Duration of one staggered tile reveal once its stagger delay has passed.
pub(super) const LAUNCHER_STAGGER_ITEM_SECS: f32 = 0.20;
/// Total stagger duration (`cap 100 ms + item 200 ms`) after which steady-state
/// caching resumes with zero idle wakeups.
pub(super) const LAUNCHER_STAGGER_TOTAL_SECS: f32 = 0.30;

impl Shell {
    pub(super) fn close_launcher(&mut self) {
        self.search_ime.disable();
        if self.app_menu.as_ref().is_some_and(|menu| menu.launcher) {
            self.close_app_menu();
        }
        let reduce_motion = self.settings.reduce_motion;
        let Some(launcher) = self.launcher.as_mut() else {
            return;
        };
        if launcher.closing {
            return;
        }
        launcher.closing = true;
        if reduce_motion {
            launcher.appear.snap_to(0.0);
        } else {
            launcher
                .surface
                .set_keyboard_interactivity(KeyboardInteractivity::None);
            if let Some(anim) = launcher.anim.as_ref() {
                anim.animate_transform(
                    0.0,
                    10.0,
                    0.985,
                    0.985,
                    0.5,
                    0.5,
                    AnimCurve::SpringSmooth,
                    0,
                );
                anim.animate_opacity(0.0, AnimCurve::EaseStandard, 140);
                if anim.version() >= 2 {
                    anim.animate_blur_strength(0.0, AnimCurve::EaseStandard, 140);
                }
            } else {
                launcher.appear.set_target(0.0);
            }
            launcher.surface.commit();
        }
        if reduce_motion && let Some(launcher) = self.launcher.take() {
            Shell::destroy_overlay_acrylic(launcher.acrylic);
            Shell::destroy_surface_anim(launcher.anim);
            eprintln!("launcher closed");
        }
    }

    pub(super) fn reload_apps(&mut self) -> bool {
        self.pacing.apps_dirty = false;
        let apps = aurora_apps::Registry::load();
        if apps.entries() != self.apps.entries() {
            self.apps = apps;
            // Hit targets and search results contain indices into the old registry.
            if let Some(launcher) = &mut self.launcher {
                launcher.selected = 0;
                launcher.offset = 0;
                launcher.buttons.clear();
                launcher.hits_category = None;
            }
            self.refresh_search();
            self.invalidate_dock_window_rows();
            self.icon_cache.clear();
            self.dirty = true;
            return true;
        }
        false
    }

    pub(super) fn toggle_launcher(
        &mut self,
        mode: OverlayMode,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        let output = self
            .launcher
            .as_ref()
            .and_then(|launcher| launcher.output.clone());
        self.toggle_launcher_on(mode, output, qh)
    }

    pub(super) fn toggle_launcher_on(
        &mut self,
        mode: OverlayMode,
        output: Option<wl_output::WlOutput>,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        self.close_app_menu();
        self.close_calendar();
        let output_size = output
            .as_ref()
            .and_then(|output| self.docks.iter().find(|dock| &dock.output == output))
            .map_or(self.screen_size, |dock| dock.size);
        // Mid-flight reversal: re-opening the same closing launcher reverses
        // the compositor animation in place with zero surface recreation.
        if let Some(launcher) = self.launcher.as_mut()
            && launcher.closing
            && launcher.output == output
            && launcher.mode == mode
            && let Some(anim) = launcher.anim.as_ref()
        {
            launcher.closing = false;
            launcher
                .surface
                .set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            anim.animate_transform(0.0, 0.0, 1.0, 1.0, 0.5, 0.5, AnimCurve::SpringSmooth, 0);
            anim.animate_opacity(1.0, AnimCurve::EaseStandard, 200);
            if anim.version() >= 2 {
                anim.animate_blur_strength(1.0, AnimCurve::EaseStandard, 200);
            }
            launcher.surface.commit();
            return Ok(());
        }
        if self
            .launcher
            .as_ref()
            .is_some_and(|launcher| launcher.output != output || launcher.closing)
            && let Some(launcher) = self.launcher.take()
        {
            Self::destroy_overlay_acrylic(launcher.acrylic);
            Self::destroy_surface_anim(launcher.anim);
        }
        // Decide from a short immutable borrow; acting on it needs `&mut self`.
        let existing_mode = self.launcher.as_ref().map(|launcher| launcher.mode);
        if mode == OverlayMode::Apps && existing_mode != Some(mode) {
            self.reload_apps();
        }
        if let Some(existing_mode) = existing_mode {
            if existing_mode == mode {
                self.close_launcher();
            } else {
                let size = match mode {
                    OverlayMode::Apps => output_size,
                    OverlayMode::Windows => (520, 400),
                };
                if let Some(launcher) = self.launcher.as_mut() {
                    launcher.mode = mode;
                    launcher.search.clear();
                    launcher.focus = LauncherFocus::Search;
                    launcher.offset = 0;
                    launcher.selected = 0;
                    // A mode change can change the panel height; the surface
                    // is resized so the client-side size matches the layer.
                    if mode == OverlayMode::Apps {
                        launcher.surface.set_anchor(
                            Anchor::LEFT | Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM,
                        );
                        launcher.surface.set_size(0, 0);
                        launcher.surface.set_exclusive_zone(-1);
                        launcher.surface.commit();
                    } else if launcher.width != size.0 || launcher.height != size.1 {
                        launcher.surface.set_anchor(Anchor::empty());
                        launcher.surface.set_size(size.0, size.1);
                        launcher.surface.set_exclusive_zone(0);
                        launcher.surface.commit();
                        let _ = launcher
                            .pool
                            .resize((size.0 as usize * size.1 as usize * 4).max(1));
                    }
                }
                self.draw_launcher()?;
            }
            return Ok(());
        }

        let surface = self.compositor_state.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("aurora-launcher"),
            output.as_ref(),
        );
        let (overlay_w, overlay_h) = match mode {
            // The application list is a Launchpad-style fullscreen grid.
            OverlayMode::Apps => output_size,
            OverlayMode::Windows => (520, 400),
        };
        if mode == OverlayMode::Apps {
            // Anchor to all four output edges and ignore exclusive zones so
            // opening the launcher before wl_output finishes still fills the
            // real output size and follows live modesets.
            layer.set_anchor(Anchor::LEFT | Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM);
            layer.set_size(0, 0);
            layer.set_exclusive_zone(-1);
        } else {
            layer.set_anchor(Anchor::empty());
            layer.set_size(overlay_w, overlay_h);
            layer.set_exclusive_zone(0);
        }
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.commit();

        let pool = SlotPool::new(overlay_w as usize * overlay_h as usize * 4, &self.shm)
            .context("creating launcher pool")?;
        let acrylic = self.create_acrylic(
            layer.wl_surface(),
            qh,
            0.0,
            0.0,
            overlay_w as f64,
            overlay_h as f64,
            if mode == OverlayMode::Apps { 0.0 } else { 20.0 },
        );
        let anim = if mode == OverlayMode::Apps {
            self.create_surface_anim(layer.wl_surface(), AnimTarget::Launcher, qh)
        } else {
            None
        };
        if let Some(anim) = anim.as_ref() {
            anim.set_from_transform(0.0, 10.0, 0.985, 0.985, 0.5, 0.5);
            anim.set_from_opacity(0.0);
            anim.animate_transform(0.0, 0.0, 1.0, 1.0, 0.5, 0.5, AnimCurve::SpringSmooth, 0);
            anim.animate_opacity(1.0, AnimCurve::EaseStandard, 200);
            if anim.version() >= 2 {
                anim.set_from_blur_strength(0.0);
                anim.animate_blur_strength(1.0, AnimCurve::EaseStandard, 200);
            }
        }
        let appear = {
            let mut appear = Spring::new(SpringConfig::SMOOTH, 0.0);
            appear.set_target(1.0);
            if self.settings.reduce_motion || anim.is_some() {
                appear.snap_to(1.0);
            }
            appear
        };
        let stagger_active = mode == OverlayMode::Apps && !self.settings.reduce_motion;
        self.launcher = Some(Launcher {
            feedback: aurora_ui::Feedback::default(),
            output,
            surface: layer,
            pool,
            width: overlay_w,
            height: overlay_h,
            buttons: Vec::new(),
            close: Region::new(overlay_w as i32 - 40, 16, 24, 24),
            search: TextInput::new().with_max_chars(64),
            focus: LauncherFocus::Search,
            search_region: Region::new(0, 0, 0, 0),
            selected: 0,
            offset: 0,
            category: Category::All,
            hits: Vec::new(),
            hits_query: String::new(),
            hits_category: None,
            file_index: None,
            mode,
            acrylic,
            anim,
            stagger_elapsed: 0.0,
            stagger_active,
            closing: false,
            scene_cache: None,
            appear,
        });
        eprintln!("launcher open");
        // Read the recent list once per open. The file only changes when
        // something opens a document, so a per-frame read would be wasted.
        if mode == OverlayMode::Apps {
            self.recent_items = aurora_apps::launcher::load_recent(4);
            // Files move underneath a long-lived shell; a fresh index per open
            // is what makes a just-created document findable without a restart.
            if let Some(launcher) = self.launcher.as_mut() {
                launcher.file_index = None;
            }
        }
        Ok(())
    }

    /// Keep the global-search sections in step with the search field.
    ///
    /// The file index is built on the first query of at least two characters
    /// and dropped when the launcher closes; the scan is bounded (see
    /// `aurora_search::FileIndex`), so it cannot stall the panel. One-character
    /// queries still search applications and settings, which need no
    /// filesystem work.
    pub(super) fn refresh_search(&mut self) {
        let (query, category) = match self.launcher.as_ref() {
            Some(launcher) => (launcher.search.text().trim().to_string(), launcher.category),
            None => return,
        };
        if query.is_empty() {
            if let Some(launcher) = self.launcher.as_mut() {
                launcher.hits.clear();
                launcher.hits_query.clear();
                launcher.hits_category = None;
            }
            return;
        }
        if self.launcher.as_ref().is_some_and(|launcher| {
            launcher.hits_query == query && launcher.hits_category == Some(category)
        }) {
            return;
        }
        // A single character is too broad to be worth a filesystem hit (and
        // would scan the user's documents on the first keystroke); applications
        // and settings still answer.
        let files_wanted = query.chars().count() >= 2;
        if files_wanted
            && self
                .launcher
                .as_ref()
                .is_some_and(|launcher| launcher.file_index.is_none())
        {
            let index = aurora_search::FileIndex::load();
            if let Some(launcher) = self.launcher.as_mut() {
                launcher.file_index = Some(index);
            }
        }
        let hits = {
            let files = if files_wanted {
                self.launcher
                    .as_ref()
                    .and_then(|launcher| launcher.file_index.as_ref())
            } else {
                None
            };
            aurora_search::search(
                self.apps.entries(),
                &self.launches,
                &query,
                category,
                &self.recent_items,
                files,
            )
        };
        let count = |source| {
            hits.iter()
                .find(|group| group.source == source)
                .map(|group| group.hits.len())
                .unwrap_or(0)
        };
        eprintln!(
            "launcher search {query:?}: {} apps, {} settings, {} files",
            count(aurora_search::Source::App),
            count(aurora_search::Source::Setting),
            count(aurora_search::Source::File),
        );
        if let Some(launcher) = self.launcher.as_mut() {
            launcher.hits = hits;
            launcher.hits_query = query;
            launcher.hits_category = Some(category);
            launcher.offset = 0;
            launcher.selected = 0;
        }
    }

    /// The launcher's grid result list for a category chip.
    ///
    /// The registry is the only source (design spec §7.4): entries come from
    /// `.desktop` files, Flatpak exports and AppImages alike, deduplicated by
    /// the registry itself, and the shell does not add its own shortcuts.
    pub(super) fn launcher_results(&self, query: &str, category: Category) -> Vec<LauncherResult> {
        let query = query.trim().to_lowercase();
        let mut results: Vec<LauncherResult> = self
            .apps
            .entries()
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                // The test client is a development binary; a release image
                // does not ship it, and showing it here would be a debug
                // artefact in a user-facing list.
                entry.id != "aurora-test-client"
            })
            .filter(|(_, entry)| match category {
                Category::All | Category::Frequent => true,
                other => aurora_apps::launcher::category_of(entry) == other,
            })
            .filter(|(_, entry)| {
                query.is_empty()
                    || entry.name.to_lowercase().contains(&query)
                    || entry.id.to_lowercase().contains(&query)
                    || entry.comment.to_lowercase().contains(&query)
                    || entry
                        .categories
                        .iter()
                        .any(|category| category.to_lowercase().contains(&query))
            })
            .map(|(index, entry)| LauncherResult {
                index,
                name: entry.name.clone(),
                tile_index: entry.tile_index(),
                initial: entry.initial(),
            })
            .collect();
        if category == Category::Frequent {
            // Most-launched first; the registry order is the tie-break so the
            // chip does not reshuffle between identical counts.
            results.sort_by(|a, b| {
                let weight = |result: &LauncherResult| {
                    self.launches
                        .get(&self.apps.entries()[result.index].id)
                        .copied()
                        .unwrap_or(0)
                };
                weight(b).cmp(&weight(a)).then_with(|| a.name.cmp(&b.name))
            });
        }
        results
    }

    /// The decoded icon for a launcher action, cached by entry id.
    pub(super) fn app_icon(&mut self, action: LauncherAction) -> Option<IconImage> {
        let LauncherAction::Desktop(index) = action else {
            return None;
        };
        self.app_icon_at(index, 56)
    }

    pub(super) fn app_icon_at(&mut self, index: usize, size: i32) -> Option<IconImage> {
        let entry = self.apps.entries().get(index)?;
        let key = (entry.id.clone(), size);
        if let Some(cached) = self.icon_cache.get(&key) {
            return cached.clone();
        }
        let decoded = self
            .apps
            .app_icon_path(entry, size)
            .and_then(|path| load_icon(&path, size));
        self.icon_cache.insert(key, decoded.clone());
        decoded
    }

    pub(super) fn launcher_result_count(&self) -> usize {
        let Some(launcher) = self.launcher.as_ref() else {
            return 0;
        };
        if launcher.search.text().trim().is_empty() {
            self.launcher_results("", launcher.category).len()
        } else {
            launcher.hits.iter().map(|group| group.hits.len()).sum()
        }
    }

    /// Enter from the search field with the first result. With result focus,
    /// resolve the absolute index, including rows scrolled out of the viewport.
    fn selected_launcher_action(&self) -> Option<LauncherAction> {
        let launcher = self.launcher.as_ref()?;
        let selected = match launcher.focus {
            LauncherFocus::Category(index) => return Some(LauncherAction::Category(index)),
            LauncherFocus::Recent(index) => return Some(LauncherAction::Recent(index)),
            LauncherFocus::Page(direction) => return Some(LauncherAction::Page(direction)),
            LauncherFocus::Search => 0,
            LauncherFocus::Result => launcher.selected,
        };
        if !launcher.search.text().trim().is_empty() {
            return Some(
                launcher
                    .hits
                    .iter()
                    .flat_map(|group| &group.hits)
                    .nth(selected)
                    .map_or(LauncherAction::AskAi, search_action),
            );
        }
        self.launcher_results("", launcher.category)
            .get(selected)
            .map(|entry| LauncherAction::Desktop(entry.index))
            .or(Some(LauncherAction::AskAi))
    }

    fn tab_launcher(&mut self, backward: bool) {
        let count = self.launcher_result_count().max(1);
        let Some(launcher) = self.launcher.as_mut() else {
            return;
        };
        if launcher.focus == LauncherFocus::Result {
            let next = list_neighbour(launcher.selected, count, if backward { -1 } else { 1 });
            if next != launcher.selected {
                launcher.selected = next;
                return;
            }
        }
        let mut stops = vec![LauncherFocus::Search];
        stops.extend((0..Category::CHOICES.len()).map(LauncherFocus::Category));
        stops.extend(
            launcher
                .buttons
                .iter()
                .filter_map(|(_, action)| match action {
                    LauncherAction::Recent(index) => Some(LauncherFocus::Recent(*index)),
                    _ => None,
                }),
        );
        stops.push(LauncherFocus::Result);
        stops.extend(
            launcher
                .buttons
                .iter()
                .filter_map(|(_, action)| match action {
                    LauncherAction::Page(direction) => Some(LauncherFocus::Page(*direction)),
                    _ => None,
                }),
        );
        let index = stops
            .iter()
            .position(|stop| *stop == launcher.focus)
            .unwrap_or(0);
        let step = if backward { stops.len() - 1 } else { 1 };
        launcher.focus = stops[(index + step) % stops.len()];
        if launcher.focus == LauncherFocus::Result {
            launcher.selected = if backward { count - 1 } else { 0 };
        }
    }

    pub(super) fn launcher_key(&mut self, event: KeyEvent, qh: &QueueHandle<Self>) {
        use aurora_text::Movement;
        let symbol = event.keysym;
        let focus = self.launcher.as_ref().expect("launcher is open").focus;
        let count = self.launcher_result_count();
        let launcher = self.launcher.as_mut().expect("launcher is open");
        let search_mode = !launcher.search.text().trim().is_empty();
        match symbol {
            Keysym::Escape => {
                self.close_launcher();
                return;
            }
            Keysym::Return | Keysym::KP_Enter | Keysym::space
                if symbol != Keysym::space || focus != LauncherFocus::Search =>
            {
                if let Some(action) = self.selected_launcher_action() {
                    let keeps_open = matches!(
                        action,
                        LauncherAction::Category(_) | LauncherAction::Page(_)
                    );
                    self.launch_action(action);
                    if !keeps_open {
                        self.close_launcher();
                    }
                }
                return;
            }
            Keysym::Menu | Keysym::F10 if symbol == Keysym::Menu || self.modifiers.shift => {
                if focus == LauncherFocus::Result
                    && let Some(LauncherAction::Desktop(index)) = self.selected_launcher_action()
                    && let Some(launcher) = self.launcher.as_ref()
                    && let Some((region, _)) = launcher.buttons.iter().find(
                        |(_, action)| matches!(action, LauncherAction::Desktop(item) if *item == index)
                    )
                    && let Some(entry) = self.apps.entries().get(index)
                {
                    let id = chrome::canonical_app_id(&entry.id).to_owned();
                    if let Err(error) = self.open_app_menu(
                        id, true, region.x as i32, (region.y + region.height) as i32, None, qh,
                    ) {
                        eprintln!("could not open application menu: {error:?}");
                    } else if let Some(menu) = self.app_menu.as_mut() {
                        menu.selected = Some(0);
                        menu.keyboard_focus = true;
                    }
                }
                return;
            }
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                self.tab_launcher(symbol == Keysym::ISO_Left_Tab || self.modifiers.shift);
            }
            Keysym::Up | Keysym::Down if focus == LauncherFocus::Search => {
                launcher.selected = if symbol == Keysym::Up && search_mode && count > 0 {
                    count - 1
                } else {
                    0
                };
                launcher.offset = 0;
                launcher.focus = LauncherFocus::Result;
            }
            Keysym::Left
            | Keysym::Right
            | Keysym::Up
            | Keysym::Down
            | Keysym::Home
            | Keysym::End
                if focus == LauncherFocus::Result =>
            {
                if search_mode && symbol == Keysym::Up && launcher.selected == 0 {
                    launcher.focus = LauncherFocus::Search;
                } else {
                    let dx = i32::from(symbol == Keysym::Right) - i32::from(symbol == Keysym::Left);
                    let dy = i32::from(symbol == Keysym::Down) - i32::from(symbol == Keysym::Up);
                    let start = launcher.selected;
                    launcher.selected = match symbol {
                        Keysym::Home => 0,
                        Keysym::End => count.saturating_sub(1),
                        _ if search_mode => list_neighbour(start, count, dy),
                        _ => chrome::grid_neighbour(
                            start,
                            count,
                            chrome::launcher_columns(
                                launcher.width as i32,
                                self.settings.text_size.factor(),
                            ),
                            dx,
                            dy,
                        ),
                    };
                }
            }
            Keysym::Left | Keysym::Right | Keysym::Home | Keysym::End
                if focus == LauncherFocus::Search =>
            {
                let movement = match symbol {
                    Keysym::Left => Movement::Left,
                    Keysym::Right => Movement::Right,
                    Keysym::Home => Movement::Home,
                    _ => Movement::End,
                };
                launcher.search.move_caret(movement, self.modifiers.shift);
            }
            Keysym::a | Keysym::A if focus == LauncherFocus::Search && self.modifiers.ctrl => {
                launcher.search.select_all();
            }
            _ => {
                let changed = match symbol {
                    Keysym::BackSpace if self.modifiers.ctrl => {
                        let mut any = false;
                        while launcher.search.text().ends_with(char::is_whitespace)
                            && launcher.search.backspace()
                        {
                            any = true;
                        }
                        while !launcher.search.text().is_empty()
                            && !launcher.search.text().ends_with(char::is_whitespace)
                            && launcher.search.backspace()
                        {
                            any = true;
                        }
                        any
                    }
                    Keysym::BackSpace => launcher.search.backspace(),
                    Keysym::Delete if focus == LauncherFocus::Search => {
                        launcher.search.delete_forward()
                    }
                    _ if !self.modifiers.ctrl && !self.modifiers.alt && !self.modifiers.logo => {
                        event.utf8.as_deref().is_some_and(|text| {
                            !text.is_empty()
                                && text.chars().all(|ch| !ch.is_control())
                                && launcher.search.insert_str(text)
                        })
                    }
                    _ => false,
                };
                if !changed {
                    return;
                }
                launcher.focus = LauncherFocus::Search;
                launcher.selected = 0;
                launcher.offset = 0;
            }
        }
        if let Err(err) = self.draw_launcher() {
            eprintln!("launcher redraw failed: {err:?}");
        }
    }
}
