//! Selection bridge between the Clipboard portal and the compositor.
//!
//! The portal is one of the trusted data-control clients. A dedicated thread
//! owns the Wayland connection: one device writes the selection on behalf of
//! the session that called `SetSelection`, another watches it and supplies
//! mime types for `SelectionRead`. Data moves over pipes so the D-Bus methods
//! can hand file descriptors to the frontend.

use std::{
    collections::{HashMap, HashSet},
    os::fd::{AsFd, OwnedFd},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
        mpsc::{self, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use smithay_client_toolkit::reexports::{
    calloop::{
        EventLoop,
        channel::{Channel, Event as ChannelEvent, Sender, channel},
    },
    calloop_wayland_source::WaylandSource,
    client::{
        Connection, Dispatch, Proxy, QueueHandle,
        backend::ObjectId,
        event_created_child,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_registry, wl_seat},
    },
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{Event as DeviceEvent, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::{Event as ManagerEvent, ZwlrDataControlManagerV1},
    zwlr_data_control_offer_v1::{Event as OfferEvent, ZwlrDataControlOfferV1},
    zwlr_data_control_source_v1::{Event as SourceEvent, ZwlrDataControlSourceV1},
};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const CLIPBOARD_INTERFACE: &str = "org.freedesktop.impl.portal.Clipboard";
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(10);
const READ_TIMEOUT: Duration = Duration::from_secs(10);

pub enum Command {
    SetSelection {
        session: OwnedObjectPath,
        mime_types: Vec<String>,
        reply: SyncSender<Result<(), String>>,
    },
    Read {
        mime_type: String,
        reply: SyncSender<Result<OwnedFd, String>>,
    },
    ClearSelection {
        session: OwnedObjectPath,
    },
    /// Re-emit the current owner to every enabled session; called when a
    /// session starts so it learns the selection it missed.
    Refresh,
}

/// The public handle used by the D-Bus interface. Cloning is cheap.
#[derive(Clone)]
pub struct Bridge {
    sender: Sender<Command>,
    pending_writes: Arc<Mutex<HashMap<u32, (Instant, std::io::PipeWriter)>>>,
}

impl Bridge {
    /// Start the bridge. Returns `None` when the compositor does not offer
    /// data-control (no Wayland session, or the portal is not trusted).
    pub fn start(
        connection: zbus::blocking::Connection,
        enabled: Arc<Mutex<HashSet<OwnedObjectPath>>>,
    ) -> Option<Self> {
        let (sender, receiver) = channel::<Command>();
        let pending_writes = Arc::new(Mutex::new(HashMap::new()));
        let serial = Arc::new(AtomicU32::new(1));
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);

        let thread_writes = pending_writes.clone();
        let thread_serial = serial.clone();
        if thread::Builder::new()
            .name("aurora-clipboard".to_string())
            .spawn(move || {
                if let Err(err) = bridge_loop(
                    receiver,
                    ready_tx,
                    connection,
                    enabled,
                    thread_writes,
                    thread_serial,
                ) {
                    eprintln!("aurora-portal: clipboard bridge stopped: {err:#}");
                }
            })
            .is_err()
        {
            return None;
        }

        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => Some(Self {
                sender,
                pending_writes,
            }),
            Ok(Err(err)) => {
                eprintln!("aurora-portal: clipboard bridge unavailable: {err}");
                None
            }
            Err(_) => {
                eprintln!("aurora-portal: clipboard bridge did not become ready");
                None
            }
        }
    }

    pub fn set_selection(&self, session: OwnedObjectPath, mime_types: Vec<String>) -> Result<()> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.sender
            .send(Command::SetSelection {
                session,
                mime_types,
                reply: tx,
            })
            .map_err(|_| anyhow::anyhow!("clipboard bridge is gone"))?;
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(err)) => bail!("{err}"),
            Err(_) => bail!("clipboard selection timed out"),
        }
    }

    pub fn read(&self, mime_type: String) -> Result<OwnedFd> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.sender
            .send(Command::Read {
                mime_type,
                reply: tx,
            })
            .map_err(|_| anyhow::anyhow!("clipboard bridge is gone"))?;
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Ok(fd)) => Ok(fd),
            Ok(Err(err)) => bail!("{err}"),
            Err(_) => bail!("clipboard read timed out"),
        }
    }

    pub fn clear(&self, session: OwnedObjectPath) {
        let _ = self.sender.send(Command::ClearSelection { session });
    }

    pub fn refresh(&self) {
        let _ = self.sender.send(Command::Refresh);
    }

    /// Take the write side of a transfer the compositor requested. The app
    /// writes into it; a copier thread feeds the compositor.
    pub fn take_write(&self, serial: u32) -> Option<std::io::PipeWriter> {
        let mut pending = self.pending_writes.lock().unwrap();
        pending.retain(|_, (created, _)| created.elapsed() < TRANSFER_TIMEOUT);
        pending.remove(&serial).map(|(_, writer)| writer)
    }
}

struct BridgeState {
    qh: QueueHandle<BridgeState>,
    wayland: Connection,
    manager: ZwlrDataControlManagerV1,
    writer: ZwlrDataControlDeviceV1,
    reader: ZwlrDataControlDeviceV1,
    source: Option<ZwlrDataControlSourceV1>,
    owner_session: Option<OwnedObjectPath>,
    owner_mimes: Vec<String>,
    /// Our own `set_selection` should produce exactly one matching selection
    /// event; a later event with the same mimes is someone else taking over.
    expect_own_selection: bool,
    current_offer: Option<ZwlrDataControlOfferV1>,
    /// Keep recent offers alive while a reader is pulling data through them.
    offers: Vec<ZwlrDataControlOfferV1>,
    offer_mimes: HashMap<ObjectId, Vec<String>>,
    pending_read_fds: Vec<(Instant, OwnedFd)>,
    connection: zbus::blocking::Connection,
    enabled: Arc<Mutex<HashSet<OwnedObjectPath>>>,
    pending_writes: Arc<Mutex<HashMap<u32, (Instant, std::io::PipeWriter)>>>,
    serial: Arc<AtomicU32>,
    last_emitted: Option<(Vec<String>, Option<OwnedObjectPath>)>,
}

fn bridge_loop(
    commands: Channel<Command>,
    ready: SyncSender<Result<(), String>>,
    connection: zbus::blocking::Connection,
    enabled: Arc<Mutex<HashSet<OwnedObjectPath>>>,
    pending_writes: Arc<Mutex<HashMap<u32, (Instant, std::io::PipeWriter)>>>,
    serial: Arc<AtomicU32>,
) -> Result<()> {
    let wayland = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init::<BridgeState>(&wayland)?;
    let qh = event_queue.handle();
    let manager = globals
        .bind::<ZwlrDataControlManagerV1, _, _>(&qh, 1..=1, ())
        .context("zwlr_data_control_manager_v1 is unavailable")?;
    let seat = globals
        .bind::<wl_seat::WlSeat, _, _>(&qh, 1..=9, ())
        .context("wl_seat is missing")?;
    let writer = manager.get_data_device(&seat, &qh, ());
    let reader = manager.get_data_device(&seat, &qh, ());

    let wayland_handle = wayland.clone();
    let mut state = BridgeState {
        qh,
        wayland: wayland_handle,
        manager,
        writer,
        reader,
        source: None,
        owner_session: None,
        owner_mimes: Vec::new(),
        expect_own_selection: false,
        current_offer: None,
        offers: Vec::new(),
        offer_mimes: HashMap::new(),
        pending_read_fds: Vec::new(),
        connection,
        enabled,
        pending_writes,
        serial,
        last_emitted: None,
    };

    let mut event_loop: EventLoop<BridgeState> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(wayland, event_queue).insert(loop_handle.clone())?;
    loop_handle
        .insert_source(commands, |event, _, state: &mut BridgeState| {
            if let ChannelEvent::Msg(command) = event {
                state.handle_command(command);
            }
        })
        .map_err(|_| anyhow::anyhow!("registering the clipboard command channel"))?;

    ready
        .send(Ok(()))
        .map_err(|_| anyhow::anyhow!("portal stopped during bridge startup"))?;
    event_loop.run(None, &mut state, |_| {})?;
    Ok(())
}

impl BridgeState {
    fn handle_command(&mut self, command: Command) {
        match command {
            Command::SetSelection {
                session,
                mime_types,
                reply,
            } => {
                let result = self
                    .set_selection(session, mime_types)
                    .map_err(|err| format!("{err:#}"));
                let _ = reply.send(result);
            }
            Command::Read { mime_type, reply } => {
                let result = self.read(mime_type).map_err(|err| format!("{err:#}"));
                let _ = reply.send(result);
            }
            Command::ClearSelection { session } => {
                if self.owner_session.as_ref() == Some(&session) {
                    self.clear_selection();
                }
            }
            Command::Refresh => {
                self.last_emitted = None;
                let mimes = self.current_mimes();
                self.emit_owner_changed(&mimes);
            }
        }
    }

    fn current_mimes(&self) -> Vec<String> {
        if self.owner_session.is_some() {
            return self.owner_mimes.clone();
        }
        self.current_offer
            .as_ref()
            .and_then(|offer| self.offer_mimes.get(&offer.id()).cloned())
            .unwrap_or_default()
    }

    fn set_selection(&mut self, session: OwnedObjectPath, mime_types: Vec<String>) -> Result<()> {
        self.drop_source();
        if mime_types.is_empty() {
            self.writer.set_selection(None);
            self.owner_session = None;
            self.owner_mimes.clear();
            self.emit_owner_changed(&[]);
            return Ok(());
        }
        let source = self.manager.create_data_source(&self.qh, ());
        for mime in &mime_types {
            source.offer(mime.clone());
        }
        self.writer.set_selection(Some(&source));
        let _ = self.wayland.flush();
        self.source = Some(source);
        self.owner_session = Some(session);
        self.owner_mimes = mime_types;
        self.expect_own_selection = true;
        // The reader's selection event confirms this; emit immediately so the
        // session does not have to wait for a round trip.
        self.emit_owner_changed(&self.owner_mimes.clone());
        Ok(())
    }

    fn drop_source(&mut self) {
        if let Some(source) = self.source.take() {
            source.destroy();
        }
    }

    fn clear_selection(&mut self) {
        self.drop_source();
        self.writer.set_selection(None);
        let _ = self.wayland.flush();
        self.owner_session = None;
        self.owner_mimes.clear();
        self.expect_own_selection = false;
        self.emit_owner_changed(&[]);
    }

    fn on_selection(&mut self, id: Option<ZwlrDataControlOfferV1>) {
        self.current_offer = id.clone();
        if let Some(offer) = id {
            self.offers.push(offer.clone());
            if self.offers.len() > 8 {
                self.offers.remove(0);
            }
        }
        let mimes = self
            .current_offer
            .as_ref()
            .and_then(|offer| self.offer_mimes.get(&offer.id()).cloned())
            .unwrap_or_default();
        if self.owner_session.is_some() {
            if self.expect_own_selection && mimes == self.owner_mimes {
                self.expect_own_selection = false;
            } else {
                // A different client took the selection (possibly with the
                // same mime types); the portal no longer owns it.
                self.owner_session = None;
                self.owner_mimes.clear();
                self.expect_own_selection = false;
            }
        }
        self.emit_owner_changed(&mimes);
    }

    fn on_send(&mut self, mime_type: String, fd: OwnedFd) {
        let Some(session) = self.owner_session.clone() else {
            return;
        };
        let serial = self.serial.fetch_add(1, Ordering::SeqCst);
        let Ok((reader, writer)) = std::io::pipe() else {
            return;
        };
        self.pending_writes
            .lock()
            .unwrap()
            .insert(serial, (Instant::now(), writer));
        let mut reader = reader;
        let mut target = std::fs::File::from(fd);
        thread::spawn(move || {
            let _ = std::io::copy(&mut reader, &mut target);
        });
        let _ = self.connection.emit_signal(
            None::<&str>,
            crate::OBJECT_PATH,
            CLIPBOARD_INTERFACE,
            "SelectionTransfer",
            &(session, mime_type, serial),
        );
    }

    fn read(&mut self, mime_type: String) -> Result<OwnedFd> {
        self.pending_read_fds
            .retain(|(created, _)| created.elapsed() < READ_TIMEOUT);
        if self.owner_session.is_some() {
            bail!("the selection is owned by a portal session");
        }
        let Some(offer) = self.current_offer.clone() else {
            bail!("there is no selection");
        };
        let offered = self
            .offer_mimes
            .get(&offer.id())
            .cloned()
            .unwrap_or_default();
        if !offered.iter().any(|mime| mime == &mime_type) {
            bail!("the selection does not offer {mime_type}");
        }
        let (reader, writer) = std::io::pipe().context("creating a clipboard pipe")?;
        offer.receive(mime_type, writer.as_fd());
        let _ = self.wayland.flush();
        let fd: OwnedFd = writer.into();
        self.pending_read_fds.push((Instant::now(), fd));
        Ok(reader.into())
    }

    fn emit_owner_changed(&mut self, mimes: &[String]) {
        let key = (mimes.to_vec(), self.owner_session.clone());
        if self.last_emitted.as_ref() == Some(&key) {
            return;
        }
        self.last_emitted = Some(key);
        let sessions: Vec<OwnedObjectPath> = self.enabled.lock().unwrap().iter().cloned().collect();
        for session in sessions {
            let mut options = HashMap::new();
            if let Ok(value) = OwnedValue::try_from(Value::new(mimes.to_vec())) {
                options.insert("mime_types".to_string(), value);
            }
            let is_owner = self.owner_session.as_ref() == Some(&session);
            if let Ok(value) = OwnedValue::try_from(Value::Bool(is_owner)) {
                options.insert("session_is_owner".to_string(), value);
            }
            let _ = self.connection.emit_signal(
                None::<&str>,
                crate::OBJECT_PATH,
                CLIPBOARD_INTERFACE,
                "SelectionOwnerChanged",
                &(session, options),
            );
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for BridgeState {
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

impl Dispatch<wl_seat::WlSeat, ()> for BridgeState {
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

impl Dispatch<ZwlrDataControlManagerV1, ()> for BridgeState {
    fn event(
        _: &mut Self,
        _: &ZwlrDataControlManagerV1,
        _: ManagerEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for BridgeState {
    event_created_child!(BridgeState, ZwlrDataControlDeviceV1, [
        0 => (ZwlrDataControlOfferV1, ()),
    ]);

    fn event(
        state: &mut Self,
        proxy: &ZwlrDataControlDeviceV1,
        event: DeviceEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if proxy.id() != state.reader.id() {
            return;
        }
        if let DeviceEvent::Selection { id } = event {
            state.on_selection(id);
        }
    }
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for BridgeState {
    fn event(
        state: &mut Self,
        offer: &ZwlrDataControlOfferV1,
        event: OfferEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let OfferEvent::Offer { mime_type } = event {
            state
                .offer_mimes
                .entry(offer.id())
                .or_default()
                .push(mime_type);
        }
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ()> for BridgeState {
    fn event(
        state: &mut Self,
        source: &ZwlrDataControlSourceV1,
        event: SourceEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            SourceEvent::Send { mime_type, fd } => state.on_send(mime_type, fd),
            SourceEvent::Cancelled if state.source.as_ref().map(Proxy::id) == Some(source.id()) => {
                state.clear_selection();
            }
            _ => {}
        }
    }
}
