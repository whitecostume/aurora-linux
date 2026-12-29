mod l10n {
    include!(concat!(env!("OUT_DIR"), "/i18n_calendar.rs"));
}
mod model;
mod view;

use std::time::Duration;

use anyhow::Result;
use aurora_common::{
    calendar::{APP_ID, CLIENT_HEIGHT, CLIENT_WIDTH, initial_client_size},
    i18n,
    settings::{CalendarEdit, Settings},
};
use aurora_ics::Agenda;
use aurora_text::{Movement, TextInput};
use aurora_ui::{
    app::{
        AppConfig, AppContext, AppImeField, AppKeysym, AppPointerKind, AuroraApp, KeyInput,
        PointerInput, run_app,
    },
    ime::{ImePurpose, TextInputSession},
    scene::{CursorHint, HitInfo, PresentBackend, SceneNode},
};
use chrono::{Datelike, Days, Local, Months, NaiveDate};
use l10n::{Key, t};

use model::{Control, Field, Form};
use view::{Hit, Scene};

fn main() -> Result<()> {
    aurora_common::set_app_oom_score();
    let settings = Settings::load();
    i18n::set_language(settings.language);
    let agenda = Agenda::load();
    let today = Local::now().date_naive();
    let selected = std::env::args()
        .nth(1)
        .and_then(|value| NaiveDate::parse_from_str(&value, "%Y-%m-%d").ok())
        .filter(|date| (1..=9999).contains(&date.year()))
        .unwrap_or(today);

    let mut config = AppConfig::new(APP_ID, t(Key::Title), CLIENT_WIDTH, CLIENT_HEIGHT);
    config.min_size = Some((360, 300));
    config.max_floating_size = Some((CLIENT_WIDTH, CLIENT_HEIGHT));
    config.initial_size_from_output = Some(initial_client_size);
    config.backend = PresentBackend::Auto;
    config.tick_interval = Duration::from_millis(150);
    config.watch_settings = true;
    config.watch_data_files = vec!["calendar.json"];
    config.enable_clipboard = true;
    config.enable_ime = true;
    config.settings = Some(settings.clone());

    let app = CalendarApp {
        agenda,
        selected,
        today,
        form: None,
        hits: Vec::new(),
        focus: None,
        focus_visible: false,
        hover: None,
        pressed: None,
        paste_target: None,
        body_scroll: 0,
        form_scroll: 0,
        scroll_max: 0,
        reveal_focus: false,
        last_text_size: settings.text_size,
        pending_dumps: Vec::new(),
        month_transition: aurora_ui::widgets::motion::ViewTransition::default(),
    };

    run_app(config, app)?;
    Ok(())
}

struct CalendarApp {
    agenda: Agenda,
    selected: NaiveDate,
    today: NaiveDate,
    form: Option<Form>,
    hits: Vec<Hit>,
    focus: Option<Control>,
    focus_visible: bool,
    hover: Option<Control>,
    pressed: Option<Control>,
    paste_target: Option<Field>,
    body_scroll: i32,
    form_scroll: i32,
    scroll_max: i32,
    reveal_focus: bool,
    last_text_size: aurora_common::settings::TextSize,
    pending_dumps: Vec<(String, aurora_text::InputRect, i32)>,
    month_transition: aurora_ui::widgets::motion::ViewTransition<(i32, u32)>,
}

impl CalendarApp {
    fn hit(&self, x: f64, y: f64) -> Option<Hit> {
        let menu_open = self
            .form
            .as_ref()
            .is_some_and(|form| form.choices.is_some());
        self.hits.iter().rev().copied().find(|hit| {
            (!menu_open || matches!(hit.control, Control::Choice(_))) && hit.contains(x, y)
        })
    }

    fn scroll(&mut self, delta: i32, ctx: &mut AppContext<'_>) {
        let scroll = if self.form.is_some() {
            &mut self.form_scroll
        } else {
            &mut self.body_scroll
        };
        let next = scroll.saturating_add(delta).clamp(0, self.scroll_max);
        if next != *scroll {
            *scroll = next;
            ctx.request_redraw();
        }
    }

    fn set_focus(&mut self, control: Control, visible: bool, ctx: &mut AppContext<'_>) {
        if self.focus != Some(control) {
            self.paste_target = None;
        }
        self.focus = Some(control);
        self.focus_visible = visible;
        self.reveal_focus = visible;
        ctx.request_redraw();
    }

    fn select_day(&mut self, date: NaiveDate, ctx: &mut AppContext<'_>) {
        if (1..=9999).contains(&date.year()) {
            self.selected = date;
            ctx.request_redraw();
        }
    }

    fn activate(&mut self, control: Control, keyboard: bool, ctx: &mut AppContext<'_>) {
        if !matches!(control, Control::Field(_)) {
            aurora_common::ipc::emit_sound_event(aurora_common::ipc::SoundEvent::ButtonClick, None);
        }
        // Enter in a text field submits the form without moving its focus to
        // the Save button, so validation can leave the caret in that field.
        let submitting_field =
            control == Control::Save && keyboard && matches!(self.focus, Some(Control::Field(_)));
        if !submitting_field {
            self.set_focus(control, keyboard, ctx);
        }
        match control {
            Control::Previous | Control::Next => {
                let first = self.selected.with_day(1).unwrap_or(self.selected);
                let month = if control == Control::Previous {
                    first.checked_sub_months(Months::new(1))
                } else {
                    first.checked_add_months(Months::new(1))
                };
                if let Some(date) = month {
                    self.select_day(date, ctx);
                    self.body_scroll = 0;
                }
            }
            Control::Today => {
                self.select_day(self.today, ctx);
                self.body_scroll = 0;
            }
            Control::Day(date) => self.select_day(date, ctx),
            Control::New => self.open_form(CalendarEdit::New, control, keyboard, ctx),
            Control::Edit(index) => {
                if let Some(edit) = self
                    .agenda
                    .on(self.selected)
                    .get(index)
                    .and_then(|item| item.edit())
                {
                    self.open_form(edit, control, keyboard, ctx);
                }
            }
            Control::Field(field) => {
                if let Some(form) = &mut self.form
                    && let Some(index) = form.option(field)
                {
                    form.choices = Some((field, index));
                    ctx.request_redraw();
                }
            }
            Control::Choice(index) => {
                if let Some(form) = &mut self.form
                    && let Some((field, _)) = form.choices
                {
                    form.select_option(field, index);
                    self.set_focus(Control::Field(field), keyboard, ctx);
                }
            }
            Control::Cancel => self.close_form(keyboard, ctx),
            Control::Save => {
                if let Some(form) = self.form.as_mut() {
                    match form.save() {
                        Ok(date) => {
                            let same_day = date == self.selected;
                            self.select_day(date, ctx);
                            self.agenda = Agenda::load();
                            self.close_form(keyboard, ctx);
                            if !same_day {
                                self.set_focus(Control::Day(date), keyboard, ctx);
                            }
                        }
                        Err(error) => {
                            form.error = Some(error);
                            self.reveal_focus = true;
                            ctx.request_redraw();
                        }
                    }
                }
            }
        }
    }

    fn open_form(
        &mut self,
        edit: CalendarEdit,
        control: Control,
        keyboard: bool,
        ctx: &mut AppContext<'_>,
    ) {
        self.form = Some(Form::new(edit, self.selected, control));
        self.form_scroll = 0;
        self.hover = None;
        self.set_focus(Control::Field(Field::Title), keyboard, ctx);
    }

    fn close_form(&mut self, keyboard: bool, ctx: &mut AppContext<'_>) {
        if let Some(form) = self.form.take() {
            self.hover = None;
            self.set_focus(form.return_focus, keyboard, ctx);
        }
    }

    fn tab(&mut self, reverse: bool, ctx: &mut AppContext<'_>) {
        let controls = if let Some(form) = self.form.as_mut() {
            form.choices = None;
            [
                Field::Title,
                Field::Date,
                Field::Mode,
                Field::Start,
                Field::End,
                Field::Zone,
                Field::Repeat,
            ]
            .into_iter()
            .filter(|field| !form.all_day || !field.is_time())
            .map(Control::Field)
            .chain([Control::Cancel, Control::Save])
            .collect::<Vec<_>>()
        } else {
            [
                Control::Previous,
                Control::Next,
                Control::Today,
                Control::New,
                Control::Day(self.selected),
            ]
            .into_iter()
            .chain(
                self.agenda
                    .on(self.selected)
                    .iter()
                    .enumerate()
                    .filter_map(|(index, item)| (!item.imported).then_some(Control::Edit(index))),
            )
            .collect::<Vec<_>>()
        };
        let index = self
            .focus
            .and_then(|focus| controls.iter().position(|item| *item == focus));
        let length = controls.len();
        let index = match (index, reverse) {
            (Some(index), true) => (index + length - 1) % length,
            (Some(index), false) => (index + 1) % length,
            (None, true) => length - 1,
            (None, false) => 0,
        };
        self.set_focus(controls[index], true, ctx);
    }
}

impl AuroraApp for CalendarApp {
    fn build(&mut self, ctx: &mut AppContext<'_>) -> SceneNode {
        let modal = self.form.is_some();
        let width = ctx.width();
        let height = ctx.height();
        let settings = ctx.settings().clone();
        let preedit_preview = self
            .form
            .as_ref()
            .filter(|_| self.focus == Some(Control::Field(Field::Title)))
            .and_then(|form| ctx.ime().preview(&form.title));

        let frame = view::build(
            ctx.fonts(),
            Scene {
                width,
                height,
                settings: &settings,
                agenda: &self.agenda,
                today: self.today,
                selected: self.selected,
                focus: self.focus.filter(|_| self.focus_visible),
                input_focus: self.focus,
                hover: self.hover,
                scroll: if modal {
                    self.form_scroll
                } else {
                    self.body_scroll
                },
                background_scroll: self.body_scroll,
                reveal_focus: std::mem::take(&mut self.reveal_focus),
                form: self.form.as_mut(),
                title_preedit: preedit_preview,
            },
        );
        self.scroll_max = frame.scroll_max;
        if modal {
            self.form_scroll = frame.scroll;
        } else {
            self.body_scroll = frame.scroll;
        }
        self.hits = frame.hits;
        self.pending_dumps = frame.dumps;
        let month_key = (self.selected.year(), self.selected.month());
        let (month_gen, month_dir) = self.month_transition.observe_ord(month_key);
        let mut root = frame.root;
        // UF36: horizontal month slide on month change + modal dialog reveal.
        if month_gen > 0
            && let Some(month_node) =
                aurora_ui::widgets::motion::find_node_mut(&mut root, "cal.month")
        {
            let dir = if month_dir == 0 {
                1.0
            } else {
                f32::from(month_dir)
            };
            aurora_ui::widgets::motion::apply_view_transition(
                month_node,
                ctx.animator(),
                "cal.month.slide",
                month_gen,
                dir * 32.0,
                0.0,
                aurora_ui::anim::SpringConfig::SNAPPY,
            );
        }
        if modal && let Some(dialog) = root.children.last_mut() {
            aurora_ui::widgets::motion::apply_panel_reveal(
                dialog,
                ctx.animator(),
                "cal.modal",
                0.0,
                8.0,
                0.94,
            );
        }
        root
    }

    fn after_present(&mut self, ctx: &mut AppContext<'_>) {
        if !self.pending_dumps.is_empty() {
            view::flush_dumps(&self.pending_dumps);
            self.pending_dumps.clear();
        }
        if self.focus == Some(Control::Field(Field::Title))
            && let Some(form) = self.form.as_ref()
            && let Some(hit) = self
                .hits
                .iter()
                .find(|hit| hit.control == Control::Field(Field::Title))
        {
            ctx.sync_ime(Some(AppImeField {
                field: &form.title,
                cursor_rect: [hit.rect.x, hit.rect.y, hit.rect.width, hit.rect.height],
                purpose: ImePurpose::Normal,
            }));
        } else {
            ctx.sync_ime(None);
        }
    }

    fn on_resize(&mut self, _ctx: &mut AppContext<'_>, _width: i32, _height: i32) {
        self.reveal_focus = true;
    }

    fn on_pointer(&mut self, ctx: &mut AppContext<'_>, event: PointerInput) {
        let hit = self.hit(event.x, event.y);
        match event.kind {
            AppPointerKind::Enter { .. } | AppPointerKind::Motion { .. } => {
                let hover = hit.map(|h| h.control);
                if self.hover != hover {
                    self.hover = hover;
                    ctx.request_redraw();
                }
            }
            AppPointerKind::Leave { .. } => {
                if self.hover.take().is_some() {
                    ctx.request_redraw();
                }
                self.pressed = None;
            }
            AppPointerKind::Press { button: 0x110, .. } => {
                self.pressed = hit.map(|h| h.control);
                if let Some(hit) = hit
                    && let Control::Field(field) = hit.control
                    && let Some(input) = self.form.as_mut().and_then(|form| form.input(field))
                {
                    let (style, padding) = view::form_input_metrics(ctx.settings());
                    let metrics = ctx.fonts_mut().measure_input(
                        input.text(),
                        style.font_size,
                        style.line_height,
                        style.family,
                        (hit.rect.width as f32 - 2.0 * padding).max(1.0),
                    );
                    let position = event.x as f32 - hit.rect.x as f32 - padding + input.scroll();
                    if let Some((index, _)) =
                        metrics.caret_x.iter().enumerate().min_by(|(_, a), (_, b)| {
                            (*a - position).abs().total_cmp(&(*b - position).abs())
                        })
                    {
                        input.pointer_press(index, event.modifiers.shift);
                    }
                    self.set_focus(hit.control, false, ctx);
                }
            }
            AppPointerKind::Release { button: 0x110, .. } => {
                let pressed = self.pressed.take();
                if let Some(hit) = hit
                    && pressed == Some(hit.control)
                {
                    self.activate(hit.control, false, ctx);
                } else if let Some(form) = self.form.as_mut()
                    && form.choices.take().is_some()
                {
                    ctx.request_redraw();
                }
            }
            AppPointerKind::Axis { vertical, .. } => {
                let delta = if vertical.absolute != 0.0 {
                    vertical.absolute.round() as i32
                } else {
                    vertical.discrete * 36
                };
                self.scroll(delta, ctx);
            }
            _ => {}
        }
    }

    fn on_key(&mut self, ctx: &mut AppContext<'_>, event: KeyInput) {
        if !event.pressed {
            return;
        }
        let key = event.keysym;
        let ctrl = event.modifiers.ctrl;
        let shift = event.modifiers.shift;
        if matches!(key, AppKeysym::Tab | AppKeysym::ISO_Left_Tab) {
            self.tab(shift || key == AppKeysym::ISO_Left_Tab, ctx);
            return;
        }
        if let Some(form) = &mut self.form {
            if let Some((field, index)) = form.choices {
                let length = view::option_count(field);
                match key {
                    AppKeysym::Escape => form.choices = None,
                    AppKeysym::Up => form.choices = Some((field, (index + length - 1) % length)),
                    AppKeysym::Down => form.choices = Some((field, (index + 1) % length)),
                    AppKeysym::space | AppKeysym::Return | AppKeysym::KP_Enter => {
                        form.select_option(field, index);
                    }
                    _ => return,
                }
                ctx.request_redraw();
                return;
            }
            if key == AppKeysym::Escape {
                self.close_form(true, ctx);
                return;
            }
            if let Some(Control::Field(field)) = self.focus {
                if let Some(input) = form.input(field) {
                    match key {
                        AppKeysym::Return | AppKeysym::KP_Enter => {
                            self.activate(Control::Save, true, ctx);
                        }
                        AppKeysym::a if ctrl => {
                            input.select_all();
                            ctx.request_redraw();
                        }
                        AppKeysym::c | AppKeysym::x if ctrl => {
                            if let Some(text) = input.selected_text() {
                                ctx.copy_text(text, Some(event.serial));
                                if key == AppKeysym::x {
                                    input.delete_forward();
                                }
                                ctx.request_redraw();
                            }
                        }
                        AppKeysym::v if ctrl => {
                            self.paste_target = Some(field);
                            ctx.request_paste();
                        }
                        _ => {
                            if edit_input(input, &event, ctrl, shift) {
                                ctx.request_redraw();
                            }
                        }
                    }
                    return;
                }
                if matches!(key, AppKeysym::Up | AppKeysym::Down) {
                    self.activate(Control::Field(field), true, ctx);
                    return;
                }
            }
        } else if let Some(Control::Day(date)) = self.focus {
            let target = match key {
                AppKeysym::Left => date.checked_sub_days(Days::new(1)),
                AppKeysym::Right => date.checked_add_days(Days::new(1)),
                AppKeysym::Up => date.checked_sub_days(Days::new(7)),
                AppKeysym::Down => date.checked_add_days(Days::new(7)),
                _ => None,
            };
            if let Some(date) = target
                && (1..=9999).contains(&date.year())
            {
                self.activate(Control::Day(date), true, ctx);
                return;
            }
        }
        if matches!(
            key,
            AppKeysym::Return | AppKeysym::KP_Enter | AppKeysym::space
        ) && let Some(control) = self.focus
        {
            self.activate(control, true, ctx);
        } else if key == AppKeysym::Page_Down || key == AppKeysym::Page_Up {
            let step = (ctx.height() - 80).max(40);
            self.scroll(
                if key == AppKeysym::Page_Down {
                    step
                } else {
                    -step
                },
                ctx,
            );
        }
    }

    fn on_focus_lost(&mut self, ctx: &mut AppContext<'_>) {
        self.focus_visible = false;
        self.paste_target = None;
        ctx.request_redraw();
    }

    fn on_paste(&mut self, ctx: &mut AppContext<'_>, text: String) {
        if let Some(field) = self.paste_target.take()
            && self.focus == Some(Control::Field(field))
            && let Some(input) = self.form.as_mut().and_then(|form| form.input(field))
            && input.insert_str(&text)
        {
            ctx.request_redraw();
        }
    }

    fn on_ime_ready(&mut self, ctx: &mut AppContext<'_>, ime: &mut TextInputSession) {
        if self.focus == Some(Control::Field(Field::Title))
            && let Some(form) = self.form.as_mut()
        {
            if ime.apply_pending(&mut form.title).any() {
                ctx.request_redraw();
            }
        } else {
            ime.discard_pending();
        }
    }

    fn on_settings_changed(&mut self, ctx: &mut AppContext<'_>, settings: &Settings) {
        self.reveal_focus |= settings.text_size != self.last_text_size;
        self.last_text_size = settings.text_size;
        ctx.set_title(t(Key::Title));
        self.agenda = Agenda::load();
        ctx.request_redraw();
    }

    fn on_data_changed(&mut self, ctx: &mut AppContext<'_>) {
        self.agenda = Agenda::load();
        ctx.request_redraw();
    }

    fn on_tick(&mut self, ctx: &mut AppContext<'_>) {
        let today = Local::now().date_naive();
        if self.today != today {
            self.today = today;
            ctx.request_redraw();
        }
    }

    fn cursor_hint(&self, hit: Option<&HitInfo>) -> CursorHint {
        hit.map_or(CursorHint::Default, |h| h.cursor)
    }
}

fn edit_input(input: &mut TextInput, event: &KeyInput, ctrl: bool, shift: bool) -> bool {
    match event.keysym {
        AppKeysym::BackSpace => return input.backspace(),
        AppKeysym::Delete => return input.delete_forward(),
        AppKeysym::Left => input.move_caret(
            if ctrl {
                Movement::WordLeft
            } else {
                Movement::Left
            },
            shift,
        ),
        AppKeysym::Right => input.move_caret(
            if ctrl {
                Movement::WordRight
            } else {
                Movement::Right
            },
            shift,
        ),
        AppKeysym::Home => input.move_caret(Movement::Home, shift),
        AppKeysym::End => input.move_caret(Movement::End, shift),
        _ => {
            return !ctrl
                && event
                    .utf8
                    .as_deref()
                    .is_some_and(|text| input.insert_str(text));
        }
    }
    true
}
