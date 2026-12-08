//! Trusted-capability probes used by the security integration tests.
//!
//! `aurora-shell` is one of the few components allowed to bind the
//! screen-capture and clipboard-control globals. These hidden modes exercise
//! the real protocol path against the compositor and print a single result
//! line, so the shell's normal panel can stay out of the test.

use std::{
    io::{Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use smithay_client_toolkit::{
    delegate_shm,
    reexports::client::{
        Connection, Dispatch, Proxy, QueueHandle, WEnum, event_created_child,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_output, wl_registry, wl_seat},
    },
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};
use wayland_protocols_wlr::{
    data_control::v1::client::{
        zwlr_data_control_device_v1::{Event as DeviceEvent, ZwlrDataControlDeviceV1},
        zwlr_data_control_manager_v1::{Event as DataManagerEvent, ZwlrDataControlManagerV1},
        zwlr_data_control_offer_v1::{Event as OfferEvent, ZwlrDataControlOfferV1},
        zwlr_data_control_source_v1::{Event as SourceEvent, ZwlrDataControlSourceV1},
    },
    screencopy::v1::client::{
        zwlr_screencopy_frame_v1::{Event as FrameEvent, ZwlrScreencopyFrameV1},
        zwlr_screencopy_manager_v1::{Event as ManagerEvent, ZwlrScreencopyManagerV1},
    },
};

/// Run the screencopy probe. Arguments:
/// `--pixel X,Y` selects the pixel printed in the result.
pub fn run_screencopy(arguments: &[String]) -> Result<()> {
    let pixel = argument_value(arguments, "--pixel")
        .and_then(|value| {
            let (x, y) = value.split_once(',')?;
            Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
        })
        .unwrap_or((500, 300));

    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, mut queue) = registry_queue_init::<ScreencopyProbe>(&connection)?;
    let qh = queue.handle();
    let shm = Shm::bind(&globals, &qh).context("wl_shm is missing")?;
    let manager = globals
        .bind::<ZwlrScreencopyManagerV1, _, _>(&qh, 1..=1, ())
        .context("zwlr_screencopy_manager_v1 (trusted-only capability) is unavailable")?;
    let output = globals
        .bind::<wl_output::WlOutput, _, _>(&qh, 1..=4, ())
        .context("wl_output is missing")?;

    let mut probe = ScreencopyProbe {
        shm,
        pool: None,
        buffer: None,
        size: None,
        pixel,
        done: false,
        failure: None,
    };
    let frame = manager.capture_output(0, &output, &qh, ());
    // `frame` is kept alive by the probe state through its Dispatch impl; the
    // cursor is deliberately not requested so the capture is deterministic.
    let _ = &frame;

    let deadline = Instant::now() + Duration::from_secs(5);
    while !probe.done && Instant::now() < deadline {
        queue.roundtrip(&mut probe)?;
    }
    if let Some(failure) = probe.failure {
        bail!("screencopy failed: {failure}");
    }
    if !probe.done {
        bail!("screencopy timed out");
    }
    Ok(())
}

struct ScreencopyProbe {
    shm: Shm,
    pool: Option<SlotPool>,
    buffer: Option<Buffer>,
    size: Option<(i32, i32, i32)>,
    pixel: (i32, i32),
    done: bool,
    failure: Option<String>,
}

impl ShmHandler for ScreencopyProbe {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_shm!(ScreencopyProbe);

impl Dispatch<wl_output::WlOutput, ()> for ScreencopyProbe {
    fn event(
        _state: &mut Self,
        _proxy: &wl_output::WlOutput,
        _event: wl_output::Event,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ScreencopyProbe {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for ScreencopyProbe {
    fn event(
        _state: &mut Self,
        _proxy: &ZwlrScreencopyManagerV1,
        _event: ManagerEvent,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for ScreencopyProbe {
    fn event(
        state: &mut Self,
        frame: &ZwlrScreencopyFrameV1,
        event: FrameEvent,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
        match event {
            FrameEvent::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                let WEnum::Value(format) = format else {
                    state.failure = Some(format!("unknown shm format {format:?}"));
                    state.done = true;
                    return;
                };
                let result = (|| -> Result<(SlotPool, Buffer)> {
                    let mut pool = SlotPool::new((stride * height) as usize, &state.shm)
                        .context("creating shm pool")?;
                    let (buffer, _) = pool
                        .create_buffer(width as i32, height as i32, stride as i32, format)
                        .context("creating shm buffer")?;
                    Ok((pool, buffer))
                })();
                match result {
                    Ok((pool, buffer)) => {
                        frame.copy(buffer.wl_buffer());
                        state.pool = Some(pool);
                        state.buffer = Some(buffer);
                        state.size = Some((width as i32, height as i32, stride as i32));
                    }
                    Err(err) => {
                        state.failure = Some(format!("{err:#}"));
                        state.done = true;
                    }
                }
            }
            FrameEvent::Ready { .. } => {
                let Some((width, height, _)) = state.size else {
                    state.failure = Some("ready before buffer".to_string());
                    state.done = true;
                    return;
                };
                let Some(pool) = state.pool.as_mut() else {
                    state.failure = Some("ready without pool".to_string());
                    state.done = true;
                    return;
                };
                let Some(buffer) = state.buffer.as_ref() else {
                    state.failure = Some("ready without buffer".to_string());
                    state.done = true;
                    return;
                };
                let Some(canvas) = buffer.canvas(pool) else {
                    state.failure = Some("buffer is not drawable".to_string());
                    state.done = true;
                    return;
                };
                let (x, y) = state.pixel;
                if x < 0 || y < 0 || x >= width || y >= height {
                    state.failure = Some(format!("pixel {x},{y} outside {width}x{height}"));
                    state.done = true;
                    return;
                }
                let index = ((y * width + x) * 4) as usize;
                let [b, g, r, _] = [
                    canvas[index],
                    canvas[index + 1],
                    canvas[index + 2],
                    canvas[index + 3],
                ];
                println!("screencopy ok {width}x{height} pixel={r},{g},{b}");
                state.done = true;
            }
            FrameEvent::Failed => {
                state.failure = Some("compositor reported failure".to_string());
                state.done = true;
            }
            _ => {}
        }
    }
}

/// Run the clipboard probe: install a selection through the trusted data
/// control device, then read it back through a second device.
pub fn run_data_control(_arguments: &[String]) -> Result<()> {
    const CLIPBOARD: &str = "aurora-clipboard";

    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, mut queue) = registry_queue_init::<ClipboardProbe>(&connection)?;
    let qh = queue.handle();
    let manager = globals
        .bind::<ZwlrDataControlManagerV1, _, _>(&qh, 1..=1, ())
        .context("zwlr_data_control_manager_v1 (trusted-only capability) is unavailable")?;
    let seat = globals
        .bind::<wl_seat::WlSeat, _, _>(&qh, 1..=9, ())
        .context("wl_seat is missing")?;

    let source = manager.create_data_source(&qh, ());
    source.offer("text/plain; charset=utf-8".to_string());
    let writer = manager.get_data_device(&seat, &qh, ());
    let reader = manager.get_data_device(&seat, &qh, ());
    writer.set_selection(Some(&source));

    let (read_end, write_end) = UnixStream::pair().context("creating clipboard pipe")?;
    read_end.set_nonblocking(true)?;
    let mut probe = ClipboardProbe {
        reader: reader.clone(),
        reader_offer: None,
        receive_fd: Some(write_end.into()),
        held_fd: None,
        clipboard: CLIPBOARD.as_bytes().to_vec(),
        read_end,
        received: Vec::new(),
        done: false,
        failure: None,
    };

    let deadline = Instant::now() + Duration::from_secs(5);
    while !probe.done && Instant::now() < deadline {
        queue.roundtrip(&mut probe)?;
        let mut chunk = [0u8; 256];
        match probe.read_end.read(&mut chunk) {
            Ok(0) => {}
            Ok(count) => probe.received.extend_from_slice(&chunk[..count]),
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(err) => return Err(err).context("reading clipboard data"),
        }
        if probe.received.len() >= probe.clipboard.len() {
            probe.done = true;
        }
    }
    // Keep `seat`/`reader`/`writer` alive until the roundtrips above finish.
    let _ = (&reader, &seat);
    if let Some(failure) = probe.failure {
        bail!("data-control failed: {failure}");
    }
    if probe.received != probe.clipboard {
        bail!(
            "data-control did not round-trip the selection ({} bytes: {:?})",
            probe.received.len(),
            String::from_utf8_lossy(&probe.received)
        );
    }
    println!(
        "data-control ok bytes={}",
        String::from_utf8_lossy(&probe.received)
    );
    Ok(())
}

/// Read the current selection through data-control. Used to check the
/// Clipboard portal's SelectionRead/Send bridge.
pub fn run_data_control_read(arguments: &[String]) -> Result<()> {
    let mime = argument_value(arguments, "--mime")
        .unwrap_or("text/plain; charset=utf-8")
        .to_string();
    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, mut queue) = registry_queue_init::<SelectionReader>(&connection)?;
    let qh = queue.handle();
    let manager = globals
        .bind::<ZwlrDataControlManagerV1, _, _>(&qh, 1..=1, ())
        .context("zwlr_data_control_manager_v1 (trusted-only capability) is unavailable")?;
    let seat = globals
        .bind::<wl_seat::WlSeat, _, _>(&qh, 1..=9, ())
        .context("wl_seat is missing")?;
    let device = manager.get_data_device(&seat, &qh, ());
    let (read_end, write_end) = UnixStream::pair().context("creating clipboard pipe")?;
    read_end.set_nonblocking(true)?;
    let mut state = SelectionReader {
        device,
        offer: None,
        write_end: Some(write_end),
        mime,
        sent: false,
        read_end,
        received: Vec::new(),
    };

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        queue.roundtrip(&mut state)?;
        if state.sent {
            // The compositor has the fd; our copy is only needed until the
            // receive request is flushed.
            state.write_end = None;
        }
        let mut chunk = [0u8; 4096];
        match state.read_end.read(&mut chunk) {
            Ok(0) if state.sent => break,
            Ok(0) => {}
            Ok(count) => state.received.extend_from_slice(&chunk[..count]),
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(err) => return Err(err).context("reading clipboard data"),
        }
        if state.sent && !state.received.is_empty() {
            // Give the source a moment to finish writing, then look for EOF.
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let _ = (&seat, state.device);
    if state.received.is_empty() {
        bail!("data-control read saw no data");
    }
    if let Some(output) = argument_value(arguments, "--output") {
        std::fs::write(output, &state.received).context("writing the clipboard probe output")?;
    } else {
        println!(
            "data-control read bytes={}",
            String::from_utf8_lossy(&state.received)
        );
    }
    Ok(())
}

/// Install a selection and keep it alive for the given number of seconds.
pub fn run_data_control_hold(arguments: &[String]) -> Result<()> {
    let bytes = match argument_value(arguments, "--file") {
        Some(file) => std::fs::read(file).context("reading the clipboard probe fixture")?,
        None => argument_value(arguments, "--text")
            .unwrap_or("aurora-clipboard")
            .as_bytes()
            .to_vec(),
    };
    let seconds = argument_value(arguments, "--seconds")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(5);
    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, mut queue) = registry_queue_init::<SelectionHolder>(&connection)?;
    let qh = queue.handle();
    let manager = globals
        .bind::<ZwlrDataControlManagerV1, _, _>(&qh, 1..=1, ())
        .context("zwlr_data_control_manager_v1 (trusted-only capability) is unavailable")?;
    let seat = globals
        .bind::<wl_seat::WlSeat, _, _>(&qh, 1..=9, ())
        .context("wl_seat is missing")?;
    let device = manager.get_data_device(&seat, &qh, ());
    let source = manager.create_data_source(&qh, ());
    source.offer(
        argument_value(arguments, "--mime")
            .unwrap_or("text/plain; charset=utf-8")
            .to_owned(),
    );
    if arguments.iter().any(|argument| argument == "--sensitive") {
        source.offer("x-kde-passwordManagerHint".to_owned());
    }
    device.set_selection(Some(&source));
    let mut state = SelectionHolder { text: bytes };
    println!("data-control holding bytes={}", state.text.len());
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        queue.roundtrip(&mut state)?;
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = (&seat, &device, &source);
    Ok(())
}

struct SelectionReader {
    device: ZwlrDataControlDeviceV1,
    offer: Option<ZwlrDataControlOfferV1>,
    write_end: Option<UnixStream>,
    mime: String,
    sent: bool,
    read_end: UnixStream,
    received: Vec<u8>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for SelectionReader {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for SelectionReader {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlManagerV1, ()> for SelectionReader {
    fn event(
        _: &mut Self,
        _: &ZwlrDataControlManagerV1,
        _: DataManagerEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for SelectionReader {
    event_created_child!(SelectionReader, ZwlrDataControlDeviceV1, [
        0 => (ZwlrDataControlOfferV1, ()),
    ]);

    fn event(
        state: &mut Self,
        _: &ZwlrDataControlDeviceV1,
        event: DeviceEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let DeviceEvent::Selection { id } = event {
            state.offer = id;
        }
    }
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for SelectionReader {
    fn event(
        state: &mut Self,
        offer: &ZwlrDataControlOfferV1,
        event: OfferEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let OfferEvent::Offer { mime_type } = event else {
            return;
        };
        if state.sent || mime_type != state.mime {
            return;
        }
        if let Some(fd) = state.write_end.as_ref() {
            offer.receive(mime_type, fd.as_fd());
            state.sent = true;
        }
    }
}

struct SelectionHolder {
    text: Vec<u8>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for SelectionHolder {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for SelectionHolder {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlManagerV1, ()> for SelectionHolder {
    fn event(
        _: &mut Self,
        _: &ZwlrDataControlManagerV1,
        _: DataManagerEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for SelectionHolder {
    event_created_child!(SelectionHolder, ZwlrDataControlDeviceV1, [
        0 => (ZwlrDataControlOfferV1, ()),
    ]);

    fn event(
        _: &mut Self,
        _: &ZwlrDataControlDeviceV1,
        _: DeviceEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for SelectionHolder {
    fn event(
        _: &mut Self,
        _: &ZwlrDataControlOfferV1,
        _: OfferEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ()> for SelectionHolder {
    fn event(
        state: &mut Self,
        _: &ZwlrDataControlSourceV1,
        event: SourceEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let SourceEvent::Send { fd, .. } = event {
            let mut file = std::fs::File::from(fd);
            if let Err(err) = file.write_all(&state.text) {
                eprintln!("holder: write failed: {err}");
            }
        }
    }
}

struct ClipboardProbe {
    reader: ZwlrDataControlDeviceV1,
    reader_offer: Option<ZwlrDataControlOfferV1>,
    receive_fd: Option<OwnedFd>,
    held_fd: Option<OwnedFd>,
    clipboard: Vec<u8>,
    read_end: UnixStream,
    received: Vec<u8>,
    done: bool,
    failure: Option<String>,
}

impl Dispatch<wl_seat::WlSeat, ()> for ClipboardProbe {
    fn event(
        _state: &mut Self,
        _proxy: &wl_seat::WlSeat,
        _event: wl_seat::Event,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ClipboardProbe {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlManagerV1, ()> for ClipboardProbe {
    fn event(
        _state: &mut Self,
        _proxy: &ZwlrDataControlManagerV1,
        _event: DataManagerEvent,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for ClipboardProbe {
    event_created_child!(ClipboardProbe, ZwlrDataControlDeviceV1, [
        0 => (ZwlrDataControlOfferV1, ()),
    ]);

    fn event(
        state: &mut Self,
        proxy: &ZwlrDataControlDeviceV1,
        event: DeviceEvent,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
        // The writer device receives the same selection broadcast; only the
        // second device is used as the reader.
        if proxy.id() != state.reader.id() {
            return;
        }
        match event {
            // `data_offer` arrives before the offer's mime-type events and
            // before `selection`; remember it so those events can be filtered
            // to the reader device.
            DeviceEvent::DataOffer { id } => state.reader_offer = Some(id),
            DeviceEvent::Selection { id: Some(id) } => state.reader_offer = Some(id),
            _ => {}
        }
    }
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for ClipboardProbe {
    fn event(
        state: &mut Self,
        offer: &ZwlrDataControlOfferV1,
        event: OfferEvent,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
        let OfferEvent::Offer { mime_type } = event else {
            return;
        };
        if state.reader_offer.as_ref().map(Proxy::id) != Some(offer.id()) {
            return;
        }
        if mime_type != "text/plain; charset=utf-8" {
            return;
        }
        if let Some(fd) = state.receive_fd.take() {
            // Keep the owned fd alive until the request is flushed.
            state.held_fd = Some(fd);
        }
        if let Some(fd) = state.held_fd.as_ref() {
            offer.receive(mime_type, fd.as_fd());
        }
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ()> for ClipboardProbe {
    fn event(
        state: &mut Self,
        _source: &ZwlrDataControlSourceV1,
        event: SourceEvent,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
        match event {
            SourceEvent::Send { mime_type, fd } => {
                if mime_type == "text/plain; charset=utf-8" {
                    let mut file = std::fs::File::from(fd);
                    if let Err(err) = file.write_all(&state.clipboard) {
                        state.failure = Some(format!("writing clipboard: {err}"));
                    }
                }
            }
            SourceEvent::Cancelled => {
                state.failure = Some("selection was cancelled".to_string());
            }
            _ => {}
        }
    }
}

fn argument_value<'a>(arguments: &'a [String], name: &str) -> Option<&'a str> {
    let position = arguments.iter().position(|argument| argument == name)?;
    arguments.get(position + 1).map(String::as_str)
}
