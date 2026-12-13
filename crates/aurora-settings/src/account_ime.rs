//! Display names accept input method commits. Passwords and login names stay
//! in their local masked or ASCII-only widgets.
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop, globals::GlobalList, protocol::wl_seat,
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{ContentHint, ContentPurpose, Event, ZwpTextInputV3},
};

use crate::{
    Action, App,
    accounts::{Control, Field},
    layout::Rect,
};
use smithay_client_toolkit::shell::WaylandSurface;

pub(crate) struct InputMethod {
    manager: Option<ZwpTextInputManagerV3>,
    input: Option<ZwpTextInputV3>,
    entered: bool,
    cursor: Option<Rect>,
    pending: String,
    serial: u32,
}

impl InputMethod {
    pub fn new(globals: &GlobalList, qh: &QueueHandle<App>) -> Self {
        Self {
            manager: globals.bind(qh, 1..=1, ()).ok(),
            input: None,
            entered: false,
            cursor: None,
            pending: String::new(),
            serial: 0,
        }
    }

    pub fn attach(&mut self, seat: &wl_seat::WlSeat, qh: &QueueHandle<App>) {
        if let Some(manager) = &self.manager {
            self.input = Some(manager.get_text_input(seat, qh, ()));
        }
    }

    pub fn detach(&mut self) {
        if let Some(input) = self.input.take() {
            input.destroy();
        }
        self.entered = false;
        self.cursor = None;
        self.pending.clear();
        self.serial = 0;
    }

    fn focus(&mut self, cursor: Option<Rect>) {
        let Some(input) = self.input.as_ref().filter(|_| self.entered) else {
            return;
        };
        if self.cursor == cursor {
            return;
        }
        if let Some(cursor) = cursor {
            if self.cursor.is_none() {
                input.enable();
                input.set_content_type(ContentHint::empty(), ContentPurpose::Name);
            }
            input.set_cursor_rectangle(cursor.x, cursor.y, cursor.width, cursor.height);
        } else {
            input.disable();
            self.pending.clear();
        }
        self.cursor = cursor;
        input.commit();
        self.serial = self.serial.wrapping_add(1);
    }
}

impl App {
    pub(super) fn sync_account_ime(&mut self) {
        let focus = Action::Account(Control::Field(Field::Display));
        let cursor = if self.keyboard_focus.as_ref() == Some(&focus) {
            self.regions.iter().find_map(|(region, action)| {
                (*action == focus).then_some(Rect {
                    x: region.x as i32,
                    y: region.y as i32,
                    width: region.width as i32,
                    height: region.height as i32,
                })
            })
        } else {
            None
        };
        self.account_ime.focus(cursor);
    }
}

delegate_noop!(App: ignore ZwpTextInputManagerV3);

impl Dispatch<ZwpTextInputV3, ()> for App {
    fn event(
        state: &mut Self,
        _: &ZwpTextInputV3,
        event: Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            Event::Enter { surface } if surface == *state.window.wl_surface() => {
                state.account_ime.entered = true;
                state.sync_account_ime();
            }
            Event::Leave { .. } => {
                state.account_ime.focus(None);
                state.account_ime.entered = false;
            }
            Event::CommitString { text } if state.account_ime.cursor.is_some() => {
                state.account_ime.pending = text.unwrap_or_default();
            }
            Event::Done { serial } => {
                let text = std::mem::take(&mut state.account_ime.pending);
                if serial == state.account_ime.serial
                    && state.account_ime.cursor.is_some()
                    && state.accounts.field(Field::Display).insert_str(&text)
                    && let Err(err) = state.draw(qh)
                {
                    eprintln!("settings redraw failed: {err:?}");
                }
            }
            _ => {}
        }
    }
}
