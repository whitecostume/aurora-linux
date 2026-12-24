use super::*;
use crate::menu_scene::MenuScene;
use aurora_common::ipc::{AppCrash, MAX_CRASH_TRACE_BYTES};
use aurora_common::theme::Theme;
use aurora_motion::CubicBezier;
use aurora_scene::{Fill, GradientStop, Stroke, TextAlign};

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
        let x = rect.x as i32;
        let y = rect.y as i32;
        let scale = SessionScale(self.settings.text_size.factor());
        let px = |value| scale.px(value);
        let dump = aurora_text::LayoutDump::from_env();
        dump.rect("session.menu", rect.rect());
        scene.panel(rect, 12., theme.glass_strong, Some(theme.glass_border));

        // .menu-head .ava is a 28 px circle with the local user's initial.
        let name = self.user_name();
        let initial: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
        let avatar = Region::new(x + px(13), y + px(16), px(28), px(28));
        let n = scene.node(avatar);
        n.radius = avatar.width as f32 / 2.;
        n.fill = Some(Fill::LinearGradient {
            angle_deg: 135.,
            stops: vec![
                GradientStop::new(0., [74, 123, 255, 255]),
                GradientStop::new(1., [34, 197, 138, 255]),
            ],
        });
        scene.label(
            avatar,
            &initial,
            scale.style(9.5, 14.).weight(WEIGHT_STRONG),
            [255; 4],
            TextAlign::Center,
        );
        scene.label(
            Region::new(x + px(49), y + px(15), px(145), px(15)),
            &name,
            scale.style(10.5, 15.).weight(WEIGHT_LABEL),
            theme.text,
            TextAlign::Left,
        );
        scene.label(
            Region::new(x + px(49), y + px(32), px(145), px(12)),
            &copy.account,
            scale.style(8.5, 12.),
            theme.text_3,
            TextAlign::Left,
        );
        for (inset, top) in [(MENU_INSET, 53), (MENU_INSET + 2, 152)] {
            scene.panel(
                Region::new(
                    x + px(inset),
                    y + px(top),
                    rect.width as i32 - 2 * px(inset),
                    1,
                ),
                0.,
                theme.hairline,
                None,
            );
        }
        menu.regions.clear();
        for (index, (label_index, action, glyph, shortcut)) in
            visible_menu_entries(menu.can_suspend)
                .into_iter()
                .enumerate()
        {
            let row = scale.row(rect, index);
            let top = row.y as i32;
            dump.rect("session.menu.row", row.rect());
            let hovered = menu.selection == Some(index);
            if hovered {
                scene.panel(row, 6., theme.accent_soft, None);
            }
            let ink = if action == Action::PowerOff {
                theme.danger
            } else if hovered {
                theme.text
            } else {
                theme.text_2
            };
            let cell = |left, w| Region::new(x + px(left), top, px(w), row.height as i32);
            self.push_status_icon(
                &mut scene.root,
                &mut scene.ids,
                glyph,
                cell(14, GLYPH_SIZE),
                px(GLYPH_SIZE),
                ink,
            );
            let style = scale.style(8., 12.);
            let shortcut_width = self
                .ribbon_text
                .engine()
                .measure_styled(shortcut, style)
                .ceil() as i32;
            let right = x + px(196);
            let label_width = (right - shortcut_width - px(35) - x - px(6)).max(1);
            scene.label(
                Region::new(x + px(35), top, label_width, row.height as i32),
                &copy.rows[label_index],
                scale.style(9.5, 14.),
                ink,
                TextAlign::Left,
            );
            if shortcut_width > 0 {
                scene.label(
                    Region::new(
                        right - shortcut_width,
                        top,
                        shortcut_width,
                        row.height as i32,
                    ),
                    shortcut,
                    style,
                    theme.text_3,
                    TextAlign::Right,
                );
            }
            menu.regions.push((row, action));
        }
    }

    fn paint_app_crash(
        &mut self,
        scene: &mut MenuScene,
        menu: &mut SessionMenu,
        theme: &Theme,
        stack: &mut crash_stack::Stack,
    ) {
        let (width, height) = (menu.size.0 as i32, menu.size.1 as i32);
        if let Some(reason) = &stack.report.failure {
            self.paint_launch_failure(scene, menu, theme, &stack.report.app_id, reason);
            return;
        }
        let mut shade = theme.ink;
        shade[3] = if theme.dark { 128 } else { 46 };
        scene.panel(Region::new(0, 0, width, height), 0., shade, None);

        let (dialog_width, dialog_height) = if stack.expanded {
            (crash_stack::WIDTH, crash_stack::HEIGHT)
        } else {
            (CRASH_WIDTH, CRASH_HEIGHT)
        };
        let dialog_width = dialog_width.min((width - 32).max(1));
        let (x, y) = ((width - dialog_width) / 2, (height - dialog_height) / 2);
        let dialog = Region::new(x, y, dialog_width, dialog_height);
        aurora_text::LayoutDump::from_env().rect("session.crash", dialog.rect());
        scene.panel(
            dialog,
            METRICS.window_radius,
            theme.surface,
            Some(theme.glass_border),
        );
        let (title, okay) = crash_labels(self.settings.language);
        let icon_x = x + CRASH_PADDING;
        let icon_y = y + CRASH_PADDING + 2;
        let text_x = icon_x + CRASH_ICON + CRASH_ICON_GAP;
        let text_width = (x + dialog_width - CRASH_PADDING - text_x).max(1);
        let icon = Region::new(icon_x, icon_y, CRASH_ICON, CRASH_ICON);
        scene.panel(icon, 10., theme.danger, None);
        scene.label(
            icon,
            "!",
            TextStyle::new(13., 20., "Inter").weight(WEIGHT_STRONG),
            theme.surface,
            TextAlign::Center,
        );
        scene.label(
            Region::new(text_x, y + CRASH_PADDING, text_width, 24),
            &title,
            TextStyle::new(18., 24., "Inter").weight(WEIGHT_TITLE),
            theme.text,
            TextAlign::Left,
        );
        let app_id = stack.report.app_id.as_str();
        let name = self
            .app_index(app_id)
            .map_or(app_id, |index| self.apps.entries()[index].name.as_str());
        scene.label(
            Region::new(text_x, y + CRASH_PADDING + 30, text_width, 20),
            name,
            TextStyle::new(13., 20., "Inter"),
            theme.text_2,
            TextAlign::Left,
        );

        let bx = x + dialog_width - CRASH_PADDING - CRASH_BUTTON_WIDTH;
        let by = y + dialog_height - CRASH_PADDING - CRASH_BUTTON_HEIGHT;
        // .crash-actions :focus-visible has a 2px outline with 2px offset.
        let focus = scene.node(Region::new(
            bx - 4,
            by - 4,
            CRASH_BUTTON_WIDTH + 8,
            CRASH_BUTTON_HEIGHT + 8,
        ));
        focus.radius = 12.;
        focus.stroke = Some(Stroke::new(theme.accent, 2.));
        let mut button = theme.accent;
        if menu.selection == Some(0) {
            for (value, ink) in button.iter_mut().zip(theme.on_accent) {
                *value = ((u16::from(*value) * 92 + u16::from(ink) * 8) / 100) as u8;
            }
        }
        let bounds = Region::new(bx, by, CRASH_BUTTON_WIDTH, CRASH_BUTTON_HEIGHT);
        scene.panel(bounds, 8., button, None);
        scene.label(
            bounds,
            &okay,
            TextStyle::new(13., 20., "Inter").weight(WEIGHT_LABEL),
            theme.on_accent,
            TextAlign::Center,
        );
        menu.regions.clear();
        menu.regions.push((bounds, Action::Cancel));
        let [show, hide, select, copy, _] = crash_stack::labels(self.settings.language);
        let left = x + CRASH_PADDING;
        let right = x + dialog_width - CRASH_PADDING;
        let toggle = if stack.expanded { &hide } else { &show };
        self.crash_button(
            scene,
            menu,
            theme,
            (left, by),
            false,
            toggle,
            Action::ToggleStack,
        );
        if stack.expanded {
            stack.paint(
                scene,
                self.ribbon_text.engine(),
                theme,
                Region::new(
                    left,
                    y + crash_stack::TOP,
                    right - left,
                    crash_stack::VIEW_HEIGHT,
                ),
            );
            let tools_y = y + crash_stack::TOP + crash_stack::VIEW_HEIGHT + 8;
            let copy_width = self.crash_button(
                scene,
                menu,
                theme,
                (right, tools_y),
                true,
                &copy,
                Action::CopyStack,
            );
            self.crash_button(
                scene,
                menu,
                theme,
                (right - copy_width - 8, tools_y),
                true,
                &select,
                Action::SelectStack,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn crash_button(
        &mut self,
        scene: &mut MenuScene,
        menu: &mut SessionMenu,
        theme: &Theme,
        (edge, y): (i32, i32),
        align_right: bool,
        label: &str,
        action: Action,
    ) -> i32 {
        let style = TextStyle::new(13.0, 20.0, "Inter").weight(WEIGHT_LABEL);
        let w = self
            .ribbon_text
            .engine()
            .measure_styled(label, style)
            .ceil() as i32
            + 26;
        let x = if align_right { edge - w } else { edge };
        let hover = menu.selection == Some(menu.regions.len());
        let bounds = Region::new(x, y, w, 34);
        scene.panel(
            bounds,
            8.,
            if hover { theme.card() } else { theme.surface },
            Some(theme.glass_border),
        );
        scene.label(bounds, label, style, theme.text, TextAlign::Center);
        menu.regions.push((bounds, action));
        w
    }

    fn paint_power_confirmation(
        &mut self,
        scene: &mut MenuScene,
        menu: &mut SessionMenu,
        theme: &Theme,
        copy: &MenuLabels,
        action: Action,
    ) {
        let width = menu.size.0 as i32;
        let height = menu.size.1 as i32;
        // .power-backdrop uses a different scrim for each theme.
        let scrim = if theme.dark {
            [2, 5, 6, 128]
        } else {
            [11, 26, 22, 46]
        };
        scene.panel(Region::new(0, 0, width, height), 0., scrim, None);
        let scale = SessionScale(self.settings.text_size.factor());
        let px = |value| scale.px(value);
        let w = px(DIALOG_WIDTH);
        let h = px(DIALOG_HEIGHT);
        let x = (width - w) / 2;
        let y = (height - h) / 2;
        let dump = aurora_text::LayoutDump::from_env();
        dump.rect("session.power", Region::new(x, y, w, h).rect());
        scene.panel(
            Region::new(x, y, w, h),
            8.,
            theme.surface,
            Some(theme.hairline),
        );
        let line = |top, height| Region::new(x + px(10), y + px(top), w - 2 * px(10), px(height));
        let index = usize::from(action == Action::Restart);
        let title = scale.style(9., 13.).weight(WEIGHT_TITLE);
        let body = scale.style(7., 11.2);
        scene.label(
            line(10, 13),
            &copy.titles[index],
            title,
            theme.text,
            TextAlign::Left,
        );
        scene.label(
            line(25, 11),
            &copy.warning,
            body,
            theme.text_3,
            TextAlign::Left,
        );
        let countdown = scale
            .style(24., 32.)
            .weight(aurora_text::WEIGHT_LIGHT)
            .tracking(-0.03)
            .tabular(true);
        scene.label(
            line(40, 32),
            &aurora_i18n::format_u64_current(menu.seconds),
            countdown,
            theme.warning,
            TextAlign::Left,
        );
        scene.label(
            line(77, 11),
            &copy.hints[index],
            body,
            theme.text_3,
            TextAlign::Left,
        );

        menu.regions.clear();
        let mut right = x + w - px(10);
        for (index, (label, action)) in [
            (copy.cancel.as_str(), Action::Cancel),
            (copy.rows[4].as_str(), Action::Restart),
            (copy.power_now.as_str(), Action::PowerOff),
        ]
        .into_iter()
        .enumerate()
        .rev()
        {
            let size =
                self.ribbon_text.engine().measure_styled(label, body).ceil() as i32 + 2 * px(8);
            let left = right - size;
            let top = y + px(98);
            let fill = if menu.selection == Some(index) {
                theme.accent_soft
            } else {
                theme.hairline
            };
            let button = Region::new(left, top, size, px(BUTTON_HEIGHT));
            scene.panel(button, 4., fill, Some(theme.hairline));
            let ink = if action == Action::PowerOff {
                theme.danger
            } else {
                theme.text_2
            };
            scene.label(button, label, body, ink, TextAlign::Center);
            dump.rect("session.power.button", button.rect());
            menu.regions.push((button, action));
            right = left - px(4);
        }
        menu.regions.reverse();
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
