//! The clipboard watcher: a background thread that reads every selection
//! through `zwlr_data_control_v1`, and serves selections restored from history.
//!
//! The protocol is the manager's, not a data device's: the shell is one of the
//! two components the compositor lets bind it (the other is the portal). A
//! separate thread with its own `Connection` is deliberate — the shell's main
//! loop must keep painting while an application responds to the selection
//! request.
//!
//! It reports completed text transfers and releases their offers. The
//! history in `aurora-clipboard` deduplicates and persists the text.

use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use aurora_clipboard::{Content, MAX_BYTES, MAX_PNG_BYTES};
use smithay_client_toolkit::reexports::{
    calloop::{
        EventLoop,
        channel::{self, Sender},
    },
    calloop_wayland_source::WaylandSource,
    client::{
        Connection, Dispatch, Proxy, QueueHandle,
        backend::ObjectId,
        event_created_child,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_callback, wl_registry, wl_seat},
    },
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{Event as DeviceEvent, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::{Event as DataManagerEvent, ZwlrDataControlManagerV1},
    zwlr_data_control_offer_v1::{Event as OfferEvent, ZwlrDataControlOfferV1},
    zwlr_data_control_source_v1::{Event as SourceEvent, ZwlrDataControlSourceV1},
};

const PNG: &str = "image/png";
const TEXT_MIMES: &[&str] = &[
    "text/plain; charset=utf-8",
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
];
const SENSITIVE_MIMES: &[&str] = &["x-kde-passwordManagerHint", "application/x-keepassxc"];
const READ_INTERVAL: Duration = Duration::from_millis(10);
const READ_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_TRANSFERS: usize = 8;

pub enum Event {
    Selection {
        content: Content,
        generation: u64,
    },
    Restored {
        content: Arc<Content>,
        applied: bool,
    },
    Unavailable,
}

pub enum Command {
    Capture { enabled: bool, generation: u64 },
    Restore(Arc<Content>),
    Copy(String),
    Files(String),
}

/// Start the watcher on a background thread.
///
/// Return the command channel for restoring a selection owned by the shell.
pub fn spawn(report: Sender<Event>) -> Result<Sender<Command>> {
    let (restore, requests) = channel::channel();
    thread::Builder::new()
        .name("aurora-clipboard".to_string())
        .spawn(move || {
            if let Err(err) = run(report.clone(), requests) {
                eprintln!("clipboard watcher stopped: {err:#}");
            }
            let _ = report.send(Event::Unavailable);
        })
        .context("starting the clipboard watcher thread")?;
    Ok(restore)
}

fn run(report: Sender<Event>, requests: channel::Channel<Command>) -> Result<()> {
    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, queue) = registry_queue_init::<Watcher>(&connection)?;
    let qh = queue.handle();
    let manager = globals
        .bind::<ZwlrDataControlManagerV1, _, _>(&qh, 1..=1, ())
        .context("zwlr_data_control_manager_v1 is unavailable")?;
    let seat = globals
        .bind::<wl_seat::WlSeat, _, _>(&qh, 1..=9, ())
        .context("wl_seat is missing")?;
    let device = manager.get_data_device(&seat, &qh, ());
    let mut event_loop: EventLoop<Watcher> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    WaylandSource::new(connection.clone(), queue).insert(handle.clone())?;
    handle
        .insert_source(requests, move |event, _, watcher| match event {
            channel::Event::Msg(Command::Capture {
                enabled,
                generation,
            }) => {
                if enabled != watcher.capture {
                    eprintln!("clipboard capture enabled={enabled}");
                }
                watcher.capture = enabled;
                watcher.generation = generation;
                watcher.pending = None;
            }
            channel::Event::Msg(Command::Restore(content)) => {
                let source = manager.create_data_source(&qh, content.clone());
                for mime in content_mimes(&content) {
                    source.offer((*mime).to_owned());
                }
                device.set_selection(Some(&source));
                watcher.pending = None;
                // Replacing a source gives the previous source its own Cancelled
                // event. Its queued sends still use its own data.
                watcher.owned = Some(source.id());
                connection.display().sync(&qh, (source.id(), content));
            }
            channel::Event::Msg(Command::Files(uris)) => {
                let source =
                    manager.create_data_source(&qh, FileList(Arc::new(Content::Text(uris))));
                source.offer("text/uri-list".into());
                device.set_selection(Some(&source));
                watcher.pending = None;
                watcher.owned = Some(source.id());
            }
            channel::Event::Msg(Command::Copy(text)) => {
                // Diagnostic text is explicitly copied, but does not belong
                // in persistent clipboard history.
                let content = Arc::new(Content::Text(text));
                let source = manager.create_data_source(&qh, content.clone());
                for mime in content_mimes(&content) {
                    source.offer((*mime).to_owned());
                }
                device.set_selection(Some(&source));
                watcher.pending = None;
                watcher.owned = Some(source.id());
            }
            channel::Event::Closed => watcher.finished = true,
        })
        .map_err(|_| anyhow::anyhow!("registering clipboard restore channel"))?;
    let mut watcher = Watcher {
        report,
        mimes: HashMap::new(),
        pending: None,
        // The compositor sends its lock state once the shell connects. Until
        // then, a shell restarted at the lock screen must not collect offers.
        capture: false,
        generation: 0,
        owned: None,
        writes: Vec::new(),
        finished: false,
    };
    eprintln!("clipboard watcher running");
    while !watcher.finished {
        // Once the receive request is flushed, the source writes to the
        // socket without sending any more Wayland events to this client.
        let timeout =
            (watcher.pending.is_some() || !watcher.writes.is_empty()).then_some(READ_INTERVAL);
        event_loop.dispatch(timeout, &mut watcher)?;
        watcher.writes.retain_mut(|transfer| transfer.flush());
        if let Some(mut pending) = watcher.pending.take() {
            match pending.read() {
                Ok(Some(content)) => {
                    if watcher
                        .report
                        .send(Event::Selection {
                            content,
                            generation: watcher.generation,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                Ok(None) if pending.started.elapsed() < READ_TIMEOUT => {
                    watcher.pending = Some(pending);
                }
                Ok(None) => {}
                Err(err) => eprintln!("clipboard read failed: {err}"),
            }
        }
    }
    Ok(())
}

struct Watcher {
    report: Sender<Event>,
    mimes: HashMap<ObjectId, OfferMimes>,
    pending: Option<PendingRead>,
    capture: bool,
    generation: u64,
    owned: Option<ObjectId>,
    writes: Vec<PendingWrite>,
    finished: bool,
}

#[derive(Default)]
struct OfferMimes {
    sensitive: bool,
    png: bool,
    text: Option<usize>,
}

fn content_mimes(content: &Content) -> &'static [&'static str] {
    match content {
        Content::Text(_) => TEXT_MIMES,
        Content::Png(_) => &[PNG],
    }
}

struct PendingWrite {
    file: File,
    content: Arc<Content>,
    offset: usize,
    started: Instant,
}

impl PendingWrite {
    fn new(fd: OwnedFd, content: Arc<Content>) -> io::Result<Self> {
        let fd_number = fd.as_raw_fd();
        // SAFETY: `fd` is live and uniquely owned here. fcntl does not retain it.
        let flags = unsafe { libc::fcntl(fd_number, libc::F_GETFL) };
        if flags < 0
            || unsafe { libc::fcntl(fd_number, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            file: File::from(fd),
            content,
            offset: 0,
            started: Instant::now(),
        })
    }

    fn flush(&mut self) -> bool {
        let bytes = self.content.bytes();
        while self.offset < bytes.len() && self.started.elapsed() < READ_TIMEOUT {
            match self.file.write(&bytes[self.offset..]) {
                Ok(0) => break,
                Ok(count) => self.offset += count,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => return true,
                Err(_) => break,
            }
        }
        false
    }
}

struct PendingRead {
    stream: UnixStream,
    received: Vec<u8>,
    started: Instant,
    png: bool,
}

impl PendingRead {
    fn start(offer: &ZwlrDataControlOfferV1, mime: &str) -> io::Result<Self> {
        let (stream, writer) = UnixStream::pair()?;
        stream.set_nonblocking(true)?;
        offer.receive(mime.to_owned(), writer.as_fd());
        Ok(Self {
            stream,
            received: Vec::new(),
            started: Instant::now(),
            png: mime == PNG,
        })
    }

    fn read(&mut self) -> io::Result<Option<Content>> {
        let limit = if self.png { MAX_PNG_BYTES } else { MAX_BYTES };
        let mut chunk = [0; 8192];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => {
                    let bytes = std::mem::take(&mut self.received);
                    if self.png {
                        return Ok(Some(Content::Png(bytes)));
                    }
                    return String::from_utf8(bytes)
                        .map(|text| Some(Content::Text(text)))
                        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err));
                }
                Ok(count) if self.received.len() + count <= limit => {
                    self.received.extend_from_slice(&chunk[..count]);
                }
                Ok(_) => return Err(io::Error::other("selection exceeds the history size limit")),
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Watcher {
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

impl Dispatch<wl_seat::WlSeat, ()> for Watcher {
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

impl Dispatch<ZwlrDataControlManagerV1, ()> for Watcher {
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

impl Dispatch<ZwlrDataControlDeviceV1, ()> for Watcher {
    event_created_child!(Watcher, ZwlrDataControlDeviceV1, [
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
        match event {
            // The device announces the offer and all its MIME types before
            // identifying it as the clipboard selection.
            DeviceEvent::Selection { id: Some(offer) } => {
                let mimes = state.mimes.remove(&offer.id()).unwrap_or_default();
                // Smithay cancels our source before announcing an external
                // replacement. While it remains live, this is our own offer.
                if state.capture
                    && state.owned.is_none()
                    && !mimes.sensitive
                    && let Some(mime) = if mimes.png {
                        Some(PNG)
                    } else {
                        mimes.text.map(|index| TEXT_MIMES[index])
                    }
                {
                    match PendingRead::start(&offer, mime) {
                        Ok(pending) => state.pending = Some(pending),
                        Err(err) => eprintln!("clipboard read could not start: {err}"),
                    }
                }
                offer.destroy();
            }
            DeviceEvent::Finished => {
                state.finished = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for Watcher {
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
        let offer = state.mimes.entry(offer.id()).or_default();
        if mime_type == PNG {
            offer.png = true;
        } else if SENSITIVE_MIMES
            .iter()
            .any(|mime| mime_type.eq_ignore_ascii_case(mime))
        {
            offer.sensitive = true;
        } else if let Some(index) = TEXT_MIMES.iter().position(|mime| *mime == mime_type) {
            offer.text = Some(offer.text.map_or(index, |best| best.min(index)));
        }
    }
}

// File selections must not land in the text history or be exposed as text.
struct FileList(Arc<Content>);
impl Dispatch<ZwlrDataControlSourceV1, FileList> for Watcher {
    fn event(
        state: &mut Self,
        source: &ZwlrDataControlSourceV1,
        event: SourceEvent,
        list: &FileList,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            SourceEvent::Send { mime_type, fd }
                if mime_type == "text/uri-list" && state.writes.len() < MAX_TRANSFERS =>
            {
                if let Ok(write) = PendingWrite::new(fd, list.0.clone()) {
                    state.writes.push(write);
                }
            }
            SourceEvent::Cancelled => {
                if state.owned.as_ref() == Some(&source.id()) {
                    state.owned = None;
                }
                source.destroy();
            }
            _ => (),
        }
    }
}

impl Dispatch<ZwlrDataControlSourceV1, Arc<Content>> for Watcher {
    fn event(
        state: &mut Self,
        source: &ZwlrDataControlSourceV1,
        event: SourceEvent,
        content: &Arc<Content>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            SourceEvent::Send { mime_type, fd }
                if content_mimes(content).contains(&mime_type.as_str())
                    && state.writes.len() < MAX_TRANSFERS =>
            {
                if let Ok(write) = PendingWrite::new(fd, content.clone()) {
                    state.writes.push(write);
                }
            }
            SourceEvent::Cancelled => {
                if state.owned.as_ref() == Some(&source.id()) {
                    state.owned = None;
                }
                source.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, (ObjectId, Arc<Content>)> for Watcher {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        (source, content): &(ObjectId, Arc<Content>),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let applied = state.owned.as_ref() == Some(source);
        let _ = state.report.send(Event::Restored {
            content: content.clone(),
            applied,
        });
    }
}
