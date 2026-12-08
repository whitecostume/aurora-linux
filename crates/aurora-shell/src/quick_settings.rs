//! The quick-settings switches report the providers' confirmed state.
//! D-Bus calls can wait for a daemon or a polkit prompt, so they run off the
//! Wayland event loop.

use std::{sync::mpsc, thread, time::Duration};

use anyhow::{Context, Result, ensure};
use aurora_bt::bluez::Bluetooth;
use aurora_net::nm::NetworkManager;
use smithay_client_toolkit::reexports::calloop::channel;
use zbus::blocking::{Connection, Proxy};

pub const MIRACAST_PROGRAM: &str = "/usr/bin/gnome-network-displays";
pub const MIRACAST_APP_ID: &str = "org.gnome.NetworkDisplays";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Wifi,
    Bluetooth,
    PowerSaver,
}

#[derive(Default, PartialEq, Eq)]
pub struct Snapshot {
    pub network: Option<aurora_net::nm::Status>,
    pub network_line: String,
    pub bluetooth: Option<aurora_bt::Status>,
    pub power_saver: Option<bool>,
}

impl Snapshot {
    pub fn wifi_direct(&self) -> Option<bool> {
        let status = self
            .network
            .as_ref()
            .filter(|status| status.wireless_enabled)?;
        let mut devices = status.devices.iter().filter(|device| {
            device.kind == aurora_net::DeviceKind::WifiP2p
                && !matches!(
                    device.state,
                    aurora_net::DeviceState::Unmanaged | aurora_net::DeviceState::Unavailable
                )
        });
        let first = devices.next()?;
        Some(first.state.is_connected() || devices.any(|device| device.state.is_connected()))
    }

    pub fn powered(&self, control: Control) -> Option<bool> {
        match control {
            Control::Wifi => {
                let status = self.network.as_ref()?;
                status.wifi_device().map(|_| status.wireless_enabled)
            }
            Control::Bluetooth => Some(self.bluetooth.as_ref()?.adapter()?.powered),
            Control::PowerSaver => self.power_saver,
        }
    }
}

pub struct Event {
    pub snapshot: Snapshot,
    pub result: Option<(Control, Result<()>)>,
}

pub fn spawn(events: channel::Sender<Event>) -> std::io::Result<mpsc::Sender<Control>> {
    let (sender, commands) = mpsc::channel();
    thread::Builder::new()
        .name("quick-settings".into())
        .spawn(move || {
            let mut last_profile = String::from("balanced");
            let mut result = None;
            loop {
                let profile = with_power_profiles(active_profile).ok();
                if let Some(profile) = &profile
                    && profile != "power-saver"
                {
                    last_profile.clone_from(profile);
                }
                let network = NetworkManager::connect(None)
                    .and_then(|nm| nm.status())
                    .ok();
                let snapshot = Snapshot {
                    network_line: network
                        .as_ref()
                        .map_or_else(super::sysfs_network_state, |status| status.summary()),
                    network,
                    bluetooth: Bluetooth::connect(None).and_then(|bt| bt.status()).ok(),
                    power_saver: profile.map(|profile| profile == "power-saver"),
                };
                if events.send(Event { snapshot, result }).is_err() {
                    break;
                }
                result = match commands.recv_timeout(Duration::from_secs(3)) {
                    Ok(control) => Some((control, toggle(control, &mut last_profile))),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
            }
        })?;
    Ok(sender)
}

fn toggle(control: Control, last_profile: &mut String) -> Result<()> {
    match control {
        Control::Wifi => {
            let nm = NetworkManager::connect(None)?;
            let status = nm.status()?;
            ensure!(status.wifi_device().is_some(), "no Wi-Fi adapter");
            nm.set_wireless_enabled(!status.wireless_enabled)
        }
        Control::Bluetooth => {
            let bt = Bluetooth::connect(None)?;
            let status = bt.status()?;
            let adapter = status.adapter().context("no Bluetooth adapter")?;
            bt.set_powered(Some(&adapter.path), !adapter.powered)
        }
        Control::PowerSaver => with_power_profiles(|proxy| {
            let current = active_profile(proxy)?;
            let target = if current == "power-saver" {
                last_profile.as_str()
            } else {
                *last_profile = current;
                "power-saver"
            };
            proxy.set_property("ActiveProfile", target)?;
            Ok(())
        }),
    }
}

fn active_profile(proxy: &Proxy<'_>) -> Result<String> {
    proxy
        .get_property("ActiveProfile")
        .context("reading the power profile")
}

fn with_power_profiles<T>(read: impl FnOnce(&Proxy<'_>) -> Result<T>) -> Result<T> {
    let bus = Connection::system()?;
    let proxy = Proxy::new(
        &bus,
        "org.freedesktop.UPower.PowerProfiles",
        "/org/freedesktop/UPower/PowerProfiles",
        "org.freedesktop.UPower.PowerProfiles",
    )?;
    read(&proxy)
}
