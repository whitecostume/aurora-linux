use super::*;

fn device(name: &str, address: &str, paired: bool, connected: bool, rssi: Option<i16>) -> BtDevice {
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
