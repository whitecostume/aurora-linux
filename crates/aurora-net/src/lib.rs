//! Network state for Aurora: NetworkManager over D-Bus.
//!
//! The split is the same one the file manager uses: everything that can be
//! decided without a bus (what a state number means, how a radio's flags turn
//! into a security label, which order a scan list belongs in, whether a
//! passphrase is even acceptable) lives in this module and is unit tested, and
//! [`nm`] is a thin blocking D-Bus client around it.
//!
//! Two details are worth knowing:
//!
//! * `Ssid` is a byte array in NetworkManager, not a string, because an SSID is
//!   arbitrary bytes. Non-UTF-8 names are shown lossily rather than dropped —
//!   hiding a network someone can see on their phone is worse than showing a
//!   replacement character.
//! * Device states are numeric constants with gaps; an unknown number is kept
//!   rather than coerced to "Disconnected", so a newer NetworkManager shows as
//!   `Unknown(n)` instead of claiming the link is down.

use serde::{Deserialize, Serialize};

pub mod nm;

/// NetworkManager's well-known names. Kept here so the mock and the client
/// cannot drift apart.
pub const NM_NAME: &str = "org.freedesktop.NetworkManager";
pub const NM_PATH: &str = "/org/freedesktop/NetworkManager";
pub const NM_IFACE: &str = "org.freedesktop.NetworkManager";
pub const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
pub const SETTINGS_IFACE: &str = "org.freedesktop.NetworkManager.Settings";
pub const CONNECTION_IFACE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
pub const DEVICE_IFACE: &str = "org.freedesktop.NetworkManager.Device";
pub const WIRED_IFACE: &str = "org.freedesktop.NetworkManager.Device.Wired";
pub const WIRELESS_IFACE: &str = "org.freedesktop.NetworkManager.Device.Wireless";
pub const AP_IFACE: &str = "org.freedesktop.NetworkManager.AccessPoint";
pub const IP4_IFACE: &str = "org.freedesktop.NetworkManager.IP4Config";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    Wired,
    Wifi,
    WifiP2p,
    Other,
}

impl DeviceKind {
    /// `NMDeviceType`: 1 ethernet, 2 Wi-Fi, 30 Wi-Fi Direct. Everything else (modem, bridge,
    /// tunnel) is listed as `Other` rather than hidden, because an interface
    /// someone configured by hand should not silently disappear.
    pub fn from_nm(value: u32) -> Self {
        match value {
            1 => Self::Wired,
            2 => Self::Wifi,
            30 => Self::WifiP2p,
            _ => Self::Other,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Wired => "Wired",
            Self::Wifi => "Wi-Fi",
            Self::WifiP2p => "Wi-Fi Direct",
            Self::Other => "Other",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "raw")]
pub enum DeviceState {
    Unmanaged,
    Unavailable,
    Disconnected,
    Connecting,
    Connected,
    Disconnecting,
    Failed,
    Unknown(u32),
}

impl DeviceState {
    /// `NMDeviceState`. The buckets are NM's own ranges: <30 unavailable,
    /// 30..=90 in flight, 100 activated, >100 winding down.
    pub fn from_nm(value: u32) -> Self {
        match value {
            0..=10 => Self::Unmanaged,
            20 => Self::Unavailable,
            30 => Self::Disconnected,
            40..=90 => Self::Connecting,
            100 => Self::Connected,
            110 => Self::Disconnecting,
            120 => Self::Failed,
            other => Self::Unknown(other),
        }
    }

    pub fn is_connected(self) -> bool {
        matches!(self, Self::Connected)
    }

    /// Whether the interface is on its way somewhere, so a UI can show a
    /// spinner instead of pretending the click did nothing.
    pub fn is_busy(self) -> bool {
        matches!(self, Self::Connecting | Self::Disconnecting)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Unmanaged => "Unmanaged",
            Self::Unavailable => "Unavailable",
            Self::Disconnected => "Disconnected",
            Self::Connecting => "Connecting",
            Self::Connected => "Connected",
            Self::Disconnecting => "Disconnecting",
            Self::Failed => "Failed",
            Self::Unknown(_) => "Unknown",
        }
    }
}

/// How a network protects itself, derived from the AP's WPA/RSN flag words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Security {
    Open,
    Wep,
    Wpa,
    Wpa2,
    /// A WPA3 network that also accepts WPA2 clients.
    Wpa2Wpa3,
    Wpa3,
    Enterprise,
}

impl Security {
    /// `NM_802_11_AP_SEC_*` bits, split across `WpaFlags` and `RsnFlags`.
    /// `Flags` only says whether there is *any* privacy, which is how WEP is
    /// told apart from an open network.
    pub fn from_flags(flags: u32, wpa: u32, rsn: u32) -> Self {
        const KEY_MGMT_PSK: u32 = 0x100;
        const KEY_MGMT_802_1X: u32 = 0x200;
        const KEY_MGMT_SAE: u32 = 0x400;
        const PRIVACY: u32 = 0x1;

        let sae = rsn & KEY_MGMT_SAE != 0;
        let psk = rsn & KEY_MGMT_PSK != 0 || wpa & KEY_MGMT_PSK != 0;
        let enterprise = rsn & KEY_MGMT_802_1X != 0 || wpa & KEY_MGMT_802_1X != 0;
        if sae && psk {
            Self::Wpa2Wpa3
        } else if sae {
            Self::Wpa3
        } else if enterprise {
            Self::Enterprise
        } else if psk {
            // RSN is WPA2, a bare WPA flag is WPA1.
            if rsn & KEY_MGMT_PSK != 0 {
                Self::Wpa2
            } else {
                Self::Wpa
            }
        } else if flags & PRIVACY != 0 {
            Self::Wep
        } else {
            Self::Open
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Wep => "WEP",
            Self::Wpa => "WPA",
            Self::Wpa2 => "WPA2",
            Self::Wpa2Wpa3 => "WPA2/WPA3",
            Self::Wpa3 => "WPA3",
            Self::Enterprise => "Enterprise",
        }
    }

    /// Whether a passphrase is needed. WEP and enterprise networks do not take
    /// a WPA-PSK, so the connect path refuses them instead of failing inside
    /// NetworkManager with a generic error.
    pub fn takes_psk(self) -> bool {
        matches!(self, Self::Wpa | Self::Wpa2 | Self::Wpa2Wpa3 | Self::Wpa3)
    }

    pub fn is_open(self) -> bool {
        matches!(self, Self::Open)
    }
}

/// One access point from a scan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessPoint {
    /// D-Bus object path, used as the "specific object" when activating.
    pub path: String,
    pub ssid: String,
    /// 0..=100 as NetworkManager reports it.
    pub strength: u8,
    pub security: Security,
    /// MHz. 2.4 GHz is 2412..=2484, 5 GHz starts at 5180.
    pub frequency: u32,
    /// True for the AP the device is currently associated with.
    pub active: bool,
}

impl AccessPoint {
    /// Four bars, the way every other network menu draws strength.
    pub fn bars(&self) -> u8 {
        match self.strength {
            0..=20 => 1,
            21..=40 => 2,
            41..=60 => 3,
            61..=80 => 4,
            _ => 5,
        }
    }

    pub fn band(&self) -> &'static str {
        if self.frequency >= 5000 {
            "5 GHz"
        } else if self.frequency >= 2400 {
            "2.4 GHz"
        } else {
            ""
        }
    }
}

/// Sort a scan: the associated network first, then strongest first, then by
/// name so two equally strong APs keep a stable order between scans.
pub fn sort_access_points(mut access_points: Vec<AccessPoint>) -> Vec<AccessPoint> {
    access_points.sort_by(|a, b| {
        b.active
            .cmp(&a.active)
            .then(b.strength.cmp(&a.strength))
            .then_with(|| a.ssid.cmp(&b.ssid))
            .then_with(|| a.path.cmp(&b.path))
    });
    access_points
}

/// Turn an SSID's bytes into display text. Returns `None` for an empty SSID
/// (hidden networks still get an entry, but there is nothing to show) and for
/// the all-zero placeholder some drivers report.
pub fn decode_ssid(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || bytes.iter().all(|byte| *byte == 0) {
        return None;
    }
    let text = String::from_utf8_lossy(bytes).trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// Whether a WPA passphrase is acceptable, checked before the D-Bus call so the
/// UI can say "8–63 characters" instead of surfacing NetworkManager's error.
pub fn validate_psk(psk: &str) -> Result<(), String> {
    let length = psk.len();
    if length == 0 {
        return Err("Enter the network password".to_string());
    }
    // A 64-character passphrase is a raw hex key; anything else is 8–63 bytes
    // of ASCII. NetworkManager applies the same rule.
    if length == 64 && psk.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(());
    }
    if !(8..=63).contains(&length) {
        return Err(format!(
            "A password is 8 to 63 characters (this one is {length})"
        ));
    }
    if psk.chars().any(|character| character.is_control()) {
        return Err("The password contains a control character".to_string());
    }
    Ok(())
}

/// A device as the panel and the settings list need it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSummary {
    pub name: String,
    pub kind: DeviceKind,
    pub state: DeviceState,
    /// SSID when connected (or the one being joined).
    pub ssid: Option<String>,
    pub strength: Option<u8>,
}

impl DeviceSummary {
    /// The line under the interface name in the settings list.
    pub fn detail(&self) -> String {
        match (&self.ssid, self.state) {
            (Some(ssid), DeviceState::Connected) => format!("{} · {ssid}", self.kind.label()),
            (Some(ssid), _) if self.state.is_busy() => {
                format!("{} · {ssid}", self.state.label())
            }
            _ => format!("{} · {}", self.kind.label(), self.state.label()),
        }
    }
}

/// The shell panel's one-line status.
///
/// Order matters: a working connection beats a disabled radio, and a disabled
/// radio is worth saying explicitly — "Offline" would make someone look for a
/// cable when Wi-Fi is simply switched off.
pub fn summary_line(wireless_enabled: bool, devices: &[DeviceSummary]) -> String {
    if let Some(device) = devices
        .iter()
        .find(|device| device.state.is_connected() && device.kind == DeviceKind::Wifi)
    {
        return match &device.ssid {
            Some(ssid) => format!("Wi-Fi · {ssid}"),
            None => format!("Wi-Fi · {}", device.name),
        };
    }
    if let Some(device) = devices
        .iter()
        .find(|device| device.state.is_connected() && device.kind == DeviceKind::Wired)
    {
        return format!("Wired · {}", device.name);
    }
    if !wireless_enabled && devices.iter().any(|device| device.kind == DeviceKind::Wifi) {
        return "Wi-Fi off".to_string();
    }
    if let Some(device) = devices
        .iter()
        .find(|device| device.kind == DeviceKind::Wifi)
    {
        return format!("Wi-Fi · {} (off)", device.name);
    }
    if let Some(device) = devices.iter().find(|device| device.state.is_connected()) {
        return format!("{} · {}", device.kind.label(), device.name);
    }
    "Offline".to_string()
}

/// A UUID for a new connection. NetworkManager only needs a unique string, not
/// an RFC 4122 one, so this hashes the seed instead of pulling in a uuid crate.
/// Deterministic in the seed, which is what makes it unit testable.
pub fn connection_uuid(seed: &str) -> String {
    // FNV-1a, twice with different offset bases, to fill 128 bits.
    let mut first: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in seed.as_bytes() {
        first ^= u64::from(*byte);
        first = first.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let mut second: u64 = 0x9e37_79b9_7f4a_7c15;
    for byte in seed.bytes().rev() {
        second ^= u64::from(byte);
        second = second.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let hex = format!("{first:016x}{second:016x}");
    format!(
        "{}-{}-4{}-a{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..32]
    )
}

#[cfg(test)]
mod tests;
