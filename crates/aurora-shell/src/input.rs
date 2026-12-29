use super::*;

impl PointerHandler for Shell {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        if self.session_menu.is_none()
            && self
                .launcher
                .as_ref()
                .is_some_and(|launcher| launcher.closing)
        {
            return;
        }
        for event in events {
            let mut feedback_hint = aurora_ui::CursorHint::Default;
            if let Some((_, feedback)) = self
                .feedback_surfaces()
                .find(|(surface, _)| *surface == &event.surface)
            {
                feedback.pointer(&event.kind, event.position);
                feedback_hint = feedback.cursor_hint();
            }
            let x = event.position.0;
            let y = event.position.1;

            if self
                .capture
                .as_ref()
                .is_some_and(|c| &event.surface == c.surface.wl_surface())
            {
                self.handle_capture_pointer(event.kind.clone(), x, y);
                continue;
            }
            let scene_hint = dock::snapshot_for(&event.surface)
                .map(|snap| snap.cursor_at(x.round() as i32, y.round() as i32))
                .unwrap_or(aurora_ui::CursorHint::Default);
            let effective_hint = if scene_hint != aurora_ui::CursorHint::Default {
                scene_hint
            } else {
                feedback_hint
            };
            match &event.kind {
                PointerEventKind::Enter { serial } => {
                    self.cursor_shape.on_enter(*serial, effective_hint);
                }
                PointerEventKind::Motion { .. } => {
                    self.cursor_shape.set(effective_hint);
                }
                PointerEventKind::Leave { .. } => {
                    self.scroll_steps = Default::default();
                    self.cursor_shape.on_leave();
                }
                _ => {}
            }
            if matches!(event.kind, PointerEventKind::Release { button: 0x110, .. }) {
                for dock in &mut self.docks {
                    dock.motion.target(None, true, self.settings.reduce_motion);
                }
                if self.dock_drag.is_some() {
                    self.finish_dock_drag(qh);
                }
            }
            if self.desktop_popup_pointer(event, qh) {
                continue;
            }
            if self
                .app_menu
                .as_ref()
                .is_some_and(|menu| menu.surface.wl_surface() == &event.surface)
            {
                self.app_menu_pointer(event);
                continue;
            }
            if self.tray_menu_matches(&event.surface) {
                self.tray_menu_pointer(event, qh);
                continue;
            }
            if self.ime_menu_matches(&event.surface) {
                self.ime_menu_pointer(event);
                continue;
            }
            if self.workspace_popup_matches(&event.surface) {
                self.workspace_popup_pointer(event, qh);
                continue;
            }
            if self
                .dock_windows
                .as_ref()
                .is_some_and(|menu| menu.matches(&event.surface))
            {
                self.dock_windows_pointer(event, qh);
                continue;
            }
            if let Some(d) = &mut self.desktop
                && d.layer.wl_surface() == &event.surface
            {
                if matches!(event.kind, PointerEventKind::Press { button: 0x111, .. }) {
                    self.close_dock_windows();
                    self.desktop_context(
                        Some((event.position.0 as i32, event.position.1 as i32)),
                        qh,
                    );
                    continue;
                }
                if self.transfer.dragging()
                    && matches!(
                        event.kind,
                        PointerEventKind::Leave { .. } | PointerEventKind::Enter { .. }
                    )
                {
                    continue;
                }
                let open = d.pointer(event, self.modifiers);
                if matches!(event.kind, PointerEventKind::Motion { .. }) {
                    self.start_desktop_drag(qh);
                }
                if matches!(event.kind, PointerEventKind::Release { button: 0x110, .. }) {
                    self.transfer.clear_source();
                }
                if matches!(event.kind, PointerEventKind::Press { .. }) {
                    self.close_dock_windows();
                }
                if let Some(path) = open {
                    self.open_path(&path);
                }
                continue;
            }
            if let PointerEventKind::Axis { vertical, .. } = &event.kind
                && self.launcher.as_ref().is_some_and(|launcher| {
                    launcher.mode == OverlayMode::Apps
                        && launcher.surface.wl_surface() == &event.surface
                })
            {
                let direction = self.scroll_steps.rows(*vertical, 1).signum();
                if direction != 0 {
                    let search = self
                        .launcher
                        .as_ref()
                        .is_some_and(|launcher| !launcher.search.text().trim().is_empty());
                    if search {
                        let count = self.launcher_result_count();
                        if let Some(launcher) = self.launcher.as_mut() {
                            launcher.selected = list_neighbour(launcher.selected, count, direction);
                            launcher.focus = LauncherFocus::Result;
                        }
                        if let Err(error) = self.draw_launcher() {
                            eprintln!("launcher scroll draw failed: {error:?}");
                        }
                    } else {
                        self.launch_action(LauncherAction::Page(direction));
                    }
                }
                continue;
            }
            let dock_index = self
                .docks
                .iter()
                .position(|dock| dock.surface.wl_surface() == &event.surface);
            if dock_index.is_none() && matches!(event.kind, PointerEventKind::Press { .. }) {
                self.close_dock_windows();
            }
            if let Some(index) = dock_index
                && let PointerEventKind::Axis {
                    vertical,
                    horizontal,
                    ..
                } = &event.kind
            {
                let axis = if vertical.absolute == 0. && vertical.discrete == 0 {
                    horizontal
                } else {
                    vertical
                };
                let delta = self.scroll_steps.rows(*axis, 1);
                self.close_dock_windows();
                let dock = &mut self.docks[index];
                let last = self.dock_apps.len().saturating_sub(dock.layout.apps.len());
                let next = dock.offset.saturating_add_signed(delta as isize).min(last);
                if next != dock.offset {
                    dock.offset = next;
                    dock.motion = Default::default();
                    dock.hover = None;
                    self.dirty = true;
                }
                continue;
            }
            if self
                .session_menu
                .as_ref()
                .is_some_and(|menu| menu.surface.wl_surface() == &event.surface)
            {
                self.session_menu_pointer(event, qh);
                continue;
            }

            // The clipboard popover: 清空 empties it, a row picks an entry, a
            // click on the scrim closes.
            let on_clipboard = self
                .clip_popover
                .as_ref()
                .is_some_and(|popover| &event.surface == popover.surface.wl_surface());
            if on_clipboard && let Some(panel) = self.clip_popover.as_mut() {
                let action = panel.action_at(x, y);
                match &event.kind {
                    PointerEventKind::Press { button: 0x110, .. } => {
                        if let Some(action) = action {
                            self.clipboard_action(action);
                        } else if !panel.card.contains(x, y) {
                            self.close_clipboard();
                        }
                    }
                    PointerEventKind::Axis { vertical, .. } if panel.card.contains(x, y) => {
                        let delta = self.scroll_steps.rows(*vertical, 1);
                        panel.first = panel
                            .first
                            .saturating_add_signed(delta as isize)
                            .min(self.clipboard.len().saturating_sub(panel.visible));
                        panel.hover = None;
                        panel.focus = None;
                        let _ = self.draw_clipboard();
                    }
                    PointerEventKind::Motion { .. }
                    | PointerEventKind::Enter { .. }
                    | PointerEventKind::Leave { .. } => {
                        let hover = if matches!(event.kind, PointerEventKind::Leave { .. }) {
                            None
                        } else {
                            action
                        };
                        if panel.hover != hover {
                            panel.hover = hover;
                            let _ = self.draw_clipboard();
                        }
                    }
                    _ => {}
                }
                continue;
            }

            // The calendar flyout: the two arrows step the month, a day cell
            // selects it, and a click outside the panel closes the flyout —
            // the same "click away to dismiss" a popover has everywhere else.
            let on_calendar = self
                .calendar
                .as_ref()
                .is_some_and(|calendar| &event.surface == calendar.surface.wl_surface());
            if on_calendar && let Some(calendar) = self.calendar.as_ref() {
                if let PointerEventKind::Axis { vertical, .. } = event.kind
                    && calendar.events.contains(x, y)
                {
                    let delta = if vertical.absolute != 0.0 {
                        vertical.absolute.round() as i32
                    } else {
                        vertical.discrete * 24
                    };
                    self.scroll_calendar_events(delta);
                } else if matches!(event.kind, PointerEventKind::Press { button: 0x110, .. }) {
                    let action = if calendar.open_app.contains(x, y) {
                        Some(CalendarControl::Open)
                    } else if calendar.previous.contains(x, y) {
                        Some(CalendarControl::Previous)
                    } else if calendar.next.contains(x, y) {
                        Some(CalendarControl::Next)
                    } else {
                        calendar.days.iter().find_map(|(region, day)| {
                            day.filter(|_| region.contains(x, y))
                                .map(CalendarControl::Day)
                        })
                    };
                    if let Some(action) = action {
                        self.activate_calendar(action, false);
                    }
                }
                // The shadow ring is outside the panel and outside the input
                // region, so a press reaching here is on the panel itself.
                continue;
            }

            // Toasts: hover freezes the countdown, a click on × dismisses.
            // This runs before the generic press filter because a toast is the
            // one surface with no other interactive affordance — losing the
            // motion events here would make "hover pauses" a promise the shell
            // never keeps.
            let toast_index = self
                .toasts
                .iter()
                .position(|toast| &event.surface == toast.surface.wl_surface());
            if let Some(index) = toast_index {
                match event.kind {
                    PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                        self.set_toast_hover(index, true);
                    }
                    PointerEventKind::Leave { .. } => {
                        self.set_toast_hover(index, false);
                    }
                    PointerEventKind::Press { button: 0x110, .. } => {
                        let invoked = self.toasts.get(index).and_then(|toast| {
                            toast
                                .action_regions
                                .iter()
                                .find(|(region, _)| region.contains(x, y))
                                .map(|(_, action_id)| {
                                    (
                                        toast.app_id.clone(),
                                        toast.notification_id.clone(),
                                        action_id.clone(),
                                    )
                                })
                        });
                        if let Some((app_id, notification_id, action_id)) = invoked {
                            if let Some(path) = action_id.strip_prefix("aurora-open:") {
                                crate::capture::open_capture_file(Path::new(path));
                            } else if let Some(path) = action_id.strip_prefix("aurora-folder:") {
                                crate::capture::open_capture_folder(Path::new(path));
                            } else {
                                self.queue_command(ShellCommand::InvokeNotificationAction {
                                    app_id,
                                    notification_id,
                                    action_id,
                                });
                            }
                            self.start_toast_close(index);
                        } else if self
                            .toasts
                            .get(index)
                            .is_some_and(|toast| toast.close.contains(x, y))
                        {
                            self.start_toast_close(index);
                        }
                    }
                    _ => {}
                }
                continue;
            }

            if let Some(index) = dock_index {
                match event.kind {
                    PointerEventKind::Motion { .. } => {
                        if self.update_dock_drag(index, (x, y)) {
                            continue;
                        }
                        self.dock_window_hover(index, Some((x, y)), qh);
                        continue;
                    }
                    PointerEventKind::Enter { .. } => {
                        self.dock_window_hover(index, Some((x, y)), qh);
                        continue;
                    }
                    PointerEventKind::Leave { .. } => {
                        if self
                            .dock_drag
                            .as_ref()
                            .is_some_and(|drag| drag.dock_index == index)
                        {
                            self.cancel_dock_drag();
                        }
                        self.dock_window_hover(index, None, qh);
                        continue;
                    }
                    _ => {}
                }
            }

            // A slider drag owns the pointer until release. This has to run
            // *before* the press-only filter below: the motion events are what
            // move the slider, and the filter would drop them.
            let on_drawer_surface = self
                .drawer
                .as_ref()
                .is_some_and(|drawer| &event.surface == drawer.surface.wl_surface());
            if self.slider_drag.is_some() {
                match event.kind {
                    PointerEventKind::Motion { .. } => {
                        self.drag_slider(x);
                    }
                    PointerEventKind::Release { .. } | PointerEventKind::Leave { .. } => {
                        // Release ends it; so does leaving the surface, since
                        // the shell cannot know where the pointer went after.
                        self.slider_drag = None;
                        eprintln!("slider released");
                    }
                    _ => {}
                }
                continue;
            }
            if on_drawer_surface
                && matches!(
                    event.kind,
                    PointerEventKind::Enter { .. }
                        | PointerEventKind::Motion { .. }
                        | PointerEventKind::Leave { .. }
                )
                && let Some(drawer) = self.drawer.as_mut()
                && drawer.tab == chrome::DrawerTab::Notifications
                && !drawer.closing
            {
                let hit = |pointer: Option<(f64, f64)>| {
                    let (x, y) = pointer?;
                    let body = drawer.scrollable.data.as_ref()?;
                    if !body.viewport.contains(x, y) {
                        return None;
                    }
                    body.controls.iter().find_map(|(region, action)| {
                        matches!(action, DrawerAction::Notice(_))
                            .then_some(*action)
                            .filter(|_| region.contains(x, y))
                    })
                };
                let old = hit(drawer.pointer);
                let pointer =
                    (!matches!(event.kind, PointerEventKind::Leave { .. })).then_some((x, y));
                let new = hit(pointer);
                drawer.pointer = pointer;
                if old != new {
                    let _ = self.draw_drawer();
                }
                continue;
            }
            if on_drawer_surface
                && let PointerEventKind::Axis { vertical, .. } = &event.kind
                && let Some(drawer) = self.drawer.as_mut()
                && !drawer.closing
                && let Some(content) = &drawer.scrollable.data
                && content.viewport.contains(x, y)
            {
                let delta = if vertical.absolute != 0.0 {
                    vertical.absolute.round() as i32
                } else {
                    vertical.discrete * 36
                };
                let scroll = (drawer.scrollable.scroll + delta).clamp(0, content.max_scroll);
                if scroll != drawer.scrollable.scroll {
                    if drawer.tab != chrome::DrawerTab::Ai
                        || !matches!(
                            drawer.focus,
                            Some(
                                DrawerAction::Close
                                    | DrawerAction::Tab(_)
                                    | DrawerAction::AiShowHistory
                            )
                        )
                    {
                        drawer.focus = None;
                    }
                    drawer.scrollable.scroll = scroll;
                    let _ = self.draw_drawer();
                }
                continue;
            }

            // The fullscreen capsule is summoned by the compositor, which is
            // the only process that sees the pointer while the capsule is
            // hidden and click-through. Motion over the capsule while it *is*
            // visible resets its idle timer, which is what keeps it from
            // vanishing under the pointer.
            let chip_output = self.fullscreen_outputs.values_mut().find(|output| {
                output
                    .chip
                    .as_ref()
                    .is_some_and(|chip| &event.surface == chip.surface.wl_surface())
            });
            let on_chip = chip_output.is_some();
            let mut chip_action = None;
            if let Some(output) = chip_output
                && let Some(chip) = output.chip.as_mut()
            {
                if matches!(
                    event.kind,
                    PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. }
                ) {
                    chip.shown_at = Instant::now();
                }
                if let Some(window) = &output.window
                    && let Some((_, action)) = chip
                        .buttons
                        .iter()
                        .find(|(region, _)| region.contains(x, y))
                {
                    chip_action = Some((window.id, *action));
                }
                // A press still falls through to the click handling below.
                if !matches!(event.kind, PointerEventKind::Press { .. }) {
                    continue;
                }
            }

            let PointerEventKind::Press { button, .. } = event.kind else {
                continue;
            };

            let on_modal = self
                .ai
                .modal
                .as_ref()
                .is_some_and(|modal| &event.surface == modal.surface.wl_surface());
            if on_modal {
                if button != 0x110 {
                    continue;
                }
                let action = self.ai.modal.as_ref().and_then(|modal| {
                    modal
                        .regions
                        .iter()
                        .find(|(region, _)| region.contains(x, y))
                        .map(|(_, action)| *action)
                });
                let inside = self
                    .ai
                    .modal
                    .as_ref()
                    .is_some_and(|modal| modal.card.contains(x, y));
                match action {
                    Some(AiModalAction::Allow) => self.allow_ai(),
                    Some(AiModalAction::Cancel | AiModalAction::Close) => self.cancel_ai(),
                    None if !inside => self.cancel_ai(),
                    None => {}
                }
                continue;
            }

            let on_launcher = self
                .launcher
                .as_ref()
                .is_some_and(|launcher| &event.surface == launcher.surface.wl_surface());
            if on_launcher {
                if button == 0x111 {
                    let id = self
                        .launcher
                        .as_ref()
                        .filter(|launcher| launcher.mode == OverlayMode::Apps)
                        .and_then(|launcher| {
                            launcher
                                .buttons
                                .iter()
                                .find(|(region, _)| region.contains(x, y))
                        })
                        .and_then(|(_, action)| match action {
                            LauncherAction::Desktop(index) => self.apps.entries().get(*index),
                            _ => None,
                        })
                        .map(|entry| chrome::canonical_app_id(&entry.id).to_owned());
                    if let Some(id) = id
                        && let Err(error) =
                            self.open_app_menu(id, true, x as i32, y as i32, None, qh)
                    {
                        eprintln!("could not open application menu: {error:?}");
                    }
                    continue;
                }
                if button != 0x110 {
                    continue;
                }
                let (action, close) = {
                    let Some(launcher) = self.launcher.as_mut() else {
                        continue;
                    };
                    if launcher.close.contains(x, y) {
                        (None, true)
                    } else if let Some((_, action)) = launcher
                        .buttons
                        .iter()
                        .find(|(region, _)| region.contains(x, y))
                    {
                        // Category chips and paging change what the open
                        // launcher shows, so they must not close it;
                        // launching something must.
                        let keeps_open = match action {
                            LauncherAction::Category(_) | LauncherAction::Page(_) => {
                                launcher.mode == OverlayMode::Apps
                            }
                            _ => false,
                        };
                        if let LauncherAction::Category(index) = action {
                            launcher.focus = LauncherFocus::Category(*index);
                        }
                        (Some(action.clone()), !keeps_open)
                    } else if launcher.search_region.contains(x, y)
                        && launcher.mode == OverlayMode::Apps
                    {
                        launcher.focus = LauncherFocus::Search;
                        if let Err(error) = self.draw_launcher() {
                            eprintln!("launcher search redraw failed: {error:?}");
                        }
                        continue;
                    } else {
                        (
                            None,
                            launcher.mode == OverlayMode::Apps
                                && !launcher.search_region.contains(x, y),
                        )
                    }
                };
                if let Some(action) = action {
                    self.launch_action(action);
                }
                if close {
                    self.close_launcher();
                }
                continue;
            }

            // The veil covers everything: any click on it closes the drawer.
            if self
                .veil
                .as_ref()
                .is_some_and(|veil| &event.surface == veil.surface.wl_surface())
            {
                if button == 0x110 {
                    self.close_drawer();
                }
                continue;
            }

            let on_drawer = on_drawer_surface;
            if on_drawer {
                if button != 0x110 {
                    continue;
                }
                let Some(drawer) = self.drawer.as_mut().filter(|drawer| !drawer.closing) else {
                    continue;
                };
                let action = drawer
                    .chrome_regions
                    .iter()
                    .chain(drawer.pane_regions.iter())
                    .find(|(region, _)| region.contains(x, y))
                    .map(|(_, action)| *action);
                let content = drawer
                    .scrollable
                    .data
                    .as_ref()
                    .filter(|data| data.viewport.contains(x, y));
                let action = action.or_else(|| {
                    content?
                        .controls
                        .iter()
                        .rev()
                        .find_map(|(region, action)| region.contains(x, y).then_some(*action))
                });
                let had_focus = drawer.focus.take().is_some();
                if matches!(
                    action,
                    Some(DrawerAction::AiFocus | DrawerAction::AiSend | DrawerAction::AiPrompt(_))
                ) {
                    drawer.focus = action;
                }
                if let Some(DrawerAction::Slider(kind)) = action {
                    if let Some(tracks) = content.and_then(|content| content.tracks) {
                        let track = tracks[usize::from(kind == SliderKind::Volume)];
                        if chrome::slider_hit(track).contains(x, y) {
                            self.begin_slider(kind, track, x);
                        }
                    }
                } else if let Some(action) = action {
                    self.activate_drawer(action, qh);
                }
                if had_focus {
                    let _ = self.draw_drawer();
                }
                continue;
            }

            // The fullscreen capsule: only present while an app is fullscreen.
            if on_chip {
                if button != 0x110 {
                    continue;
                }
                match chip_action {
                    Some((id, ChipAction::Exit)) => {
                        // Leaving fullscreen is the compositor's business: ask
                        // it, and the FullscreenChanged event brings the chrome
                        // back. Clearing the flag here would desynchronise the
                        // two if the app refused.
                        self.queue_command(ShellCommand::SetFullscreen {
                            id,
                            fullscreen: false,
                        });
                    }
                    Some((_, ChipAction::Ai)) => {
                        if let Err(err) = self.open_drawer(chrome::DrawerTab::Ai, qh) {
                            eprintln!("fullscreen chip AI drawer failed: {err:?}");
                        }
                    }
                    None => {}
                }
                continue;
            }

            if let Some(index) = dock_index {
                self.docks[index].set_keyboard(None);
                let hit = self.docks[index]
                    .regions
                    .iter()
                    .find(|(region, _)| region.contains(x, y))
                    .copied();
                if let Some((region, action)) = hit {
                    if button == 0x110 {
                        self.docks[index].motion.target(
                            Some(action),
                            true,
                            self.settings.reduce_motion,
                        );
                        self.dirty = true;
                        if let DockAction::App(app_index) = action
                            && self.begin_dock_drag(index, app_index, region, (x, y))
                        {
                            continue;
                        }
                    } else {
                        self.cancel_dock_drag();
                    }
                    if let Err(err) = self.dock_press(index, action, region, button, qh) {
                        eprintln!("Dock panel: {err:?}");
                    }
                } else {
                    self.cancel_dock_drag();
                    self.close_dock_windows();
                }
                continue;
            }

            let ribbon_index = self
                .ribbons
                .iter()
                .position(|ribbon| &event.surface == ribbon.surface.wl_surface());
            let Some(ribbon_index) = ribbon_index else {
                continue;
            };
            if button != 0x110 && button != 0x111 {
                continue;
            }
            let hit = self.ribbons[ribbon_index]
                .regions
                .iter()
                .find(|(region, _)| region.contains(x, y))
                .copied();
            if button == 0x111 {
                if let Some((region, RibbonAction::Workspace(ws))) = hit {
                    let output = self.ribbons[ribbon_index].output.clone();
                    if let Err(err) =
                        self.open_workspace_menu(ws, region.x.round() as i32, &output, qh)
                    {
                        eprintln!("could not open workspace menu: {err:#}");
                    }
                } else if let Some((region, RibbonAction::TrayItem(slot))) = hit
                    && let Some(key) = self.tray.items.get(slot).map(|item| item.key.clone())
                {
                    let output = self.ribbons[ribbon_index].output.clone();
                    let anchor_right_x = (region.x + region.width).round() as i32;
                    if let Err(err) = self.open_tray_menu(&key, &output, anchor_right_x, qh) {
                        eprintln!("could not open tray menu: {err:#}");
                    }
                } else if let Some((region, RibbonAction::Ime)) = hit {
                    let output = self.ribbons[ribbon_index].output.clone();
                    let anchor_right_x = (region.x + region.width).round() as i32;
                    if let Err(err) = self.toggle_ime_menu(&output, anchor_right_x, qh) {
                        eprintln!("could not open IME menu: {err:#}");
                    }
                }
                continue;
            }
            let action = hit.map(|(_, action)| action);
            if !matches!(action, Some(RibbonAction::Clock)) {
                self.close_calendar();
            }
            if !matches!(
                action,
                Some(RibbonAction::TrayItem(_) | RibbonAction::TrayOverflow)
            ) {
                self.close_tray_menu();
            }
            if !matches!(action, Some(RibbonAction::Ime)) {
                self.close_ime_menu();
            }
            if let Some((region, action)) = hit {
                self.activate_ribbon(action, region, ribbon_index, qh);
            }
        }
    }
}

impl KeyboardHandler for Shell {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        if let Some(d) = &mut self.desktop {
            d.focused = d.layer.wl_surface() == surface;
            if d.popup
                .as_ref()
                .is_some_and(|p| p.layer.wl_surface() != surface)
                && !d.focused
            {
                d.popup = None;
                d.dirty = true;
            }
        }
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        self.key_repeat.cancel();
        if let Some(d) = &mut self.desktop
            && d.layer.wl_surface() == surface
        {
            d.focused = false;
            d.cancel();
        }
        if let Some(dock) = self
            .docks
            .iter_mut()
            .find(|d| d.surface.wl_surface() == surface && d.keyboard.is_some())
        {
            dock.set_keyboard(None);
            self.dirty = true;
        }
    }

    fn update_repeat_info(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        info: smithay_client_toolkit::seat::keyboard::RepeatInfo,
    ) {
        self.key_repeat.update(info);
    }

    fn press_key(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key_repeat.press(
            0,
            &event,
            self.modifiers,
            self.launcher.is_some()
                || self
                    .drawer
                    .as_ref()
                    .is_some_and(|d| d.focus == Some(DrawerAction::AiFocus)),
        );
        self.handle_key(qh, event);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key_repeat.release(event.raw_code);
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: u32,
    ) {
        self.key_repeat.cancel();
        self.modifiers = modifiers;
    }
}

impl Shell {
    pub(super) fn handle_key(&mut self, qh: &QueueHandle<Self>, event: KeyEvent) {
        if self.capture.is_some() {
            self.handle_capture_key(event);
            return;
        }
        if self.desktop_key(&event, qh) {
            return;
        }
        if self.dock_windows_key(event.keysym, qh) {
            return;
        }
        if self.tray_menu_key(event.keysym, qh) {
            return;
        }
        if self.ime_menu_key(event.keysym) {
            return;
        }
        if self.workspace_popup_key(&event, qh) {
            return;
        }
        if let Some(menu) = self.app_menu.as_mut() {
            match event.keysym {
                Keysym::Escape => self.close_app_menu(),
                Keysym::Return | Keysym::KP_Enter => {
                    let row = menu.selected.or(Some(0));
                    self.activate_app_menu(row);
                }
                Keysym::Up | Keysym::Down | Keysym::Tab | Keysym::ISO_Left_Tab => {
                    let count = menu.row_count();
                    let step = if matches!(event.keysym, Keysym::Up | Keysym::ISO_Left_Tab)
                        || event.keysym == Keysym::Tab && self.modifiers.shift
                    {
                        count - 1
                    } else {
                        1
                    };
                    menu.selected = Some(menu.selected.map_or(0, |row| (row + step) % count));
                    menu.keyboard_focus = true;
                    if let Err(error) = self.draw_app_menu() {
                        eprintln!("app menu draw failed: {error:?}");
                    }
                }
                _ => {}
            }
            return;
        }
        if self.session_menu.is_some() {
            self.session_menu_key(event.keysym, qh);
            return;
        }
        // Keep focus in the topmost permission surface until it is dismissed.
        if let Some(modal) = &mut self.ai.modal {
            let order = [
                AiModalAction::Close,
                AiModalAction::Cancel,
                AiModalAction::Allow,
            ];
            match event.keysym {
                Keysym::Escape => self.cancel_ai(),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    if modal.focus == AiModalAction::Allow {
                        self.allow_ai();
                    } else {
                        self.cancel_ai();
                    }
                }
                Keysym::Tab | Keysym::ISO_Left_Tab => {
                    let index = order
                        .iter()
                        .position(|action| *action == modal.focus)
                        .unwrap_or(1);
                    let step = if self.modifiers.shift || event.keysym == Keysym::ISO_Left_Tab {
                        2
                    } else {
                        1
                    };
                    modal.focus = order[(index + step) % order.len()];
                    let _ = self.draw_ai_modal();
                }
                _ => {}
            }
            return;
        }
        // The clipboard popover takes the keyboard while it is up: Escape
        // closes, and the numbered shortcuts pick an entry by position.
        if self
            .clip_popover
            .as_ref()
            .is_some_and(|panel| !panel.closing)
        {
            match event.keysym {
                Keysym::Escape => self.close_clipboard(),
                Keysym::Up | Keysym::ISO_Left_Tab => self.move_clipboard_focus(-1),
                Keysym::Down => self.move_clipboard_focus(1),
                Keysym::Tab => self.move_clipboard_focus(if self.modifiers.shift { -1 } else { 1 }),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    if let Some(action) = self.clip_popover.as_ref().and_then(|panel| panel.focus) {
                        self.clipboard_action(action);
                    }
                }
                symbol @ (Keysym::_1 | Keysym::_2 | Keysym::_3 | Keysym::_4)
                    if !self.modifiers.ctrl && !self.modifiers.alt && !self.modifiers.logo =>
                {
                    self.use_clipboard_entry((symbol.raw() - Keysym::_1.raw()) as usize);
                }
                _ => {}
            }
            return;
        }
        if self.calendar.as_ref().is_some_and(|panel| !panel.closing) {
            self.calendar_key(event.keysym);
            return;
        }
        // The drawer takes Escape before the launcher: it is the newer surface
        // and, unlike the launcher, holds keyboard focus. On the AI tab it also
        // owns the prompt field, so printable keys and Backspace edit it.
        if let Some(drawer) = &self.drawer {
            if drawer.closing {
                return;
            }
            if event.keysym == Keysym::Escape {
                self.close_drawer();
                eprintln!("smart centre closing");
                return;
            }
            if drawer.tab != chrome::DrawerTab::Ai
                || drawer.focus != Some(DrawerAction::AiFocus)
                || matches!(
                    event.keysym,
                    Keysym::Tab | Keysym::ISO_Left_Tab | Keysym::Up | Keysym::Down
                )
            {
                self.drawer_key(event.keysym, qh);
                return;
            }
            use aurora_text::Movement;
            let redraw = match event.keysym {
                Keysym::Return | Keysym::KP_Enter => {
                    let prompt = self.ai.input.text().to_string();
                    self.submit_ai(prompt);
                    return;
                }
                Keysym::BackSpace => self.ai.input.backspace(),
                Keysym::Delete => self.ai.input.delete_forward(),
                Keysym::Left | Keysym::Right | Keysym::Home | Keysym::End => {
                    let movement = match event.keysym {
                        Keysym::Left => Movement::Left,
                        Keysym::Right => Movement::Right,
                        Keysym::Home => Movement::Home,
                        _ => Movement::End,
                    };
                    self.ai.input.move_caret(movement, self.modifiers.shift);
                    true
                }
                Keysym::a | Keysym::A if self.modifiers.ctrl => {
                    self.ai.input.select_all();
                    true
                }
                _ if !self.modifiers.ctrl && !self.modifiers.alt && !self.modifiers.logo => {
                    event.utf8.as_deref().is_some_and(|text| {
                        !text.is_empty()
                            && text.chars().all(|character| !character.is_control())
                            && self.ai.input.insert_str(text)
                    })
                }
                _ => false,
            };
            if redraw {
                self.request_ai_history();
                if let Err(error) = self.draw_drawer() {
                    eprintln!("drawer draw failed: {error:?}");
                }
            }
            return;
        }
        if self
            .launcher
            .as_ref()
            .is_some_and(|launcher| launcher.closing)
        {
            return;
        }

        match self.launcher.as_ref().map(|launcher| launcher.mode) {
            Some(OverlayMode::Apps) => self.launcher_key(event, qh),
            None => {
                if let Some(d) = self.desktop.as_mut().filter(|d| d.focused) {
                    for path in d.key(event.keysym, self.modifiers) {
                        self.open_path(&path);
                    }
                }
            }
            _ if event.keysym == Keysym::Escape => self.close_launcher(),
            _ => {}
        }
    }
}
