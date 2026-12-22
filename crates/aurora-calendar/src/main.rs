mod l10n {
    include!(concat!(env!("OUT_DIR"), "/i18n_calendar.rs"));
}
mod model;
mod view;
mod wayland;

use std::{
    num::NonZeroU32,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result};
use aurora_common::{
    calendar::{APP_ID, CLIENT_HEIGHT, CLIENT_WIDTH},
    i18n,
    settings::{CalendarEdit, Settings},
};
use aurora_ics::Agenda;
use aurora_text::{Movement, TextInput, TextRenderer, WaylandClipboard};
use chrono::{Datelike, Days, Local, Months, NaiveDate};
use l10n::{Key, t};
use smithay_client_toolkit::{
    compositor::CompositorState,
    output::OutputState,
    reexports::{
        calloop::EventLoop,
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, QueueHandle,
            globals::registry_queue_init,
            protocol::{wl_keyboard::WlKeyboard, wl_pointer::WlPointer, wl_shm},
        },
    },
    registry::RegistryState,
    seat::{
        SeatState,
        keyboard::{KeyEvent, Keysym, Modifiers},
    },
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell,
            window::{Window, WindowDecorations},
        },
    },
    shm::{Shm, slot::SlotPool},
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3, zwp_text_input_v3::ZwpTextInputV3,
};

use model::{Control, Field, Form};
use view::{Hit, Scene};

fn main() -> Result<()> {
    aurora_common::set_app_oom_score();
    let settings = Settings::load();
    i18n::set_language(settings.language);
    let mut data_watch = aurora_common::settings::data::Watch::new(&["calendar.json"]);
    let agenda = Agenda::load();
    let today = Local::now().date_naive();
    let selected = std::env::args()
        .nth(1)
        .and_then(|value| NaiveDate::parse_from_str(&value, "%Y-%m-%d").ok())
        .filter(|date| (1..=9999).contains(&date.year()))
        .unwrap_or(today);

    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, queue) = registry_queue_init(&connection)?;
    let qh = queue.handle();
    let mut events: EventLoop<App> = EventLoop::try_new()?;
    WaylandSource::new(connection, queue).insert(events.handle())?;
    let compositor = CompositorState::bind(&globals, &qh)?;
    let shell = XdgShell::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;
    // Bind outputs before requesting the first xdg configure so the window
    // can choose its initial size from the current output mode.
    let outputs = OutputState::new(&globals, &qh);
    let window = shell.create_window(
        compositor.create_surface(&qh),
        WindowDecorations::RequestServer,
        &qh,
    );
    window.set_title(t(Key::Title));
    window.set_app_id(APP_ID);
    window.set_min_size(Some((360, 300)));
    window.commit();
    let pool = SlotPool::new((CLIENT_WIDTH * CLIENT_HEIGHT * 4) as usize, &shm)?;
    let mut app = App {
        feedback: aurora_ui::Feedback::default(),
        registry: RegistryState::new(&globals),
        outputs,
        seats: SeatState::new(&globals, &qh),
        shm,
        window,
        pool,
        keyboard: None,
        pointer: None,
        modifiers: Modifiers::default(),
        clipboard: WaylandClipboard::bind(&globals, &qh)?,
        paste_target: None,
        ime_manager: globals.bind(&qh, 1..=1, ()).ok(),
        ime: None,
        ime_entered: false,
        ime_enabled: false,
        ime_commit: String::new(),
        width: CLIENT_WIDTH,
        height: CLIENT_HEIGHT,
        configured: false,
        resize_pending: false,
        dirty: true,
        exit: false,
        last_configure: (None, None),
        settings,
        last_settings: Settings::mtime(),
        agenda,
        selected,
        today,
        form: None,
        hits: Vec::new(),
        focus: None,
        focus_visible: false,
        hover: None,
        pressed: None,
        body_scroll: 0,
        form_scroll: 0,
        scroll_max: 0,
        reveal_focus: false,
        text: TextRenderer::new(),
    };
    let mut refresh = Instant::now();
    while !app.exit {
        events.dispatch(app.feedback.timeout(Duration::from_millis(150)), &mut app)?;
        app.dirty |= app.feedback.animating();
        if app.exit {
            break;
        }
        if let Some(text) = app.clipboard.take_paste()
            && let Some(field) = app.paste_target.take()
            && app.focus == Some(Control::Field(field))
            && let Some(input) = app.form.as_mut().and_then(|form| form.input(field))
        {
            app.dirty |= input.insert_str(&text);
        }
        if refresh.elapsed() >= Duration::from_secs(1) {
            refresh = Instant::now();
            let mtime = Settings::mtime();
            if data_watch.changed() || mtime != app.last_settings {
                app.last_settings = mtime;
                app.reload();
            }
            let today = Local::now().date_naive();
            app.dirty |= app.today != today;
            app.today = today;
        }
        if app.configured && app.dirty {
            app.draw()?;
        }
    }
    Ok(())
}

struct App {
    feedback: aurora_ui::Feedback,
    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    shm: Shm,
    window: Window,
    pool: SlotPool,
    keyboard: Option<WlKeyboard>,
    pointer: Option<WlPointer>,
    modifiers: Modifiers,
    clipboard: WaylandClipboard,
    paste_target: Option<Field>,
    ime_manager: Option<ZwpTextInputManagerV3>,
    ime: Option<ZwpTextInputV3>,
    ime_entered: bool,
    ime_enabled: bool,
    ime_commit: String,
    width: i32,
    height: i32,
    configured: bool,
    resize_pending: bool,
    last_configure: (Option<NonZeroU32>, Option<NonZeroU32>),
    dirty: bool,
    exit: bool,
    settings: Settings,
    last_settings: Option<SystemTime>,
    agenda: Agenda,
    selected: NaiveDate,
    today: NaiveDate,
    form: Option<Form>,
    hits: Vec<Hit>,
    focus: Option<Control>,
    focus_visible: bool,
    hover: Option<Control>,
    pressed: Option<Control>,
    body_scroll: i32,
    form_scroll: i32,
    scroll_max: i32,
    reveal_focus: bool,
    text: TextRenderer,
}

impl App {
    fn reload(&mut self) {
        let settings = Settings::load();
        self.reveal_focus |= settings.text_size != self.settings.text_size;
        self.settings = settings;
        i18n::set_language(self.settings.language);
        self.window.set_title(t(Key::Title));
        self.agenda = Agenda::load();
        self.dirty = true;
    }

    fn draw(&mut self) -> Result<()> {
        let modal = self.form.is_some();
        let mut frame = view::draw(
            &mut self.text,
            Scene {
                width: self.width,
                height: self.height,
                settings: &self.settings,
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
            },
        );
        self.scroll_max = frame.scroll_max;
        if modal {
            self.form_scroll = frame.scroll;
        } else {
            self.body_scroll = frame.scroll;
        }
        self.hits = frame.hits;
        self.sync_ime();
        let (buffer, output) = self.pool.create_buffer(
            self.width,
            self.height,
            self.width * 4,
            wl_shm::Format::Xrgb8888,
        )?;
        let controls = self.hits.iter().rev().filter_map(|hit| {
            if matches!(hit.control, Control::Field(_)) {
                return None;
            }
            let rect = aurora_ui::Region::from(hit.rect);
            Some(
                hit.clip
                    .map_or(rect, |clip| rect.clipped(clip.into()))
                    .custom(),
            )
        });
        self.feedback.paint(
            &mut frame.canvas,
            &aurora_common::theme::Theme::from(&self.settings),
            controls,
        );
        let pixels = frame.canvas.into_pixels();
        for (dst, src) in output
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(pixels.as_chunks::<4>().0)
        {
            *dst = [src[2], src[1], src[0], 255];
        }
        let surface = self.window.wl_surface();
        buffer.attach_to(surface)?;
        surface.damage_buffer(0, 0, self.width, self.height);
        self.window.commit();
        self.dirty = false;
        Ok(())
    }

    fn hit(&self, x: f64, y: f64) -> Option<Hit> {
        let menu_open = self
            .form
            .as_ref()
            .is_some_and(|form| form.choices.is_some());
        self.hits.iter().rev().copied().find(|hit| {
            (!menu_open || matches!(hit.control, Control::Choice(_))) && hit.contains(x, y)
        })
    }

    fn scroll(&mut self, delta: i32) {
        let scroll = if self.form.is_some() {
            &mut self.form_scroll
        } else {
            &mut self.body_scroll
        };
        let next = scroll.saturating_add(delta).clamp(0, self.scroll_max);
        self.dirty |= next != *scroll;
        *scroll = next;
    }

    fn set_focus(&mut self, control: Control, visible: bool) {
        if self.focus != Some(control) {
            self.paste_target = None;
        }
        self.focus = Some(control);
        self.focus_visible = visible;
        self.reveal_focus = visible;
        self.dirty = true;
    }

    fn select_day(&mut self, date: NaiveDate) {
        if (1..=9999).contains(&date.year()) {
            self.selected = date;
            self.dirty = true;
        }
    }

    fn activate(&mut self, control: Control, keyboard: bool) {
        // Enter in a text field submits the form without moving its focus to
        // the Save button, so validation can leave the caret in that field.
        let submitting_field =
            control == Control::Save && keyboard && matches!(self.focus, Some(Control::Field(_)));
        if !submitting_field {
            self.set_focus(control, keyboard);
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
                    self.select_day(date);
                    self.body_scroll = 0;
                }
            }
            Control::Today => {
                self.select_day(self.today);
                self.body_scroll = 0;
            }
            Control::Day(date) => self.select_day(date),
            Control::New => self.open_form(CalendarEdit::New, control, keyboard),
            Control::Edit(index) => {
                if let Some(edit) = self
                    .agenda
                    .on(self.selected)
                    .get(index)
                    .and_then(|item| item.edit())
                {
                    self.open_form(edit, control, keyboard);
                }
            }
            Control::Field(field) => {
                if let Some(form) = &mut self.form
                    && let Some(index) = form.option(field)
                {
                    form.choices = Some((field, index));
                }
            }
            Control::Choice(index) => {
                if let Some(form) = &mut self.form
                    && let Some((field, _)) = form.choices
                {
                    form.select_option(field, index);
                    self.set_focus(Control::Field(field), keyboard);
                }
            }
            Control::Cancel => self.close_form(keyboard),
            Control::Save => {
                if let Some(form) = self.form.as_mut() {
                    match form.save() {
                        Ok(date) => {
                            let same_day = date == self.selected;
                            self.select_day(date);
                            self.reload();
                            self.close_form(keyboard);
                            if !same_day {
                                self.set_focus(Control::Day(date), keyboard);
                            }
                        }
                        Err(error) => {
                            form.error = Some(error);
                            self.reveal_focus = true;
                            self.dirty = true;
                        }
                    }
                }
            }
        }
    }

    fn open_form(&mut self, edit: CalendarEdit, control: Control, keyboard: bool) {
        self.form = Some(Form::new(edit, self.selected, control));
        self.form_scroll = 0;
        self.hover = None;
        self.set_focus(Control::Field(Field::Title), keyboard);
    }

    fn close_form(&mut self, keyboard: bool) {
        if let Some(form) = self.form.take() {
            self.hover = None;
            self.set_focus(form.return_focus, keyboard);
        }
    }

    fn tab(&mut self, reverse: bool) {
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
        self.set_focus(controls[index], true);
    }

    fn key(&mut self, qh: &QueueHandle<Self>, serial: u32, event: KeyEvent) {
        let key = event.keysym;
        let ctrl = self.modifiers.ctrl;
        let shift = self.modifiers.shift;
        if matches!(key, Keysym::Tab | Keysym::ISO_Left_Tab) {
            self.tab(shift || key == Keysym::ISO_Left_Tab);
            return;
        }
        if let Some(form) = &mut self.form {
            if let Some((field, index)) = form.choices {
                let length = view::option_count(field);
                match key {
                    Keysym::Escape => form.choices = None,
                    Keysym::Up => form.choices = Some((field, (index + length - 1) % length)),
                    Keysym::Down => form.choices = Some((field, (index + 1) % length)),
                    Keysym::space | Keysym::Return | Keysym::KP_Enter => {
                        form.select_option(field, index)
                    }
                    _ => return,
                }
                self.dirty = true;
                return;
            }
            if key == Keysym::Escape {
                self.close_form(true);
                return;
            }
            if let Some(Control::Field(field)) = self.focus {
                if let Some(input) = form.input(field) {
                    match key {
                        Keysym::Return | Keysym::KP_Enter => self.activate(Control::Save, true),
                        Keysym::a if ctrl => {
                            input.select_all();
                            self.dirty = true;
                        }
                        Keysym::c | Keysym::x if ctrl => {
                            self.clipboard.set_serial(serial);
                            let text = if key == Keysym::x {
                                input.cut(&mut self.clipboard)
                            } else {
                                input.copy(&mut self.clipboard)
                            };
                            if text.is_some() {
                                self.clipboard.publish(qh);
                            }
                            self.dirty = true;
                        }
                        Keysym::v if ctrl => {
                            self.paste_target = Some(field);
                            self.clipboard.request_paste();
                        }
                        _ => self.dirty |= edit_input(input, &event, ctrl, shift),
                    }
                    return;
                }
                if matches!(key, Keysym::Up | Keysym::Down) {
                    self.activate(Control::Field(field), true);
                    return;
                }
            }
        } else if let Some(Control::Day(date)) = self.focus {
            let target = match key {
                Keysym::Left => date.checked_sub_days(Days::new(1)),
                Keysym::Right => date.checked_add_days(Days::new(1)),
                Keysym::Up => date.checked_sub_days(Days::new(7)),
                Keysym::Down => date.checked_add_days(Days::new(7)),
                _ => None,
            };
            if let Some(date) = target
                && (1..=9999).contains(&date.year())
            {
                self.activate(Control::Day(date), true);
                return;
            }
        }
        if matches!(key, Keysym::Return | Keysym::KP_Enter | Keysym::space)
            && let Some(control) = self.focus
        {
            self.activate(control, true);
        } else if key == Keysym::Page_Down || key == Keysym::Page_Up {
            let step = (self.height - 80).max(40);
            self.scroll(if key == Keysym::Page_Down {
                step
            } else {
                -step
            });
        }
    }

    fn sync_ime(&mut self) {
        let target = if self.ime_entered && self.focus == Some(Control::Field(Field::Title)) {
            self.hits
                .iter()
                .find(|hit| Some(hit.control) == self.focus)
                .map(|hit| hit.rect)
        } else {
            None
        };
        if let Some(ime) = &self.ime {
            if let Some(rect) = target {
                if !self.ime_enabled {
                    ime.enable();
                }
                ime.set_cursor_rectangle(rect.x, rect.y, rect.width, rect.height);
                ime.commit();
                self.ime_enabled = true;
            } else if self.ime_enabled {
                ime.disable();
                ime.commit();
                self.ime_enabled = false;
                self.ime_commit.clear();
            }
        }
    }
}

fn edit_input(input: &mut TextInput, event: &KeyEvent, ctrl: bool, shift: bool) -> bool {
    match event.keysym {
        Keysym::BackSpace => return input.backspace(),
        Keysym::Delete => return input.delete_forward(),
        Keysym::Left => input.move_caret(
            if ctrl {
                Movement::WordLeft
            } else {
                Movement::Left
            },
            shift,
        ),
        Keysym::Right => input.move_caret(
            if ctrl {
                Movement::WordRight
            } else {
                Movement::Right
            },
            shift,
        ),
        Keysym::Home => input.move_caret(Movement::Home, shift),
        Keysym::End => input.move_caret(Movement::End, shift),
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
