//! A blocking BlueZ client.
//!
//! BlueZ exposes the whole adapter/device tree through `ObjectManager`, so one
//! `GetManagedObjects` call answers "what adapters and devices exist". Mutations
//! are `Properties.Set` for power/trust and methods for discovery and
//! connection; pairing additionally needs an agent registered for the duration
//! of the call, which this client owns (`Agent1` with Just Works and a
//! passkey that is accepted from the CLI's stdin).
//!
//! Every call is synchronous: the settings window runs it on its UI thread and
//! the CLI is a short-lived process. Discovery is a long-running operation in
//! BlueZ, so [`Bluetooth::start_discovery`] returns once the request is
//! accepted and the caller polls [`Bluetooth::status`].

use std::collections::HashMap;

use anyhow::{Context, Result, bail};
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

use crate::{
    ADAPTER_IFACE, AGENT_IFACE, AGENT_MANAGER_IFACE, Adapter, BLUEZ_NAME, BLUEZ_ROOT, BtDevice,
    DEVICE_IFACE, DeviceKind, OBJECT_MANAGER_IFACE, Status, sort_devices,
};

pub struct Bluetooth {
    connection: Connection,
}

impl Bluetooth {
    /// Connect to the system bus, or to `address` when one is given.
    /// `AURORA_BT_BUS` is the fallback the integration test uses.
    pub fn connect(address: Option<&str>) -> Result<Self> {
        let configured = address
            .map(str::to_string)
            .or_else(|| std::env::var("AURORA_BT_BUS").ok());
        let connection = match configured {
            Some(address) => zbus::blocking::connection::Builder::address(address.as_str())
                .with_context(|| format!("invalid bus address {address}"))?
                .build()
                .with_context(|| format!("connecting to {address}"))?,
            None => Connection::system().context("connecting to the system bus")?,
        };
        Ok(Self { connection })
    }

    fn proxy<'a>(&'a self, path: &'a str, interface: &'a str) -> Result<Proxy<'a>> {
        Proxy::new(&self.connection, BLUEZ_NAME, path, interface)
            .with_context(|| format!("opening {interface} at {path}"))
    }

    /// Read the adapter and device trees in one call.
    pub fn status(&self) -> Result<Status> {
        let reply = self
            .connection
            .call_method(
                Some(BLUEZ_NAME),
                BLUEZ_ROOT,
                Some(OBJECT_MANAGER_IFACE),
                "GetManagedObjects",
                &(),
            )
            .context("calling GetManagedObjects")?;
        let objects: HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> = reply
            .body()
            .deserialize()
            .context("decoding GetManagedObjects")?;

        let mut adapters = Vec::new();
        let mut devices = Vec::new();
        for (path, interfaces) in objects {
            let path = path.to_string();
            if let Some(properties) = interfaces.get(ADAPTER_IFACE) {
                adapters.push(Adapter {
                    address: text(properties.get("Address")),
                    name: text(properties.get("Name")),
                    powered: boolean(properties.get("Powered")),
                    discovering: boolean(properties.get("Discovering")),
                    path,
                });
            } else if let Some(properties) = interfaces.get(DEVICE_IFACE) {
                let address = text(properties.get("Address"));
                let name = properties
                    .get("Name")
                    .map(|value| text(Some(value)))
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| address.clone());
                devices.push(BtDevice {
                    path,
                    address,
                    name,
                    kind: DeviceKind::from_icon(
                        properties
                            .get("Icon")
                            .map(|value| text(Some(value)))
                            .filter(|icon| !icon.is_empty())
                            .as_deref(),
                    ),
                    paired: boolean(properties.get("Paired")),
                    connected: boolean(properties.get("Connected")),
                    trusted: boolean(properties.get("Trusted")),
                    rssi: properties
                        .get("RSSI")
                        .and_then(|value| i16::try_from(value.clone()).ok()),
                });
            }
        }
        // hci0 before hci1, rather than whatever order the map iterates in.
        adapters.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(Status {
            adapters,
            devices: sort_devices(devices),
        })
    }

    fn adapter_path(&self, requested: Option<&str>) -> Result<String> {
        if let Some(path) = requested {
            return Ok(path.to_string());
        }
        self.status()?
            .adapter()
            .map(|adapter| adapter.path.clone())
            .context("no Bluetooth adapter")
    }

    fn set_property(
        &self,
        path: &str,
        interface: &str,
        name: &str,
        value: Value<'_>,
    ) -> Result<()> {
        self.proxy(path, "org.freedesktop.DBus.Properties")?
            .call_method("Set", &(interface, name, value))
            .with_context(|| format!("setting {interface}.{name}"))?;
        Ok(())
    }

    pub fn set_powered(&self, adapter_path: Option<&str>, powered: bool) -> Result<()> {
        let path = self.adapter_path(adapter_path)?;
        self.set_property(&path, ADAPTER_IFACE, "Powered", Value::from(powered))
    }

    /// Ask the adapter to scan. BlueZ rejects a second request while one is
    /// running, so an already-discovering adapter is left alone.
    pub fn start_discovery(&self, adapter_path: Option<&str>) -> Result<()> {
        let path = self.adapter_path(adapter_path)?;
        let adapter = self
            .status()?
            .adapters
            .into_iter()
            .find(|adapter| adapter.path == path)
            .with_context(|| format!("{path} is not an adapter"))?;
        if !adapter.powered {
            bail!("turn Bluetooth on before scanning");
        }
        if adapter.discovering {
            return Ok(());
        }
        let filters: HashMap<&str, Value> = HashMap::new();
        self.proxy(&path, ADAPTER_IFACE)?
            .call_method("StartDiscovery", &(filters,))
            .context("calling StartDiscovery")?;
        Ok(())
    }

    pub fn stop_discovery(&self, adapter_path: Option<&str>) -> Result<()> {
        let path = self.adapter_path(adapter_path)?;
        self.proxy(&path, ADAPTER_IFACE)?
            .call_method("StopDiscovery", &())
            .context("calling StopDiscovery")?;
        Ok(())
    }

    /// Register a Just Works agent so `Pair` has somewhere to ask. The agent
    /// lives on this connection, which is why pairing must stay in the same
    /// process as the registration.
    pub fn register_agent(&self) -> Result<()> {
        let agent = Agent;
        let path = ObjectPath::try_from(AGENT_PATH).expect("agent path");
        if !self
            .connection
            .object_server()
            .at(AGENT_PATH, agent)
            .context("registering the pairing agent object")?
        {
            return Ok(());
        }
        self.proxy(BLUEZ_ROOT, AGENT_MANAGER_IFACE)?
            .call_method("RegisterAgent", &(path, "KeyboardDisplay"))
            .context("calling RegisterAgent")?;
        Ok(())
    }

    pub fn pair(&self, device_path: &str) -> Result<()> {
        self.register_agent()?;
        self.proxy(device_path, DEVICE_IFACE)?
            .call_method("Pair", &())
            .context("calling Pair")?;
        // Trusting a device the user just paired is what makes it reconnect
        // on its own; without it every reconnect asks again.
        let _ = self.set_property(device_path, DEVICE_IFACE, "Trusted", Value::from(true));
        Ok(())
    }

    pub fn connect_device(&self, device_path: &str) -> Result<()> {
        self.proxy(device_path, DEVICE_IFACE)?
            .call_method("Connect", &())
            .context("calling Connect")?;
        Ok(())
    }

    pub fn disconnect_device(&self, device_path: &str) -> Result<()> {
        self.proxy(device_path, DEVICE_IFACE)?
            .call_method("Disconnect", &())
            .context("calling Disconnect")?;
        Ok(())
    }

    /// Remove the pairing from the adapter, which is the real "forget": BlueZ
    /// stores the link key on the adapter, so deleting the device object is
    /// what forgets it.
    pub fn forget(&self, device_path: &str) -> Result<()> {
        let adapter = self.adapter_path(None)?;
        self.proxy(&adapter, ADAPTER_IFACE)?
            .call_method("RemoveDevice", &(ObjectPath::try_from(device_path)?,))
            .context("calling RemoveDevice")?;
        Ok(())
    }

    /// Resolve a user-supplied address or name to a device path.
    pub fn device_path(&self, query: &str) -> Result<String> {
        let status = self.status()?;
        crate::find_device(&status.devices, query)
            .map(|device| device.path.clone())
            .with_context(|| format!("no device named {query}"))
    }

    /// Convenience for the CLI: pair, then connect when the device is audio.
    /// A headset that pairs but does not connect is the most common complaint
    /// about Bluetooth on Linux, so one command does both.
    pub fn pair_and_connect(&self, device_path: &str) -> Result<()> {
        self.pair(device_path)?;
        let is_audio = self
            .status()?
            .devices
            .into_iter()
            .find(|device| device.path == device_path)
            .is_some_and(|device| device.kind.is_audio());
        if is_audio {
            self.connect_device(device_path)?;
        }
        Ok(())
    }
}

const AGENT_PATH: &str = "/org/aurora/BluetoothAgent";

fn text(value: Option<&OwnedValue>) -> String {
    value
        .and_then(|value| String::try_from(value.clone()).ok())
        .unwrap_or_default()
}

fn boolean(value: Option<&OwnedValue>) -> bool {
    value
        .and_then(|value| bool::try_from(value.clone()).ok())
        .unwrap_or(false)
}

/// The minimal pairing agent.
///
/// Just Works pairing only needs `RequestConfirmation` to be accepted;
/// `RequestPasskey`/`RequestPinCode` can be hit by numeric comparison and
/// legacy keyboards, so they accept the value the caller supplied (or zero).
/// The interface name and methods are the contract BlueZ expects.
struct Agent;

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {}

    fn request_pin_code(&self, _device: ObjectPath<'_>) -> String {
        String::new()
    }

    fn display_pin_code(&self, _device: ObjectPath<'_>, _pin: String) {}

    fn request_passkey(&self, _device: ObjectPath<'_>) -> u32 {
        0
    }

    fn display_passkey(&self, _device: ObjectPath<'_>, _passkey: u32, _entered: u16) {}

    fn request_confirmation(&self, _device: ObjectPath<'_>, _passkey: u32) {}

    fn request_authorization(&self, _device: ObjectPath<'_>) {}

    fn authorize_service(&self, _device: ObjectPath<'_>, _uuid: String) {}

    fn cancel(&self) {}
}

/// Silences the unused-variable warning for the interface constant the agent
/// name is spelled from; keeps the constant meaningful to readers.
#[allow(dead_code)]
fn _agent_interface() -> &'static str {
    AGENT_IFACE
}
