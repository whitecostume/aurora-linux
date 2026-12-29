use super::*;
const LEAVE_DELAY: Duration = Duration::from_millis(180);
#[derive(PartialEq, Eq)]
struct WindowRow {
    id: u64,
    active: bool,
    minimized: bool,
    workspace: u32,
    title: String,
    ordinal: Option<usize>,
}

impl WindowRow {
    fn meta(&self) -> String {
        if self.minimized {
            l10n::t(l10n::Key::DockMinimized)
        } else {
            l10n::one(
                l10n::Key::DockWorkspace,
                count_label(self.workspace as usize + 1),
            )
        }
    }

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
                    active: window.active,
                    minimized: window.minimized,
                    workspace: window.workspace,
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
    anim: Option<OrgAuroraSurfaceAnimV1>,
    region: Region,
    configured: bool,
}

impl Drop for WindowPanel {
    fn drop(&mut self) {
        Shell::destroy_surface_anim(self.anim.take());
        Shell::destroy_overlay_acrylic(self.acrylic.take());
    }
}

use aurora_common::{ipc::DockPreview, settings::DockPosition};
use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Preview,
    Menu,
    TrashMenu,
    Expose,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Target {
    Window(u64),
    Close(u64),
    Show,
    New,
    Pin,
    Quit,
    OpenTrash,
    EmptyTrash,
}

struct Tile {
    card: Region,
    shot: Option<Region>,
    dismiss: Region,
    title: Region,
    check: Region,
    meta: Region,
}
struct PanelLayout {
    region: Region,
    columns: usize,
    capacity: usize,
    tiles: Vec<Tile>,
    actions: Vec<(Target, Region, Region)>,
    heading: Option<(Region, Region, Region)>,
    divider: Option<Region>,
}
impl Mode {
    fn radius(self) -> f32 {
        match self {
            Self::Preview => 16.,
            Self::Menu | Self::TrashMenu => 13.,
            Self::Expose => 0.,
        }
    }
}

struct PanelMetrics {
    header: [i32; 3],
    meta: Vec<i32>,
    scale: f32,
}

fn meta_style() -> TextStyle {
    TextStyle::new(10., 18., "Inter")
}

// dock-v2.css .dock-panel, .instances, .instance .activate and .dismiss.
// Keep the header and action footer stationary while paging whole grid rows.
fn panel_layout(
    mode: Mode,
    size: (u32, u32),
    dock: &chrome::DockLayout,
    cell: Region,
    offset: usize,
    metrics: &PanelMetrics,
) -> PanelLayout {
    let count = metrics.meta.len();
    let header = metrics.header;
    let (sw, sh) = (size.0 as i32, size.1 as i32);
    let bottom = dock.edge == DockPosition::Bottom;
    let menu = mode == Mode::Menu;
    let expose = mode == Mode::Expose;
    let (columns, tile, shot, gap, pad, extra) = match mode {
        Mode::Menu | Mode::TrashMenu => (1, 262, 0, 2, 7, 139),
        Mode::Preview => (
            if bottom {
                ((sw - 42) / 242).clamp(1, 4) as usize
            } else {
                1
            },
            234,
            134,
            8,
            11,
            34,
        ),
        Mode::Expose if sw < 940 || sh < 700 => (2, 290, 160, 22, 4, 58),
        Mode::Expose if count > 4 && sw >= 1262 => (3, 382, 208, 22, 4, 58),
        Mode::Expose => (2, 436, 265, 22, 4, 58),
    };
    let columns = columns.min(count.max(1));
    let tile = if expose {
        tile.min(((sw - 72 - gap * (columns as i32 - 1)) / columns as i32).max(1))
    } else {
        tile
    };
    let height = if menu {
        34
    } else {
        shot + 5 + if expose { 36 } else { 30 }
    };
    let width = if expose {
        sw
    } else {
        2 * pad + (tile + gap) * columns as i32 - gap
    };
    // Chromium snaps each 1px CSS border down to physical pixels. The menu
    // has two outer borders and one footer rule. Round their combined extents
    // only once, as place() uses offsetHeight and the grid fills the remainder.
    let scale = metrics.scale.max(1.);
    let loss = if menu { 1. - scale.floor() / scale } else { 0. };
    let outer_loss = (2. * loss).round() as i32;
    let total_loss = (3. * loss).round() as i32;
    let extra = extra - total_loss;
    let max_h = if expose {
        sh - 160
    } else if bottom {
        sh - dock.pill.height as i32 - 70
    } else {
        sh - 60
    };
    let lines =
        ((max_h - if expose { 0 } else { 2 * pad + extra } + gap) / (height + gap)).max(1) as usize;
    let shown = (lines * columns).min(count.saturating_sub(offset).max(1));
    let h = if expose {
        sh - 32
    } else {
        2 * pad + extra + shown.div_ceil(columns) as i32 * (height + gap) - gap
    };
    let (ox, oy) = dock.origin;
    let center = |start: f64, len: f64| (start + len / 2.).round() as i32;
    let (x, y) = if expose {
        (0, 32)
    } else {
        let x = match dock.edge {
            DockPosition::Left => ox + (dock.pill.x + dock.pill.width) as i32 + 10,
            DockPosition::Right => ox + dock.pill.x as i32 - 10 - width,
            DockPosition::Bottom => ox + center(cell.x, cell.width) - width / 2,
        };
        let y = if bottom {
            oy + dock.pill.y as i32 - 10 - h
        } else {
            oy + center(cell.y, cell.height) - h / 2
        };
        (
            x.clamp(14, (sw - width - 14).max(14)),
            y.clamp(46, (sh - h - 14).max(46)),
        )
    };
    // The row's top includes both the Dock and the panel border on side
    // rails. A clamped or bottom-anchored panel only has the latter.
    let top_loss = if !bottom && y > 46 && y < sh - h - 14 {
        outer_loss
    } else {
        0
    };
    let inset = if expose { 32. } else { pad as f32 };
    let mut root = E::column()
        .size(width as f32, h as f32)
        .padding(
            inset - top_loss as f32,
            inset - outer_loss as f32,
            inset,
            inset,
        )
        .gap(if expose {
            24.
        } else if menu {
            5.
        } else {
            8.
        })
        .justify_content(LayoutJustify::CENTER);
    if !menu {
        let icon = if expose { 30. } else { 22. };
        let mut top = E::row()
            .h(icon + 4.)
            .px(4.)
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .gap(if expose { 10. } else { 8. })
            .child(E::box_().name("icon").size(icon, icon).flex_shrink(0.))
            .child(E::box_().name("app").size(header[0] as f32, icon))
            .child(
                E::box_()
                    .name("count")
                    .size(header[1] as f32, icon)
                    .flex_shrink(0.),
            );
        if !expose {
            top = top.child(E::box_().flex_1()).child(
                E::box_()
                    .name("show")
                    .size((header[2] + 12).min(130) as f32, 22.)
                    .flex_shrink(0.),
            );
        }
        root = root.child(top);
    }
    // At 800 px tall the two 306 px rows fit, but have only 6 px of focus gutter.
    let gutter = (max_h - shown.div_ceil(columns) as i32 * (height + gap) + gap).clamp(0, 8);
    let mut grid = E::column()
        .gap(gap as f32)
        .py(if expose { gutter as f32 / 2. } else { 0. });
    for line in (0..shown).step_by(columns) {
        let mut row = E::row().h(height as f32).gap(gap as f32);
        if expose {
            row = row.justify_content(LayoutJustify::CENTER);
        }
        for i in line..shown.min(line + columns) {
            let mut card = E::column()
                .name(format!("card{i}"))
                .size((tile + outer_loss) as f32, height as f32)
                .padding(
                    if menu { 0. } else { 5. },
                    if menu { 34. } else { 5. },
                    0.,
                    if menu { 4. } else { 5. },
                );
            if !menu {
                card = card.child(E::box_().name(format!("shot{i}")).h(shot as f32));
            }
            let dim = if expose { 28. } else { 24. };
            let inset = if expose {
                12.
            } else if menu {
                5.
            } else {
                10.
            };
            card = card
                .child(
                    E::row()
                        .flex_1()
                        .align_items(LayoutAlignItems::CENTER)
                        .gap(6.)
                        .px(if expose { 10. } else { 5. })
                        .child(
                            E::box_()
                                .name(format!("check{i}"))
                                .size(14., 18.)
                                .flex_shrink(0.),
                        )
                        .child(E::box_().name(format!("title{i}")).flex_1().h(18.))
                        .child(
                            E::box_()
                                .name(format!("meta{i}"))
                                .size(
                                    metrics.meta.get(offset + i).copied().unwrap_or_default()
                                        as f32,
                                    18.,
                                )
                                .flex_shrink(0.),
                        ),
                )
                .child(
                    E::row()
                        .absolute()
                        .inset_all(0.)
                        // Snap the right inset independently of the rounded row width.
                        .size(tile as f32, height as f32)
                        .p(inset)
                        .justify_content(LayoutJustify::END)
                        .child(E::box_().name(format!("close{i}")).size(dim, dim)),
                );
            row = row.child(card);
        }
        grid = grid.child(row);
    }
    root = root.child(grid);
    if menu {
        let mut footer = E::column()
            .child(E::box_().name("line").h(1.))
            .child(E::box_().h((5 - (total_loss - top_loss)) as f32));
        for i in 0..4 {
            footer = footer.child(
                E::row()
                    .name(format!("action{i}"))
                    .h(32.)
                    .px(12.)
                    .child(E::box_().name(format!("caption{i}")).flex_1()),
            );
        }
        root = root.child(footer);
    }
    let tree = layout_to_scene(root, width, h, None);
    let rect = |name: &str| {
        let b = tree.rect(name).expect("named Dock panel element");
        Region::new(b.left, b.top, b.right - b.left, b.bottom - b.top)
    };
    let tiles = (0..shown)
        .map(|i| Tile {
            card: rect(&format!("card{i}")),
            shot: (!menu).then(|| rect(&format!("shot{i}"))),
            dismiss: rect(&format!("close{i}")),
            check: rect(&format!("check{i}")),
            title: rect(&format!("title{i}")),
            meta: rect(&format!("meta{i}")),
        })
        .collect();
    let actions = match mode {
        Mode::Menu => [Target::Show, Target::New, Target::Pin, Target::Quit]
            .into_iter()
            .enumerate()
            .map(|(i, t)| (t, rect(&format!("action{i}")), rect(&format!("caption{i}"))))
            .collect(),
        Mode::TrashMenu => vec![],
        Mode::Preview => vec![(Target::Show, rect("show"), rect("show"))],
        Mode::Expose => vec![],
    };
    PanelLayout {
        region: Region::new(x, y, width, h),
        columns,
        capacity: lines * columns,
        tiles,
        actions,
        heading: (!menu).then(|| (rect("icon"), rect("app"), rect("count"))),
        divider: menu.then(|| rect("line")),
    }
}

// dock-v2.css `.dock-panel.dock-actions`: 13 px radius, 6 px padding (+ 1 px
// border), 32 px action rows with 12 px horizontal padding, anchored 10 px from
// the Dock inner edge and centered on the Trash icon cell.
fn trash_menu_layout(
    size: (u32, u32),
    dock: &chrome::DockLayout,
    cell: Region,
    max_label_width: i32,
) -> PanelLayout {
    const PAD: i32 = 7;
    const ROW_H: i32 = 32;
    let (sw, sh) = (size.0 as i32, size.1 as i32);
    let bottom = dock.edge == DockPosition::Bottom;
    let width = (max_label_width + 24 + 2 * PAD).clamp(184, 276);
    let h = 2 * PAD + 2 * ROW_H;
    let (ox, oy) = dock.origin;
    let center = |start: f64, len: f64| (start + len / 2.).round() as i32;
    let x = match dock.edge {
        DockPosition::Left => ox + (dock.pill.x + dock.pill.width) as i32 + 10,
        DockPosition::Right => ox + dock.pill.x as i32 - 10 - width,
        DockPosition::Bottom => ox + center(cell.x, cell.width) - width / 2,
    };
    let y = if bottom {
        oy + dock.pill.y as i32 - 10 - h
    } else {
        oy + center(cell.y, cell.height) - h / 2
    };
    let (x, y) = (
        x.clamp(14, (sw - width - 14).max(14)),
        y.clamp(46, (sh - h - 14).max(46)),
    );
    let mut root = E::column().size(width as f32, h as f32).p(PAD as f32);
    for i in 0..2 {
        root = root.child(
            E::row()
                .name(format!("action{i}"))
                .h(ROW_H as f32)
                .px(12.)
                .child(E::box_().name(format!("caption{i}")).flex_1()),
        );
    }
    let tree = layout_to_scene(root, width, h, None);
    let rect = |name: &str| {
        let b = tree.rect(name).expect("named Trash menu element");
        Region::new(b.left, b.top, b.right - b.left, b.bottom - b.top)
    };
    let actions = [Target::OpenTrash, Target::EmptyTrash]
        .into_iter()
        .enumerate()
        .map(|(i, t)| (t, rect(&format!("action{i}")), rect(&format!("caption{i}"))))
        .collect();
    PanelLayout {
        region: Region::new(x, y, width, h),
        columns: 1,
        capacity: 0,
        tiles: vec![],
        actions,
        heading: None,
        divider: None,
    }
}

pub(super) struct DockWindows {
    app_id: String,
    output: wl_output::WlOutput,
    action: DockAction,
    cell: Region,
    size: (u32, u32),
    mode: Mode,
    pinned: bool,
    trash_has_items: bool,
    rows: Vec<WindowRow>,
    rows_dirty: bool,
    list: WindowPanel,
    layout: PanelLayout,
    scroll_steps: aurora_ui::app::ScrollSteps,
    offset: usize,
    leave_at: Option<Instant>,
    selected: Option<Target>,
    keyboard: bool,
    return_focus: bool,
}
impl DockWindows {
    pub(super) fn on_output(&self, output: &wl_output::WlOutput) -> bool {
        &self.output == output
    }
    pub(super) fn exposing(&self, output: &wl_output::WlOutput) -> bool {
        self.on_output(output) && self.mode == Mode::Expose
    }
    pub(super) fn matches(&self, surface: &wl_surface::WlSurface) -> bool {
        self.list.surface.wl_surface() == surface
    }
    pub(super) fn leave_delay(&self, now: Instant) -> Option<Duration> {
        self.leave_at.map(|at| at.saturating_duration_since(now))
    }
    fn enabled(&self, t: Target) -> bool {
        match t {
            Target::EmptyTrash => self.trash_has_items,
            Target::Show | Target::Quit => !self.rows.is_empty(),
            _ => true,
        }
    }
    fn hit(&self, (x, y): (f64, f64)) -> Option<Target> {
        for (tile, row) in self
            .layout
            .tiles
            .iter()
            .zip(self.rows.iter().skip(self.offset))
        {
            if tile.dismiss.contains(x, y) {
                return Some(Target::Close(row.id));
            }
            if tile.card.contains(x, y) {
                return Some(Target::Window(row.id));
            }
        }
        self.layout
            .actions
            .iter()
            .find(|(t, r, _)| self.enabled(*t) && r.contains(x, y))
            .map(|a| a.0)
    }
    fn max_offset(&self) -> usize {
        let cols = self.layout.columns;
        self.rows
            .len()
            .saturating_sub(self.layout.capacity)
            .div_ceil(cols)
            * cols
    }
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
        prev_origin: Option<(f64, f64)>,
        mode: Mode,
        keyboard: bool,
        qh: &QueueHandle<Self>,
    ) -> Result<WindowPanel> {
        let pool = SlotPool::new((region.width * region.height * 4.0) as usize, &self.shm)?;
        let surface = self.create_layer_surface(
            qh,
            Layer::Overlay,
            Some(if mode == Mode::Expose {
                "aurora-app-expose"
            } else {
                "aurora-dock-window-list"
            }),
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
            f64::from(mode.radius()),
        );
        let anim = (!self.settings.reduce_motion)
            .then(|| self.create_surface_anim(surface.wl_surface(), AnimTarget::DockPanel, qh))
            .flatten();
        if let Some(a) = anim.as_ref() {
            let (ax, ay) = if mode == Mode::Expose {
                (0.5, 0.5)
            } else {
                match self.settings.dock.position {
                    aurora_common::settings::DockPosition::Left => (0.0, 0.5),
                    aurora_common::settings::DockPosition::Right => (1.0, 0.5),
                    aurora_common::settings::DockPosition::Bottom => (0.5, 1.0),
                }
            };
            let (curve, opacity_ms, from_scale) = if mode == Mode::Expose {
                (AnimCurve::SpringFluid, 200, 0.96)
            } else {
                (AnimCurve::SpringSnappy, 120, 0.94)
            };
            let (dx, dy, from_scale, from_opacity) =
                if let Some((px, py)) = prev_origin.filter(|_| mode == Mode::Preview) {
                    (
                        (px - region.x).clamp(-320.0, 320.0),
                        (py - region.y).clamp(-320.0, 320.0),
                        0.98,
                        0.85,
                    )
                } else {
                    (0.0, 0.0, from_scale, 0.0)
                };
            a.set_from_transform(dx, dy, from_scale, from_scale, ax, ay);
            a.set_from_opacity(from_opacity);
            a.animate_transform(0., 0., 1., 1., ax, ay, curve, 0);
            a.animate_opacity(1., AnimCurve::EaseStandard, opacity_ms);
            if a.version() >= 2 && prev_origin.is_none() {
                a.set_from_blur_strength(0.);
                a.animate_blur_strength(1., AnimCurve::EaseStandard, opacity_ms);
            }
        }
        surface.commit();
        Ok(WindowPanel {
            anim,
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

    /// Open or toggle App Exposé for `app_id` on `output_index` (UF37 3-finger swipe down).
    pub(super) fn toggle_app_expose_for_gesture(
        &mut self,
        output_index: u32,
        app_id: &str,
        qh: &QueueHandle<Self>,
    ) {
        if self
            .dock_windows
            .as_ref()
            .is_some_and(|m| m.mode == Mode::Expose)
        {
            self.close_dock_windows();
            return;
        }
        let Some(dock_index) = self
            .docks
            .iter()
            .position(|d| self.output_index(&d.output) == output_index)
            .or_else(|| (!self.docks.is_empty()).then_some(0))
        else {
            return;
        };
        let canonical_target = chrome::canonical_app_id(app_id);
        let target = self.docks[dock_index]
            .regions
            .iter()
            .find(|(_, action)| {
                self.dock_app_id(*action)
                    .is_some_and(|id| chrome::canonical_app_id(id) == canonical_target)
            })
            .copied();
        if let Some((cell, action)) = target
            && let Err(err) = self.open_panel(dock_index, action, cell, Mode::Expose, true, qh)
        {
            eprintln!("app expose gesture open failed: {err:#}");
        }
    }

    pub(super) fn close_dock_windows(&mut self) {
        self.dock_hover_at = None;
        for dock in &mut self.docks {
            if dock.keyboard.is_some() {
                dock.set_keyboard(None);
                self.dirty = true;
            }
        }
        if let Some(menu) = self.dock_windows.take() {
            if menu.mode != Mode::TrashMenu {
                self.queue_command(ShellCommand::SetDockPreviews {
                    output: self.output_index(&menu.output),
                    app_id: menu.app_id,
                    previews: vec![],
                });
            }
            self.dirty = true;
        }
    }
    pub(super) fn dock_window_hover(
        &mut self,
        index: usize,
        position: Option<(f64, f64)>,
        _qh: &QueueHandle<Self>,
    ) {
        self.update_dock_hover(index, position);
        if self.docks.iter().any(|d| d.keyboard.is_some()) {
            return;
        }
        let dock = &self.docks[index];
        let hit = position
            .and_then(|(x, y)| dock.regions.iter().find(|(r, _)| r.contains(x, y)).copied());
        if let Some(menu) = self.dock_windows.as_mut() {
            if menu.pinned {
                return;
            }
            if menu.output == dock.output && hit.is_some_and(|(_, a)| a == menu.action) {
                menu.leave_at = None;
                self.dock_hover_at = None;
                return;
            }
            menu.leave_at
                .get_or_insert_with(|| Instant::now() + LEAVE_DELAY);
        }
        let Some((cell, action)) = hit.filter(|(_, a)| {
            self.dock_app_id(*a)
                .is_some_and(|id| self.app_windows(id).nth(1).is_some())
        }) else {
            self.dock_hover_at = None;
            return;
        };
        if !self
            .dock_hover_at
            .as_ref()
            .is_some_and(|(_, out, a, r)| out == &dock.output && *a == action && *r == cell)
        {
            self.dock_hover_at = Some((
                Instant::now() + Duration::from_millis(300),
                dock.output.clone(),
                action,
                cell,
            ));
        }
    }
    pub(super) fn dock_press(
        &mut self,
        index: usize,
        action: DockAction,
        cell: Region,
        button: u32,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        if button == 0x111 && action == DockAction::Trash {
            if self
                .dock_windows
                .as_ref()
                .is_some_and(|m| m.output == self.docks[index].output && m.mode == Mode::TrashMenu)
            {
                self.play_sound(aurora_common::ipc::SoundEvent::MenuClose, None);
                self.close_dock_windows();
                return Ok(());
            }
            self.play_sound(aurora_common::ipc::SoundEvent::MenuOpen, None);
            return self.open_trash_menu(index, cell, qh);
        }
        if button == 0x111 && self.dock_app_id(action).is_some() {
            self.play_sound(aurora_common::ipc::SoundEvent::MenuOpen, None);
            return self.open_panel(index, action, cell, Mode::Menu, true, qh);
        }
        if button != 0x110 {
            return Ok(());
        }
        self.play_sound(aurora_common::ipc::SoundEvent::ButtonClick, None);
        if let Some(menu) = self.dock_windows.as_mut().filter(|m| {
            m.output == self.docks[index].output && m.action == action && m.mode == Mode::Preview
        }) {
            if menu.pinned {
                self.close_dock_windows();
            } else {
                menu.pinned = true;
                menu.leave_at = None;
                menu.list
                    .surface
                    .set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
                menu.list.surface.commit();
            }
        } else if self
            .dock_app_id(action)
            .is_some_and(|id| self.app_windows(id).nth(1).is_some())
        {
            self.open_panel(index, action, cell, Mode::Preview, true, qh)?;
        } else {
            self.close_dock_windows();
            self.activate_dock(action, index, qh);
        }
        Ok(())
    }
    fn panel_metrics(
        &self,
        id: &str,
        rows: &[WindowRow],
        mode: Mode,
        output: &wl_output::WlOutput,
    ) -> PanelMetrics {
        // wl_output.scale is integral. Compare long sides so rotated modes
        // also recover the fractional ratio from xdg-output's logical size.
        let scale = self
            .output_state
            .info(output)
            .and_then(|info| {
                let (w, h) = info.logical_size?;
                let (pw, ph) = info.modes.iter().find(|m| m.current)?.dimensions;
                Some(pw.max(ph) as f32 / w.max(h).max(1) as f32)
            })
            .unwrap_or(1.);
        let measure =
            |s: &str, style| self.ribbon_text.engine().measure_styled(s, style).ceil() as i32;
        let small = TextStyle::new(11., 18., "Inter");
        PanelMetrics {
            scale,
            meta: rows
                .iter()
                .map(|row| measure(&row.meta(), meta_style()))
                .collect(),
            header: [
                measure(&self.dock_app_name(id), heading_style(mode)),
                measure(&count_label(rows.len()), small),
                measure(&l10n::t(l10n::Key::DockShowAll), small),
            ],
        }
    }
    fn open_panel(
        &mut self,
        index: usize,
        action: DockAction,
        cell: Region,
        mode: Mode,
        pinned: bool,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        let prev_origin = self
            .dock_windows
            .as_ref()
            .filter(|m| {
                mode == Mode::Preview
                    && m.mode == Mode::Preview
                    && m.output == self.docks[index].output
                    && m.action != action
            })
            .map(|m| (m.layout.region.x, m.layout.region.y));
        let return_focus = self.docks[index].keyboard == Some(action)
            || self
                .dock_windows
                .as_ref()
                .is_some_and(|m| mode == Mode::Expose && m.return_focus);
        self.close_dock_windows();
        let Some(app_id) = self.dock_app_id(action).map(str::to_owned) else {
            return Ok(());
        };
        let rows = self.dock_window_rows(&app_id);
        let dock = &self.docks[index];
        if (rows.is_empty() && mode != Mode::Menu)
            || self.clip_locked
            || self.output_is_fullscreen(&dock.output)
            || self.app_menu.is_some()
            || self.launcher.is_some()
            || self.drawer.is_some()
            || self.session_menu.is_some()
        {
            return Ok(());
        }
        let size = dock.size;
        let output = dock.output.clone();
        let layout = panel_layout(
            mode,
            size,
            &dock.layout,
            cell,
            0,
            &self.panel_metrics(&app_id, &rows, mode, &output),
        );
        let list = self.new_window_panel(&output, layout.region, prev_origin, mode, pinned, qh)?;
        let selected = pinned.then(|| rows.first().map_or(Target::New, |r| Target::Window(r.id)));
        self.dock_windows = Some(DockWindows {
            app_id,
            output,
            action,
            cell,
            size,
            mode,
            pinned,
            trash_has_items: false,
            rows,
            rows_dirty: false,
            list,
            layout,
            scroll_steps: Default::default(),
            offset: 0,
            leave_at: None,
            selected,
            keyboard: return_focus,
            return_focus,
        });
        self.publish_previews();
        self.dirty = true;
        Ok(())
    }
    fn open_trash_menu(
        &mut self,
        index: usize,
        cell: Region,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        let return_focus = self.docks[index].keyboard == Some(DockAction::Trash);
        self.close_dock_windows();
        let dock = &self.docks[index];
        if self.clip_locked
            || self.output_is_fullscreen(&dock.output)
            || self.app_menu.is_some()
            || self.launcher.is_some()
            || self.drawer.is_some()
            || self.session_menu.is_some()
        {
            return Ok(());
        }
        let body = TextStyle::new(12., 18., "Inter");
        let label_width = [l10n::Key::AppMenuOpen, l10n::Key::DockEmptyTrash]
            .into_iter()
            .map(|key| {
                self.ribbon_text
                    .engine()
                    .measure_styled(&l10n::t(key), body)
                    .ceil() as i32
            })
            .max()
            .unwrap_or(120);
        let size = dock.size;
        let output = dock.output.clone();
        let layout = trash_menu_layout(size, &dock.layout, cell, label_width);
        let list =
            self.new_window_panel(&output, layout.region, None, Mode::TrashMenu, true, qh)?;
        let trash_has_items = dock::trash_has_items();
        self.dock_windows = Some(DockWindows {
            app_id: String::new(),
            output,
            action: DockAction::Trash,
            cell,
            size,
            mode: Mode::TrashMenu,
            pinned: true,
            trash_has_items,
            rows: vec![],
            rows_dirty: false,
            list,
            layout,
            scroll_steps: Default::default(),
            offset: 0,
            leave_at: None,
            selected: return_focus.then_some(Target::OpenTrash),
            keyboard: return_focus,
            return_focus,
        });
        self.dirty = true;
        Ok(())
    }
    fn publish_previews(&mut self) {
        let Some(menu) = self
            .dock_windows
            .as_ref()
            .filter(|m| !matches!(m.mode, Mode::Menu | Mode::TrashMenu))
        else {
            return;
        };
        let bounds = |r: Region| [r.x as i32, r.y as i32, r.width as i32, r.height as i32];
        let previews = menu
            .layout
            .tiles
            .iter()
            .zip(menu.rows.iter().skip(menu.offset))
            .filter_map(|(t, r)| {
                Some(DockPreview {
                    id: r.id,
                    shot: bounds(t.shot?),
                    dismiss: bounds(t.dismiss),
                })
            })
            .collect();
        let output = self.output_index(&menu.output);
        let app_id = menu.app_id.clone();
        let expose = menu.mode == Mode::Expose;
        self.queue_command(ShellCommand::SetDockPreviews {
            output,
            app_id: app_id.clone(),
            previews,
        });
        if expose {
            self.queue_command(ShellCommand::AppExpose { app_id });
        }
    }
    pub(super) fn invalidate_dock_window_rows(&mut self) {
        if let Some(menu) = self.dock_windows.as_mut() {
            menu.rows_dirty = true;
        }
    }
    pub(super) fn tick_dock_windows(&mut self, now: Instant, qh: &QueueHandle<Self>) -> Result<()> {
        if self
            .docks
            .iter()
            .any(|d| d.keyboard.is_some() && !self.can_focus_dock(&d.output))
        {
            self.close_dock_windows();
        }
        if self
            .dock_hover_at
            .as_ref()
            .is_some_and(|(at, ..)| now >= *at)
            && let Some((_, output, action, cell)) = self.dock_hover_at.take()
            && let Some(index) = self.docks.iter().position(|d| {
                d.output == output && d.hover == Some(action) && d.regions.contains(&(cell, action))
            })
            && self
                .dock_app_id(action)
                .is_some_and(|id| self.app_windows(id).nth(1).is_some())
        {
            self.open_panel(index, action, cell, Mode::Preview, false, qh)?;
        }
        let Some(menu) = self.dock_windows.as_ref() else {
            return Ok(());
        };
        let valid_source = self.docks.iter().any(|dock| {
            dock.output == menu.output
                && !self.output_is_fullscreen(&dock.output)
                && dock.size == menu.size
                && dock.regions.iter().any(|(cell, action)| {
                    *cell == menu.cell
                        && *action == menu.action
                        && (menu.mode == Mode::TrashMenu
                            || self.dock_app_id(*action) == Some(menu.app_id.as_str()))
                })
        });
        if !valid_source
            || self.clip_locked
            || self.launcher.is_some()
            || self.drawer.is_some()
            || self.app_menu.is_some()
            || self.session_menu.is_some()
        {
            self.close_dock_windows();
            return Ok(());
        }
        if menu.leave_at.is_some_and(|leave_at| now >= leave_at) {
            let next = self.dock_hover_at.take();
            self.close_dock_windows();
            self.dock_hover_at = next;
            return Ok(());
        }
        if !menu.rows_dirty || menu.mode == Mode::TrashMenu {
            return Ok(());
        }
        let rows = self.dock_window_rows(&menu.app_id);
        if rows.is_empty() && !menu.rows.is_empty() {
            self.close_dock_windows();
            return Ok(());
        }
        let metrics = self.panel_metrics(&menu.app_id, &rows, menu.mode, &menu.output);
        let menu = self.dock_windows.as_mut().unwrap();
        menu.rows_dirty = false;
        menu.rows = rows;
        let dock = self.docks.iter().find(|d| d.output == menu.output).unwrap();
        let layout = |offset| {
            panel_layout(
                menu.mode,
                menu.size,
                &dock.layout,
                menu.cell,
                offset,
                &metrics,
            )
        };
        menu.layout = layout(0);
        menu.offset =
            menu.offset.min(menu.max_offset()) / menu.layout.columns * menu.layout.columns;
        if menu.offset > 0 {
            menu.layout = layout(menu.offset);
        }
        if let Some(Target::Window(id) | Target::Close(id)) = menu.selected
            && !menu.rows.iter().any(|r| r.id == id)
        {
            menu.selected = menu
                .keyboard
                .then(|| Target::Window(menu.rows[menu.offset].id));
        }
        let region = menu.layout.region;
        if region != menu.list.region {
            menu.list.region = region;
            menu.list
                .surface
                .set_margin(region.y as i32, 0, 0, region.x as i32);
            menu.list
                .surface
                .set_size(region.width as u32, region.height as u32);
            if let Some(a) = &menu.list.acrylic {
                a.set_region(0., 0., region.width, region.height);
            }
        }
        self.publish_previews();
        self.dirty = true;
        Ok(())
    }
    pub(super) fn configure_dock_windows(&mut self, surface: &wl_surface::WlSurface) -> bool {
        if let Some(menu) = self.dock_windows.as_mut().filter(|m| m.matches(surface)) {
            menu.list.configured = true;
            self.dirty = true;
            return true;
        }
        false
    }

    fn panel_action(&mut self, t: Target, qh: &QueueHandle<Self>) {
        let Some(m) = self.dock_windows.as_ref() else {
            return;
        };
        if !m.enabled(t) {
            return;
        }
        let app = m.app_id.clone();
        match t {
            Target::Show => {
                let Some(index) = self.docks.iter().position(|d| d.output == m.output) else {
                    return;
                };
                if let Err(err) = self.open_panel(index, m.action, m.cell, Mode::Expose, true, qh) {
                    eprintln!("App Exposé: {err:#}");
                }
            }
            Target::Close(id) => self.queue_command(ShellCommand::Close { id }),
            Target::Window(id) => {
                self.close_dock_windows();
                self.queue_command(ShellCommand::Activate { id });
            }
            Target::New => {
                self.close_dock_windows();
                self.spawn_app_id(&app);
            }
            Target::Pin => {
                self.close_dock_windows();
                self.toggle_pin(app);
            }
            Target::Quit => {
                self.close_dock_windows();
                self.quit_app(&app);
            }
            Target::OpenTrash => {
                self.play_sound(aurora_common::ipc::SoundEvent::ButtonClick, None);
                self.close_dock_windows();
                self.launch_files(true);
            }
            Target::EmptyTrash => {
                self.close_dock_windows();
                let report = aurora_files_core::ops::empty_trash();
                if !report.done.is_empty() {
                    self.play_sound(aurora_common::ipc::SoundEvent::TrashEmpty, None);
                }
                if !report.failed.is_empty() {
                    self.play_sound(aurora_common::ipc::SoundEvent::Error, None);
                    self.show_notification(
                        l10n::t(l10n::Key::DockTrash),
                        l10n::t(l10n::Key::DesktopFailed),
                        qh,
                    );
                }
                for idx in 0..self.docks.len() {
                    if let Err(err) = self.draw_dock(idx) {
                        eprintln!("dock redraw after empty trash failed: {err:?}");
                    }
                }
            }
        }
    }
    pub(super) fn dock_windows_pointer(&mut self, event: &PointerEvent, qh: &QueueHandle<Self>) {
        let Some(m) = self.dock_windows.as_mut() else {
            return;
        };
        let hit = m.hit(event.position);
        match event.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                self.dock_hover_at = None;
                m.leave_at = None;
                self.dirty |= m.selected != hit || m.keyboard;
                m.selected = hit;
                m.keyboard = false;
            }
            PointerEventKind::Leave { .. } => {
                if !m.pinned {
                    m.leave_at = Some(Instant::now() + LEAVE_DELAY);
                }
                if !m.keyboard {
                    m.selected = None;
                    self.dirty = true;
                }
            }
            PointerEventKind::Axis { vertical, .. } => {
                let steps = m.scroll_steps.rows(vertical, 1);
                if steps != 0 {
                    m.offset = m
                        .offset
                        .saturating_add_signed(steps as isize * m.layout.columns as isize)
                        .min(m.max_offset());
                    m.rows_dirty = true;
                    m.selected = None;
                }
            }
            PointerEventKind::Press { button: 0x110, .. } => {
                if let Some(t) = hit {
                    self.panel_action(t, qh);
                } else if m.mode == Mode::Expose {
                    self.close_dock_windows();
                }
            }
            PointerEventKind::Press { button: 0x112, .. } => {
                if let Some(Target::Window(id) | Target::Close(id)) = hit {
                    self.panel_action(Target::Close(id), qh);
                }
            }
            _ => {}
        }
    }
    fn can_focus_dock(&self, output: &wl_output::WlOutput) -> bool {
        !self.clip_locked
            && !self.output_is_fullscreen(output)
            && self.launcher.is_none()
            && self.drawer.is_none()
            && self.app_menu.is_none()
            && self.session_menu.is_none()
            && self.calendar.is_none()
            && self.clip_popover.is_none()
            && self.ai.modal.is_none()
            && self.tray.popup.is_none()
    }

    pub(super) fn focus_dock(&mut self, output: u32, restore: Option<DockAction>) {
        self.close_dock_windows();
        let Some(index) = self.docks.iter().position(|d| {
            d.output_index == output && d.configured && self.can_focus_dock(&d.output)
        }) else {
            return;
        };
        let dock = &mut self.docks[index];
        if let Some((_, action)) = dock
            .regions
            .iter()
            .find(|(_, action)| {
                restore.map_or(
                    matches!(action, DockAction::App(_) | DockAction::Settings),
                    |old| *action == old,
                )
            })
            .copied()
        {
            dock.set_keyboard(Some(action));
            self.dirty = true;
        }
    }

    fn dock_icon_key(
        &mut self,
        index: usize,
        action: DockAction,
        key: Keysym,
        qh: &QueueHandle<Self>,
    ) {
        let dock = &self.docks[index];
        let Some((cell, _)) = dock.regions.iter().find(|(_, a)| *a == action).copied() else {
            self.close_dock_windows();
            return;
        };
        let context = key == Keysym::Menu || key == Keysym::F10 && self.modifiers.shift;
        let enter = matches!(key, Keysym::Return | Keysym::KP_Enter | Keysym::space);
        if context || key == Keysym::Down || enter {
            if action == DockAction::Trash {
                if enter {
                    self.close_dock_windows();
                    self.activate_dock(action, index, qh);
                } else {
                    self.play_sound(aurora_common::ipc::SoundEvent::MenuOpen, None);
                    if let Err(err) = self.open_trash_menu(index, cell, qh) {
                        eprintln!("Dock keyboard trash menu: {err:#}");
                    }
                }
                return;
            }
            let windows = self
                .dock_app_id(action)
                .map_or(0, |id| self.app_windows(id).count());
            if enter && windows < 2 {
                self.close_dock_windows();
                self.activate_dock(action, index, qh);
            } else {
                let mode = if context || windows == 0 {
                    Mode::Menu
                } else {
                    Mode::Preview
                };
                if let Err(err) = self.open_panel(index, action, cell, mode, true, qh) {
                    eprintln!("Dock keyboard panel: {err:#}");
                }
            }
            return;
        }
        if key == Keysym::Escape {
            self.close_dock_windows();
            return;
        }
        // Traverse the full model so offscreen apps can be reached without a wheel.
        let apps = self.dock_apps.len();
        let has_settings = dock.layout.bottom.len() == 2;
        let has_trash = !dock.layout.bottom.is_empty();
        let count = apps + usize::from(has_settings) + usize::from(has_trash);
        let current = match action {
            DockAction::App(i) => i,
            DockAction::Settings => apps,
            DockAction::Trash => apps + usize::from(has_settings),
            DockAction::Launcher => 0,
        };
        let next = match key {
            Keysym::Home => 0,
            Keysym::End => count - 1,
            Keysym::Tab if !self.modifiers.shift => (current + 1) % count,
            Keysym::Right => (current + 1) % count,
            Keysym::Left | Keysym::Up | Keysym::ISO_Left_Tab | Keysym::Tab => {
                (current + count - 1) % count
            }
            _ => return,
        };
        let dock = &mut self.docks[index];
        let target = if has_settings && next == apps {
            DockAction::Settings
        } else if has_trash && next == apps + usize::from(has_settings) {
            DockAction::Trash
        } else {
            dock.offset = dock
                .offset
                .min(next)
                .max((next + 1).saturating_sub(dock.layout.apps.len()));
            DockAction::App(next)
        };
        dock.set_keyboard(Some(target));
        self.dirty = true;
    }

    pub(super) fn dock_windows_key(&mut self, key: Keysym, qh: &QueueHandle<Self>) -> bool {
        if let Some((index, action)) = self
            .docks
            .iter()
            .enumerate()
            .find_map(|(i, d)| Some((i, d.keyboard?)))
        {
            self.dock_icon_key(index, action, key, qh);
            return true;
        }
        let Some(m) = self.dock_windows.as_mut().filter(|m| m.pinned) else {
            return false;
        };
        let targets: Vec<_> = m
            .rows
            .iter()
            .map(|r| Target::Window(r.id))
            .chain(
                m.layout
                    .actions
                    .iter()
                    .map(|a| a.0)
                    .filter(|t| m.enabled(*t)),
            )
            .collect();
        let selected = match m.selected {
            Some(Target::Close(id)) => Some(Target::Window(id)),
            target => target,
        };
        let current = targets
            .iter()
            .position(|t| Some(*t) == selected)
            .unwrap_or(m.offset);
        let n = targets.len();
        let step = match key {
            Keysym::Escape => {
                if m.return_focus {
                    let (output, action) = (m.output.clone(), m.action);
                    self.focus_dock(self.output_index(&output), Some(action));
                } else {
                    self.close_dock_windows();
                }
                return true;
            }
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                self.panel_action(targets[current], qh);
                return true;
            }
            Keysym::Delete => {
                if let Target::Window(id) = targets[current] {
                    self.panel_action(Target::Close(id), qh);
                }
                return true;
            }
            Keysym::Home => 0,
            Keysym::End => n - 1,
            Keysym::Left | Keysym::ISO_Left_Tab => (current + n - 1) % n,
            Keysym::Right | Keysym::Tab => (current + 1) % n,
            Keysym::Up => (current + n - m.layout.columns) % n,
            Keysym::Down => (current + m.layout.columns) % n,
            _ => return true,
        };
        m.keyboard = true;
        m.selected = Some(targets[step]);
        if step < m.rows.len() && !(m.offset..m.offset + m.layout.tiles.len()).contains(&step) {
            m.offset = (step / m.layout.columns * m.layout.columns).min(m.max_offset());
            m.rows_dirty = true;
        }
        self.dirty = true;
        true
    }
    pub(super) fn draw_dock_windows(&mut self) -> Result<()> {
        use aurora_scene::TextAlign::{Center, Left, Right};
        use l10n::Key;
        let Some(m) = self.dock_windows.as_ref().filter(|m| m.list.configured) else {
            return Ok(());
        };
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let opaque = self.settings.opaque_panels();
        let glass = if opaque {
            theme.surface
        } else {
            theme.glass_strong
        };
        let pinned = Self::dock_pins(&self.settings)
            .iter()
            .any(|id| id.eq_ignore_ascii_case(&m.app_id));
        let name = self.dock_app_name(&m.app_id);
        let icon = m
            .layout
            .heading
            .and_then(|(r, ..)| self.app_index(&m.app_id).map(|i| (i, r.width as i32)));
        let icon = icon.and_then(|(i, w)| self.app_icon_at(i, w));
        let m = self.dock_windows.as_mut().unwrap();
        let region = m.layout.region;
        let (w, h) = (region.width as i32, region.height as i32);
        let mut scene = menu_scene::MenuScene::new(w, h);
        let expose = m.mode == Mode::Expose;
        let menu = matches!(m.mode, Mode::Menu | Mode::TrashMenu);
        let small = TextStyle::new(11., 18., "Inter");
        let body = TextStyle::new(12., 18., "Inter");
        let dump = |label: &str, mut r: Region| {
            r.x += region.x;
            r.y += region.y;
            dump_region(label, r);
        };
        dump_region(
            match m.mode {
                Mode::Preview => "dock.windows",
                Mode::Menu | Mode::TrashMenu => "dock.menu",
                Mode::Expose => "dock.expose",
            },
            region,
        );
        scene.panel(
            Region::new(0, 0, w, h),
            m.mode.radius(),
            if expose && !opaque {
                theme.scrim()
            } else {
                glass
            },
            (!expose).then_some(theme.glass_border),
        );
        if let Some((ic, app, count)) = m.layout.heading {
            if let Some(icon) = icon {
                scene.node(ic).image = Some(dock::rgba_icon(&icon));
            }
            scene.label(app, &name, heading_style(m.mode), theme.text, Left);
            scene.label(
                count,
                &count_label(m.rows.len()),
                small,
                theme.text_2,
                Center,
            );
        }
        if let Some(line) = m.layout.divider {
            scene.panel(line, 0., theme.hairline, None);
        }
        if m.mode != Mode::TrashMenu && m.rows.is_empty() {
            scene.label(
                m.layout.tiles[0].card,
                &l10n::t(Key::DockEmpty),
                body,
                theme.text_2,
                Center,
            );
        }
        for (tile, row) in m.layout.tiles.iter().zip(m.rows.iter().skip(m.offset)) {
            dump("dock.windows.row", tile.card);
            dump("dock.windows.close", tile.dismiss);
            let selected = m.selected == Some(Target::Window(row.id));
            let close = m.selected == Some(Target::Close(row.id));
            let bg = if selected || row.active {
                theme.accent_soft
            } else if expose {
                glass
            } else if menu {
                [0; 4]
            } else {
                theme.card()
            };
            scene.panel(tile.card, if expose { 12. } else { 9. }, bg, None);
            if selected && m.keyboard || expose && row.active {
                scene.node(tile.card).stroke = Some(aurora_scene::Stroke::new(theme.accent, 2.));
            }
            if let Some(shot) = tile.shot {
                dump("dock.windows.shot", shot);
                scene.panel(shot, 6., theme.sidebar, None);
                scene.label(
                    shot,
                    &l10n::t(Key::DockUnavailable),
                    body,
                    theme.text_2,
                    Center,
                );
            }
            if row.active {
                scene.label(
                    tile.check,
                    "✓",
                    TextStyle::new(13., 18., "Inter").weight(WEIGHT_STRONG),
                    theme.accent,
                    Center,
                );
            }
            let title = match row.ordinal {
                Some(n) => format!("{} ({})", row.title, count_label(n)),
                None => row.title.clone(),
            };
            scene.label(
                tile.title,
                &title,
                if m.mode == Mode::Preview { small } else { body }
                    .weight(aurora_text::WEIGHT_MEDIUM),
                if row.active { theme.text } else { theme.text_2 },
                Left,
            );
            scene.label(tile.meta, &row.meta(), meta_style(), theme.text_2, Right);
            if close || !menu {
                scene.panel(
                    tile.dismiss,
                    if menu { 6. } else { 14. },
                    if close { theme.danger } else { glass },
                    None,
                );
            }
            scene.label(
                tile.dismiss,
                "×",
                TextStyle::new(17., 17., "Inter").weight(aurora_text::WEIGHT_MEDIUM),
                if close { [255; 4] } else { theme.text },
                Center,
            );
        }
        for &(target, r, caption) in &m.layout.actions {
            let (key, label) = match target {
                Target::Show => (Key::DockShowAll, "dock.show"),
                Target::New => (Key::DockNewWindow, "dock.new"),
                Target::Pin => (
                    if pinned {
                        Key::DockUnpin
                    } else {
                        Key::AppMenuPin
                    },
                    "dock.pin",
                ),
                Target::Quit => (Key::DockQuitAll, "dock.quit"),
                Target::OpenTrash => (Key::AppMenuOpen, "dock.trash.open"),
                Target::EmptyTrash => (Key::DockEmptyTrash, "dock.trash.empty"),
                _ => unreachable!(),
            };
            dump(label, r);
            let selected = m.selected == Some(target);
            let mut color = scene.row(r, selected, m.keyboard, &palette, theme.accent);
            if !m.enabled(target) {
                color[3] = (f32::from(color[3]) * 0.42) as u8;
            } else if selected && matches!(target, Target::Quit | Target::EmptyTrash) {
                color = theme.danger;
            }
            scene.label(
                caption,
                &l10n::t(key),
                if menu { body } else { small },
                color,
                if menu { Left } else { Center },
            );
        }
        if let Some(a) = &m.list.acrylic {
            a.set_enabled(i32::from(!opaque));
        }
        dock::submit_scene(
            &m.list.surface,
            &mut m.list.pool,
            self.ribbon_text.engine(),
            &theme,
            &scene.root,
            (w, h),
            1.,
        )
    }
}
fn count_label(n: usize) -> String {
    aurora_i18n::format_u64_current(n as u64)
}
fn heading_style(mode: Mode) -> TextStyle {
    if mode == Mode::Expose {
        TextStyle::new(18., 26., "Inter")
    } else {
        TextStyle::new(13., 18., "Inter")
    }
    .weight(WEIGHT_LABEL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_snaps_combined_borders_at_fractional_output_scales() {
        let size = (1440, 900);
        let dock = chrome::dock_for_output(6, true, size, &Default::default());
        for (scale, h, row_y, w, action_y) in [
            (1., 187, 83, 262, 128),
            (1.25, 186, 83, 262, 127),
            (1.5, 186, 82, 263, 127),
            (2., 187, 83, 262, 128),
        ] {
            let metrics = PanelMetrics {
                header: [40, 8, 84],
                meta: vec![92],
                scale,
            };
            let menu = panel_layout(Mode::Menu, size, &dock, dock.apps[0].region, 0, &metrics);
            assert_eq!(menu.region, Region::new(86, 76, 276, h));
            assert_eq!(menu.tiles[0].card, Region::new(7, row_y - 76, w, 34));
            assert_eq!(menu.tiles[0].dismiss, Region::new(240, row_y - 71, 24, 24));
            assert_eq!(menu.actions[0].1, Region::new(7, action_y - 76, w, 32));
        }
    }

    #[test]
    fn dock_panels_track_the_rail_and_keep_controls_inside_the_output() {
        use aurora_common::settings::DockSettings;
        for size in [(1440, 900), (1280, 800), (800, 600)] {
            for position in [
                DockPosition::Left,
                DockPosition::Right,
                DockPosition::Bottom,
            ] {
                for percent in [80, 90, 100, 110, 120] {
                    let prefs = DockSettings {
                        position,
                        size: percent,
                        ..Default::default()
                    };
                    let dock = chrome::dock_for_output(6, true, size, &prefs);
                    let cell = dock.apps[0].region;
                    let metrics = PanelMetrics {
                        header: [40, 8, 84],
                        meta: vec![92, 36, 56],
                        scale: 1.,
                    };
                    let panel = |mode| panel_layout(mode, size, &dock, cell, 0, &metrics);
                    for m in [Mode::Preview, Mode::Menu] {
                        let p = panel(m);
                        let b = p.region;
                        assert!(
                            b.x >= 14.
                                && b.y >= 46.
                                && b.x + b.width <= size.0 as f64 - 14.
                                && b.y + b.height <= size.1 as f64 - 14.
                        );
                        let inset = f64::from(prefs.thickness() + 24);
                        match position {
                            DockPosition::Left => assert_eq!(b.x, inset),
                            DockPosition::Right => assert_eq!(b.x + b.width, size.0 as f64 - inset),
                            DockPosition::Bottom => {
                                assert_eq!(b.y + b.height, size.1 as f64 - inset)
                            }
                        }
                        assert_eq!(p.tiles[0].meta.width, 92.);
                        assert_eq!(p.tiles[1].meta.width, 36.);
                        for t in &p.tiles {
                            assert!(t.title.x + t.title.width <= t.meta.x);
                            assert!(
                                t.meta.x + t.meta.width <= t.dismiss.x
                                    || t.meta.y >= t.dismiss.y + t.dismiss.height
                            );
                            assert_eq!(t.dismiss.width, 24.);
                            let inset = if m == Mode::Menu { 5. } else { 10. };
                            assert_eq!(
                                t.dismiss.x + t.dismiss.width + inset,
                                t.card.x + t.card.width
                            );
                            assert_eq!(t.dismiss.y, t.card.y + inset);
                            assert_eq!(t.title.height, 18.);
                            assert!(t.title.width > 0. && t.card.y + t.card.height <= b.height);
                            if m == Mode::Preview {
                                assert_eq!((t.card.width, t.card.height), (234., 169.));
                                let s = t.shot.unwrap();
                                assert_eq!((s.width, s.height), (224., 134.));
                            }
                        }
                    }
                    let menu = panel(Mode::Menu);
                    assert_eq!((menu.region.width, menu.region.height), (276., 259.));
                    assert_eq!(menu.tiles[1].card, Region::new(7, 43, 262, 34));
                    assert_eq!(menu.actions.len(), 4);
                    assert!(menu.actions.iter().all(|a| a.1.height == 32.));
                    let p = panel(Mode::Preview);
                    assert_eq!(
                        p.region.width,
                        if position == DockPosition::Bottom {
                            740.
                        } else {
                            256.
                        }
                    );
                    let view = panel(Mode::Expose);
                    assert_eq!(
                        view.region,
                        Region::new(0, 32, size.0 as i32, size.1 as i32 - 32)
                    );
                    assert_eq!(view.tiles.len(), 3);
                    let last = &view.tiles[2];
                    assert_eq!(last.card.x * 2. + last.card.width, view.region.width);
                    assert_eq!(
                        (last.card.width, last.shot.unwrap().height),
                        if size.0 == 800 {
                            (290., 160.)
                        } else {
                            (436., 265.)
                        }
                    );
                }
            }
        }
    }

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
            x: 0,
            y: 0,
            width: 0,
            height: 0,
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
    fn trash_menu_anchors_to_dock_edges_and_sizes_intrinsically() {
        use aurora_common::settings::DockSettings;
        for size in [(1440, 900), (1280, 800), (800, 600)] {
            for position in [
                DockPosition::Left,
                DockPosition::Right,
                DockPosition::Bottom,
            ] {
                for percent in [80, 100, 120] {
                    let prefs = DockSettings {
                        position,
                        size: percent,
                        ..Default::default()
                    };
                    let dock = chrome::dock_for_output(6, true, size, &prefs);
                    let trash_cell = dock.bottom.last().expect("trash cell").region;
                    let layout = trash_menu_layout(size, &dock, trash_cell, 110);
                    let b = layout.region;
                    assert!(
                        b.x >= 14.
                            && b.y >= 46.
                            && b.x + b.width <= size.0 as f64 - 14.
                            && b.y + b.height <= size.1 as f64 - 14.
                    );
                    assert_eq!(b.width, 184.);
                    assert_eq!(b.height, 78.);
                    assert_eq!(layout.actions.len(), 2);
                    assert_eq!(layout.actions[0].0, Target::OpenTrash);
                    assert_eq!(layout.actions[1].0, Target::EmptyTrash);
                    assert!(layout.actions.iter().all(|a| a.1.height == 32.));
                }
            }
        }
        // Long translated labels expand width cleanly up to the panel ceiling.
        let dock = chrome::dock_for_output(6, true, (1440, 900), &Default::default());
        let trash_cell = dock.bottom.last().expect("trash cell").region;
        let wide = trash_menu_layout((1440, 900), &dock, trash_cell, 180);
        assert_eq!(wide.region.width, 218.);
        let capped = trash_menu_layout((1440, 900), &dock, trash_cell, 400);
        assert_eq!(capped.region.width, 276.);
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
}
