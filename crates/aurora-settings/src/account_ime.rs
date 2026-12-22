//! Wayland `text-input-v3` coordinator for Settings, backed by `aurora_ui::ime`.
//! Routes IME sessions across the sidebar search box, account display names and
//! printer fields while keeping password/login fields strictly local.
use aurora_text::{InputRect, InputRenderer, InputStyle, RasterSurface, TextInput};
use aurora_ui::ime::{ImeOutcome, ImePurpose, ImeTarget, TextInputSession};
use smithay_client_toolkit::shell::WaylandSurface;
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop, globals::GlobalList, protocol::wl_seat,
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{Event, ZwpTextInputV3},
};

use crate::{
    Action, App,
    accounts::{Control, Field},
    hardware::{Control as HardwareControl, Field as HardwareField},
    layout,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveField {
    NavSearch,
    AccountDisplay,
    Hardware(HardwareField),
}

pub(crate) struct InputMethod {
    session: TextInputSession,
}

impl InputMethod {
    pub fn new(globals: &GlobalList, qh: &QueueHandle<App>) -> Self {
        Self {
            session: TextInputSession::new(globals, qh),
        }
    }

    pub fn attach(&mut self, seat: &wl_seat::WlSeat, qh: &QueueHandle<App>) {
        self.session.bind(seat, qh);
    }

    pub fn detach(&mut self) {
        self.session.unbind();
    }

    pub fn has_preedit(&self) -> bool {
        self.session.has_preedit()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_field(
        &self,
        canvas: &mut RasterSurface,
        renderer: &mut (impl InputRenderer + ?Sized),
        field: &mut TextInput,
        rect: InputRect,
        style: &InputStyle<'_>,
        focused: bool,
        active_ime: bool,
        placeholder: &str,
    ) -> (i32, bool) {
        self.session.draw_field(
            canvas,
            renderer,
            field,
            rect,
            style,
            focused,
            active_ime,
            placeholder,
        )
    }
}

impl App {
    fn active_ime_field(&self) -> Option<ActiveField> {
        if self.nav_focused {
            return Some(ActiveField::NavSearch);
        }
        match self.keyboard_focus.as_ref()? {
            Action::Account(Control::Field(Field::Display)) => Some(ActiveField::AccountDisplay),
            Action::Hardware(HardwareControl::Field(field)) => Some(ActiveField::Hardware(*field)),
            _ => None,
        }
    }

    pub(super) fn sync_account_ime(&mut self) {
        let Some(active) = self.active_ime_field() else {
            self.account_ime.session.disable();
            return;
        };
        let action = match active {
            ActiveField::NavSearch => Action::NavFocus,
            ActiveField::AccountDisplay => Action::Account(Control::Field(Field::Display)),
            ActiveField::Hardware(field) => Action::Hardware(HardwareControl::Field(field)),
        };
        let Some(rect) = self.regions.iter().find_map(|(region, candidate)| {
            (*candidate == action).then_some([
                region.x as i32,
                region.y as i32,
                region.width as i32,
                region.height as i32,
            ])
        }) else {
            self.account_ime.session.disable();
            return;
        };
        let (field, purpose): (&TextInput, ImePurpose) = match active {
            ActiveField::NavSearch => (&self.nav_query, ImePurpose::Normal),
            ActiveField::AccountDisplay => {
                (&*self.accounts.field(Field::Display), ImePurpose::Name)
            }
            ActiveField::Hardware(field) => (
                &*self.hardware.field(field),
                match field {
                    HardwareField::Name => ImePurpose::Normal,
                    HardwareField::Address => ImePurpose::Url,
                },
            ),
        };
        self.account_ime.session.sync(Some(ImeTarget {
            surface: self.window.wl_surface(),
            field,
            cursor_rect: rect,
            purpose,
        }));
    }
}

delegate_noop!(App: ignore ZwpTextInputManagerV3);

impl Dispatch<ZwpTextInputV3, ()> for App {
    fn event(
        state: &mut Self,
        input: &ZwpTextInputV3,
        event: Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match state.account_ime.session.handle_event(input, event) {
            ImeOutcome::None => {}
            ImeOutcome::Entered(surface) if surface == *state.window.wl_surface() => {
                state.sync_account_ime();
                if state.active_ime_field().is_some()
                    && let Err(err) = state.draw(qh)
                {
                    eprintln!("settings IME redraw failed: {err:?}");
                }
            }
            ImeOutcome::Entered(_) => {}
            ImeOutcome::Left { changed } => {
                if changed && let Err(err) = state.draw(qh) {
                    eprintln!("settings IME redraw failed: {err:?}");
                }
            }
            ImeOutcome::Ready { surface } if surface == *state.window.wl_surface() => {
                let Some(active) = state.active_ime_field() else {
                    state.account_ime.session.discard_pending();
                    return;
                };
                let update = match active {
                    ActiveField::NavSearch => state
                        .account_ime
                        .session
                        .apply_pending(&mut state.nav_query),
                    ActiveField::AccountDisplay => state
                        .account_ime
                        .session
                        .apply_pending(state.accounts.field(Field::Display)),
                    ActiveField::Hardware(field) => state
                        .account_ime
                        .session
                        .apply_pending(state.hardware.field(field)),
                };
                if !update.any() {
                    return;
                }
                if aurora_text::LayoutDump::from_env().enabled() && active == ActiveField::NavSearch
                {
                    println!(
                        "settings search ime preedit={} committed={} matches={}",
                        state.account_ime.has_preedit(),
                        state.nav_query.len(),
                        layout::filter(state.nav_query.text()).len()
                    );
                }
                if let Err(err) = state.draw(qh) {
                    eprintln!("settings redraw failed: {err:?}");
                }
            }
            ImeOutcome::Ready { .. } => {
                state.account_ime.session.discard_pending();
            }
        }
    }
}
