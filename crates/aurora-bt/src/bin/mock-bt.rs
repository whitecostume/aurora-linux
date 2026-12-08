//! A fake BlueZ for the integration test.
//!
//! Real BlueZ needs an adapter, root and a kernel stack. This serves the same
//! `ObjectManager` shape over a bus the test owns, so `aurora-bt` runs its real
//! D-Bus code: `GetManagedObjects`, `Properties.Set`, discovery, pairing with an
//! agent, connecting and `RemoveDevice`.
//!
//! Scenario: one adapter (`hci0`, initially powered off) and two devices — a
//! headset that pairs and connects, and a keyboard that pairs but refuses to
//! connect, so both the happy path and a refusal are covered.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use zbus::{
    interface,
    object_server::ObjectServer,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

const ADAPTER_PATH: &str = "/org/bluez/hci0";
const HEADSET_PATH: &str = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_01";
const KEYBOARD_PATH: &str = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_02";

#[derive(Clone)]
struct DeviceState {
    path: &'static str,
    address: &'static str,
    name: &'static str,
    icon: &'static str,
    paired: bool,
    connected: bool,
    /// Some devices refuse `Connect`; the keyboard does.
    connect_fails: bool,
}

struct State {
    powered: bool,
    discovering: bool,
    devices: Vec<DeviceState>,
    /// Whether an agent was registered, so the test can prove pairing used one.
    agent_registered: bool,
}

type Shared = Arc<Mutex<State>>;

fn text(value: &str) -> OwnedValue {
    OwnedValue::try_from(Value::from(value)).expect("a string is a value")
}

fn boolean(value: bool) -> OwnedValue {
    OwnedValue::try_from(Value::from(value)).expect("a bool is a value")
}

fn number(value: i16) -> OwnedValue {
    OwnedValue::try_from(Value::from(value)).expect("an i16 is a value")
}

/// Build the dictionary `GetManagedObjects` returns.
fn managed_objects(
    state: &State,
) -> HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> {
    let mut objects = HashMap::new();

    let mut adapter = HashMap::new();
    adapter.insert("Address".to_string(), text("00:11:22:33:44:55"));
    adapter.insert("Name".to_string(), text("aurora"));
    adapter.insert("Powered".to_string(), boolean(state.powered));
    adapter.insert("Discovering".to_string(), boolean(state.discovering));
    objects.insert(
        OwnedObjectPath::try_from(ADAPTER_PATH).unwrap(),
        HashMap::from([("org.bluez.Adapter1".to_string(), adapter)]),
    );

    for device in &state.devices {
        let mut properties = HashMap::new();
        properties.insert("Address".to_string(), text(device.address));
        properties.insert("Name".to_string(), text(device.name));
        properties.insert("Icon".to_string(), text(device.icon));
        properties.insert("Paired".to_string(), boolean(device.paired));
        properties.insert("Connected".to_string(), boolean(device.connected));
        properties.insert("Trusted".to_string(), boolean(device.paired));
        properties.insert("RSSI".to_string(), number(-58));
        objects.insert(
            OwnedObjectPath::try_from(device.path).unwrap(),
            HashMap::from([("org.bluez.Device1".to_string(), properties)]),
        );
    }
    objects
}

fn find_device(state: &State, path: &str) -> Option<usize> {
    state.devices.iter().position(|device| device.path == path)
}

struct ObjectManager(Shared);

#[interface(name = "org.freedesktop.DBus.ObjectManager")]
impl ObjectManager {
    fn get_managed_objects(
        &self,
    ) -> HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> {
        managed_objects(&self.0.lock().unwrap())
    }
}

struct AdapterObject(Shared);

#[interface(name = "org.bluez.Adapter1")]
impl AdapterObject {
    fn start_discovery(&self, _filters: HashMap<String, Value<'_>>) -> zbus::fdo::Result<()> {
        let mut state = self.0.lock().unwrap();
        if !state.powered {
            return Err(zbus::fdo::Error::Failed(
                "adapter is not powered".to_string(),
            ));
        }
        state.discovering = true;
        Ok(())
    }

    fn stop_discovery(&self) -> zbus::fdo::Result<()> {
        self.0.lock().unwrap().discovering = false;
        Ok(())
    }

    fn remove_device(&self, path: ObjectPath<'_>) -> zbus::fdo::Result<()> {
        let mut state = self.0.lock().unwrap();
        state.devices.retain(|device| device.path != path.as_str());
        Ok(())
    }

    #[zbus(property)]
    fn address(&self) -> String {
        "00:11:22:33:44:55".to_string()
    }

    #[zbus(property)]
    fn name(&self) -> String {
        "aurora".to_string()
    }

    #[zbus(property)]
    fn powered(&self) -> bool {
        self.0.lock().unwrap().powered
    }

    #[zbus(property)]
    fn set_powered(&self, powered: bool) {
        self.0.lock().unwrap().powered = powered;
    }

    #[zbus(property)]
    fn discovering(&self) -> bool {
        self.0.lock().unwrap().discovering
    }
}

struct DeviceObject {
    path: String,
    shared: Shared,
}

#[interface(name = "org.bluez.Device1")]
impl DeviceObject {
    async fn pair(&self, #[zbus(object_server)] _server: &ObjectServer) -> zbus::fdo::Result<()> {
        let mut state = self.shared.lock().unwrap();
        if !state.powered {
            return Err(zbus::fdo::Error::Failed(
                "adapter is not powered".to_string(),
            ));
        }
        // Pairing without an agent is exactly what BlueZ refuses; the test
        // relies on this to prove `aurora-bt` registers one.
        if !state.agent_registered {
            return Err(zbus::fdo::Error::Failed(
                "org.bluez.Error.AuthenticationFailed: no agent".to_string(),
            ));
        }
        let Some(index) = find_device(&state, &self.path) else {
            return Err(zbus::fdo::Error::UnknownObject("gone".to_string()));
        };
        state.devices[index].paired = true;
        Ok(())
    }

    fn connect(&self) -> zbus::fdo::Result<()> {
        let mut state = self.shared.lock().unwrap();
        let Some(index) = find_device(&state, &self.path) else {
            return Err(zbus::fdo::Error::UnknownObject("gone".to_string()));
        };
        if !state.devices[index].paired {
            return Err(zbus::fdo::Error::Failed("not paired".to_string()));
        }
        if state.devices[index].connect_fails {
            return Err(zbus::fdo::Error::Failed(
                "org.bluez.Error.ConnectionAttemptFailed: profile unavailable".to_string(),
            ));
        }
        state.devices[index].connected = true;
        Ok(())
    }

    fn disconnect(&self) -> zbus::fdo::Result<()> {
        let mut state = self.shared.lock().unwrap();
        let Some(index) = find_device(&state, &self.path) else {
            return Err(zbus::fdo::Error::UnknownObject("gone".to_string()));
        };
        state.devices[index].connected = false;
        Ok(())
    }
}

struct AgentManager(Shared);

#[interface(name = "org.bluez.AgentManager1")]
impl AgentManager {
    fn register_agent(&self, _agent: ObjectPath<'_>, _capability: &str) -> zbus::fdo::Result<()> {
        self.0.lock().unwrap().agent_registered = true;
        Ok(())
    }

    fn unregister_agent(&self, _agent: ObjectPath<'_>) -> zbus::fdo::Result<()> {
        self.0.lock().unwrap().agent_registered = false;
        Ok(())
    }

    fn request_default_agent(&self, _agent: ObjectPath<'_>) -> zbus::fdo::Result<()> {
        Ok(())
    }
}

fn main() -> anyhow::Result<()> {
    let address = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "unix:path=/nonexistent".to_string());
    let connection = zbus::blocking::connection::Builder::address(address.as_str())?
        .name("org.bluez")?
        .build()?;

    let shared: Shared = Arc::new(Mutex::new(State {
        powered: false,
        discovering: false,
        agent_registered: false,
        devices: vec![
            DeviceState {
                path: HEADSET_PATH,
                address: "AA:BB:CC:DD:EE:01",
                name: "Aurora Buds",
                icon: "audio-headset",
                paired: false,
                connected: false,
                connect_fails: false,
            },
            DeviceState {
                path: KEYBOARD_PATH,
                address: "AA:BB:CC:DD:EE:02",
                name: "Aurora Keyboard",
                icon: "input-keyboard",
                paired: false,
                connected: false,
                connect_fails: true,
            },
        ],
    }));

    let server = connection.object_server();
    server.at("/org/bluez", ObjectManager(shared.clone()))?;
    server.at(ADAPTER_PATH, AdapterObject(shared.clone()))?;
    server.at("/org/bluez", AgentManager(shared.clone()))?;
    server.at(
        HEADSET_PATH,
        DeviceObject {
            path: HEADSET_PATH.to_string(),
            shared: shared.clone(),
        },
    )?;
    server.at(
        KEYBOARD_PATH,
        DeviceObject {
            path: KEYBOARD_PATH.to_string(),
            shared: shared.clone(),
        },
    )?;

    println!("ready");
    use std::io::Write as _;
    std::io::stdout().flush()?;
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}
