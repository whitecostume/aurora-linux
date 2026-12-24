//! Clipboard bridge for Aurora's first-party GUI widgets.
//!
//! `wl_data_device` is how a Wayland client participates in the session
//! clipboard: copying advertises a data source, pasting receives the
//! compositor's current selection offer. The protocol is verbose, so this
//! module keeps the bookkeeping in one place and exposes three operations:
//!
//! * [`WaylandClipboard::copy`] publishes a string as the selection.
//! * [`WaylandClipboard::request_paste`] asks the current selection for text.
//! * [`WaylandClipboard::take_paste`] returns it once the worker that drained
//!   the pipe has finished.
//!
//! Reads happen on a worker thread: a source that writes slowly must not stall
//! the UI thread, and `ReadPipe` blocks until EOF. Pasting is therefore
//! asynchronous; the host polls `take_paste` from its event loop.
//!
//! # Host wiring
//!
//! The host app implements `DataDeviceHandler`, `DataOfferHandler` and
//! `DataSourceHandler` as one-line forwards, and calls
//! `delegate_data_device!(App)`. See `aurora-installer` for the reference.

use std::{
    io::{Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use smithay_client_toolkit::{
    data_device_manager::{
        DataDeviceManagerState,
        data_device::{DataDevice, DataDeviceData},
        data_offer::SelectionOffer,
        data_source::{CopyPasteSource, DataSourceData, DataSourceHandler},
    },
    reexports::client::{
        Dispatch, QueueHandle,
        globals::{BindError, GlobalList},
        protocol::{
            wl_data_device::WlDataDevice, wl_data_device_manager::WlDataDeviceManager,
            wl_data_source::WlDataSource, wl_seat::WlSeat,
        },
    },
};

use crate::input::Clipboard;

/// MIME types a text selection is published under. `text/plain;charset=utf-8`
/// is what GTK/Qt/Chromium agree on; `UTF8_STRING` covers X11-era clients.
pub const TEXT_MIME_TYPES: &[&str] = &[
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
];

/// Cap on a pasted document (1 MiB). A text field never needs more, and the
/// cap keeps a misbehaving source from exhausting memory.
const MAX_PASTE_BYTES: usize = 1024 * 1024;

/// A clipboard that works inside one process. Used when the compositor does
/// not advertise `wl_data_device_manager`, and by unit tests.
#[derive(Debug, Default)]
pub struct LocalClipboard {
    text: Option<String>,
}

impl LocalClipboard {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Clipboard for LocalClipboard {
    fn set(&mut self, text: &str) {
        self.text = Some(text.to_string());
    }

    fn get(&mut self) -> Option<String> {
        self.text.clone()
    }
}

pub struct WaylandClipboard {
    manager: DataDeviceManagerState,
    device: Option<DataDevice>,
    /// The source advertised for the last copy. Kept alive because Wayland
    /// requires the source to outlive the selection.
    source: Option<CopyPasteSource>,
    /// Text behind the current source: the compositor may ask for it at any
    /// time while the selection lives.
    source_text: String,
    /// Text drained by a paste worker, picked up by `take_paste`.
    pending: Arc<Mutex<Option<String>>>,
    /// True while a worker is reading; a second request is ignored instead of
    /// spawning another thread.
    reading: Arc<AtomicBool>,
    /// The compositor's current selection offer, if one was announced.
    offer: Option<SelectionOffer>,
    /// Last keyboard serial, needed by `set_selection`.
    serial: u32,
    /// Text from the last copy, used when no data device exists yet.
    local: Option<String>,
}

impl WaylandClipboard {
    pub fn bind<D>(globals: &GlobalList, qh: &QueueHandle<D>) -> Result<Self, BindError>
    where
        D: Dispatch<WlDataDeviceManager, smithay_client_toolkit::globals::GlobalData> + 'static,
    {
        Ok(Self {
            manager: DataDeviceManagerState::bind(globals, qh)?,
            device: None,
            source: None,
            source_text: String::new(),
            pending: Arc::new(Mutex::new(None)),
            reading: Arc::new(AtomicBool::new(false)),
            offer: None,
            serial: 0,
            local: None,
        })
    }

    /// Create the data device for a seat. Called when the seat is announced.
    pub fn attach<D>(&mut self, qh: &QueueHandle<D>, seat: &WlSeat)
    where
        D: Dispatch<WlDataDevice, DataDeviceData> + 'static,
    {
        if self.device.is_some() {
            return;
        }
        self.device = Some(self.manager.get_data_device(qh, seat));
    }

    pub fn has_device(&self) -> bool {
        self.device.is_some()
    }

    /// Drag and drop shares the same seat data device as the clipboard.
    pub fn data_device(&self) -> Option<&DataDevice> {
        self.device.as_ref()
    }

    /// Expose the bound `wl_data_device_manager` for outgoing drag sources.
    pub fn data_device_manager(&self) -> &DataDeviceManagerState {
        &self.manager
    }

    /// Record the serial of the key press that triggered a copy. Wayland
    /// rejects `set_selection` when the serial is not from an input event.
    pub fn set_serial(&mut self, serial: u32) {
        if serial != 0 {
            self.serial = serial;
        }
    }

    /// Publish `text` as the selection. Returns false for empty text.
    pub fn copy<D>(&mut self, qh: &QueueHandle<D>, text: &str) -> bool
    where
        D: Dispatch<WlDataSource, DataSourceData> + DataSourceHandler + 'static,
    {
        if text.is_empty() {
            return false;
        }
        self.local = Some(text.to_string());
        self.source_text = text.to_string();
        let Some(device) = self.device.as_ref() else {
            return true;
        };
        let source = self
            .manager
            .create_copy_paste_source(qh, TEXT_MIME_TYPES.iter().copied());
        source.set_selection(device, self.serial);
        self.source = Some(source);
        true
    }

    /// Ask the current selection for its text. The result arrives through
    /// `take_paste`.
    pub fn request_paste(&mut self) {
        let Some(offer) = self.offer.as_ref() else {
            return;
        };
        if self.reading.load(Ordering::Relaxed) {
            return;
        }
        let mime = offer
            .with_mime_types(|types| {
                TEXT_MIME_TYPES
                    .iter()
                    .find(|wanted| types.iter().any(|offered| offered == *wanted))
                    .map(|wanted| (*wanted).to_string())
            })
            .or_else(|| offer.with_mime_types(|types| types.first().cloned()));
        let Some(mime) = mime else {
            return;
        };
        let Ok(mut pipe) = offer.receive(mime) else {
            return;
        };
        let pending = Arc::clone(&self.pending);
        let reading = Arc::clone(&self.reading);
        reading.store(true, Ordering::Relaxed);
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 8192];
            while buffer.len() < MAX_PASTE_BYTES {
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => buffer.extend_from_slice(&chunk[..n]),
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            let text = String::from_utf8_lossy(&buffer).into_owned();
            if let Ok(mut slot) = pending.lock() {
                *slot = Some(text);
            }
            reading.store(false, Ordering::Relaxed);
        });
    }

    /// Text from a finished paste request, or the local fallback.
    pub fn take_paste(&mut self) -> Option<String> {
        let text = self.pending.lock().ok().and_then(|mut slot| slot.take());
        if text.is_some() {
            return text;
        }
        if !self.has_device() {
            return self.local.clone();
        }
        None
    }

    /// The app's `DataDeviceHandler::selection` calls this.
    pub fn on_selection(&mut self, device: &WlDataDevice) {
        self.offer = self
            .device
            .as_ref()
            .filter(|ours| ours.inner() == device)
            .and_then(|ours| ours.data().selection_offer());
    }

    /// The app's `DataSourceHandler::send_request` calls this: write the data
    /// and let the pipe close.
    pub fn on_send(&self, source: &WlDataSource, mime: &str, fd: &mut impl Write) {
        if self.source.as_ref().map(|ours| ours.inner()) != Some(source) {
            return;
        }
        if !TEXT_MIME_TYPES.contains(&mime) {
            return;
        }
        let _ = fd.write_all(self.source_text.as_bytes());
        let _ = fd.flush();
    }

    /// The app's `DataSourceHandler::cancelled` calls this.
    pub fn on_cancelled(&mut self, source: &WlDataSource) {
        if self.source.as_ref().map(|ours| ours.inner()) == Some(source) {
            self.source = None;
        }
    }
}

impl Clipboard for WaylandClipboard {
    fn set(&mut self, text: &str) {
        // `Clipboard::set` is used by `TextInput::copy`/`cut`, which run
        // without a queue handle. Store the text locally and let the host
        // publish it with `publish` right after the edit.
        self.local = Some(text.to_string());
    }

    fn get(&mut self) -> Option<String> {
        self.local.clone()
    }
}

impl WaylandClipboard {
    /// Publish whatever `Clipboard::set` stored. The host calls this right
    /// after an edit that may have touched the clipboard.
    pub fn publish<D>(&mut self, qh: &QueueHandle<D>)
    where
        D: Dispatch<WlDataSource, DataSourceData> + DataSourceHandler + 'static,
    {
        let Some(text) = self.local.clone() else {
            return;
        };
        if self.source.is_some() && self.source_text == text {
            return;
        }
        self.copy(qh, &text);
    }
}
