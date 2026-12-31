use super::*;
use smithay::wayland::compositor::{CompositorClientState, CompositorHandler, CompositorState};
use wayland_client::{
    Connection, Dispatch as ClientDispatch, QueueHandle,
    protocol::{
        wl_compositor::WlCompositor,
        wl_pointer::{self, WlPointer},
        wl_registry::{self, WlRegistry},
        wl_seat::WlSeat,
        wl_surface::WlSurface as ClientWlSurface,
    },
};

struct TestClientData {
    compositor_state: CompositorClientState,
}

impl ClientData for TestClientData {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
}

struct TestServer {
    compositor_state: CompositorState,
    seat_state: SeatState<Self>,
    surfaces: Vec<WlSurface>,
}

impl CompositorHandler for TestServer {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        &client
            .get_data::<TestClientData>()
            .expect("test client data")
            .compositor_state
    }

    fn commit(&mut self, surface: &WlSurface) {
        if !self.surfaces.iter().any(|existing| existing == surface) {
            self.surfaces.push(surface.clone());
        }
    }
}

impl SeatHandler for TestServer {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, _: &Seat<Self>, _: Option<&WlSurface>) {}
    fn cursor_image(&mut self, _: &Seat<Self>, _: smithay::input::pointer::CursorImageStatus) {}
}

delegate_compositor!(TestServer);
delegate_seat!(TestServer);

#[derive(Debug, PartialEq)]
enum ClientEvent {
    Enter(u32, i32, i32),
    Motion(i32, i32),
    Button(u32),
    Leave,
}

#[derive(Default)]
struct TestClient {
    compositor: Option<WlCompositor>,
    seat: Option<WlSeat>,
    events: Vec<ClientEvent>,
}

impl ClientDispatch<WlRegistry, ()> for TestClient {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            if interface == "wl_compositor" {
                state.compositor =
                    Some(registry.bind::<WlCompositor, _, _>(name, version.min(4), qh, ()));
            } else if interface == "wl_seat" {
                state.seat = Some(registry.bind::<WlSeat, _, _>(name, version.min(7), qh, ()));
            }
        }
    }
}

impl ClientDispatch<WlCompositor, ()> for TestClient {
    fn event(
        _: &mut Self,
        _: &WlCompositor,
        _: wayland_client::protocol::wl_compositor::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl ClientDispatch<ClientWlSurface, ()> for TestClient {
    fn event(
        _: &mut Self,
        _: &ClientWlSurface,
        _: wayland_client::protocol::wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl ClientDispatch<WlSeat, ()> for TestClient {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wayland_client::protocol::wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl ClientDispatch<WlPointer, ()> for TestClient {
    fn event(
        state: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface_x,
                surface_y,
                ..
            } => state.events.push(ClientEvent::Enter(
                serial,
                surface_x.round() as i32,
                surface_y.round() as i32,
            )),
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => state.events.push(ClientEvent::Motion(
                surface_x.round() as i32,
                surface_y.round() as i32,
            )),
            wl_pointer::Event::Button { button, .. } => {
                state.events.push(ClientEvent::Button(button));
            }
            wl_pointer::Event::Leave { .. } => state.events.push(ClientEvent::Leave),
            _ => {}
        }
    }
}

fn pump(
    display: &mut Display<TestServer>,
    server: &mut TestServer,
    conn: &Connection,
    queue: &mut wayland_client::EventQueue<TestClient>,
    client: &mut TestClient,
) {
    let _ = conn.flush();
    display.dispatch_clients(server).unwrap();
    display.flush_clients().unwrap();
    if let Some(guard) = queue.prepare_read() {
        let _ = guard.read();
    }
    queue.dispatch_pending(client).unwrap();
}

#[test]
fn defers_pointer_enter_until_client_binds_wl_pointer() {
    let mut display: Display<TestServer> = Display::new().unwrap();
    let mut dh = display.handle();
    let compositor_state = CompositorState::new::<TestServer>(&dh);
    let mut seat_state = SeatState::new();
    let mut seat = seat_state.new_wl_seat(&dh, "test-seat");
    let pointer = seat.add_pointer();
    let mut server = TestServer {
        compositor_state,
        seat_state,
        surfaces: Vec::new(),
    };

    let (server_sock, client_sock) = UnixStream::pair().unwrap();
    dh.insert_client(
        server_sock,
        Arc::new(TestClientData {
            compositor_state: CompositorClientState::default(),
        }),
    )
    .unwrap();

    let conn = Connection::from_socket(client_sock).unwrap();
    let mut queue = conn.new_event_queue::<TestClient>();
    let qh = queue.handle();
    let mut client = TestClient::default();
    let _registry = conn.display().get_registry(&qh, ());
    pump(&mut display, &mut server, &conn, &mut queue, &mut client);
    pump(&mut display, &mut server, &conn, &mut queue, &mut client);

    // Client creates and commits a surface before calling wl_seat.get_pointer.
    let client_surface = client.compositor.as_ref().unwrap().create_surface(&qh, ());
    client_surface.commit();
    pump(&mut display, &mut server, &conn, &mut queue, &mut client);
    let server_surface = server.surfaces.pop().expect("committed surface");

    let mut serial_counter = 0u32;
    let mut next_serial = || {
        serial_counter += 1;
        Serial::from(serial_counter)
    };
    let mut pending = false;
    let mut entered = Vec::new();

    // Motion lands on the surface while the client has no wl_pointer yet.
    let (focused, _) = deliver_pointer_focus(
        &mut server,
        &pointer,
        Some((server_surface.clone(), Point::from((0.0, 0.0)))),
        Point::from((100.0, 120.0)),
        1,
        &mut next_serial,
        &mut pending,
        &mut entered,
    );
    assert!(focused.is_none());
    assert!(pending);
    assert!(pointer.current_focus().is_none());

    // Client now binds wl_pointer.
    let _client_pointer = client.seat.as_ref().unwrap().get_pointer(&qh, ());
    pump(&mut display, &mut server, &conn, &mut queue, &mut client);

    // Replaying deferred focus enters the surface cleanly.
    let (focused, changed) = deliver_pointer_focus(
        &mut server,
        &pointer,
        Some((server_surface.clone(), Point::from((0.0, 0.0)))),
        Point::from((100.0, 120.0)),
        2,
        &mut next_serial,
        &mut pending,
        &mut entered,
    );
    assert!(focused.is_some());
    assert!(changed);
    assert!(!pending);
    assert!(pointer.last_enter().is_some());

    // Subsequent motion and button press arrive after enter.
    deliver_pointer_focus(
        &mut server,
        &pointer,
        Some((server_surface, Point::from((0.0, 0.0)))),
        Point::from((130.0, 150.0)),
        3,
        &mut next_serial,
        &mut pending,
        &mut entered,
    );
    let button_serial = next_serial();
    pointer.button(
        &mut server,
        &ButtonEvent {
            serial: button_serial,
            time: 4,
            button: 0x110,
            state: ButtonState::Pressed,
        },
    );
    pointer.frame(&mut server);
    pump(&mut display, &mut server, &conn, &mut queue, &mut client);

    assert!(
        matches!(
            client.events.as_slice(),
            [
                ClientEvent::Enter(_, 100, 120),
                ClientEvent::Motion(130, 150),
                ClientEvent::Button(0x110),
            ]
        ),
        "unexpected pointer events: {:?}",
        client.events
    );
}

#[test]
fn reenters_when_client_replaces_wl_pointer_while_focused() {
    let mut display: Display<TestServer> = Display::new().unwrap();
    let mut dh = display.handle();
    let compositor_state = CompositorState::new::<TestServer>(&dh);
    let mut seat_state = SeatState::new();
    let mut seat = seat_state.new_wl_seat(&dh, "test-seat");
    let pointer = seat.add_pointer();
    let mut server = TestServer {
        compositor_state,
        seat_state,
        surfaces: Vec::new(),
    };

    let (server_sock, client_sock) = UnixStream::pair().unwrap();
    dh.insert_client(
        server_sock,
        Arc::new(TestClientData {
            compositor_state: CompositorClientState::default(),
        }),
    )
    .unwrap();

    let conn = Connection::from_socket(client_sock).unwrap();
    let mut queue = conn.new_event_queue::<TestClient>();
    let qh = queue.handle();
    let mut client = TestClient::default();
    let _registry = conn.display().get_registry(&qh, ());
    pump(&mut display, &mut server, &conn, &mut queue, &mut client);
    pump(&mut display, &mut server, &conn, &mut queue, &mut client);

    let client_surface = client.compositor.as_ref().unwrap().create_surface(&qh, ());
    client_surface.commit();
    let old_pointer = client.seat.as_ref().unwrap().get_pointer(&qh, ());
    pump(&mut display, &mut server, &conn, &mut queue, &mut client);
    let server_surface = server.surfaces.pop().expect("committed surface");

    let mut serial_counter = 0u32;
    let mut next_serial = || {
        serial_counter += 1;
        Serial::from(serial_counter)
    };
    let mut pending = false;
    let mut entered = Vec::new();

    deliver_pointer_focus(
        &mut server,
        &pointer,
        Some((server_surface.clone(), Point::from((0.0, 0.0)))),
        Point::from((40.0, 50.0)),
        1,
        &mut next_serial,
        &mut pending,
        &mut entered,
    );
    pump(&mut display, &mut server, &conn, &mut queue, &mut client);
    client.events.clear();

    // Client replaces its wl_pointer while the pointer stays on the surface.
    old_pointer.release();
    let _new_pointer = client.seat.as_ref().unwrap().get_pointer(&qh, ());
    pump(&mut display, &mut server, &conn, &mut queue, &mut client);

    deliver_pointer_focus(
        &mut server,
        &pointer,
        Some((server_surface, Point::from((0.0, 0.0)))),
        Point::from((60.0, 70.0)),
        2,
        &mut next_serial,
        &mut pending,
        &mut entered,
    );
    pump(&mut display, &mut server, &conn, &mut queue, &mut client);

    assert!(
        client
            .events
            .iter()
            .any(|event| matches!(event, ClientEvent::Enter(_, 60, 70))),
        "replacement wl_pointer did not receive enter: {:?}",
        client.events
    );
}
