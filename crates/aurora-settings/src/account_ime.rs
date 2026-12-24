//! Wayland `text-input-v3` coordinator for Settings, backed by `aurora_ui::ime`.
//! Routes IME sessions across the sidebar search box, account display names and
//! printer fields while keeping password/login fields strictly local.
use aurora_text::TextInput;
use aurora_ui::{
    app::{AppContext, AppImeField},
    ime::{ImePurpose, TextInputSession},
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

    pub(super) fn sync_account_ime(&mut self, ctx: &mut AppContext<'_>) {
        let Some(active) = self.active_ime_field() else {
            ctx.sync_ime(None);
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
            ctx.sync_ime(None);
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
        ctx.sync_ime(Some(AppImeField {
            field,
            cursor_rect: rect,
            purpose,
        }));
    }

    pub(super) fn handle_ime_ready(
        &mut self,
        ctx: &mut AppContext<'_>,
        ime: &mut TextInputSession,
    ) {
        let Some(active) = self.active_ime_field() else {
            ime.discard_pending();
            return;
        };
        let update = match active {
            ActiveField::NavSearch => ime.apply_pending(&mut self.nav_query),
            ActiveField::AccountDisplay => ime.apply_pending(self.accounts.field(Field::Display)),
            ActiveField::Hardware(field) => ime.apply_pending(self.hardware.field(field)),
        };
        if !update.any() {
            return;
        }
        if aurora_text::LayoutDump::from_env().enabled() && active == ActiveField::NavSearch {
            println!(
                "settings search ime preedit={} committed={} matches={}",
                ime.has_preedit(),
                self.nav_query.len(),
                layout::filter(self.nav_query.text()).len()
            );
        }
        ctx.request_redraw();
    }
}
