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

    pub fn sync_desktop(&mut self, popup: &crate::desktop::menu::Popup) {
        let Some((field, cursor_rect)) = popup.ime_target() else {
            self.disable_for(popup.layer.wl_surface());
            return;
        };
        self.session.sync(Some(ImeTarget {
            surface: popup.layer.wl_surface(),
            field,
            cursor_rect,
            purpose: ImePurpose::Normal,
        }));
    }

    pub fn preview(&self, field: &TextInput) -> Option<aurora_ui::ime::ImePreview> {
        self.session.preview(field)
    }

    pub fn is_entered(&self, surface: &wl_surface::WlSurface) -> bool {
        self.session.is_entered(surface)
    }

    /// Append the clipped field with selection and IME preedit underline.
    /// Returns `(caret_x_in_parent, show_caret)`.
    #[allow(clippy::too_many_arguments)]
    pub fn push_scene_field(
        &self,
        parent: &mut aurora_scene::Node,
        ids: &mut crate::dock::IdGen,
        fonts: &mut aurora_text::TextRenderer,
        field: &mut TextInput,
        rect: InputRect,
        style: &InputStyle<'static>,
        active_ime: bool,
        placeholder: &str,
        semantic_label: &str,
    ) -> (i32, bool) {
        use aurora_scene::{
            Fill, Label as SceneLabel, Node as SceneNode, Rect as SceneRect, Semantics,
        };
        use aurora_text::InputRenderer;

        let (shown_field, preedit_range, show_caret) =
            if active_ime && let Some(preview) = self.session.preview(field) {
                (
                    Some(preview.field),
                    Some(preview.preedit_range),
                    preview.show_caret,
                )
            } else {
                (None, None, true)
            };
        let mut temp;
        let active: &mut TextInput = match shown_field {
            Some(f) => {
                temp = f;
                &mut temp
            }
            None => field,
        };

        let inner_x = style.padding.round() as i32;
        let inner_w = (rect.width - 2 * inner_x).max(1);
        let text = active.text().to_owned();
        let text_style = TextStyle::new(style.font_size, style.line_height, style.family);

        let mut viewport = SceneNode::new(
            ids.next(),
            SceneRect::xywh(rect.x + inner_x, rect.y, inner_w, rect.height.max(1)),
        );
        viewport.clip_children = true;
        viewport.semantics = Some(Semantics {
            role: "textbox".into(),
            label: semantic_label.into(),
            disabled: false,
        });

        let caret_local_x = if text.is_empty() {
            active.set_scroll(0.0);
            if !placeholder.is_empty() {
                let mut ph = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(0, 0, inner_w, rect.height.max(1)),
                );
                ph.label = Some(
                    SceneLabel::new(placeholder, text_style)
                        .color(style.placeholder.as_rgba())
                        .single_line()
                        .vertical_center(),
                );
                viewport.children.push(ph);
            }
            0
        } else {
            let metrics = fonts.input_metrics(&text, style, inner_w as f32);
            let cursor_x = metrics
                .caret_x
                .get(active.cursor())
                .copied()
                .unwrap_or(metrics.width);
            let mut scroll = active
                .scroll()
                .clamp(0.0, (metrics.width - inner_w as f32).max(0.0));
            let pad_end = (inner_w as f32 - 2.0).max(0.0);
            if cursor_x < scroll {
                scroll = cursor_x;
            } else if cursor_x > scroll + pad_end {
                scroll = cursor_x - pad_end;
            }
            active.set_scroll(scroll);
            let scroll_i = scroll.round() as i32;

            if let Some((a, b)) = active.selection() {
                let start = metrics.caret_x.get(a).copied().unwrap_or(0.0);
                let end = metrics.caret_x.get(b).copied().unwrap_or(start);
                let sx = (start - scroll).round() as i32;
                let sw = (end - start).round().max(1.0) as i32;
                let [ar, ag, ab, _] = style.accent.as_rgba();
                let mut sel = SceneNode::new(
                    ids.next(),
                    SceneRect::xywh(sx, 1, sw, (rect.height - 2).max(1)),
                );
                sel.radius = 2.0;
                sel.fill = Some(Fill::Solid([ar, ag, ab, 72]));
                viewport.children.push(sel);
            }

            if let Some(range) = preedit_range {
                let start = metrics.caret_x.get(range.start).copied().unwrap_or(0.0);
                let end = metrics.caret_x.get(range.end).copied().unwrap_or(start);
                let ux = (start - scroll).round() as i32;
                let uw = (end - start).round().max(1.0) as i32;
                let uy = (rect.height - 2).max(0);
                let mut under = SceneNode::new(ids.next(), SceneRect::xywh(ux, uy, uw, 2));
                under.fill = Some(Fill::Solid(style.accent.as_rgba()));
                viewport.children.push(under);
            }

            let label_w = (metrics.width.ceil() as i32 + 8).max(inner_w);
            let mut lbl = SceneNode::new(
                ids.next(),
                SceneRect::xywh(-scroll_i, 0, label_w, rect.height.max(1)),
            );
            lbl.label = Some(
                SceneLabel::new(&text, text_style)
                    .color(style.text.as_rgba())
                    .single_line()
                    .vertical_center(),
            );
            viewport.children.push(lbl);
            (cursor_x - scroll).round() as i32
        };

        let final_scroll = active.scroll();
        if active_ime {
            field.set_scroll(final_scroll);
        }

        parent.children.push(viewport);
        (rect.x + inner_x + caret_local_x, show_caret)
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
                } else if let Some(p) = state
                    .desktop
                    .as_mut()
                    .and_then(|d| d.popup.as_mut())
                    .filter(|p| p.is_editing() && *p.layer.wl_surface() == surface)
                {
                    p.dirty = true;
                    state.update_desktop();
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
                if let Some(p) = state
                    .desktop
                    .as_mut()
                    .and_then(|d| d.popup.as_mut())
                    .filter(|p| p.is_editing())
                {
                    p.dirty = true;
                    state.update_desktop();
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
                } else if let Some(p) = state
                    .desktop
                    .as_mut()
                    .and_then(|d| d.popup.as_mut())
                    .filter(|p| *p.layer.wl_surface() == surface)
                    && let Some(input) = p.edit_input_mut()
                {
                    let update = state.search_ime.session.apply_pending(input);
                    if !update.any() {
                        return;
                    }
                    p.dirty = true;
                    state.update_desktop();
                } else {
                    state.search_ime.session.discard_pending();
                }
            }
        }
    }
}
