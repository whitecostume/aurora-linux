//! Bluetooth state for Aurora: BlueZ over D-Bus.
//!
//! Same split as `aurora-net`: the decisions (what an icon string means, which
//! order devices belong in, whether an address is well formed, what the panel
//! should say) are pure and unit tested here; [`bluez`] is the thin blocking
//! D-Bus client.
//!
//! Three BlueZ details shape this:
//!
//! * devices and adapters are not listed by a method — clients read the whole
//!   object tree through `org.freedesktop.DBus.ObjectManager`, so the client
//!   filters `GetManagedObjects` instead of probing known paths;
//! * an adapter's `Powered` is a property, but changing it is a `Properties.Set`
//!   call, not a method;
//! * pairing requires an agent object to be registered for the duration of the
//!   `Pair()` call, even for a headset that pairs with Just Works. Without one
//!   BlueZ fails the request, so the client owns a minimal agent.

use serde::{Deserialize, Serialize};

pub mod bluez;

pub const BLUEZ_NAME: &str = "org.bluez";
pub const BLUEZ_ROOT: &str = "/org/bluez";
pub const OBJECT_MANAGER_IFACE: &str = "org.freedesktop.DBus.ObjectManager";
pub const ADAPTER_IFACE: &str = "org.bluez.Adapter1";
pub const DEVICE_IFACE: &str = "org.bluez.Device1";
pub const AGENT_MANAGER_IFACE: &str = "org.bluez.AgentManager1";
pub const AGENT_IFACE: &str = "org.bluez.Agent1";

/// The kind of thing a device is, from BlueZ's `Icon` string.
///
/// `Icon` is a freedesktop icon name and is absent for some devices; those
/// stay `Other` rather than being guessed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Headset,
    Headphones,
    Speaker,
    Keyboard,
    Mouse,
    Gamepad,
    Phone,
    Computer,
    Printer,
    Camera,
    MediaPlayer,
    Other,
}

impl DeviceKind {
    pub fn from_icon(icon: Option<&str>) -> Self {
        match icon.unwrap_or_default() {
            "audio-headset" => Self::Headset,
            "audio-headphones" => Self::Headphones,
            "audio-speakers" | "audio-card" => Self::Speaker,
            "input-keyboard" => Self::Keyboard,
            "input-mouse" => Self::Mouse,
            "input-gaming" => Self::Gamepad,
            "phone" => Self::Phone,
            "computer" => Self::Computer,
            "printer" => Self::Printer,
            "camera-photo" | "camera-video" => Self::Camera,
            "multimedia-player" => Self::MediaPlayer,
            _ => Self::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Headset => "Headset",
            Self::Headphones => "Headphones",
            Self::Speaker => "Speaker",
            Self::Keyboard => "Keyboard",
            Self::Mouse => "Mouse",
            Self::Gamepad => "Gamepad",
            Self::Phone => "Phone",
            Self::Computer => "Computer",
            Self::Printer => "Printer",
            Self::Camera => "Camera",
            Self::MediaPlayer => "Media player",
            Self::Other => "Device",
        }
    }

    /// The single character the settings list uses in place of an icon.
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Headset | Self::Headphones | Self::Speaker => "A",
            Self::Keyboard | Self::Mouse | Self::Gamepad => "I",
            Self::Phone => "P",
            Self::Computer => "C",
            Self::Printer => "R",
            Self::Camera => "K",
            Self::MediaPlayer => "M",
            Self::Other => "B",
        }
    }

    /// Audio devices are the ones worth connecting automatically after pairing:
    /// a headset that pairs but never connects is the classic complaint.
    pub fn is_audio(self) -> bool {
        matches!(self, Self::Headset | Self::Headphones | Self::Speaker)
    }
}

/// One discovered device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BtDevice {
    /// BlueZ object path, used for every action.
    pub path: String,
    /// `AA:BB:CC:DD:EE:FF`.
    pub address: String,
    /// `Name` if the device published one, else the address. BlueZ fills
    /// `Alias` with the address until a name is known, so the alias alone is
    /// not a good display name.
    pub name: String,
    pub kind: DeviceKind,
    pub paired: bool,
    pub connected: bool,
    pub trusted: bool,
    /// dBm, negative; absent when the device has not been seen recently.
    pub rssi: Option<i16>,
}

impl BtDevice {
    /// The line under the name.
    pub fn detail(&self) -> String {
        let state = if self.connected {
            "Connected"
        } else if self.paired {
            "Paired"
        } else {
            "Available"
        };
        match self.rssi {
            Some(rssi) if !self.connected => format!("{} · {} dBm", state, rssi),
            _ => state.to_string(),
        }
    }

    pub fn can_pair(&self) -> bool {
        !self.paired
    }

    pub fn can_connect(&self) -> bool {
        self.paired && !self.connected
    }

    pub fn can_disconnect(&self) -> bool {
        self.connected
    }

    pub fn can_forget(&self) -> bool {
        self.paired
    }
}

/// One adapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adapter {
    pub path: String,
    pub address: String,
    pub name: String,
    pub powered: bool,
    pub discovering: bool,
}

impl Adapter {
    /// `hci0` from `/org/bluez/hci0`, which is what people recognise.
    pub fn short_name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.name)
    }

    pub fn detail(&self) -> String {
        format!(
            "{} · {}",
            self.short_name(),
            if self.powered {
                if self.discovering { "Scanning" } else { "On" }
            } else {
                "Off"
            }
        )
    }
}

/// Everything the settings page and the panel render.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub adapters: Vec<Adapter>,
    pub devices: Vec<BtDevice>,
}

impl Status {
    pub fn adapter(&self) -> Option<&Adapter> {
        self.adapters.first()
    }

    pub fn powered(&self) -> bool {
        self.adapter().is_some_and(|adapter| adapter.powered)
    }

    /// The first connected device, if any: what the panel names.
    pub fn connected_device(&self) -> Option<&BtDevice> {
        self.devices.iter().find(|device| device.connected)
    }

    /// The panel's one-line status, or `None` when there is no adapter so the
    /// panel can hide the row entirely.
    pub fn summary(&self) -> Option<String> {
        let adapter = self.adapter()?;
        if !adapter.powered {
            return Some("Bluetooth off".to_string());
        }
        if let Some(device) = self.connected_device() {
            return Some(format!("Bluetooth · {}", device.name));
        }
        if adapter.discovering {
            return Some("Bluetooth · scanning".to_string());
        }
        Some("Bluetooth · on".to_string())
    }
}

/// Order devices for display: connected first, then paired, then by name, then
/// by address so the order is stable between scans.
pub fn sort_devices(mut devices: Vec<BtDevice>) -> Vec<BtDevice> {
    devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then(b.paired.cmp(&a.paired))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.address.cmp(&b.address))
    });
    devices
}

/// Whether `value` is six colon-separated pairs of hex digits.
pub fn validate_address(value: &str) -> bool {
    let groups: Vec<&str> = value.split(':').collect();
    groups.len() == 6
        && groups
            .iter()
            .all(|group| group.len() == 2 && group.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Upper-case a Bluetooth address; BlueZ always reports and accepts this form.
pub fn normalize_address(value: &str) -> String {
    value.trim().to_uppercase()
}

/// Signal bars from an RSSI in dBm. `None` when the device has not been seen.
pub fn signal_bars(rssi: Option<i16>) -> Option<u8> {
    let rssi = rssi?;
    Some(match rssi {
        -50..=0 => 4,
        -65..=-51 => 3,
        -80..=-66 => 2,
        _ => 1,
    })
}

/// Find a device by address or by (case-insensitive) name. Addresses are
/// normalised first so `aa:bb:...` works like `AA:BB:...`.
pub fn find_device<'a>(devices: &'a [BtDevice], query: &str) -> Option<&'a BtDevice> {
    let address = normalize_address(query);
    if validate_address(&address) {
        return devices.iter().find(|device| device.address == address);
    }
    let query = query.trim().to_lowercase();
    devices
        .iter()
        .find(|device| device.name.to_lowercase() == query)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(
        name: &str,
        address: &str,
        paired: bool,
        connected: bool,
        rssi: Option<i16>,
    ) -> BtDevice {
        BtDevice {
            path: format!("/org/bluez/hci0/dev_{}", address.replace(':', "_")),
            address: address.to_string(),
            name: name.to_string(),
            kind: DeviceKind::Headset,
            paired,
            connected,
            trusted: paired,
            rssi,
        }
    }

    fn adapter(powered: bool, discovering: bool) -> Adapter {
        Adapter {
            path: "/org/bluez/hci0".to_string(),
            address: "00:11:22:33:44:55".to_string(),
            name: "aurora".to_string(),
            powered,
            discovering,
        }
    }

    #[test]
    fn icons_map_to_the_device_kinds_the_list_names() {
        assert_eq!(
            DeviceKind::from_icon(Some("audio-headset")),
            DeviceKind::Headset
        );
        assert_eq!(
            DeviceKind::from_icon(Some("input-keyboard")),
            DeviceKind::Keyboard
        );
        assert_eq!(
            DeviceKind::from_icon(Some("input-mouse")),
            DeviceKind::Mouse
        );
        assert_eq!(DeviceKind::from_icon(Some("phone")), DeviceKind::Phone);
        // An unknown or missing icon is a generic device, not a guess.
        assert_eq!(DeviceKind::from_icon(None), DeviceKind::Other);
        assert_eq!(
            DeviceKind::from_icon(Some("video-display")),
            DeviceKind::Other
        );
        assert!(DeviceKind::Headset.is_audio());
        assert!(DeviceKind::Speaker.is_audio());
        assert!(!DeviceKind::Keyboard.is_audio());
        assert_eq!(DeviceKind::Headset.label(), "Headset");
        assert_eq!(DeviceKind::Other.glyph(), "B");
    }

    #[test]
    fn addresses_are_six_hex_pairs() {
        assert!(validate_address("00:11:22:33:44:55"));
        assert!(validate_address("aa:bb:cc:dd:ee:ff"));
        assert!(!validate_address("00:11:22:33:44"));
        assert!(!validate_address("00:11:22:33:44:55:66"));
        assert!(!validate_address("00-11-22-33-44-55"));
        assert!(!validate_address("00:11:22:33:44:gg"));
        assert!(!validate_address("0:11:22:33:44:55"));
        assert_eq!(
            normalize_address(" aa:bb:cc:dd:ee:ff "),
            "AA:BB:CC:DD:EE:FF"
        );
    }

    #[test]
    fn devices_sort_connected_then_paired_then_name() {
        let sorted = sort_devices(vec![
            device("Zulu", "00:00:00:00:00:03", false, false, None),
            device("Alpha", "00:00:00:00:00:02", true, false, None),
            device("Mike", "00:00:00:00:00:01", true, true, None),
            device("Bravo", "00:00:00:00:00:04", false, false, None),
        ]);
        assert_eq!(
            sorted.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
            ["Mike", "Alpha", "Bravo", "Zulu"]
        );
    }

    #[test]
    fn a_device_offers_the_actions_its_state_allows() {
        let unpaired = device("Mouse", "00:00:00:00:00:01", false, false, Some(-40));
        assert!(unpaired.can_pair());
        assert!(!unpaired.can_connect());
        assert!(!unpaired.can_disconnect());
        assert!(!unpaired.can_forget());
        assert_eq!(unpaired.detail(), "Available · -40 dBm");

        let paired = device("Headset", "00:00:00:00:00:02", true, false, None);
        assert!(!paired.can_pair());
        assert!(paired.can_connect());
        assert_eq!(paired.detail(), "Paired");

        let connected = device("Headset", "00:00:00:00:00:02", true, true, Some(-60));
        assert!(connected.can_disconnect());
        assert_eq!(connected.detail(), "Connected");
    }

    #[test]
    fn the_summary_says_what_the_panel_needs_and_hides_without_an_adapter() {
        assert_eq!(Status::default().summary(), None, "no adapter, no row");
        assert_eq!(
            Status {
                adapters: vec![adapter(false, false)],
                devices: Vec::new(),
            }
            .summary()
            .as_deref(),
            Some("Bluetooth off")
        );
        assert_eq!(
            Status {
                adapters: vec![adapter(true, true)],
                devices: Vec::new(),
            }
            .summary()
            .as_deref(),
            Some("Bluetooth · scanning")
        );
        assert_eq!(
            Status {
                adapters: vec![adapter(true, false)],
                devices: Vec::new(),
            }
            .summary()
            .as_deref(),
            Some("Bluetooth · on")
        );
        assert_eq!(
            Status {
                adapters: vec![adapter(true, false)],
                devices: vec![device("Buds", "00:00:00:00:00:01", true, true, None)],
            }
            .summary()
            .as_deref(),
            Some("Bluetooth · Buds"),
            "a connected device is named, not just 'on'"
        );
    }

    #[test]
    fn a_device_is_found_by_address_or_name() {
        let devices = vec![
            device("Buds", "AA:BB:CC:DD:EE:01", true, false, None),
            device("Mouse", "AA:BB:CC:DD:EE:02", false, false, None),
        ];
        assert_eq!(
            find_device(&devices, "aa:bb:cc:dd:ee:02").map(|d| d.name.as_str()),
            Some("Mouse"),
            "addresses are matched case-insensitively"
        );
        assert_eq!(
            find_device(&devices, "buds").map(|d| d.address.as_str()),
            Some("AA:BB:CC:DD:EE:01"),
            "names are matched case-insensitively"
        );
        assert!(find_device(&devices, "Speaker").is_none());
    }

    #[test]
    fn rssi_maps_to_four_bars_and_absence_is_none() {
        assert_eq!(signal_bars(None), None);
        assert_eq!(signal_bars(Some(-40)), Some(4));
        assert_eq!(signal_bars(Some(-60)), Some(3));
        assert_eq!(signal_bars(Some(-70)), Some(2));
        assert_eq!(signal_bars(Some(-95)), Some(1));
    }

    #[test]
    fn an_adapter_names_itself_by_its_hci_number() {
        assert_eq!(adapter(true, false).short_name(), "hci0");
        assert_eq!(adapter(true, false).detail(), "hci0 · On");
        assert_eq!(adapter(true, true).detail(), "hci0 · Scanning");
        assert_eq!(adapter(false, false).detail(), "hci0 · Off");
    }
}
