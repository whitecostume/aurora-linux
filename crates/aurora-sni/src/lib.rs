//! Hardened `StatusNotifierWatcher` and `StatusNotifierItem` / `DBusMenu`
//! client for the Aurora shell.
//!
//! Third-party Linux applications (Electron, Qt, GTK) publish tray icons by
//! calling `RegisterStatusNotifierItem` on `org.kde.StatusNotifierWatcher`.
//! Because the shell owns both the watcher and the sole host in one trusted
//! process, the watcher narrows the traditional KDE surface:
//!
//! - `RegisterStatusNotifierItem` binds the entry to the D-Bus caller's unique
//!   name and verifies well-known name ownership via `GetNameOwner`, so one
//!   sandboxed app cannot register or hijack another app's item.
//! - `RegisteredStatusNotifierItems` returns an empty list to external peers,
//!   preventing sandboxed apps from enumerating what else is in the tray.
//! - `RegisterStatusNotifierHost` is ignored for external callers.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use zbus::{
    blocking::Connection,
    interface,
    message::Header,
    zvariant::{OwnedObjectPath, OwnedValue, Structure, Value},
};

/// Well-known bus name and path of the watcher owned by the shell.
pub const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
pub const WATCHER_PATH: &str = "/StatusNotifierWatcher";
pub const WATCHER_INTERFACE: &str = "org.kde.StatusNotifierWatcher";

/// Standard StatusNotifierItem interface and default object path.
pub const ITEM_INTERFACE: &str = "org.kde.StatusNotifierItem";
pub const DEFAULT_ITEM_PATH: &str = "/StatusNotifierItem";

/// Canonical DBusMenu interface used by Electron, Qt and libappindicator.
pub const DBUSMENU_INTERFACE: &str = "com.canonical.dbusmenu";

const PROPERTIES_INTERFACE: &str = "org.freedesktop.DBus.Properties";
const DBUS_NAME: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";
const DBUS_INTERFACE: &str = "org.freedesktop.DBus";

/// Reject absurd icon pixmaps so a misbehaving client cannot blow up shell RAM.
const MAX_ICON_DIM: i32 = 256;
const MAX_ITEMS: usize = 32;
const MAX_MENU_ITEMS: usize = 64;

/// Straight RGBA8888 raster icon decoded from an SNI `IconPixmap`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayPixmap {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u8>,
}

/// Visibility status advertised by `org.kde.StatusNotifierItem.Status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemStatus {
    Passive,
    Active,
    NeedsAttention,
}

impl ItemStatus {
    pub fn parse(value: &str) -> Self {
        match value {
            "Passive" => Self::Passive,
            "NeedsAttention" => Self::NeedsAttention,
            _ => Self::Active,
        }
    }
}

/// One registered third-party tray entry flattened for the shell ribbon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayItem {
    /// Stable key (`<unique-sender><object-path>`) used for commands and diffing.
    pub key: String,
    /// D-Bus destination used for method calls (unique name or verified well-known name).
    pub bus_name: String,
    /// Unique D-Bus sender name owning this item (`:1.xxx`), used for exit tracking.
    pub sender: String,
    /// Object path implementing `org.kde.StatusNotifierItem`.
    pub object_path: String,
    /// Application-supplied `Id` property (e.g. `chrome_status_icon_1`).
    pub id: String,
    /// Human-readable label from `ToolTip` title, `Title`, or `Id`.
    pub title: String,
    pub status: ItemStatus,
    pub icon_name: Option<String>,
    pub icon_theme_path: Option<String>,
    pub pixmap: Option<TrayPixmap>,
    pub menu_path: Option<String>,
    pub item_is_menu: bool,
    /// Host PID reported by `GetConnectionUnixProcessID`, when available.
    pub pid: Option<u32>,
}

/// One row of a `com.canonical.dbusmenu` popup menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuEntry {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub is_separator: bool,
    /// `1` for checked, `0` for unchecked, `-1` for non-toggle items.
    pub toggle_state: i32,
    /// Lazy menus may have no children until AboutToShow(id).
    pub submenu: bool,
    pub children: Vec<MenuEntry>,
}

/// Check whether `name` strictly matches `org.kde.StatusNotifierItem-<digits>-<digits>`.
///
/// Old Electron/Chromium (e.g. Electron 8.2.1 in QQ Music 1.1.8) requests this
/// exact hyphenated well-known name and aborts tray registration if denied.
/// Matching it strictly lets sandbox proxies permit it without opening `org.kde.*`.
pub fn is_sni_item_bus_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("org.kde.StatusNotifierItem-") else {
        return false;
    };
    let Some((pid, seq)) = rest.split_once('-') else {
        return false;
    };
    !pid.is_empty()
        && pid.len() <= 10
        && pid.bytes().all(|b| b.is_ascii_digit())
        && !seq.is_empty()
        && seq.len() <= 10
        && seq.bytes().all(|b| b.is_ascii_digit())
}

/// Registration record stored by the watcher for one live client.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Registration {
    key: String,
    sender: String,
    bus_name: String,
    object_path: String,
    registered_order: u64,
}

#[derive(Default)]
struct RegistryState {
    next_order: u64,
    entries: HashMap<String, Registration>,
    dirty: bool,
}

struct WatcherObject {
    state: Arc<Mutex<RegistryState>>,
    wake: mpsc::Sender<Command>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl WatcherObject {
    async fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> zbus::fdo::Result<()> {
        let Some(sender) = header.sender() else {
            return Err(zbus::fdo::Error::AccessDenied(
                "missing D-Bus sender".to_string(),
            ));
        };
        let sender_str = sender.as_str().to_string();
        let (bus_name, object_path) = if service.starts_with('/') {
            if OwnedObjectPath::try_from(service).is_err() {
                return Err(zbus::fdo::Error::InvalidArgs(format!(
                    "invalid StatusNotifierItem path: {service}"
                )));
            }
            (sender_str.clone(), service.to_string())
        } else {
            // Verify that `service` actually belongs to `sender` so a sandboxed
            // client cannot register another process's bus name.
            let owner: String = connection
                .call_method(
                    Some(DBUS_NAME),
                    DBUS_PATH,
                    Some(DBUS_INTERFACE),
                    "GetNameOwner",
                    &(service,),
                )
                .await
                .map_err(|_| zbus::fdo::Error::InvalidArgs(format!("unknown bus name: {service}")))?
                .body()
                .deserialize()
                .map_err(|_| zbus::fdo::Error::Failed("invalid GetNameOwner reply".to_string()))?;
            if owner != sender_str {
                return Err(zbus::fdo::Error::AccessDenied(format!(
                    "{sender_str} does not own {service}"
                )));
            }
            (service.to_string(), DEFAULT_ITEM_PATH.to_string())
        };

        let key = format!("{sender_str}{object_path}");
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.entries.contains_key(&key) && state.entries.len() >= MAX_ITEMS {
            return Err(zbus::fdo::Error::LimitsExceeded(
                "maximum StatusNotifierItem count reached".to_string(),
            ));
        }
        let order = if let Some(existing) = state.entries.get(&key) {
            existing.registered_order
        } else {
            state.next_order += 1;
            state.next_order
        };
        state.entries.insert(
            key.clone(),
            Registration {
                key,
                sender: sender_str,
                bus_name,
                object_path,
                registered_order: order,
            },
        );
        state.dirty = true;
        drop(state);
        let _ = self.wake.send(Command::Wake);
        Ok(())
    }

    fn register_status_notifier_host(&self, _service: &str) {
        // The shell is the sole host; ignore external host registrations.
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        // Deliberately hide other apps' items from untrusted D-Bus peers;
        // the shell reads `RegistryState` directly in-process.
        Vec::new()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }
}

/// Commands queued from the shell UI thread to the SNI worker thread.
enum Command {
    Wake,
    Activate {
        key: String,
        x: i32,
        y: i32,
    },
    FetchMenu {
        key: String,
        parent: i32,
        reply: mpsc::Sender<Result<Vec<MenuEntry>>>,
    },
    TriggerMenuItem {
        key: String,
        menu_id: i32,
    },
}

/// Handle returned by [`spawn_watch`] for non-blocking UI interactions.
#[derive(Clone)]
pub struct WatchHandle {
    sender: mpsc::Sender<Command>,
}

impl WatchHandle {
    /// Invoke `org.kde.StatusNotifierItem.Activate(x, y)` on the worker thread.
    pub fn activate(&self, key: &str, x: i32, y: i32) -> Result<()> {
        self.sender
            .send(Command::Activate {
                key: key.to_string(),
                x,
                y,
            })
            .map_err(|_| anyhow::anyhow!("the SNI watcher thread has stopped"))
    }

    /// Fetch the current `com.canonical.dbusmenu` rows for `key`.
    ///
    /// Waits up to 1.5 s for the worker thread to query the client so a hung
    /// app cannot freeze the shell's Wayland loop.
    pub fn fetch_menu(&self, key: &str) -> Result<Vec<MenuEntry>> {
        self.request_menu(key, 0)?
            .recv_timeout(Duration::from_millis(1500))
            .context("timed out reading tray menu")?
    }

    /// Hover must never wait on an application's D-Bus event loop.
    pub fn request_menu(
        &self,
        key: &str,
        parent: i32,
    ) -> Result<mpsc::Receiver<Result<Vec<MenuEntry>>>> {
        let (tx, rx) = mpsc::channel();
        self.sender
            .send(Command::FetchMenu {
                key: key.to_string(),
                parent,
                reply: tx,
            })
            .map_err(|_| anyhow::anyhow!("the SNI watcher thread has stopped"))?;
        Ok(rx)
    }

    /// Trigger a click on `menu_id` in `key`'s `com.canonical.dbusmenu`.
    pub fn trigger_menu_item(&self, key: &str, menu_id: i32) -> Result<()> {
        self.sender
            .send(Command::TriggerMenuItem {
                key: key.to_string(),
                menu_id,
            })
            .map_err(|_| anyhow::anyhow!("the SNI watcher thread has stopped"))
    }
}

/// Own `org.kde.StatusNotifierWatcher` on a background thread and report changes.
///
/// Connects to `AURORA_SNI_BUS` when set (for isolated headless tests), or to
/// the session bus otherwise.
pub fn spawn_watch<F>(interval: Duration, mut report: F) -> Result<WatchHandle>
where
    F: FnMut(Vec<TrayItem>) + Send + 'static,
{
    let interval = interval.max(Duration::from_millis(100));
    let (sender, receiver) = mpsc::channel();
    let wake = sender.clone();
    thread::Builder::new()
        .name("aurora-sni".to_string())
        .spawn(move || watch_loop(interval, &mut report, receiver, wake))
        .context("starting the SNI watcher thread")?;
    Ok(WatchHandle { sender })
}

fn connect_watcher(
    state: Arc<Mutex<RegistryState>>,
    wake: mpsc::Sender<Command>,
) -> Result<Connection> {
    let builder = match std::env::var("AURORA_SNI_BUS").ok() {
        Some(address) => zbus::blocking::connection::Builder::address(address.as_str())
            .with_context(|| format!("invalid SNI bus address {address}"))?,
        None => zbus::blocking::connection::Builder::session()
            .context("connecting SNI watcher to session bus")?,
    };
    builder
        .name(WATCHER_NAME)
        .context("requesting org.kde.StatusNotifierWatcher")?
        .serve_at(WATCHER_PATH, WatcherObject { state, wake })
        .context("serving /StatusNotifierWatcher")?
        .build()
        .context("building SNI watcher connection")
}

fn watch_loop(
    interval: Duration,
    report: &mut impl FnMut(Vec<TrayItem>),
    receiver: mpsc::Receiver<Command>,
    wake: mpsc::Sender<Command>,
) {
    let state = Arc::new(Mutex::new(RegistryState::default()));
    let mut connection: Option<Connection> = None;
    let mut connect_error_logged = false;
    let mut last_snapshot: Option<Vec<TrayItem>> = None;
    let mut next_poll = Instant::now();

    loop {
        let mut command_handled = false;
        loop {
            match receiver.try_recv() {
                Ok(Command::Wake) => {
                    command_handled = true;
                }
                Ok(cmd) => {
                    command_handled = true;
                    handle_command(connection.as_ref(), &state, cmd);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }

        let dirty = {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            let was = guard.dirty;
            guard.dirty = false;
            was
        };
        if dirty || command_handled {
            next_poll = Instant::now();
        }

        if Instant::now() >= next_poll {
            if connection.is_none() {
                match connect_watcher(Arc::clone(&state), wake.clone()) {
                    Ok(conn) => {
                        eprintln!("SNI watcher ready on {WATCHER_NAME}");
                        connection = Some(conn);
                        connect_error_logged = false;
                    }
                    Err(err) => {
                        if !connect_error_logged {
                            eprintln!("SNI watcher unavailable: {err:#}");
                            connect_error_logged = true;
                        }
                    }
                }
            }

            if let Some(conn) = connection.as_ref() {
                match poll_items(conn, &state) {
                    Ok(items) => {
                        if last_snapshot.as_ref() != Some(&items) {
                            report(items.clone());
                            last_snapshot = Some(items);
                        }
                    }
                    Err(err) => {
                        eprintln!("SNI poll failed: {err:#}");
                        connection = None;
                        state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .entries
                            .clear();
                        if last_snapshot.as_ref() != Some(&Vec::new()) {
                            report(Vec::new());
                            last_snapshot = Some(Vec::new());
                        }
                    }
                }
            }
            next_poll = Instant::now() + interval;
        }

        // Sleep on the channel instead of polling at 40 Hz: when connected
        // with zero registered tray items, park with zero periodic wakeups
        // until D-Bus delivers a registration (`Command::Wake`) or the shell
        // sends a command / drops the handle.
        let has_items = !state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .is_empty();
        let next_cmd = if connection.is_some() && !has_items {
            match receiver.recv() {
                Ok(cmd) => Some(cmd),
                Err(_) => return,
            }
        } else {
            let wait = if connection.is_none() {
                Duration::from_secs(2)
            } else {
                next_poll.saturating_duration_since(Instant::now())
            };
            match receiver.recv_timeout(wait) {
                Ok(cmd) => Some(cmd),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        };
        if let Some(cmd) = next_cmd {
            if !matches!(cmd, Command::Wake) {
                handle_command(connection.as_ref(), &state, cmd);
            }
            next_poll = Instant::now();
        }
    }
}

fn handle_command(connection: Option<&Connection>, state: &Mutex<RegistryState>, cmd: Command) {
    let Some(conn) = connection else {
        if let Command::FetchMenu { reply, .. } = cmd {
            let _ = reply.send(Err(anyhow::anyhow!("SNI watcher is not connected")));
        }
        return;
    };
    match cmd {
        Command::Wake => {}
        Command::Activate { key, x, y } => {
            let reg = state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entries
                .get(&key)
                .cloned();
            if let Some(reg) = reg
                && let Err(err) = conn.call_method(
                    Some(reg.bus_name.as_str()),
                    reg.object_path.as_str(),
                    Some(ITEM_INTERFACE),
                    "Activate",
                    &(x, y),
                )
            {
                eprintln!("SNI Activate failed for {}: {err:#}", reg.key);
            }
        }
        Command::FetchMenu { key, parent, reply } => {
            let reg = state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entries
                .get(&key)
                .cloned();
            let result = match reg {
                Some(reg) => fetch_menu_for_registration(conn, &reg, parent),
                None => Err(anyhow::anyhow!("tray item {key} is no longer registered")),
            };
            let _ = reply.send(result);
        }
        Command::TriggerMenuItem { key, menu_id } => {
            let reg = state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entries
                .get(&key)
                .cloned();
            if let Some(reg) = reg
                && let Err(err) = trigger_menu_for_registration(conn, &reg, menu_id)
            {
                eprintln!("SNI menu Event({menu_id}) failed for {}: {err:#}", reg.key);
            }
        }
    }
}

fn poll_items(conn: &Connection, state: &Mutex<RegistryState>) -> Result<Vec<TrayItem>> {
    let mut registrations: Vec<Registration> = state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entries
        .values()
        .cloned()
        .collect();
    registrations.sort_by_key(|reg| reg.registered_order);

    let mut live_items = Vec::new();
    let mut dead_keys = Vec::new();

    for reg in registrations {
        if !sender_alive(conn, &reg.sender)? {
            dead_keys.push(reg.key);
            continue;
        }
        match read_item(conn, &reg) {
            Ok(Some(item)) => live_items.push(item),
            Ok(None) => {}
            Err(_) => {
                // Re-check liveness: an item that vanished mid-read is dropped.
                if !sender_alive(conn, &reg.sender).unwrap_or(false) {
                    dead_keys.push(reg.key);
                }
            }
        }
    }

    if !dead_keys.is_empty() {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        for key in dead_keys {
            guard.entries.remove(&key);
        }
    }

    Ok(live_items)
}

fn sender_alive(conn: &Connection, sender: &str) -> Result<bool> {
    let reply = conn
        .call_method(
            Some(DBUS_NAME),
            DBUS_PATH,
            Some(DBUS_INTERFACE),
            "NameHasOwner",
            &(sender,),
        )
        .context("checking SNI sender liveness")?;
    reply
        .body()
        .deserialize()
        .context("decoding NameHasOwner reply")
}

fn sender_pid(conn: &Connection, sender: &str) -> Option<u32> {
    let reply = conn
        .call_method(
            Some(DBUS_NAME),
            DBUS_PATH,
            Some(DBUS_INTERFACE),
            "GetConnectionUnixProcessID",
            &(sender,),
        )
        .ok()?;
    reply.body().deserialize().ok()
}

fn read_item(conn: &Connection, reg: &Registration) -> Result<Option<TrayItem>> {
    let reply = conn
        .call_method(
            Some(reg.bus_name.as_str()),
            reg.object_path.as_str(),
            Some(PROPERTIES_INTERFACE),
            "GetAll",
            &(ITEM_INTERFACE,),
        )
        .with_context(|| format!("reading SNI properties from {}", reg.bus_name))?;
    let props: HashMap<String, OwnedValue> = reply
        .body()
        .deserialize()
        .context("decoding SNI GetAll dictionary")?;

    let status = prop_string(&props, "Status")
        .map(|s| ItemStatus::parse(&s))
        .unwrap_or(ItemStatus::Active);
    if status == ItemStatus::Passive {
        return Ok(None);
    }

    let id = prop_string(&props, "Id").unwrap_or_default();
    let tooltip_title = props.get("ToolTip").and_then(parse_tooltip_title);
    let title = tooltip_title
        .or_else(|| prop_string(&props, "Title"))
        .or_else(|| (!id.is_empty()).then(|| id.clone()))
        .unwrap_or_else(|| reg.bus_name.clone());
    let attention_name = (status == ItemStatus::NeedsAttention)
        .then(|| prop_string(&props, "AttentionIconName"))
        .flatten();
    let attention_pixmap = (status == ItemStatus::NeedsAttention)
        .then(|| props.get("AttentionIconPixmap").and_then(parse_icon_pixmap))
        .flatten();
    let icon_name = attention_name.or_else(|| prop_string(&props, "IconName"));
    let icon_theme_path = prop_string(&props, "IconThemePath");
    let pixmap = attention_pixmap.or_else(|| props.get("IconPixmap").and_then(parse_icon_pixmap));
    let menu_path = props.get("Menu").and_then(|value| {
        OwnedObjectPath::try_from(value.clone())
            .ok()
            .map(|p| p.as_str().to_string())
            .or_else(|| String::try_from(value.clone()).ok())
            .filter(|p| p.starts_with('/') && p != "/")
    });
    let item_is_menu = props
        .get("ItemIsMenu")
        .and_then(|v| bool::try_from(v.clone()).ok())
        .unwrap_or(false);
    let pid = sender_pid(conn, &reg.sender);

    Ok(Some(TrayItem {
        key: reg.key.clone(),
        bus_name: reg.bus_name.clone(),
        sender: reg.sender.clone(),
        object_path: reg.object_path.clone(),
        id,
        title,
        status,
        icon_name,
        icon_theme_path,
        pixmap,
        menu_path,
        item_is_menu,
        pid,
    }))
}

type MenuNode = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

fn fetch_menu_for_registration(
    conn: &Connection,
    reg: &Registration,
    parent: i32,
) -> Result<Vec<MenuEntry>> {
    let menu_path = read_menu_path(conn, reg)?
        .ok_or_else(|| anyhow::anyhow!("tray item {} has no DBusMenu", reg.key))?;
    // Notify the client before reading the layout; Electron/Qt rebuild dynamic
    // entries on `AboutToShow`. Ignore errors if the client omits it.
    let _ = conn.call_method(
        Some(reg.bus_name.as_str()),
        menu_path.as_str(),
        Some(DBUSMENU_INTERFACE),
        "AboutToShow",
        &(parent,),
    );
    let empty_props: Vec<&str> = Vec::new();
    let reply = conn
        .call_method(
            Some(reg.bus_name.as_str()),
            menu_path.as_str(),
            Some(DBUSMENU_INTERFACE),
            "GetLayout",
            &(parent, -1i32, empty_props),
        )
        .context("calling com.canonical.dbusmenu.GetLayout")?;
    let (_revision, root): (u32, MenuNode) = reply
        .body()
        .deserialize()
        .context("decoding DBusMenu GetLayout reply")?;
    anyhow::ensure!(root.0 == parent, "DBusMenu returned a different parent");
    Ok(parse_dbusmenu_children(&root.2))
}

fn trigger_menu_for_registration(
    conn: &Connection,
    reg: &Registration,
    menu_id: i32,
) -> Result<()> {
    let menu_path = read_menu_path(conn, reg)?
        .ok_or_else(|| anyhow::anyhow!("tray item {} has no DBusMenu", reg.key))?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(0);
    conn.call_method(
        Some(reg.bus_name.as_str()),
        menu_path.as_str(),
        Some(DBUSMENU_INTERFACE),
        "Event",
        &(menu_id, "clicked", Value::I32(0), timestamp),
    )
    .context("calling com.canonical.dbusmenu.Event")?;
    Ok(())
}

fn read_menu_path(conn: &Connection, reg: &Registration) -> Result<Option<String>> {
    let reply = conn
        .call_method(
            Some(reg.bus_name.as_str()),
            reg.object_path.as_str(),
            Some(PROPERTIES_INTERFACE),
            "Get",
            &(ITEM_INTERFACE, "Menu"),
        )
        .context("reading SNI Menu property")?;
    let value: OwnedValue = reply.body().deserialize()?;
    let path = OwnedObjectPath::try_from(value.clone())
        .ok()
        .map(|p| p.as_str().to_string())
        .or_else(|| String::try_from(value).ok())
        .filter(|p| p.starts_with('/') && p != "/");
    Ok(path)
}

fn prop_string(props: &HashMap<String, OwnedValue>, name: &str) -> Option<String> {
    props
        .get(name)
        .and_then(|v| String::try_from(v.clone()).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Parse SNI `ToolTip` `(sa(iiay)ss)` and return its title (field 2), falling
/// back to description (field 3) when title is empty.
fn parse_tooltip_title(value: &OwnedValue) -> Option<String> {
    let structure = Structure::try_from(value.clone()).ok()?;
    let fields = structure.fields();
    let title = fields
        .get(2)
        .and_then(|v| String::try_from(v.clone()).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    title.or_else(|| {
        fields
            .get(3)
            .and_then(|v| String::try_from(v.clone()).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    })
}

/// Decode SNI `IconPixmap` `a(iiay)` (network-order ARGB32) into straight RGBA.
///
/// Chooses the bitmap closest to 32 px so 16 px ribbon icons stay sharp on 1×
/// and 2× outputs without wasting memory on oversized thumbnails.
pub fn parse_icon_pixmap(value: &OwnedValue) -> Option<TrayPixmap> {
    let entries: Vec<(i32, i32, Vec<u8>)> = Vec::try_from(value.clone()).ok()?;
    let best = entries
        .into_iter()
        .filter(|(w, h, data)| {
            *w > 0
                && *h > 0
                && *w <= MAX_ICON_DIM
                && *h <= MAX_ICON_DIM
                && (*w as usize)
                    .checked_mul(*h as usize)
                    .and_then(|n| n.checked_mul(4))
                    == Some(data.len())
        })
        .min_by_key(|(w, h, _)| (w.max(h) - 32).abs())?;
    Some(argb32_to_rgba(best.0, best.1, &best.2))
}

/// Convert big-endian ARGB32 bytes (as specified by SNI `IconPixmap`) to
/// straight RGBA8888 expected by `aurora-shell`'s `IconImage`.
pub fn argb32_to_rgba(width: i32, height: i32, argb: &[u8]) -> TrayPixmap {
    let mut pixels = Vec::with_capacity(argb.len());
    for &[a, r, g, b] in argb.as_chunks::<4>().0 {
        pixels.extend_from_slice(&[r, g, b, a]);
    }
    TrayPixmap {
        width,
        height,
        pixels,
    }
}

/// Strip single GTK/Qt mnemonic underscores (`_Quit` → `Quit`, `__` → `_`).
pub fn strip_mnemonic(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '_' {
            if chars.peek() == Some(&'_') {
                out.push('_');
                chars.next();
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Retain nested children for clients that provide only a complete tree.
pub fn parse_dbusmenu_children(children: &[OwnedValue]) -> Vec<MenuEntry> {
    parse_level(children, 0, &mut (4 * MAX_MENU_ITEMS))
}

fn parse_level(children: &[OwnedValue], depth: usize, remaining: &mut usize) -> Vec<MenuEntry> {
    let mut rows = Vec::new();
    for child in children {
        if rows.len() >= MAX_MENU_ITEMS || *remaining == 0 || depth >= 8 {
            break;
        }
        *remaining -= 1;
        let Ok((id, props, subchildren)): Result<
            (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>),
            _,
        > = child.clone().try_into() else {
            continue;
        };
        let visible = props
            .get("visible")
            .and_then(|v| bool::try_from(v.clone()).ok())
            .unwrap_or(true);
        if !visible {
            continue;
        }
        let item_type = props
            .get("type")
            .and_then(|v| String::try_from(v.clone()).ok())
            .unwrap_or_default();
        if item_type == "separator" {
            // Avoid leading or duplicate separators.
            if rows
                .last()
                .is_some_and(|last: &MenuEntry| !last.is_separator)
            {
                rows.push(MenuEntry {
                    id,
                    label: String::new(),
                    enabled: false,
                    is_separator: true,
                    toggle_state: -1,
                    submenu: false,
                    children: Vec::new(),
                });
            }
            continue;
        }
        let raw_label = props
            .get("label")
            .and_then(|v| String::try_from(v.clone()).ok())
            .unwrap_or_default();
        let label = strip_mnemonic(raw_label.trim());
        if label.is_empty() {
            continue;
        }
        let enabled = props
            .get("enabled")
            .and_then(|v| bool::try_from(v.clone()).ok())
            .unwrap_or(true);
        let toggle_state = props
            .get("toggle-state")
            .and_then(|v| i32::try_from(v.clone()).ok())
            .unwrap_or(-1);
        rows.push(MenuEntry {
            id,
            label,
            enabled,
            is_separator: false,
            toggle_state,
            submenu: !subchildren.is_empty()
                || prop_string(&props, "children-display").as_deref() == Some("submenu"),
            children: parse_level(&subchildren, depth + 1, remaining),
        });
    }
    while rows.last().is_some_and(|last| last.is_separator) {
        rows.pop();
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_strict_sni_item_bus_names() {
        assert!(is_sni_item_bus_name("org.kde.StatusNotifierItem-740462-1"));
        assert!(is_sni_item_bus_name("org.kde.StatusNotifierItem-3-12"));
        assert!(!is_sni_item_bus_name("org.kde.StatusNotifierWatcher"));
        assert!(!is_sni_item_bus_name("org.kde.StatusNotifierItem-"));
        assert!(!is_sni_item_bus_name("org.kde.StatusNotifierItem-123"));
        assert!(!is_sni_item_bus_name("org.kde.StatusNotifierItem-123-abc"));
        assert!(!is_sni_item_bus_name(
            "org.kde.StatusNotifierItem-123-1-extra"
        ));
        assert!(!is_sni_item_bus_name("org.kde.kwalletd5"));
    }

    #[test]
    fn converts_argb32_to_rgba() {
        let converted = argb32_to_rgba(2, 1, &[0xFF, 0x10, 0x20, 0x30, 0x80, 0xAA, 0xBB, 0xCC]);
        assert_eq!(converted.width, 2);
        assert_eq!(converted.height, 1);
        assert_eq!(
            converted.pixels,
            vec![0x10, 0x20, 0x30, 0xFF, 0xAA, 0xBB, 0xCC, 0x80]
        );
    }

    #[test]
    fn strips_gtk_and_qt_mnemonics() {
        assert_eq!(strip_mnemonic("_Quit"), "Quit");
        assert_eq!(strip_mnemonic("Show__Hide"), "Show_Hide");
        assert_eq!(strip_mnemonic("QQ Music"), "QQ Music");
    }

    #[test]
    fn preserves_inline_and_lazy_submenus() {
        let node = |id: i32, lazy: bool, children: Vec<OwnedValue>| {
            let mut props = HashMap::new();
            props.insert(
                "label".to_string(),
                OwnedValue::try_from(Value::from("Status")).unwrap(),
            );
            if lazy {
                props.insert(
                    "children-display".to_string(),
                    OwnedValue::try_from(Value::from("submenu")).unwrap(),
                );
            }
            OwnedValue::try_from(Value::from((id, props, children))).unwrap()
        };
        let parsed = parse_dbusmenu_children(&[
            node(1, false, vec![node(12, false, vec![])]),
            node(2, true, vec![]),
        ]);
        assert!(parsed[0].submenu && parsed[1].submenu);
        assert_eq!(parsed[0].children[0].id, 12);
        assert!(!parsed[0].children[0].submenu);
        assert!(parsed[1].children.is_empty());
    }

    #[test]
    fn parses_dbusmenu_rows_and_collapses_separators() {
        let make_row = |id: i32, entries: Vec<(&str, Value<'static>)>| -> OwnedValue {
            let map: HashMap<String, OwnedValue> = entries
                .into_iter()
                .map(|(k, v)| (k.to_string(), OwnedValue::try_from(v).unwrap()))
                .collect();
            let empty: Vec<OwnedValue> = Vec::new();
            OwnedValue::try_from(Value::from((id, map, empty))).unwrap()
        };
        let children = vec![
            make_row(1, vec![("type", Value::from("separator"))]),
            make_row(2, vec![("label", Value::from("_About"))]),
            make_row(
                3,
                vec![
                    ("label", Value::from("Hidden")),
                    ("visible", Value::from(false)),
                ],
            ),
            make_row(4, vec![("type", Value::from("separator"))]),
            make_row(5, vec![("type", Value::from("separator"))]),
            make_row(
                6,
                vec![
                    ("label", Value::from("Quit")),
                    ("enabled", Value::from(true)),
                ],
            ),
            make_row(7, vec![("type", Value::from("separator"))]),
        ];
        let parsed = parse_dbusmenu_children(&children);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].label, "About");
        assert!(parsed[1].is_separator);
        assert_eq!(parsed[2].id, 6);
        assert_eq!(parsed[2].label, "Quit");
    }
}
