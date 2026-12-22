use super::*;
use aurora_common::ipc::{AppCrash, MAX_CRASH_TRACE_BYTES};
use aurora_common::theme::Theme;
use aurora_motion::CubicBezier;

mod crash_stack;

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

fn crash_labels(language: i18n::Language) -> (&'static str, &'static str) {
    use i18n::Language::*;
    match language {
        ZhCn => ("应用意外退出", "确定"),
        En => ("App closed unexpectedly", "OK"),
        Ja => ("アプリが予期せず終了しました", "OK"),
        It => ("Chiusura imprevista dell’app", "OK"),
        De => ("App wurde unerwartet beendet", "OK"),
        Fr => ("L’app s’est fermée inopinément", "OK"),
        Es => ("La app se cerró inesperadamente", "Aceptar"),
        Ru => ("Сбой приложения", "ОК"),
        PtBr => ("O app fechou inesperadamente", "OK"),
    }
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
}

const MENU: [(Action, &str, &str); 6] = [
    (Action::Lock, "lock", "⌘L"),
    (Action::Settings, "settings", ""),
    (Action::Overview, "grid", "⌘↑"),
    (Action::Sleep, "moon", ""),
    (Action::Restart, "refresh", ""),
    (Action::PowerOff, "power", ""),
];

struct MenuLabels {
    rows: [&'static str; 6],
    account: &'static str,
    titles: [&'static str; 2],
    hints: [&'static str; 2],
    warning: &'static str,
    cancel: &'static str,
    power_now: &'static str,
}

fn labels(language: i18n::Language) -> MenuLabels {
    use i18n::Language::*;
    let (rows, account, titles, hints, warning, cancel, power_now) = match language {
        ZhCn => (
            ["锁定屏幕", "设置", "窗口概览", "睡眠", "重启", "关机"],
            "本地账户",
            ["确认关机？", "确认重启？"],
            ["秒后自动关机 · 可随时取消", "秒后自动重启 · 可随时取消"],
            "未保存的文档可能会丢失。",
            "取消",
            "立即关机",
        ),
        En => (
            [
                "Lock screen",
                "Settings",
                "Window overview",
                "Sleep",
                "Restart",
                "Shut down",
            ],
            "Local account",
            ["Shut down?", "Restart?"],
            [
                "Seconds until shutdown · You can cancel",
                "Seconds until restart · You can cancel",
            ],
            "Unsaved documents may be lost.",
            "Cancel",
            "Shut down now",
        ),
        Ja => (
            [
                "画面をロック",
                "設定",
                "ウィンドウ一覧",
                "スリープ",
                "再起動",
                "シャットダウン",
            ],
            "ローカルアカウント",
            ["シャットダウンしますか？", "再起動しますか？"],
            [
                "秒後にシャットダウン · キャンセルできます",
                "秒後に再起動 · キャンセルできます",
            ],
            "保存していない変更が失われる場合があります。",
            "キャンセル",
            "今すぐシャットダウン",
        ),
        It => (
            [
                "Blocca schermo",
                "Impostazioni",
                "Panoramica finestre",
                "Sospendi",
                "Riavvia",
                "Spegni",
            ],
            "Account locale",
            ["Spegnere?", "Riavviare?"],
            [
                "Secondi allo spegnimento · Puoi annullare",
                "Secondi al riavvio · Puoi annullare",
            ],
            "I documenti non salvati potrebbero andare persi.",
            "Annulla",
            "Spegni ora",
        ),
        De => (
            [
                "Bildschirm sperren",
                "Einstellungen",
                "Fensterübersicht",
                "Ruhezustand",
                "Neu starten",
                "Ausschalten",
            ],
            "Lokales Konto",
            ["Ausschalten?", "Neu starten?"],
            [
                "Sekunden bis zum Ausschalten · Abbruch möglich",
                "Sekunden bis zum Neustart · Abbruch möglich",
            ],
            "Ungespeicherte Dokumente können verloren gehen.",
            "Abbrechen",
            "Jetzt ausschalten",
        ),
        Fr => (
            [
                "Verrouiller l’écran",
                "Paramètres",
                "Vue des fenêtres",
                "Mettre en veille",
                "Redémarrer",
                "Éteindre",
            ],
            "Compte local",
            ["Éteindre ?", "Redémarrer ?"],
            [
                "Secondes avant extinction · Annulation possible",
                "Secondes avant redémarrage · Annulation possible",
            ],
            "Les documents non enregistrés peuvent être perdus.",
            "Annuler",
            "Éteindre maintenant",
        ),
        Es => (
            [
                "Bloquear pantalla",
                "Ajustes",
                "Vista de ventanas",
                "Suspender",
                "Reiniciar",
                "Apagar",
            ],
            "Cuenta local",
            ["¿Apagar?", "¿Reiniciar?"],
            [
                "Segundos hasta apagar · Puedes cancelar",
                "Segundos hasta reiniciar · Puedes cancelar",
            ],
            "Puedes perder los documentos sin guardar.",
            "Cancelar",
            "Apagar ahora",
        ),
        Ru => (
            [
                "Заблокировать экран",
                "Настройки",
                "Обзор окон",
                "Спящий режим",
                "Перезагрузить",
                "Выключить",
            ],
            "Локальная учётная запись",
            ["Выключить?", "Перезагрузить?"],
            [
                "Секунд до выключения · Можно отменить",
                "Секунд до перезагрузки · Можно отменить",
            ],
            "Несохранённые документы могут быть потеряны.",
            "Отмена",
            "Выключить сейчас",
        ),
        PtBr => (
            [
                "Bloquear tela",
                "Configurações",
                "Visão geral das janelas",
                "Suspender",
                "Reiniciar",
                "Desligar",
            ],
            "Conta local",
            ["Desligar?", "Reiniciar?"],
            [
                "Segundos até desligar · Você pode cancelar",
                "Segundos até reiniciar · Você pode cancelar",
            ],
            "Documentos não salvos podem ser perdidos.",
            "Cancelar",
            "Desligar agora",
        ),
    };
    MenuLabels {
        rows,
        account,
        titles,
        hints,
        warning,
        cancel,
        power_now,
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

    fn menu(self, width: i32, offset_y: i32) -> Region {
        let w = self.px(MENU_WIDTH);
        Region::new(
            (width - MENU_RIGHT - w).max(0),
            MENU_TOP + offset_y,
            w,
            self.px(MENU_HEIGHT),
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

fn color([r, g, b, a]: [u8; 4]) -> TextColor {
    TextColor::rgba(r, g, b, a)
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
    crashed_app: Option<crash_stack::Stack>,
    deadline: Option<Instant>,
    seconds: u64,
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
            selection: None,
            opening: None,
            confirm: None,
            crashed_app: crashed_app
                .map(|report| crash_stack::Stack::new(report, self.settings.language)),
            deadline: None,
            seconds: CONFIRM_SECONDS,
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
        let mut canvas = Canvas::new_transparent(width, height);
        let theme = Theme::from(&self.settings);
        if let Some(mut stack) = menu.crashed_app.take() {
            self.paint_app_crash(&mut canvas, &mut menu, &theme, &mut stack);
            menu.crashed_app = Some(stack);
            menu.feedback.paint(
                &mut canvas,
                &theme,
                menu.regions.iter().map(|(r, _)| r.custom()),
            );
            match Self::submit_pixels(&menu.surface, &mut menu.pool, width, height, canvas, 1.0) {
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
            SessionScale(self.settings.text_size.factor()).menu(width, offset_y)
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
            // The acrylic source excludes chrome. A full-output blur would
            // cover the ribbon and Dock instead of dimming them in place.
            acrylic.set_enabled(i32::from(
                menu.confirm.is_none() && !self.settings.reduce_transparency && opacity >= 1.0,
            ));
        }
        if let Some(action) = menu.confirm {
            self.paint_power_confirmation(&mut canvas, &mut menu, &theme, &copy, action);
        } else {
            self.paint_session_menu(&mut canvas, &mut menu, rect, &theme, &copy);
        }
        menu.feedback.paint(
            &mut canvas,
            &theme,
            menu.regions.iter().map(|(r, _)| r.custom()),
        );
        if let Err(err) = Self::submit_pixels(
            &menu.surface,
            &mut menu.pool,
            width,
            height,
            canvas,
            opacity,
        ) {
            Self::destroy_overlay_acrylic(menu.acrylic);
            eprintln!("session menu draw failed: {err:?}");
            return;
        }
        if menu.confirm.is_some() && menu.deadline.is_none() {
            menu.deadline = Some(Instant::now() + Duration::from_secs(CONFIRM_SECONDS));
        }
        self.session_menu = Some(menu);
    }

    fn paint_session_menu(
        &mut self,
        canvas: &mut Canvas,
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
        let tint = color(theme.text_2);
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            rect.width as f32,
            rect.height as f32,
            12.0,
            color(theme.glass_strong),
        );
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            rect.width as f32,
            rect.height as f32,
            12.0,
            color(theme.glass_border),
        );

        // .menu-head .ava is a 28 px circle with the local user's initial.
        let name = self.user_name();
        let initial: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
        let avatar = Region::new(x + px(13), y + px(16), px(28), px(28));
        canvas.fill_rounded_rect_with(
            avatar.x as f32,
            avatar.y as f32,
            avatar.width as f32,
            avatar.height as f32,
            avatar.width as f32 / 2.0,
            |ax, ay| {
                let progress = ((ax - avatar.x as f32 + ay - avatar.y as f32)
                    / (2.0 * avatar.width as f32))
                    .clamp(0.0, 1.0);
                let mix = |start: f32, end: f32| (start + (end - start) * progress).round() as u8;
                TextColor::rgb(mix(74.0, 34.0), mix(123.0, 197.0), mix(255.0, 138.0))
            },
        );
        aurora_text::layout::draw_styled_aligned(
            &mut self.text,
            canvas,
            &initial,
            scale.style(9.5, 14.0).weight(WEIGHT_STRONG),
            TextColor::rgb(255, 255, 255),
            avatar.rect(),
            aurora_text::layout::Align::Center,
        );
        // The account name can be longer than the header, even at 100%.
        let name = self.text.rasterize_styled(
            &name,
            scale.style(10.5, 15.0).weight(WEIGHT_LABEL),
            theme.text,
            px(145) as f32,
        );
        canvas.blend_bitmap(&name, x + px(49), y + px(15));
        self.text.draw_styled(
            canvas,
            copy.account,
            x + px(49),
            y + px(32),
            px(145) as f32,
            scale.style(8.5, 12.0),
            color(theme.text_3),
        );
        for (inset, top) in [(MENU_INSET, 53), (MENU_INSET + 2, 152)] {
            canvas.fill_rect(
                x + px(inset),
                y + px(top),
                rect.width as i32 - 2 * px(inset),
                1,
                color(theme.hairline),
            );
        }
        menu.regions.clear();
        for (index, (action, glyph, shortcut)) in MENU.into_iter().enumerate() {
            let row = scale.row(rect, index);
            let top = row.y as i32;
            dump.rect("session.menu.row", row.rect());
            let hovered = menu.selection == Some(index);
            if hovered {
                canvas.fill_rounded_rect(
                    row.x as f32,
                    row.y as f32,
                    row.width as f32,
                    row.height as f32,
                    6.0,
                    color(theme.accent_soft),
                );
            }
            let ink = if action == Action::PowerOff {
                color(theme.danger)
            } else if hovered {
                color(theme.text)
            } else {
                tint
            };
            self.paint_status_icon(
                canvas,
                glyph,
                Region::new(x + px(14), top, px(GLYPH_SIZE), row.height as i32),
                px(GLYPH_SIZE),
                ink,
            );
            self.text.draw_styled(
                canvas,
                copy.rows[index],
                x + px(35),
                top + px(8),
                px(150) as f32,
                scale.style(9.5, 14.0),
                ink,
            );
            let style = scale.style(8.0, 12.0);
            let shortcut_width = self.text.measure_styled(shortcut, style).ceil() as i32;
            self.text.draw_styled(
                canvas,
                shortcut,
                x + px(196) - shortcut_width,
                top + px(9),
                shortcut_width.max(1) as f32,
                style,
                color(theme.text_3),
            );
            menu.regions.push((row, action));
        }
    }

    fn paint_app_crash(
        &mut self,
        canvas: &mut Canvas,
        menu: &mut SessionMenu,
        theme: &Theme,
        stack: &mut crash_stack::Stack,
    ) {
        let (width, height) = (menu.size.0 as i32, menu.size.1 as i32);
        let mut shade = theme.ink;
        shade[3] = if theme.dark { 128 } else { 46 };
        canvas.fill_rect(0, 0, width, height, color(shade));

        let (dialog_width, dialog_height) = if stack.expanded {
            (crash_stack::WIDTH, crash_stack::HEIGHT)
        } else {
            (CRASH_WIDTH, CRASH_HEIGHT)
        };
        let dialog_width = dialog_width.min((width - 32).max(1));
        let (x, y) = ((width - dialog_width) / 2, (height - dialog_height) / 2);
        let radius = METRICS.window_radius;
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            dialog_width as f32,
            dialog_height as f32,
            radius,
            color(theme.surface),
        );
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            dialog_width as f32,
            dialog_height as f32,
            radius,
            color(theme.glass_border),
        );

        let (title, okay) = crash_labels(self.settings.language);
        let icon_x = x + CRASH_PADDING;
        let icon_y = y + CRASH_PADDING + 2;
        let text_x = icon_x + CRASH_ICON + CRASH_ICON_GAP;
        let text_width = (x + dialog_width - CRASH_PADDING - text_x).max(1) as f32;
        canvas.fill_rounded_rect(
            icon_x as f32,
            icon_y as f32,
            CRASH_ICON as f32,
            CRASH_ICON as f32,
            10.0,
            color(theme.danger),
        );
        let icon_style = TextStyle::new(13.0, 20.0, "Inter").weight(aurora_text::WEIGHT_STRONG);
        let mark_x = icon_x
            + ((CRASH_ICON as f32 - self.text.measure_styled("!", icon_style)) / 2.0).round()
                as i32;
        self.text.draw_styled(
            canvas,
            "!",
            mark_x,
            icon_y,
            CRASH_ICON as f32,
            icon_style,
            color(theme.surface),
        );
        let title = aurora_i18n::pseudo_string(title);
        let title = self.text.rasterize_styled(
            &title,
            TextStyle::new(18.0, 24.0, "Inter").weight(WEIGHT_TITLE),
            theme.text,
            text_width,
        );
        canvas.blend_bitmap(&title, text_x, y + CRASH_PADDING);
        let app_id = stack.report.app_id.as_str();
        let name = self
            .app_index(app_id)
            .map_or(app_id, |index| self.apps.entries()[index].name.as_str());
        let name = self.text.rasterize_styled(
            name,
            TextStyle::new(13.0, 20.0, "Inter"),
            theme.text_2,
            text_width,
        );
        canvas.blend_bitmap(&name, text_x, y + CRASH_PADDING + 24 + 6);

        let bx = x + dialog_width - CRASH_PADDING - CRASH_BUTTON_WIDTH;
        let by = y + dialog_height - CRASH_PADDING - CRASH_BUTTON_HEIGHT;
        for inset in [3, 4] {
            canvas.stroke_rounded_rect(
                (bx - inset) as f32,
                (by - inset) as f32,
                (CRASH_BUTTON_WIDTH + inset * 2) as f32,
                (CRASH_BUTTON_HEIGHT + inset * 2) as f32,
                8.0 + inset as f32,
                color(theme.accent),
            );
        }
        let mut button = theme.accent;
        if menu.selection == Some(0) {
            for (value, ink) in button.iter_mut().zip(theme.on_accent) {
                *value = ((u16::from(*value) * 92 + u16::from(ink) * 8) / 100) as u8;
            }
        }
        canvas.fill_rounded_rect(
            bx as f32,
            by as f32,
            CRASH_BUTTON_WIDTH as f32,
            CRASH_BUTTON_HEIGHT as f32,
            8.0,
            color(button),
        );
        let okay = aurora_i18n::pseudo_string(okay);
        let label = TextStyle::new(13.0, 20.0, "Inter").weight(WEIGHT_LABEL);
        let label_x = bx
            + ((CRASH_BUTTON_WIDTH as f32 - self.text.measure_styled(&okay, label)) / 2.0).round()
                as i32;
        self.text.draw_styled(
            canvas,
            &okay,
            label_x,
            by + 7,
            CRASH_BUTTON_WIDTH as f32,
            label,
            color(theme.on_accent),
        );
        menu.regions.clear();
        menu.regions.push((
            Region::new(bx, by, CRASH_BUTTON_WIDTH, CRASH_BUTTON_HEIGHT),
            Action::Cancel,
        ));
        let [show, hide, select, copy, _] = crash_stack::labels(self.settings.language);
        let left = x + CRASH_PADDING;
        let right = x + dialog_width - CRASH_PADDING;
        let toggle = if stack.expanded { hide } else { show };
        self.crash_button(
            canvas,
            menu,
            theme,
            (left, by),
            false,
            toggle,
            Action::ToggleStack,
        );
        if stack.expanded {
            stack.paint(
                canvas,
                &mut self.text,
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
                canvas,
                menu,
                theme,
                (right, tools_y),
                true,
                copy,
                Action::CopyStack,
            );
            self.crash_button(
                canvas,
                menu,
                theme,
                (right - copy_width - 8, tools_y),
                true,
                select,
                Action::SelectStack,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn crash_button(
        &mut self,
        canvas: &mut Canvas,
        menu: &mut SessionMenu,
        theme: &Theme,
        (edge, y): (i32, i32),
        align_right: bool,
        label: &str,
        action: Action,
    ) -> i32 {
        let label = aurora_i18n::pseudo_string(label);
        let style = TextStyle::new(13.0, 20.0, "Inter").weight(WEIGHT_LABEL);
        let w = self.text.measure_styled(&label, style).ceil() as i32 + 26;
        let x = if align_right { edge - w } else { edge };
        let hover = menu.selection == Some(menu.regions.len());
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            w as f32,
            34.0,
            8.0,
            color(if hover { theme.card() } else { theme.surface }),
        );
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            w as f32,
            34.0,
            8.0,
            color(theme.glass_border),
        );
        self.text.draw_styled(
            canvas,
            &label,
            x + 13,
            y + 7,
            (w - 24) as f32,
            style,
            color(theme.text),
        );
        menu.regions.push((Region::new(x, y, w, 34), action));
        w
    }

    fn paint_power_confirmation(
        &mut self,
        canvas: &mut Canvas,
        menu: &mut SessionMenu,
        theme: &Theme,
        copy: &MenuLabels,
        action: Action,
    ) {
        let width = menu.size.0 as i32;
        let height = menu.size.1 as i32;
        // .power-backdrop uses a different scrim for each theme.
        let scrim = if theme.dark {
            TextColor::rgba(2, 5, 6, 128)
        } else {
            TextColor::rgba(11, 26, 22, 46)
        };
        canvas.fill_rect(0, 0, width, height, scrim);
        let scale = SessionScale(self.settings.text_size.factor());
        let px = |value| scale.px(value);
        let w = px(DIALOG_WIDTH);
        let h = px(DIALOG_HEIGHT);
        let x = (width - w) / 2;
        let y = (height - h) / 2;
        let dump = aurora_text::LayoutDump::from_env();
        dump.rect("session.power", Region::new(x, y, w, h).rect());
        let content_width = (w - 2 * px(10)) as f32;
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            w as f32,
            h as f32,
            8.0,
            color(theme.surface),
        );
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            w as f32,
            h as f32,
            8.0,
            color(theme.hairline),
        );
        let index = usize::from(action == Action::Restart);
        let title = scale.style(9.0, 13.0).weight(WEIGHT_TITLE);
        let body = scale.style(7.0, 11.2);
        let muted = color(theme.text_3);
        self.text.draw_styled(
            canvas,
            copy.titles[index],
            x + px(10),
            y + px(10),
            content_width,
            title,
            color(theme.text),
        );
        self.text.draw_styled(
            canvas,
            copy.warning,
            x + px(10),
            y + px(25),
            content_width,
            body,
            muted,
        );
        self.text.draw_styled(
            canvas,
            &menu.seconds.to_string(),
            x + px(10),
            y + px(40),
            content_width,
            scale
                .style(24.0, 32.0)
                .weight(aurora_text::WEIGHT_LIGHT)
                .tracking(-0.03)
                .tabular(true),
            color(theme.warning),
        );
        self.text.draw_styled(
            canvas,
            copy.hints[index],
            x + px(10),
            y + px(77),
            content_width,
            body,
            muted,
        );

        menu.regions.clear();
        let mut right = x + w - px(10);
        for (index, (label, action)) in [
            (copy.cancel, Action::Cancel),
            (copy.rows[4], Action::Restart),
            (copy.power_now, Action::PowerOff),
        ]
        .into_iter()
        .enumerate()
        .rev()
        {
            let size = self.text.measure_styled(label, body).ceil() as i32 + 2 * px(8);
            let left = right - size;
            let top = y + px(98);
            let fill = if menu.selection == Some(index) {
                theme.accent_soft
            } else {
                theme.hairline
            };
            canvas.fill_rounded_rect(
                left as f32,
                top as f32,
                size as f32,
                px(BUTTON_HEIGHT) as f32,
                4.0,
                color(fill),
            );
            canvas.stroke_rounded_rect(
                left as f32,
                top as f32,
                size as f32,
                px(BUTTON_HEIGHT) as f32,
                4.0,
                color(theme.hairline),
            );
            let ink = if action == Action::PowerOff {
                theme.danger
            } else {
                theme.text_2
            };
            self.text.draw_styled(
                canvas,
                label,
                left + px(8),
                top + px(4),
                (size - 2 * px(8)) as f32 + 1.0,
                body,
                color(ink),
            );
            let button = Region::new(left, top, size, px(BUTTON_HEIGHT));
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
                        .menu(menu.size.0 as i32, 0)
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
            Action::Cancel | Action::ToggleStack | Action::SelectStack | Action::CopyStack => {}
        }
    }
}
