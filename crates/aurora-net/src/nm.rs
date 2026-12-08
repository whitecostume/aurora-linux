//! A blocking NetworkManager client.
//!
//! Only the calls Aurora needs: enumerate devices, read a Wi-Fi scan, join a
//! network, leave one, switch the radio, forget a saved network. Everything
//! privileged stays in NetworkManager — Aurora never runs `ip`, `iw` or
//! `wpa_supplicant` itself, so polkit and the daemon's own policy decide what
//! is allowed.
//!
//! The client is blocking on purpose: the settings window and the panel both
//! call it from their own threads, and the CLI is a short-lived process. A
//! signal subscription for live updates belongs in the UI layer, which polls.

use std::collections::HashMap;

use anyhow::{Context, Result, bail};
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

use crate::{
    AP_IFACE, AccessPoint, CONNECTION_IFACE, DEVICE_IFACE, DeviceKind, DeviceState, DeviceSummary,
    NM_IFACE, NM_NAME, NM_PATH, SETTINGS_IFACE, SETTINGS_PATH, Security, WIRELESS_IFACE,
    connection_uuid, decode_ssid, sort_access_points, summary_line,
};

/// A network device as NM lists it, before any per-kind properties are read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub path: String,
    pub name: String,
    pub kind: DeviceKind,
    pub state: DeviceState,
}

/// The whole picture the panel and the settings page render.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Status {
    pub wireless_enabled: bool,
    pub devices: Vec<DeviceSummary>,
}

impl Status {
    /// The panel's one-liner.
    pub fn summary(&self) -> String {
        summary_line(self.wireless_enabled, &self.devices)
    }

    /// The Wi-Fi device to act on when the caller did not name one. Prefers a
    /// device that is already connected, so "disconnect" targets the link that
    /// is actually up.
    pub fn wifi_device(&self) -> Option<&DeviceSummary> {
        self.devices
            .iter()
            .filter(|device| device.kind == DeviceKind::Wifi)
            .max_by_key(|device| device.state.is_connected())
    }
}

pub struct NetworkManager {
    connection: Connection,
}

impl NetworkManager {
    /// Connect to the system bus, or to `address` when one is given.
    ///
    /// `AURORA_NET_BUS` is honoured as a fallback so the integration test can
    /// point a normal invocation at a private bus without the test passing a
    /// flag to every command.
    pub fn connect(address: Option<&str>) -> Result<Self> {
        let configured = address
            .map(str::to_string)
            .or_else(|| std::env::var("AURORA_NET_BUS").ok());
        let connection = match configured {
            Some(address) => zbus::blocking::connection::Builder::address(address.as_str())
                .with_context(|| format!("invalid bus address {address}"))?
                .build()
                .with_context(|| format!("connecting to {address}"))?,
            None => Connection::system().context("connecting to the system bus")?,
        };
        Ok(Self { connection })
    }

    fn manager(&self) -> Result<Proxy<'_>> {
        Proxy::new(&self.connection, NM_NAME, NM_PATH, NM_IFACE)
            .context("opening the NetworkManager proxy")
    }

    fn proxy<'a>(&'a self, path: &'a str, interface: &'a str) -> Result<Proxy<'a>> {
        Proxy::new(&self.connection, NM_NAME, path, interface)
            .with_context(|| format!("opening {interface} at {path}"))
    }

    pub fn wireless_enabled(&self) -> Result<bool> {
        self.manager()?
            .get_property("WirelessEnabled")
            .context("reading WirelessEnabled")
    }

    pub fn set_wireless_enabled(&self, enabled: bool) -> Result<()> {
        self.manager()?
            .set_property("WirelessEnabled", enabled)
            .context("writing WirelessEnabled")
    }

    pub fn devices(&self) -> Result<Vec<Device>> {
        let reply = self
            .connection
            .call_method(Some(NM_NAME), NM_PATH, Some(NM_IFACE), "GetDevices", &())
            .context("calling GetDevices")?;
        let paths: Vec<OwnedObjectPath> =
            reply.body().deserialize().context("decoding GetDevices")?;
        let mut devices = Vec::new();
        for path in paths {
            let path = path.to_string();
            let (name, device_type, state) = {
                let proxy = self.proxy(&path, DEVICE_IFACE)?;
                let name: String = proxy.get_property("Interface").unwrap_or_default();
                let device_type: u32 = proxy.get_property("DeviceType").unwrap_or_default();
                let state: u32 = proxy.get_property("State").unwrap_or_default();
                (name, device_type, state)
            };
            devices.push(Device {
                path,
                name,
                kind: DeviceKind::from_nm(device_type),
                state: DeviceState::from_nm(state),
            });
        }
        Ok(devices)
    }

    /// Ask the device to scan. NM returns as soon as the request is queued;
    /// the results show up in [`Self::access_points`] a moment later.
    pub fn request_scan(&self, device_path: &str) -> Result<()> {
        let options: HashMap<&str, Value> = HashMap::new();
        self.proxy(device_path, WIRELESS_IFACE)?
            .call_method("RequestScan", &(options,))
            .context("calling RequestScan")?;
        Ok(())
    }

    /// The AP the device is associated with, if any.
    fn active_access_point(&self, device_path: &str) -> Result<Option<AccessPoint>> {
        let wireless = self.proxy(device_path, WIRELESS_IFACE)?;
        let active: OwnedObjectPath = wireless
            .get_property("ActiveAccessPoint")
            .unwrap_or_else(|_| ObjectPath::try_from("/").expect("root path").into());
        if active.as_str() == "/" {
            return Ok(None);
        }
        let ap = self.access_point(active.as_str())?;
        Ok(Some(ap))
    }

    fn access_point(&self, path: &str) -> Result<AccessPoint> {
        let proxy = self.proxy(path, AP_IFACE)?;
        let ssid: Vec<u8> = proxy.get_property("Ssid").unwrap_or_default();
        let strength: u8 = proxy.get_property("Strength").unwrap_or_default();
        let flags: u32 = proxy.get_property("Flags").unwrap_or_default();
        let wpa: u32 = proxy.get_property("WpaFlags").unwrap_or_default();
        let rsn: u32 = proxy.get_property("RsnFlags").unwrap_or_default();
        let frequency: u32 = proxy.get_property("Frequency").unwrap_or_default();
        Ok(AccessPoint {
            path: path.to_string(),
            ssid: decode_ssid(&ssid).unwrap_or_else(|| "Hidden network".to_string()),
            strength,
            security: Security::from_flags(flags, wpa, rsn),
            frequency,
            active: false,
        })
    }

    /// Every AP in the device's last scan, sorted for display.
    pub fn access_points(&self, device_path: &str) -> Result<Vec<AccessPoint>> {
        let wireless = self.proxy(device_path, WIRELESS_IFACE)?;
        let reply = wireless
            .call_method("GetAccessPoints", &())
            .context("calling GetAccessPoints")?;
        let paths: Vec<OwnedObjectPath> = reply
            .body()
            .deserialize()
            .context("decoding GetAccessPoints")?;
        let active = self
            .active_access_point(device_path)
            .ok()
            .flatten()
            .map(|ap| ap.path);
        let mut access_points = Vec::new();
        for path in paths {
            let path = path.to_string();
            match self.access_point(&path) {
                Ok(mut ap) => {
                    ap.active = active.as_deref() == Some(path.as_str());
                    access_points.push(ap);
                }
                // One unreadable AP must not blank the whole list.
                Err(err) => eprintln!("network: skipping {path}: {err}"),
            }
        }
        Ok(sort_access_points(access_points))
    }

    /// Join `ssid` on `device_path`, creating (or replacing) a saved connection.
    ///
    /// Returns the path of the connection NM created. `psk` is required for the
    /// WPA generations and must be absent for an open network; that check is
    /// the caller's, because only the caller knows the AP's security.
    pub fn connect_wifi(&self, device_path: &str, ssid: &str, psk: Option<&str>) -> Result<String> {
        if ssid.is_empty() {
            bail!("the network name is empty");
        }
        let mut connection: HashMap<&str, Value> = HashMap::new();
        connection.insert("id", Value::from(ssid));
        connection.insert("type", Value::from("802-11-wireless"));
        connection.insert("uuid", Value::from(connection_uuid(ssid)));
        // Reconnect automatically next time the network is in range; that is
        // what "saved network" means to the person who clicked it.
        connection.insert("autoconnect", Value::from(true));

        let mut wireless: HashMap<&str, Value> = HashMap::new();
        wireless.insert("ssid", Value::from(ssid.as_bytes().to_vec()));
        wireless.insert("mode", Value::from("infrastructure"));

        let mut settings: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
        settings.insert("connection", connection);
        settings.insert("802-11-wireless", wireless);
        if let Some(psk) = psk {
            let mut security: HashMap<&str, Value> = HashMap::new();
            security.insert("key-mgmt", Value::from("wpa-psk"));
            security.insert("psk", Value::from(psk));
            settings.insert("802-11-wireless-security", security);
        }

        let device = ObjectPath::try_from(device_path).context("device path")?;
        let specific = ObjectPath::try_from("/").expect("root path");
        let options: HashMap<&str, Value> = HashMap::new();

        // `AddAndActivateConnection2` (NM 1.16+) reports failures per profile
        // instead of whole-call; fall back to v1 on an older daemon.
        let result = self.connection.call_method(
            Some(NM_NAME),
            NM_PATH,
            Some(NM_IFACE),
            "AddAndActivateConnection2",
            &(settings.clone(), &device, &specific, options),
        );
        match result {
            Ok(reply) => {
                let (connection_path, _active, _result): (
                    OwnedObjectPath,
                    OwnedObjectPath,
                    HashMap<String, OwnedValue>,
                ) = reply
                    .body()
                    .deserialize()
                    .context("decoding the activation")?;
                Ok(connection_path.to_string())
            }
            Err(err) if is_unknown_method(&err) => {
                let reply = self
                    .connection
                    .call_method(
                        Some(NM_NAME),
                        NM_PATH,
                        Some(NM_IFACE),
                        "AddAndActivateConnection",
                        &(settings, &device, &specific),
                    )
                    .context("calling AddAndActivateConnection")?;
                let (connection_path, _active): (OwnedObjectPath, OwnedObjectPath) = reply
                    .body()
                    .deserialize()
                    .context("decoding the activation")?;
                Ok(connection_path.to_string())
            }
            Err(err) => Err(err).context("calling AddAndActivateConnection2"),
        }
    }

    pub fn disconnect(&self, device_path: &str) -> Result<()> {
        self.proxy(device_path, DEVICE_IFACE)?
            .call_method("Disconnect", &())
            .context("calling Disconnect")?;
        Ok(())
    }

    /// Delete every saved Wi-Fi profile whose SSID is `ssid`. Returns how many
    /// were removed; zero means the network was joined but not saved.
    pub fn forget(&self, ssid: &str) -> Result<usize> {
        let settings = self.proxy(SETTINGS_PATH, SETTINGS_IFACE)?;
        let reply = settings
            .call_method("ListConnections", &())
            .context("calling ListConnections")?;
        let paths: Vec<OwnedObjectPath> = reply
            .body()
            .deserialize()
            .context("decoding ListConnections")?;
        let mut removed = 0;
        for path in paths {
            let path = path.to_string();
            let proxy = self.proxy(&path, CONNECTION_IFACE)?;
            let Ok(reply) = proxy.call_method("GetSettings", &()) else {
                continue;
            };
            let Ok(values) = reply
                .body()
                .deserialize::<HashMap<String, HashMap<String, OwnedValue>>>()
            else {
                continue;
            };
            let kind = values
                .get("connection")
                .and_then(|section| section.get("type"))
                .and_then(|value| String::try_from(value.clone()).ok());
            if kind.as_deref() != Some("802-11-wireless") {
                continue;
            }
            let saved = values
                .get("802-11-wireless")
                .and_then(|section| section.get("ssid"))
                .and_then(|value| Vec::<u8>::try_from(value.clone()).ok())
                .and_then(|bytes| decode_ssid(&bytes));
            if saved.as_deref() == Some(ssid) {
                proxy.call_method("Delete", &()).context("calling Delete")?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Read the devices and the active SSIDs in one pass.
    pub fn status(&self) -> Result<Status> {
        let wireless_enabled = self.wireless_enabled().unwrap_or(false);
        let mut summaries = Vec::new();
        for device in self.devices()? {
            let (ssid, strength) = if device.kind == DeviceKind::Wifi {
                match self.active_access_point(&device.path) {
                    Ok(Some(ap)) => (Some(ap.ssid), Some(ap.strength)),
                    _ => (None, None),
                }
            } else {
                (None, None)
            };
            summaries.push(DeviceSummary {
                name: device.name,
                kind: device.kind,
                state: device.state,
                ssid,
                strength,
            });
        }
        Ok(Status {
            wireless_enabled,
            devices: summaries,
        })
    }
}

/// Whether a D-Bus error means the daemon does not implement the method.
fn is_unknown_method(error: &zbus::Error) -> bool {
    match error {
        zbus::Error::MethodError(name, _, _) => is_unknown_method_name(name.as_str()),
        _ => false,
    }
}

/// The name predicate, split out so it is testable without constructing a
/// `zbus::Message` (which the `MethodError` variant requires).
fn is_unknown_method_name(name: &str) -> bool {
    name == "org.freedesktop.DBus.Error.UnknownMethod"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unknown_method_triggers_the_fallback() {
        assert!(is_unknown_method_name(
            "org.freedesktop.DBus.Error.UnknownMethod"
        ));
        assert!(!is_unknown_method_name(
            "org.freedesktop.DBus.Error.AccessDenied"
        ));
        assert!(!is_unknown_method_name(""));
    }
}
