use aurora_common::calendar::{CLIENT_HEIGHT, CLIENT_WIDTH, initial_client_size};
use smithay_client_toolkit::{
    compositor::CompositorHandler,
    data_device_manager::{
        WritePipe,
        data_device::DataDeviceHandler,
        data_offer::{DataOfferHandler, DragOffer},
        data_source::DataSourceHandler,
    },
    delegate_compositor, delegate_data_device, delegate_keyboard, delegate_output,
    delegate_pointer, delegate_registry, delegate_seat, delegate_shm, delegate_xdg_shell,
    delegate_xdg_window,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        xdg::window::{Window, WindowConfigure, WindowHandler},
    },
    shm::{Shm, ShmHandler},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    protocol::{
        wl_data_device::WlDataDevice,
        wl_data_device_manager::DndAction,
        wl_data_source::WlDataSource,
        wl_keyboard::WlKeyboard,
        wl_output::{Transform, WlOutput},
        wl_pointer::WlPointer,
        wl_seat::WlSeat,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{Event as TextInputEvent, ZwpTextInputV3},
};

use crate::{App, Control, Field, view};

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &Window,
        config: WindowConfigure,
        _: u32,
    ) {
        let previous_size = (self.width, self.height);
        let expanded = config.is_maximized() || config.is_fullscreen() || config.is_tiled();
        let sized = expanded
            || config.is_resizing()
            || self.resize_pending
            || (self.configured && config.new_size != self.last_configure);
        if let (Some(width), Some(height)) = config.new_size
            && sized
        {
            let size = (width.get() as i32, height.get() as i32);
            (self.width, self.height) = if expanded {
                size
            } else {
                (size.0.min(CLIENT_WIDTH), size.1.min(CLIENT_HEIGHT))
            };
        } else if !self.configured {
            if let Some(size) = self.outputs.outputs().find_map(|output| {
                let info = self.outputs.info(&output)?;
                info.logical_size.or_else(|| {
                    let mode = info.modes.iter().find(|mode| mode.current)?;
                    let scale = info.scale_factor.max(1);
                    Some((mode.dimensions.0 / scale, mode.dimensions.1 / scale))
                })
            }) {
                (self.width, self.height) = initial_client_size(size.0, size.1);
            } else if let Some((width, height)) = config.suggested_bounds {
                self.width = self.width.min(width as i32);
                self.height = self.height.min(height as i32);
            }
        }
        self.last_configure = config.new_size;
        self.resize_pending = config.is_resizing() || expanded;
        self.reveal_focus |= previous_size != (self.width, self.height);
        self.configured = true;
        self.dirty = true;
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        factor: i32,
    ) {
        if surface == self.window.wl_surface() && self.scene.set_integer_scale(factor) {
            self.dirty = true;
        }
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        self.clipboard.attach(qh, &seat);
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
            if let Some(pointer) = &self.pointer {
                self.cursor_shape.attach_pointer(pointer, qh);
            }
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seats.get_keyboard(qh, &seat, None).ok();
            if let Some(manager) = &self.ime_manager {
                self.ime = Some(manager.get_text_input(&seat, qh, ()));
            }
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer
            && let Some(pointer) = self.pointer.take()
        {
            self.cursor_shape.detach_pointer();
            pointer.release();
        }
        if capability == Capability::Keyboard {
            if let Some(keyboard) = self.keyboard.take() {
                keyboard.release();
            }
            if let Some(ime) = self.ime.take() {
                ime.destroy();
            }
            self.ime_entered = false;
            self.ime_enabled = false;
            self.ime_commit.clear();
        }
    }
}

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if &event.surface != self.window.wl_surface() {
                continue;
            }
            let (x, y) = event.position;
            self.feedback.pointer(&event.kind, event.position);
            let hit = self.hit(x, y);
            let hint = match hit.map(|h| h.control) {
                Some(Control::Field(_)) => aurora_ui::CursorHint::Text,
                Some(_) => aurora_ui::CursorHint::Pointer,
                None => self.feedback.cursor_hint(),
            };
            self.cursor_shape.sync_pointer(&event.kind, hint);
            match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    let hover = hit.map(|hit| hit.control);
                    self.dirty |= self.hover != hover;
                    self.hover = hover;
                }
                PointerEventKind::Leave { .. } => {
                    self.dirty |= self.hover.take().is_some();
                    self.pressed = None;
                }
                PointerEventKind::Press { button: 0x110, .. } => {
                    self.pressed = hit.map(|hit| hit.control);
                    if let Some(hit) = hit
                        && let Control::Field(field) = hit.control
                        && let Some(input) = self.form.as_mut().and_then(|form| form.input(field))
                    {
                        let (style, padding) = view::form_input_metrics(&self.settings);
                        let metrics = self.text.measure_input(
                            input.text(),
                            style.font_size,
                            style.line_height,
                            style.family,
                            (hit.rect.width as f32 - 2.0 * padding).max(1.0),
                        );
                        let position = x as f32 - hit.rect.x as f32 - padding + input.scroll();
                        if let Some((index, _)) =
                            metrics.caret_x.iter().enumerate().min_by(|(_, a), (_, b)| {
                                (*a - position).abs().total_cmp(&(*b - position).abs())
                            })
                        {
                            input.pointer_press(index, self.modifiers.shift);
                        }
                        self.set_focus(hit.control, false);
                    }
                }
                PointerEventKind::Release { button: 0x110, .. } => {
                    let pressed = self.pressed.take();
                    if let Some(hit) = hit
                        && pressed == Some(hit.control)
                    {
                        self.activate(hit.control, false);
                    } else if let Some(form) = self.form.as_mut()
                        && form.choices.take().is_some()
                    {
                        self.dirty = true;
                    }
                }
                PointerEventKind::Axis { vertical, .. } => {
                    let delta = if vertical.absolute != 0.0 {
                        vertical.absolute.round() as i32
                    } else {
                        vertical.discrete * 36
                    };
                    self.scroll(delta);
                }
                _ => {}
            }
        }
    }
}

impl KeyboardHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
    ) {
        self.focus_visible = false;
        self.paste_target = None;
        self.dirty = true;
    }

    fn press_key(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.key(qh, serial, event);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }
}

delegate_noop!(App: ignore ZwpTextInputManagerV3);

impl Dispatch<ZwpTextInputV3, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpTextInputV3,
        event: TextInputEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            TextInputEvent::Enter { surface } if surface == *app.window.wl_surface() => {
                app.ime_entered = true;
                app.dirty = true;
            }
            TextInputEvent::Leave { .. } => {
                app.ime_entered = false;
                app.dirty = true;
            }
            TextInputEvent::CommitString { text } if app.ime_enabled => {
                app.ime_commit = text.unwrap_or_default()
            }
            TextInputEvent::Done { .. } if app.ime_enabled => {
                let text = std::mem::take(&mut app.ime_commit);
                if app.focus == Some(Control::Field(Field::Title))
                    && let Some(form) = app.form.as_mut()
                {
                    app.dirty |= form.title.insert_str(&text);
                }
            }
            _ => {}
        }
    }
}

impl DataDeviceHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataDevice,
        _: f64,
        _: f64,
        _: &WlSurface,
    ) {
    }
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        self.clipboard.on_selection(device);
    }
}

impl DataOfferHandler for App {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl DataSourceHandler for App {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        mime: String,
        mut pipe: WritePipe,
    ) {
        self.clipboard.on_send(source, &mime, &mut pipe);
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        self.clipboard.on_cancelled(source);
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(App);
delegate_output!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_data_device!(App);
delegate_shm!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);
delegate_registry!(App);
wayland_client::delegate_noop!(
    App: ignore wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1
);
wayland_client::delegate_noop!(
    App: ignore wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter
);
wayland_client::delegate_noop!(
    App: ignore wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport
);
wayland_client::delegate_noop!(
    App: ignore wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1
);
wayland_client::delegate_noop!(
    App: ignore wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::WpCursorShapeDeviceV1
);

impl wayland_client::Dispatch<
    wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1,
    (),
> for App
{
    fn event(
        state: &mut Self,
        _: &wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && state.scene.set_preferred_scale(scale)
        {
            state.dirty = true;
        }
    }
}
