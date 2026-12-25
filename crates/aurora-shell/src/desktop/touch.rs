//! Touch reordering stays local. Never promote a touch serial to a pointer
//! drag. An interrupted gesture restores the selection from before contact.
use super::*;
use smithay_client_toolkit::{delegate_touch, seat::touch::TouchHandler};
use wayland_client::protocol::{wl_surface::WlSurface, wl_touch::WlTouch};

impl Shell {
    pub(crate) fn cancel_touch(&mut self) {
        if let Some(d) = &mut self.desktop
            && d.touch_id.is_some()
        {
            if cfg!(debug_assertions) && env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                eprintln!(
                    "desktop-touch cancelled moved={}",
                    d.press.as_ref().is_some_and(|p| p.moved)
                );
            }
            d.cancel();
            d.hover = None;
        }
    }
}

impl TouchHandler for Shell {
    fn down(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: u32,
        time: u32,
        surface: WlSurface,
        id: i32,
        position: (f64, f64),
    ) {
        let Some(d) = &mut self.desktop else {
            return;
        };
        if d.touch_id.is_some() {
            self.cancel_touch();
            return;
        }
        if &surface != d.layer.wl_surface() || d.press.is_some() || d.popup.is_some() {
            return;
        }
        d.touch_id = Some(id);
        d.pointer(
            &PointerEvent {
                surface,
                position,
                kind: PointerEventKind::Press {
                    time,
                    button: 0x110,
                    serial: 0,
                },
            },
            Modifiers::default(),
        );
    }
    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: u32,
        id: i32,
        (x, y): (f64, f64),
    ) {
        if let Some(d) = &mut self.desktop
            && d.touch_id == Some(id)
        {
            d.motion((x as i32, y as i32));
        }
    }
    fn up(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        serial: u32,
        time: u32,
        id: i32,
    ) {
        let Some(d) = self.desktop.as_mut().filter(|d| d.touch_id == Some(id)) else {
            return;
        };
        d.touch_id = None;
        let Some(at) = d.press.as_ref().map(|p| p.at) else {
            return;
        };
        let open = d.pointer(
            &PointerEvent {
                surface: d.layer.wl_surface().clone(),
                position: (at.0 as f64, at.1 as f64),
                kind: PointerEventKind::Release {
                    time,
                    button: 0x110,
                    serial,
                },
            },
            Modifiers::default(),
        );
        d.hover = None;
        if let Some(path) = open {
            self.open_path(&path);
        }
    }
    fn cancel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlTouch) {
        self.cancel_touch();
    }
    fn shape(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: i32,
        _: f64,
        _: f64,
    ) {
    }
    fn orientation(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlTouch, _: i32, _: f64) {}
}
delegate_touch!(Shell);
