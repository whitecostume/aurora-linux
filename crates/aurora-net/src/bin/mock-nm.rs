//! A fake NetworkManager for the integration test.
//!
//! The real daemon needs a system bus, root and hardware. This one serves the
//! same object model — manager, devices, access points, settings — over a bus
//! the test owns, so `aurora-net` runs its real D-Bus code in CI.
//!
//! The scenario is fixed and small: one wired device that stays connected and
//! one Wi-Fi device with three visible networks (open, WPA2 with the password
//! `hunter22`, WPA3). Connecting records a profile and `forget` deletes it, so
//! the CLI's whole surface can be exercised.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use zbus::{
    blocking::Connection,
    interface,
    object_server::ObjectServer,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

const MANAGER_PATH: &str = "/org/freedesktop/NetworkManager";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const WIRED_PATH: &str = "/org/freedesktop/NetworkManager/Devices/1";
const WIFI_PATH: &str = "/org/freedesktop/NetworkManager/Devices/2";
const AP_OPEN: &str = "/org/freedesktop/NetworkManager/AccessPoint/1";
const AP_WPA2: &str = "/org/freedesktop/NetworkManager/AccessPoint/2";
const AP_WPA3: &str = "/org/freedesktop/NetworkManager/AccessPoint/3";

/// One saved profile.
#[derive(Clone)]
struct Profile {
    path: String,
    ssid: String,
}

#[derive(Default)]
struct State {
    wireless_enabled: bool,
    /// SSID the Wi-Fi device is associated with, if any.
    associated: Option<String>,
    saved: Vec<Profile>,
    /// Every passphrase offered, so the test can prove the CLI sent it.
    attempts: Vec<(String, Option<String>)>,
}

type Shared = Arc<Mutex<State>>;

struct Manager(Shared);

#[interface(name = "org.freedesktop.NetworkManager")]
impl Manager {
    #[zbus(property)]
    fn wireless_enabled(&self) -> bool {
        self.0.lock().unwrap().wireless_enabled
    }

    #[zbus(property)]
    fn set_wireless_enabled(&self, enabled: bool) {
        let mut state = self.0.lock().unwrap();
        state.wireless_enabled = enabled;
        if !enabled {
            state.associated = None;
        }
    }

    fn get_devices(&self) -> Vec<OwnedObjectPath> {
        vec![
            OwnedObjectPath::try_from(WIRED_PATH).unwrap(),
            OwnedObjectPath::try_from(WIFI_PATH).unwrap(),
        ]
    }

    /// Accepts `hunter22` for the WPA2 network and any passphrase for the
    /// WPA3 one; anything else is the error NM uses for a bad key.
    #[allow(clippy::too_many_arguments)]
    async fn add_and_activate_connection2(
        &self,
        settings: HashMap<String, HashMap<String, OwnedValue>>,
        device: ObjectPath<'_>,
        _specific_object: ObjectPath<'_>,
        _options: HashMap<String, Value<'_>>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> zbus::fdo::Result<(
        OwnedObjectPath,
        OwnedObjectPath,
        HashMap<String, OwnedValue>,
    )> {
        if device.as_str() != WIFI_PATH {
            return Err(zbus::fdo::Error::Failed(
                "the mock only activates the Wi-Fi device".to_string(),
            ));
        }
        let ssid = settings
            .get("802-11-wireless")
            .and_then(|section| section.get("ssid"))
            .and_then(|value| Vec::<u8>::try_from(value.clone()).ok())
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs("no ssid".to_string()))?;
        let psk = settings
            .get("802-11-wireless-security")
            .and_then(|section| section.get("psk"))
            .and_then(|value| String::try_from(value.clone()).ok());

        let (profile, reused) = {
            let mut state = self.0.lock().unwrap();
            state.attempts.push((ssid.clone(), psk.clone()));
            if ssid == "HomeWPA2" && psk.as_deref() != Some("hunter22") {
                return Err(zbus::fdo::Error::Failed(
                    "Secrets were required, but not provided".to_string(),
                ));
            }
            state.associated = Some(ssid.clone());
            match state.saved.iter().find(|profile| profile.ssid == ssid) {
                Some(existing) => (existing.clone(), true),
                None => {
                    let profile = Profile {
                        path: format!(
                            "/org/freedesktop/NetworkManager/Settings/{}",
                            state.saved.len() + 1
                        ),
                        ssid,
                    };
                    state.saved.push(profile.clone());
                    (profile, false)
                }
            }
        };
        // A new profile becomes a real object so `GetSettings` can read it.
        if !reused {
            server
                .at(
                    profile.path.as_str(),
                    ProfileObject {
                        path: profile.path.clone(),
                        ssid: profile.ssid.clone(),
                        state: self.0.clone(),
                    },
                )
                .await
                .map_err(|err| zbus::fdo::Error::Failed(err.to_string()))?;
        }
        let connection = OwnedObjectPath::try_from(profile.path).unwrap();
        let active =
            OwnedObjectPath::try_from("/org/freedesktop/NetworkManager/ActiveConnection/1")
                .unwrap();
        Ok((connection, active, HashMap::new()))
    }
}

struct Settings(Shared);

#[interface(name = "org.freedesktop.NetworkManager.Settings")]
impl Settings {
    fn list_connections(&self) -> Vec<OwnedObjectPath> {
        self.0
            .lock()
            .unwrap()
            .saved
            .iter()
            .map(|profile| OwnedObjectPath::try_from(profile.path.as_str()).unwrap())
            .collect()
    }
}

/// A saved profile. `GetSettings` rebuilds the dictionary the client sent, and
/// `Delete` drops the entry from the registry.
struct ProfileObject {
    path: String,
    ssid: String,
    state: Shared,
}

#[interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl ProfileObject {
    fn get_settings(&self) -> HashMap<String, HashMap<String, OwnedValue>> {
        let value = |bytes: Vec<u8>| {
            OwnedValue::try_from(Value::from(bytes)).expect("an array converts to a value")
        };
        let text =
            |text: &str| OwnedValue::try_from(Value::from(text)).expect("a string is a value");
        let mut connection = HashMap::new();
        connection.insert("id".to_string(), text(&self.ssid));
        connection.insert("type".to_string(), text("802-11-wireless"));
        connection.insert("uuid".to_string(), text("mock-uuid"));
        let mut wireless = HashMap::new();
        wireless.insert("ssid".to_string(), value(self.ssid.as_bytes().to_vec()));
        let mut settings = HashMap::new();
        settings.insert("connection".to_string(), connection);
        settings.insert("802-11-wireless".to_string(), wireless);
        settings
    }

    fn delete(&self) {
        self.state
            .lock()
            .unwrap()
            .saved
            .retain(|profile| profile.path != self.path);
    }

    fn update(&self, _settings: HashMap<String, HashMap<String, OwnedValue>>) {}
}

struct Wired;

#[interface(name = "org.freedesktop.NetworkManager.Device")]
impl Wired {
    #[zbus(property)]
    fn interface(&self) -> String {
        "eth0".to_string()
    }

    #[zbus(property)]
    fn device_type(&self) -> u32 {
        1
    }

    #[zbus(property)]
    fn state(&self) -> u32 {
        100
    }

    fn disconnect(&self) {}
}

/// The Wi-Fi device's `Device` interface.
struct WifiDevice(Shared);

#[interface(name = "org.freedesktop.NetworkManager.Device")]
impl WifiDevice {
    #[zbus(property)]
    fn interface(&self) -> String {
        "wlan0".to_string()
    }

    #[zbus(property)]
    fn device_type(&self) -> u32 {
        2
    }

    #[zbus(property)]
    fn state(&self) -> u32 {
        if self.0.lock().unwrap().associated.is_some() {
            100
        } else {
            30
        }
    }

    fn disconnect(&self) {
        self.0.lock().unwrap().associated = None;
    }
}

/// The same object's `Device.Wireless` interface. zbus derives one `Interface`
/// impl per type, so the two interfaces are two types sharing the state.
struct WifiWireless(Shared);

#[interface(name = "org.freedesktop.NetworkManager.Device.Wireless")]
impl WifiWireless {
    fn request_scan(&self, _options: HashMap<String, Value<'_>>) -> zbus::fdo::Result<()> {
        Ok(())
    }

    fn get_access_points(&self) -> Vec<OwnedObjectPath> {
        vec![
            OwnedObjectPath::try_from(AP_OPEN).unwrap(),
            OwnedObjectPath::try_from(AP_WPA2).unwrap(),
            OwnedObjectPath::try_from(AP_WPA3).unwrap(),
        ]
    }

    #[zbus(property)]
    fn active_access_point(&self) -> OwnedObjectPath {
        let state = self.0.lock().unwrap();
        let path = match state.associated.as_deref() {
            Some("CafeOpen") => AP_OPEN,
            Some("HomeWPA2") => AP_WPA2,
            Some("OfficeWPA3") => AP_WPA3,
            // A network the mock does not know about is "associated" for the
            // device state but has no AP object; the client must cope.
            _ => "/",
        };
        OwnedObjectPath::try_from(path).unwrap()
    }
}

struct AccessPoint {
    ssid: &'static str,
    strength: u8,
    flags: u32,
    wpa: u32,
    rsn: u32,
    frequency: u32,
}

#[interface(name = "org.freedesktop.NetworkManager.AccessPoint")]
impl AccessPoint {
    #[zbus(property)]
    fn ssid(&self) -> Vec<u8> {
        self.ssid.as_bytes().to_vec()
    }

    #[zbus(property)]
    fn strength(&self) -> u8 {
        self.strength
    }

    #[zbus(property)]
    fn flags(&self) -> u32 {
        self.flags
    }

    #[zbus(property)]
    fn wpa_flags(&self) -> u32 {
        self.wpa
    }

    #[zbus(property)]
    fn rsn_flags(&self) -> u32 {
        self.rsn
    }

    #[zbus(property)]
    fn frequency(&self) -> u32 {
        self.frequency
    }
}

fn main() -> anyhow::Result<()> {
    let address = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "unix:path=/nonexistent".to_string());
    let connection = zbus::blocking::connection::Builder::address(address.as_str())?
        .name("org.freedesktop.NetworkManager")?
        .build()?;

    let state: Shared = Arc::new(Mutex::new(State {
        wireless_enabled: true,
        ..State::default()
    }));

    let server = connection.object_server();
    server.at(MANAGER_PATH, Manager(state.clone()))?;
    server.at(SETTINGS_PATH, Settings(state.clone()))?;
    server.at(WIRED_PATH, Wired)?;
    server.at(WIFI_PATH, WifiDevice(state.clone()))?;
    server.at(WIFI_PATH, WifiWireless(state.clone()))?;
    server.at(
        AP_OPEN,
        AccessPoint {
            ssid: "CafeOpen",
            strength: 55,
            flags: 0,
            wpa: 0,
            rsn: 0,
            frequency: 2412,
        },
    )?;
    server.at(
        AP_WPA2,
        AccessPoint {
            ssid: "HomeWPA2",
            strength: 82,
            flags: 1,
            wpa: 0,
            rsn: 0x100,
            frequency: 5180,
        },
    )?;
    server.at(
        AP_WPA3,
        AccessPoint {
            ssid: "OfficeWPA3",
            strength: 30,
            flags: 1,
            wpa: 0,
            rsn: 0x400,
            frequency: 2437,
        },
    )?;

    // The test waits for this line before running the CLI.
    println!("ready");
    use std::io::Write as _;
    std::io::stdout().flush()?;
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

// `Connection` is used for its type in the builder above; silencing the unused
// import warning keeps the file warning-free without a cfg dance.
#[allow(dead_code)]
fn _assert_connection_type(_: &Connection) {}
