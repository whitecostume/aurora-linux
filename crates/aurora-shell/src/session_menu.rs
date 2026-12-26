use super::*;
use crate::menu_scene::MenuScene;
use aurora_common::ipc::{AppCrash, MAX_CRASH_TRACE_BYTES};
use aurora_common::theme::Theme;
use aurora_motion::CubicBezier;
use aurora_scene::{Fill, GradientStop, TextAlign};
use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};

mod crash_stack;
mod launch_failure;

// prototype.html .menu, .menu-head, .menu-item and .menu-sep.
const MENU_TOP: i32 = 36;
const MENU_RIGHT: i32 = 10;
const MENU_WIDTH: i32 = 210;
const MENU_HEIGHT: i32 = 253;
const MENU_INSET: i32 = 6;
const FIRST_ROW: i32 = 58;
const ROW_HEIGHT: i32 = 30;
const SEPARATOR: i32 = 9;
const GLYPH_SIZE: i32 = 13;
const MENU_FADE_MS: f32 = 180.0;
const MENU_SLIDE_MS: f32 = 240.0;
const CSS_EASE: CubicBezier = CubicBezier::new(0.25, 0.1, 0.25, 1.0);
// prototype.html .power-dialog, .power-countdown and .power-actions.
const DIALOG_WIDTH: i32 = 250;
const DIALOG_HEIGHT: i32 = 128;
const BUTTON_HEIGHT: i32 = 20;
const CONFIRM_SECONDS: u64 = 30;
// app-crash.html .crash-dialog, .crash-heading, .crash-app and .crash-confirm.
const CRASH_WIDTH: i32 = 400;
const CRASH_HEIGHT: i32 = 156;
const CRASH_PADDING: i32 = 24;
const CRASH_ICON: i32 = 20;
const CRASH_ICON_GAP: i32 = 10;
const CRASH_BUTTON_WIDTH: i32 = 96;
const CRASH_BUTTON_HEIGHT: i32 = 34;

fn crash_labels(language: i18n::Language) -> (String, String) {
    (
        l10n::text(language, l10n::Key::CrashTitle),
        l10n::text(language, l10n::Key::CrashOk),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Lock,
    Settings,
    Overview,
    Sleep,
    Restart,
    PowerOff,
    Cancel,
    ToggleStack,
    SelectStack,
    CopyStack,
    RemoveApp,
}

const MENU: [(Action, &str, &str); 6] = [
    (Action::Lock, "lock", "⌘L"),
    (Action::Settings, "settings", ""),
    (Action::Overview, "grid", "⌘↑"),
    (Action::Sleep, "moon", ""),
    (Action::Restart, "refresh", ""),
    (Action::PowerOff, "power", ""),
];

fn visible_menu_entries(can_suspend: bool) -> Vec<(usize, Action, &'static str, &'static str)> {
    MENU.into_iter()
        .enumerate()
        .filter(|(_, (action, _, _))| can_suspend || *action != Action::Sleep)
        .map(|(label_index, (action, glyph, shortcut))| (label_index, action, glyph, shortcut))
        .collect()
}

struct MenuLabels {
    rows: [String; 6],
    account: String,
    titles: [String; 2],
    hints: [String; 2],
    warning: String,
    cancel: String,
    power_now: String,
}

fn labels(language: i18n::Language) -> MenuLabels {
    use aurora_i18n::common::{self, Key as CommonKey};
    use l10n::Key;
    MenuLabels {
        rows: [
            l10n::text(language, Key::SessionLock),
            l10n::text(language, Key::SessionSettings),
            l10n::text(language, Key::SessionOverview),
            common::text(language, CommonKey::PowerSleep),
            common::text(language, CommonKey::PowerRestart),
            common::text(language, CommonKey::PowerOff),
        ],
        account: l10n::text(language, Key::SessionAccountLocal),
        titles: [
            common::text(language, CommonKey::PowerConfirmOff),
            common::text(language, CommonKey::PowerConfirmRestart),
        ],
        hints: [
            l10n::text(language, Key::SessionHintPowerOff),
            l10n::text(language, Key::SessionHintRestart),
        ],
        warning: l10n::text(language, Key::SessionWarningUnsaved),
        cancel: common::text(language, CommonKey::CommonCancel),
        power_now: l10n::text(language, Key::SessionPowerNow),
    }
}

// Scale the authored metrics, not a finished bitmap. Rounding row boundaries
// instead of a repeated row height keeps the final row inside the menu at 125%.
#[derive(Clone, Copy)]
struct SessionScale(f32);

impl SessionScale {
    fn px(self, value: i32) -> i32 {
        (value as f32 * self.0).round() as i32
    }

    fn style(self, size: f32, line: f32) -> TextStyle {
        TextStyle::new(size * self.0, line * self.0, "Inter")
    }

    fn menu(self, width: i32, offset_y: i32, can_suspend: bool) -> Region {
        let w = self.px(MENU_WIDTH);
        let base_height = if can_suspend {
            MENU_HEIGHT
        } else {
            MENU_HEIGHT - ROW_HEIGHT
        };
        Region::new(
            (width - MENU_RIGHT - w).max(0),
            MENU_TOP + offset_y,
            w,
            self.px(base_height),
        )
    }

    fn row(self, rect: Region, index: usize) -> Region {
        let top = FIRST_ROW + index as i32 * ROW_HEIGHT + if index >= 3 { SEPARATOR } else { 0 };
        let inset = self.px(MENU_INSET);
        Region::new(
            rect.x as i32 + inset,
            rect.y as i32 + self.px(top),
            rect.width as i32 - 2 * inset,
            self.px(top + ROW_HEIGHT) - self.px(top),
        )
    }
}

pub(super) struct SessionMenu {
    pub(super) feedback: aurora_ui::Feedback,
    pub(super) surface: LayerSurface,
    pool: SlotPool,
    size: (u32, u32),
    regions: Vec<(Region, Action)>,
    selection: Option<usize>,
    opening: Option<Instant>,
    confirm: Option<Action>,
    removal: Option<String>,
    crashed_app: Option<crash_stack::Stack>,
    deadline: Option<Instant>,
    seconds: u64,
    can_suspend: bool,
    acrylic: Option<OrgAuroraAcrylicV1>,
}

impl Shell {
    pub(super) fn open_session_menu(
        &mut self,
        output: &wl_output::WlOutput,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        if self.showing_app_crash() {
            return Ok(());
        }
        self.open_session_surface(output, qh, None)
    }

    pub(super) fn showing_app_crash(&self) -> bool {
        self.session_menu
            .as_ref()
            .is_some_and(|menu| menu.crashed_app.is_some())
    }

    pub(super) fn queue_app_crash(&mut self, mut report: AppCrash) {
        if self.pending_app_crashes.len() < 8
            && !report.app_id.is_empty()
            && report.app_id.len() <= 255
        {
            report
                .trace
                .truncate(report.trace.floor_char_boundary(MAX_CRASH_TRACE_BYTES));
            self.pending_app_crashes.push_back(report);
        }
    }

    pub(super) fn defer_app_crash(&mut self) {
        if let Some(stack) = self
            .session_menu
            .as_mut()
            .and_then(|menu| menu.crashed_app.take())
        {
            self.pending_app_crashes.push_front(stack.report);
            self.close_session_menu();
        }
    }

    pub(super) fn show_pending_app_crash(&mut self, qh: &QueueHandle<Self>) {
        if self.clip_locked || self.session_menu.is_some() || self.pending_app_crashes.is_empty() {
            return;
        }
        let Some(ribbon) = self.ribbons.first() else {
            return;
        };
        let output = ribbon.output.clone();
        let pending = self.pending_app_crashes.pop_front();
        self.close_app_menu();
        if let Err(err) = self.open_session_surface(&output, qh, pending) {
            eprintln!("app crash dialog failed: {err:?}");
        }
    }

    fn open_session_surface(
        &mut self,
        output: &wl_output::WlOutput,
        qh: &QueueHandle<Self>,
        crashed_app: Option<AppCrash>,
    ) -> Result<()> {
        self.close_calendar();
        self.close_drawer();
        self.close_launcher();
        self.close_clipboard();
        let surface = self.layer_shell.create_layer_surface(
            qh,
            self.compositor_state.create_surface(qh),
            Layer::Overlay,
            Some(if crashed_app.is_some() {
                "aurora-app-crash"
            } else {
                "aurora-session-menu"
            }),
            Some(output),
        );
        surface.set_anchor(Anchor::all());
        surface.set_size(0, 0);
        surface.set_exclusive_zone(-1);
        surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        let pool = SlotPool::new(1, &self.shm)?;
        surface.commit();
        self.session_menu = Some(SessionMenu {
            feedback: aurora_ui::Feedback::default(),
            surface,
            pool,
            size: (0, 0),
            regions: Vec::new(),
            selection: crashed_app
                .as_ref()
                .and_then(|report| report.failure.as_ref().map(|_| 0)),
            opening: None,
            confirm: None,
            removal: crashed_app
                .as_ref()
                .filter(|r| r.failure.is_some())
                .and_then(|r| self.launch_removal_ref(&r.app_id)),
            crashed_app: crashed_app
                .map(|report| crash_stack::Stack::new(report, self.settings.language)),
            deadline: None,
            seconds: CONFIRM_SECONDS,
            can_suspend: aurora_common::power::can_suspend(),
            acrylic: None,
        });
        Ok(())
    }

    pub(super) fn close_session_menu(&mut self) {
        if let Some(menu) = self.session_menu.take() {
            Self::destroy_overlay_acrylic(menu.acrylic);
        }
    }

    pub(super) fn configure_session_menu(&mut self, size: (u32, u32), qh: &QueueHandle<Self>) {
        if let Some(menu) = self.session_menu.as_mut()
            && size.0 > 0
            && size.1 > 0
        {
            if menu.size == (0, 0) && menu.crashed_app.is_none() && !self.settings.reduce_motion {
                menu.opening = Some(Instant::now());
            }
            menu.size = size;
        }
        self.redraw_session_menu(qh);
    }

    pub(super) fn redraw_session_menu(&mut self, qh: &QueueHandle<Self>) {
        let Some(mut menu) = self.session_menu.take() else {
            return;
        };
        let (width, height) = (menu.size.0 as i32, menu.size.1 as i32);
        if width == 0 || height == 0 {
            self.session_menu = Some(menu);
            return;
        }
        let mut scene = MenuScene::new(width, height);
        let theme = Theme::from(&self.settings);
        if let Some(mut stack) = menu.crashed_app.take() {
            self.paint_app_crash(&mut scene, &mut menu, &theme, &mut stack);
            menu.crashed_app = Some(stack);
            match self.submit_menu(&mut menu, &theme, &scene, 1.) {
                Ok(()) => self.session_menu = Some(menu),
                Err(err) => eprintln!("app crash dialog draw failed: {err:?}"),
            }
            return;
        }
        let copy = labels(self.settings.language);
        let mut opacity = 1.0;
        let mut offset_y = 0;
        if let Some(start) = menu.opening {
            let elapsed_ms = start.elapsed().as_secs_f32() * 1000.0;
            if self.settings.reduce_motion || elapsed_ms >= MENU_SLIDE_MS {
                menu.opening = None;
            } else {
                opacity = CSS_EASE.ease(elapsed_ms / MENU_FADE_MS);
                offset_y =
                    (-5.0 * (1.0 - CSS_EASE.ease(elapsed_ms / MENU_SLIDE_MS))).round() as i32;
            }
        }
        let rect = if menu.confirm.is_some() {
            Region::new(0, 0, width, height)
        } else {
            SessionScale(self.settings.text_size.factor()).menu(width, offset_y, menu.can_suspend)
        };
        if menu.acrylic.is_none() {
            menu.acrylic = self.create_acrylic(
                menu.surface.wl_surface(),
                qh,
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                12.0,
            );
        }
        if let Some(acrylic) = &menu.acrylic {
            acrylic.set_region(rect.x, rect.y, rect.width, rect.height);
            acrylic.set_tint(0.0, 0.0, 0.0, 0.0);
            acrylic.set_corner_radius(if menu.confirm.is_some() { 0.0 } else { 12.0 });
            acrylic.set_enabled(i32::from(!self.settings.opaque_panels() && opacity >= 1.0));
        }
        if let Some(action) = menu.confirm {
            self.paint_power_confirmation(&mut scene, &mut menu, &theme, &copy, action);
        } else {
            self.paint_session_menu(&mut scene, &mut menu, rect, &theme, &copy);
        }
        if let Err(err) = self.submit_menu(&mut menu, &theme, &scene, opacity) {
            Self::destroy_overlay_acrylic(menu.acrylic);
            eprintln!("session menu draw failed: {err:?}");
            return;
        }
        if menu.confirm.is_some() && menu.deadline.is_none() {
            menu.deadline = Some(Instant::now() + Duration::from_secs(CONFIRM_SECONDS));
        }
        self.session_menu = Some(menu);
    }

    fn submit_menu(
        &self,
        menu: &mut SessionMenu,
        theme: &Theme,
        scene: &MenuScene,
        opacity: f32,
    ) -> Result<()> {
        let effects = menu
            .feedback
            .effects(theme, menu.regions.iter().map(|(r, _)| r.custom()));
        dock::submit_with_effects(
            &menu.surface,
            &mut menu.pool,
            self.ribbon_text.engine(),
            theme,
            &scene.root,
            (menu.size.0 as i32, menu.size.1 as i32),
            opacity,
            effects,
        )
    }

    fn paint_session_menu(
        &mut self,
        scene: &mut MenuScene,
        menu: &mut SessionMenu,
        rect: Region,
        theme: &Theme,
        copy: &MenuLabels,
    ) {
        use aurora_scene::Label as SceneLabel;

        let (surf_w, surf_h) = (menu.size.0 as i32, menu.size.1 as i32);
        let x = rect.x as i32;
        let y = rect.y as i32;
        let scale = SessionScale(self.settings.text_size.factor());
        let px = |value| scale.px(value);
        let dump = aurora_text::LayoutDump::from_env();
        dump.rect("session.menu", rect.rect());

        // Pre-resolve row glyph masks before building the declarative tree.
        let entries = visible_menu_entries(menu.can_suspend);
        let glyph_size = px(GLYPH_SIZE);
        let glyphs: Vec<Option<IconImage>> = entries
            .iter()
            .map(|(_, _, glyph, _)| self.status_icon(glyph, glyph_size))
            .collect();

        // prototype.html .menu, .menu-head, .menu-item, .menu-sep via `taffy` Flex.
        let name = self.user_name();
        let initial: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
        let ava_side = px(28) as f32;
        let avatar = E::label(
            SceneLabel::new(initial, scale.style(9.5, 14.0).weight(WEIGHT_STRONG))
                .color([255; 4])
                .align(TextAlign::Center)
                .single_line()
                .vertical_center(),
        )
        .size(ava_side, ava_side)
        .radius(ava_side / 2.0)
        .fill(Fill::LinearGradient {
            angle_deg: 135.0,
            stops: vec![
                GradientStop::new(0.0, [74, 123, 255, 255]),
                GradientStop::new(1.0, [34, 197, 138, 255]),
            ],
        })
        .flex_shrink(0.0);

        let head = E::row()
            .w_full()
            .h(px(53) as f32)
            .padding(px(15) as f32, px(14) as f32, px(9) as f32, px(13) as f32)
            .gap(px(8) as f32)
            .align_items(LayoutAlignItems::CENTER)
            .child(avatar)
            .child(
                E::column()
                    .flex_1()
                    .min_w(1.0)
                    .gap(px(2) as f32)
                    .child(
                        E::label(
                            SceneLabel::new(name, scale.style(10.5, 15.0).weight(WEIGHT_LABEL))
                                .color(theme.text)
                                .single_line()
                                .vertical_center(),
                        )
                        .w_full()
                        .h(px(15) as f32),
                    )
                    .child(
                        E::label(
                            SceneLabel::new(&copy.account, scale.style(8.5, 12.0))
                                .color(theme.text_3)
                                .single_line()
                                .vertical_center(),
                        )
                        .w_full()
                        .h(px(12) as f32),
                    ),
            );

        let inset = px(MENU_INSET);
        let sep_head = E::box_()
            .h(1.0)
            .margin(
                0.0,
                inset as f32,
                (px(FIRST_ROW) - px(53) - 1).max(0) as f32,
                inset as f32,
            )
            .bg(theme.hairline);

        let mut panel = E::column()
            .name("session.menu")
            .size(rect.width as f32, rect.height as f32)
            .radius(12.0)
            .bg(theme.glass_strong)
            .border(theme.glass_border, 1.0)
            .absolute()
            .inset(Some(y as f32), None, None, Some(x as f32))
            .child(head)
            .child(sep_head);

        let shortcut_style = scale.style(8.0, 12.0);
        for (index, ((label_index, action, _, shortcut), glyph_img)) in
            entries.iter().zip(glyphs.iter()).enumerate()
        {
            if index == 3 {
                let sep_h =
                    px(FIRST_ROW + 3 * ROW_HEIGHT + SEPARATOR) - px(FIRST_ROW + 3 * ROW_HEIGHT);
                panel = panel.child(
                    E::column()
                        .h(sep_h.max(1) as f32)
                        .margin(
                            0.0,
                            px(MENU_INSET + 2) as f32,
                            0.0,
                            px(MENU_INSET + 2) as f32,
                        )
                        .justify_content(LayoutJustify::CENTER)
                        .child(E::box_().w_full().h(1.0).bg(theme.hairline)),
                );
            }
            let row_geom = scale.row(rect, index);
            let hovered = menu.selection == Some(index);
            let ink = if *action == Action::PowerOff {
                theme.danger
            } else if hovered {
                theme.text
            } else {
                theme.text_2
            };
            let mut row_el = E::row()
                .name(format!("menu.row.{index}"))
                .h(row_geom.height as f32)
                .margin(0.0, inset as f32, 0.0, inset as f32)
                .padding(0.0, px(8) as f32, 0.0, px(8) as f32)
                .gap(px(8) as f32)
                .radius(6.0)
                .align_items(LayoutAlignItems::CENTER)
                .interactive();
            if hovered {
                row_el = row_el.bg(theme.accent_soft);
            }
            let icon_el = match glyph_img {
                Some(img) => E::image(dock::alpha_mask_icon(img, ink))
                    .size(glyph_size as f32, glyph_size as f32)
                    .flex_shrink(0.0),
                None => E::box_()
                    .size(glyph_size as f32, glyph_size as f32)
                    .flex_shrink(0.0),
            };
            row_el = row_el.child(icon_el).child(
                E::label(
                    SceneLabel::new(&copy.rows[*label_index], scale.style(9.5, 14.0))
                        .color(ink)
                        .single_line()
                        .vertical_center(),
                )
                .flex_1()
                .min_w(1.0)
                .h_full(),
            );
            if !shortcut.is_empty() {
                let sw = self
                    .ribbon_text
                    .engine()
                    .measure_styled(shortcut, shortcut_style)
                    .ceil();
                row_el = row_el.child(
                    E::label(
                        SceneLabel::new(*shortcut, shortcut_style)
                            .color(theme.text_3)
                            .align(TextAlign::Right)
                            .single_line()
                            .vertical_center(),
                    )
                    .size(sw.max(1.0), row_geom.height as f32)
                    .flex_shrink(0.0),
                );
            }
            panel = panel.child(row_el);
        }

        let root_el = E::box_()
            .size(surf_w as f32, surf_h as f32)
            .relative()
            .child(panel);
        let out = layout_to_scene(root_el, surf_w, surf_h, Some(self.ribbon_text.engine()));
        menu.regions.clear();
        for (index, &(_, action, _, _)) in entries.iter().enumerate() {
            if let Some(r) = out.rect(&format!("menu.row.{index}")) {
                let row = Region::new(r.left, r.top, r.width(), r.height());
                dump.rect("session.menu.row", row.rect());
                menu.regions.push((row, action));
            }
        }
        scene.root = out.root;
    }

    fn paint_app_crash(
        &mut self,
        scene: &mut MenuScene,
        menu: &mut SessionMenu,
        theme: &Theme,
        stack: &mut crash_stack::Stack,
    ) {
        use aurora_scene::Label as SceneLabel;

        let (width, height) = (menu.size.0 as i32, menu.size.1 as i32);
        if let Some(reason) = &stack.report.failure {
            self.paint_launch_failure(scene, menu, theme, &stack.report.app_id, reason);
            return;
        }
        let mut shade = theme.ink;
        shade[3] = if theme.dark { 128 } else { 46 };

        let (dialog_width, dialog_height) = if stack.expanded {
            (crash_stack::WIDTH, crash_stack::HEIGHT)
        } else {
            (CRASH_WIDTH, CRASH_HEIGHT)
        };
        let dialog_width = dialog_width.min((width - 32).max(1));
        let (title, okay) = crash_labels(self.settings.language);
        let app_id = stack.report.app_id.as_str();
        let name = self
            .app_index(app_id)
            .map_or(app_id, |index| self.apps.entries()[index].name.as_str());
        let [show, hide, select, copy, _] = crash_stack::labels(self.settings.language);
        let toggle = if stack.expanded { &hide } else { &show };
        let btn_style = TextStyle::new(13.0, 20.0, "Inter").weight(WEIGHT_LABEL);
        let fonts = self.ribbon_text.engine();
        let measure_btn = |label: &str| fonts.measure_styled(label, btn_style).ceil() + 26.0;

        let mut ok_bg = theme.accent;
        if menu.selection == Some(0) {
            for (value, ink) in ok_bg.iter_mut().zip(theme.on_accent) {
                *value = ((u16::from(*value) * 92 + u16::from(ink) * 8) / 100) as u8;
            }
        }
        let ok_btn = E::row()
            .padding(4.0, 4.0, 4.0, 4.0)
            .radius(12.0)
            .border(theme.accent, 2.0)
            .margin(-4.0, -4.0, -4.0, 0.0)
            .child(
                E::label(
                    SceneLabel::new(okay, btn_style)
                        .color(theme.on_accent)
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                )
                .name("crash.ok")
                .size(CRASH_BUTTON_WIDTH as f32, CRASH_BUTTON_HEIGHT as f32)
                .radius(8.0)
                .bg(ok_bg)
                .interactive(),
            );

        let secondary_btn = |name: &str, label: &str, hovered: bool| {
            E::label(
                SceneLabel::new(label, btn_style)
                    .color(theme.text)
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            )
            .name(name)
            .size(measure_btn(label), 34.0)
            .radius(8.0)
            .bg(if hovered { theme.card() } else { theme.surface })
            .border(theme.glass_border, 1.0)
            .interactive()
        };

        let heading = E::row()
            .w_full()
            .h(24.0)
            .gap(CRASH_ICON_GAP as f32)
            .align_items(LayoutAlignItems::CENTER)
            .child(
                E::label(
                    SceneLabel::new(
                        "!",
                        TextStyle::new(13.0, 20.0, "Inter").weight(WEIGHT_STRONG),
                    )
                    .color(theme.surface)
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
                )
                .size(CRASH_ICON as f32, CRASH_ICON as f32)
                .radius(10.0)
                .bg(theme.danger)
                .flex_shrink(0.0),
            )
            .child(
                E::label(
                    SceneLabel::new(
                        title,
                        TextStyle::new(18.0, 24.0, "Inter").weight(WEIGHT_TITLE),
                    )
                    .color(theme.text)
                    .single_line()
                    .vertical_center(),
                )
                .flex_1()
                .min_w(1.0)
                .h(24.0),
            );

        let mut dialog = E::column()
            .name("crash.dialog")
            .size(dialog_width as f32, dialog_height as f32)
            .p(CRASH_PADDING as f32)
            .radius(METRICS.window_radius)
            .bg(theme.surface)
            .border(theme.glass_border, 1.0)
            .child(heading)
            .child(
                E::label(
                    SceneLabel::new(name, TextStyle::new(13.0, 20.0, "Inter"))
                        .color(theme.text_2)
                        .single_line()
                        .vertical_center(),
                )
                .h(20.0)
                .margin(6.0, 0.0, 0.0, (CRASH_ICON + CRASH_ICON_GAP) as f32),
            );

        if stack.expanded {
            let stack_top_gap = (crash_stack::TOP - CRASH_PADDING - 50).max(0);
            dialog = dialog
                .child(
                    E::box_()
                        .name("crash.stack")
                        .w_full()
                        .h(crash_stack::VIEW_HEIGHT as f32)
                        .margin(stack_top_gap as f32, 0.0, 0.0, 0.0),
                )
                .child(
                    E::row()
                        .w_full()
                        .justify_content(LayoutJustify::END)
                        .gap(8.0)
                        .margin(8.0, 0.0, 0.0, 0.0)
                        .child(secondary_btn(
                            "crash.select",
                            &select,
                            menu.selection == Some(3),
                        ))
                        .child(secondary_btn(
                            "crash.copy",
                            &copy,
                            menu.selection == Some(2),
                        )),
                );
        }

        let bottom_actions = E::row()
            .w_full()
            .align_items(LayoutAlignItems::CENTER)
            .child(secondary_btn(
                "crash.toggle",
                toggle,
                menu.selection == Some(1),
            ))
            .child(E::spacer())
            .child(ok_btn);

        dialog = dialog.child(E::spacer()).child(bottom_actions);

        let root_el = E::row()
            .size(width as f32, height as f32)
            .bg(shade)
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .child(dialog);

        let mut ui_ids = aurora_ui::scene::IdGen(2);
        let out =
            aurora_ui::flex::layout_with_ids(root_el, width, height, Some(fonts), &mut ui_ids);
        let to_region = |name: &str| {
            out.rect(name)
                .map(|r| Region::new(r.left, r.top, r.width(), r.height()))
        };
        if let Some(d) = to_region("crash.dialog") {
            aurora_text::LayoutDump::from_env().rect("session.crash", d.rect());
        }
        menu.regions.clear();
        for (name, action) in [
            ("crash.ok", Action::Cancel),
            ("crash.toggle", Action::ToggleStack),
            ("crash.copy", Action::CopyStack),
            ("crash.select", Action::SelectStack),
        ] {
            if let Some(r) = to_region(name) {
                menu.regions.push((r, action));
            }
        }
        let stack_rect = to_region("crash.stack");
        scene.root = out.root;
        scene.ids = crate::dock::IdGen(ui_ids.0);
        if stack.expanded
            && let Some(stack_rect) = stack_rect
        {
            stack.paint(scene, self.ribbon_text.engine(), theme, stack_rect);
        }
    }

    fn paint_power_confirmation(
        &mut self,
        scene: &mut MenuScene,
        menu: &mut SessionMenu,
        theme: &Theme,
        copy: &MenuLabels,
        action: Action,
    ) {
        use aurora_scene::Label as SceneLabel;

        let width = menu.size.0 as i32;
        let height = menu.size.1 as i32;
        // .power-backdrop uses a different scrim for each theme.
        let scrim = if theme.dark {
            [2, 5, 6, 128]
        } else {
            [11, 26, 22, 46]
        };
        let scale = SessionScale(self.settings.text_size.factor());
        let px = |value| scale.px(value);
        let w = px(DIALOG_WIDTH);
        let h = px(DIALOG_HEIGHT);
        let index = usize::from(action == Action::Restart);
        let title = scale.style(9.0, 13.0).weight(WEIGHT_TITLE);
        let body = scale.style(7.0, 11.2);
        let countdown = scale
            .style(24.0, 32.0)
            .weight(aurora_text::WEIGHT_LIGHT)
            .tracking(-0.03)
            .tabular(true);

        let fonts = self.ribbon_text.engine();
        let specs = [
            ("power.0", copy.cancel.as_str(), Action::Cancel),
            ("power.1", copy.rows[4].as_str(), Action::Restart),
            ("power.2", copy.power_now.as_str(), Action::PowerOff),
        ];
        let mut actions_row = E::row()
            .w_full()
            .justify_content(LayoutJustify::END)
            .gap(px(4) as f32)
            .margin((px(98) - px(77) - px(11)).max(0) as f32, 0.0, 0.0, 0.0);
        for (i, &(name, label, btn_action)) in specs.iter().enumerate() {
            let bw = fonts.measure_styled(label, body).ceil() + 2.0 * px(8) as f32;
            let fill = if menu.selection == Some(i) {
                theme.accent_soft
            } else {
                theme.hairline
            };
            let ink = if btn_action == Action::PowerOff {
                theme.danger
            } else {
                theme.text_2
            };
            actions_row = actions_row.child(
                E::label(
                    SceneLabel::new(label, body)
                        .color(ink)
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                )
                .name(name)
                .size(bw, px(BUTTON_HEIGHT) as f32)
                .radius(4.0)
                .bg(fill)
                .border(theme.hairline, 1.0)
                .interactive()
                .flex_shrink(0.0),
            );
        }

        let dialog = E::column()
            .name("power.dialog")
            .size(w as f32, h as f32)
            .p(px(10) as f32)
            .radius(8.0)
            .bg(theme.surface)
            .border(theme.hairline, 1.0)
            .child(
                E::label(
                    SceneLabel::new(&copy.titles[index], title)
                        .color(theme.text)
                        .single_line()
                        .vertical_center(),
                )
                .w_full()
                .h(px(13) as f32),
            )
            .child(
                E::label(
                    SceneLabel::new(&copy.warning, body)
                        .color(theme.text_3)
                        .single_line()
                        .vertical_center(),
                )
                .w_full()
                .h(px(11) as f32)
                .margin((px(25) - px(10) - px(13)).max(0) as f32, 0.0, 0.0, 0.0),
            )
            .child(
                E::label(
                    SceneLabel::new(aurora_i18n::format_u64_current(menu.seconds), countdown)
                        .color(theme.warning)
                        .single_line()
                        .vertical_center(),
                )
                .w_full()
                .h(px(32) as f32)
                .margin((px(40) - px(25) - px(11)).max(0) as f32, 0.0, 0.0, 0.0),
            )
            .child(
                E::label(
                    SceneLabel::new(&copy.hints[index], body)
                        .color(theme.text_3)
                        .single_line()
                        .vertical_center(),
                )
                .w_full()
                .h(px(11) as f32)
                .margin((px(77) - px(40) - px(32)).max(0) as f32, 0.0, 0.0, 0.0),
            )
            .child(actions_row);

        let root_el = E::box_()
            .size(width as f32, height as f32)
            .bg(scrim)
            .padding(
                ((height - h) / 2) as f32,
                0.0,
                0.0,
                ((width - w) / 2) as f32,
            )
            .child(dialog);

        let out = layout_to_scene(root_el, width, height, Some(fonts));
        let dump = aurora_text::LayoutDump::from_env();
        if let Some(r) = out.rect("power.dialog") {
            dump.rect(
                "session.power",
                Region::new(r.left, r.top, r.width(), r.height()).rect(),
            );
        }
        menu.regions.clear();
        for &(name, _, btn_action) in &specs {
            if let Some(r) = out.rect(name) {
                let button = Region::new(r.left, r.top, r.width(), r.height());
                dump.rect("session.power.button", button.rect());
                menu.regions.push((button, btn_action));
            }
        }
        scene.root = out.root;
    }

    pub(super) fn session_menu_pointer(&mut self, event: &PointerEvent, qh: &QueueHandle<Self>) {
        let Some(menu) = self.session_menu.as_mut() else {
            return;
        };
        if let Some(stack) = menu.crashed_app.as_mut()
            && stack.expanded
            && stack.pointer(event)
        {
            self.redraw_session_menu(qh);
            return;
        }
        let (x, y) = event.position;
        let index = menu
            .regions
            .iter()
            .position(|(region, _)| region.contains(x, y));
        match event.kind {
            PointerEventKind::Enter { .. }
            | PointerEventKind::Motion { .. }
            | PointerEventKind::Leave { .. } => {
                let hover = if matches!(event.kind, PointerEventKind::Leave { .. }) {
                    None
                } else {
                    index
                };
                // The safe action keeps keyboard focus outside the buttons.
                let hover = hover.or_else(|| {
                    menu.crashed_app
                        .as_ref()?
                        .report
                        .failure
                        .as_ref()
                        .map(|_| 0)
                });
                if menu.selection != hover {
                    menu.selection = hover;
                    self.redraw_session_menu(qh);
                }
            }
            PointerEventKind::Press { button: 0x110, .. } => {
                if let Some(index) = index {
                    let action = menu.regions[index].1;
                    self.activate_session_action(action, qh);
                } else if menu.confirm.is_none()
                    && menu.crashed_app.is_none()
                    && !SessionScale(self.settings.text_size.factor())
                        .menu(menu.size.0 as i32, 0, menu.can_suspend)
                        .contains(x, y)
                {
                    self.close_session_menu();
                }
            }
            _ => {}
        }
    }

    pub(super) fn session_menu_key(&mut self, key: Keysym, qh: &QueueHandle<Self>) {
        let Some(menu) = self.session_menu.as_mut() else {
            return;
        };
        if let Some(stack) = menu.crashed_app.as_mut() {
            match key {
                Keysym::Escape => self.close_session_menu(),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    let action = menu
                        .selection
                        .and_then(|i| menu.regions.get(i).map(|(_, action)| *action))
                        .unwrap_or(Action::Cancel);
                    self.activate_session_action(action, qh);
                }
                Keysym::a | Keysym::A if self.modifiers.ctrl && stack.expanded => {
                    self.activate_session_action(Action::SelectStack, qh)
                }
                Keysym::c | Keysym::C if self.modifiers.ctrl && stack.expanded => {
                    self.activate_session_action(Action::CopyStack, qh)
                }
                Keysym::Up | Keysym::Down | Keysym::Page_Up | Keysym::Page_Down
                    if stack.expanded =>
                {
                    stack.scroll(match key {
                        Keysym::Up => -1,
                        Keysym::Down => 1,
                        Keysym::Page_Up => -10,
                        _ => 10,
                    });
                    self.redraw_session_menu(qh);
                }
                Keysym::Tab | Keysym::ISO_Left_Tab if !menu.regions.is_empty() => {
                    let count = menu.regions.len();
                    let step = if self.modifiers.shift { count - 1 } else { 1 };
                    menu.selection = Some((menu.selection.unwrap_or(0) + step) % count);
                    self.redraw_session_menu(qh);
                }
                _ => {}
            }
            return;
        }
        let count = menu.regions.len();
        match key {
            Keysym::Escape => self.close_session_menu(),
            Keysym::Return | Keysym::KP_Enter if let Some(index) = menu.selection => {
                let action = menu.regions[index].1;
                self.activate_session_action(action, qh);
            }
            Keysym::Up | Keysym::Left | Keysym::Down | Keysym::Right | Keysym::Tab if count > 0 => {
                let back = matches!(key, Keysym::Up | Keysym::Left);
                menu.selection = Some(
                    menu.selection
                        .map_or(if back { count - 1 } else { 0 }, |index| {
                            (index + if back { count - 1 } else { 1 }) % count
                        }),
                );
                self.redraw_session_menu(qh);
            }
            _ => {}
        }
    }

    pub(super) fn session_menu_animating(&self) -> bool {
        self.session_menu
            .as_ref()
            .is_some_and(|menu| menu.opening.is_some())
    }

    pub(super) fn tick_session_menu(&mut self, qh: &QueueHandle<Self>) {
        if self.session_menu_animating() {
            self.redraw_session_menu(qh);
        }
        let Some(menu) = self.session_menu.as_mut() else {
            return;
        };
        let (Some(action), Some(deadline)) = (menu.confirm, menu.deadline) else {
            return;
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            self.activate_session_action(action, qh);
            return;
        }
        let seconds = remaining.as_millis().div_ceil(1000) as u64;
        if seconds != menu.seconds {
            menu.seconds = seconds;
            self.redraw_session_menu(qh);
        }
    }

    fn activate_session_action(&mut self, action: Action, qh: &QueueHandle<Self>) {
        if let Some(menu) = self.session_menu.as_mut()
            && let Some(stack) = menu.crashed_app.as_mut()
        {
            match action {
                Action::RemoveApp if menu.removal.is_some() => {
                    if menu.confirm == Some(Action::RemoveApp) {
                        let id = stack.report.app_id.clone();
                        let reference = menu.removal.take().unwrap();
                        self.close_session_menu();
                        if self.launch_removal_ref(&id).as_ref() == Some(&reference) {
                            launch_failure::remove(reference);
                        }
                        return;
                    }
                    menu.confirm = Some(Action::RemoveApp);
                    menu.selection = Some(0);
                }
                Action::ToggleStack => {
                    stack.expanded = !stack.expanded;
                    menu.selection = None;
                }
                Action::SelectStack => stack.document.select_all(),
                Action::CopyStack => {
                    let text = stack
                        .document
                        .selected_text()
                        .unwrap_or_else(|| stack.document.text());
                    if let Some(clipboard) = &self.clip_restore {
                        let _ = clipboard.send(clipboard_watch::Command::Copy(text));
                    }
                }
                _ => {
                    self.close_session_menu();
                    return;
                }
            }
            self.redraw_session_menu(qh);
            return;
        }
        if matches!(action, Action::PowerOff | Action::Restart)
            && let Some(menu) = self.session_menu.as_mut()
            && menu.confirm.is_none()
        {
            menu.confirm = Some(action);
            menu.selection = None;
            menu.opening = None;
            self.redraw_session_menu(qh);
            return;
        }
        self.close_session_menu();
        match action {
            Action::Lock => self.start_lock_client(),
            Action::Settings => self.open_settings(None),
            Action::Overview => self.queue_command(ShellCommand::ToggleOverview { output: None }),
            Action::Sleep => self.request_power(aurora_common::power::SessionPowerAction::Sleep),
            Action::Restart => {
                self.request_power(aurora_common::power::SessionPowerAction::Restart)
            }
            Action::PowerOff => {
                self.request_power(aurora_common::power::SessionPowerAction::PowerOff)
            }
            Action::RemoveApp
            | Action::Cancel
            | Action::ToggleStack
            | Action::SelectStack
            | Action::CopyStack => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_menu_hides_sleep_and_shrinks_when_suspend_is_unavailable() {
        let full = visible_menu_entries(true);
        assert_eq!(full.len(), 6);
        assert_eq!(full[3].1, Action::Sleep);
        assert_eq!(SessionScale(1.0).menu(1440, 0, true).height, 253.0);

        let no_sleep = visible_menu_entries(false);
        assert_eq!(no_sleep.len(), 5);
        assert!(
            !no_sleep
                .iter()
                .any(|(_, action, _, _)| *action == Action::Sleep)
        );
        assert_eq!(no_sleep[3].1, Action::Restart);
        assert_eq!(no_sleep[4].1, Action::PowerOff);
        assert_eq!(SessionScale(1.0).menu(1440, 0, false).height, 223.0);
    }
}
