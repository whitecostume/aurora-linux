//! Shell Wayland `text-input-v3` coordinator backed by `aurora_ui::ime`.
//! Routes IME sessions across both the launcher search box and the AI drawer
//! input while keeping uncommitted preedit isolated from search/AI queries.
use super::*;
use aurora_ui::ime::{ImeOutcome, ImePurpose, ImeTarget, TextInputSession};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{Event, ZwpTextInputV3},
};

#[derive(Default)]
pub struct SearchIme {
    session: TextInputSession,
}

impl SearchIme {
    pub fn new(globals: &wayland_client::globals::GlobalList, qh: &QueueHandle<Shell>) -> Self {
        Self {
            session: TextInputSession::new(globals, qh),
        }
    }

    pub fn bind(&mut self, seat: &wl_seat::WlSeat, qh: &QueueHandle<Shell>) {
        self.session.bind(seat, qh);
    }

    pub fn unbind(&mut self) {
        self.session.unbind();
    }

    pub fn disable(&mut self) {
        self.session.disable();
    }

    pub fn disable_for(&mut self, surface: &wl_surface::WlSurface) {
        if self.session.is_entered(surface) {
            self.session.disable();
        }
    }

    pub fn sync(&mut self, launcher: &Launcher, rect: [i32; 4]) {
        if launcher.closing
            || launcher.mode != OverlayMode::Apps
            || launcher.focus != LauncherFocus::Search
        {
            self.disable_for(launcher.surface.wl_surface());
            return;
        }
        self.session.sync(Some(ImeTarget {
            surface: launcher.surface.wl_surface(),
            field: &launcher.search,
            cursor_rect: rect,
            purpose: ImePurpose::Normal,
        }));
    }

    pub fn sync_ai(&mut self, drawer: &SmartCentre, ai: &AiUi, rect: Option<[i32; 4]>) {
        let Some(rect) = rect else {
            self.disable_for(drawer.surface.wl_surface());
            return;
        };
        if drawer.closing
            || drawer.tab != chrome::DrawerTab::Ai
            || drawer.focus != Some(DrawerAction::AiFocus)
            || ai.modal.is_some()
        {
            self.disable_for(drawer.surface.wl_surface());
            return;
        }
        self.session.sync(Some(ImeTarget {
            surface: drawer.surface.wl_surface(),
            field: &ai.input,
            cursor_rect: rect,
            purpose: ImePurpose::Normal,
        }));
    }

    pub fn preview(&self, field: &TextInput) -> Option<aurora_ui::ime::ImePreview> {
        self.session.preview(field)
    }

    pub fn is_entered(&self, surface: &wl_surface::WlSurface) -> bool {
        self.session.is_entered(surface)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_field(
        &self,
        canvas: &mut Canvas,
        renderer: &mut (impl aurora_text::InputRenderer + ?Sized),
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

wayland_client::delegate_noop!(Shell: ignore ZwpTextInputManagerV3);
impl Dispatch<ZwpTextInputV3, ()> for Shell {
    fn event(
        state: &mut Self,
        input: &ZwpTextInputV3,
        event: Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match state.search_ime.session.handle_event(input, event) {
            ImeOutcome::None => {}
            ImeOutcome::Entered(surface) => {
                if state.launcher.as_ref().is_some_and(|l| {
                    l.mode == OverlayMode::Apps && *l.surface.wl_surface() == surface
                }) {
                    if let Err(error) = state.draw_launcher() {
                        eprintln!("IME launcher redraw failed: {error:?}");
                    }
                } else if state.drawer.as_ref().is_some_and(|d| {
                    d.tab == chrome::DrawerTab::Ai && *d.surface.wl_surface() == surface
                }) && let Err(error) = state.draw_drawer()
                {
                    eprintln!("IME drawer redraw failed: {error:?}");
                }
            }
            ImeOutcome::Left { changed } => {
                if !changed {
                    return;
                }
                if state
                    .launcher
                    .as_ref()
                    .is_some_and(|l| l.mode == OverlayMode::Apps && !l.closing)
                    && let Err(error) = state.draw_launcher()
                {
                    eprintln!("IME launcher redraw failed: {error:?}");
                }
                if state
                    .drawer
                    .as_ref()
                    .is_some_and(|d| d.tab == chrome::DrawerTab::Ai && !d.closing)
                    && let Err(error) = state.draw_drawer()
                {
                    eprintln!("IME drawer redraw failed: {error:?}");
                }
            }
            ImeOutcome::Ready { surface } => {
                if let Some(l) = state.launcher.as_mut().filter(|l| {
                    !l.closing
                        && l.mode == OverlayMode::Apps
                        && l.focus == LauncherFocus::Search
                        && *l.surface.wl_surface() == surface
                }) {
                    let update = state.search_ime.session.apply_pending(&mut l.search);
                    if !update.any() {
                        return;
                    }
                    if update.committed {
                        l.selected = 0;
                        l.offset = 0;
                    }
                    if aurora_text::LayoutDump::from_env().enabled() {
                        println!(
                            "launcher ime preedit={} committed={}",
                            state.search_ime.session.has_preedit(),
                            l.search.len()
                        );
                    }
                    if let Err(error) = state.draw_launcher() {
                        eprintln!("IME redraw failed: {error:?}");
                    }
                } else if state.drawer.as_ref().is_some_and(|d| {
                    !d.closing
                        && d.tab == chrome::DrawerTab::Ai
                        && d.focus == Some(DrawerAction::AiFocus)
                        && state.ai.modal.is_none()
                        && *d.surface.wl_surface() == surface
                }) {
                    let update = state.search_ime.session.apply_pending(&mut state.ai.input);
                    if !update.any() {
                        return;
                    }
                    if aurora_text::LayoutDump::from_env().enabled() {
                        println!(
                            "ai ime preedit={} committed={}",
                            state.search_ime.session.has_preedit(),
                            state.ai.input.len()
                        );
                    }
                    if let Err(error) = state.draw_drawer() {
                        eprintln!("IME drawer redraw failed: {error:?}");
                    }
                } else {
                    state.search_ime.session.discard_pending();
                }
            }
        }
    }
}
