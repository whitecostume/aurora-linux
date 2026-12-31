use super::*;

#[test]
fn device_kinds_map_from_the_nm_constants() {
    assert_eq!(DeviceKind::from_nm(1), DeviceKind::Wired);
    assert_eq!(DeviceKind::from_nm(2), DeviceKind::Wifi);
    // A modem, bridge or tunnel is not a wired/wifi link but must not
    // vanish from the list.
    assert_eq!(DeviceKind::from_nm(8), DeviceKind::Other);
    assert_eq!(DeviceKind::from_nm(2).label(), "Wi-Fi");
}

#[test]
fn device_states_bucket_the_nm_ranges() {
    assert_eq!(DeviceState::from_nm(30), DeviceState::Disconnected);
    assert_eq!(DeviceState::from_nm(40), DeviceState::Connecting);
    assert_eq!(DeviceState::from_nm(90), DeviceState::Connecting);
    assert_eq!(DeviceState::from_nm(100), DeviceState::Connected);
    assert_eq!(DeviceState::from_nm(110), DeviceState::Disconnecting);
    assert_eq!(DeviceState::from_nm(120), DeviceState::Failed);
    // Unknown values stay visible instead of being called disconnected.
    assert_eq!(DeviceState::from_nm(130), DeviceState::Unknown(130));
    assert!(DeviceState::from_nm(100).is_connected());
    assert!(DeviceState::from_nm(40).is_busy());
    assert!(!DeviceState::from_nm(30).is_busy());
}

#[test]
fn security_is_read_from_the_flag_words() {
    // Open: no privacy bit at all.
    assert_eq!(Security::from_flags(0, 0, 0), Security::Open);
    // WEP: privacy without any key management.
    assert_eq!(Security::from_flags(1, 0, 0), Security::Wep);
    // WPA2 personal is RSN+PSK.
    assert_eq!(Security::from_flags(1, 0, 0x100), Security::Wpa2);
    // WPA1 personal is the WPA word alone.
    assert_eq!(Security::from_flags(1, 0x100, 0), Security::Wpa);
    // WPA3-only is SAE in RSN.
    assert_eq!(Security::from_flags(1, 0, 0x400), Security::Wpa3);
    // WPA3 transition mode advertises both.
    assert_eq!(Security::from_flags(1, 0, 0x500), Security::Wpa2Wpa3);
    // 802.1X is enterprise whatever the generation.
    assert_eq!(Security::from_flags(1, 0, 0x200), Security::Enterprise);
    assert_eq!(Security::from_flags(1, 0x200, 0), Security::Enterprise);
}

#[test]
fn security_labels_and_passphrase_expectations_agree() {
    assert_eq!(Security::Wpa2Wpa3.label(), "WPA2/WPA3");
    assert!(Security::Wpa2.takes_psk());
    assert!(Security::Wpa2Wpa3.takes_psk());
    assert!(Security::Wpa3.takes_psk());
    assert!(!Security::Open.takes_psk());
    assert!(!Security::Wep.takes_psk());
    assert!(!Security::Enterprise.takes_psk());
    assert!(Security::Open.is_open());
}

#[test]
fn access_points_sort_active_then_strength_then_name() {
    let ap = |ssid: &str, strength: u8, active: bool, path: &str| AccessPoint {
        path: path.to_string(),
        ssid: ssid.to_string(),
        strength,
        security: Security::Wpa2,
        frequency: 2412,
        active,
    };
    let sorted = sort_access_points(vec![
        ap("weak", 20, false, "/1"),
        ap("strong", 90, false, "/2"),
        ap("joined", 10, true, "/3"),
        ap("stronger", 90, false, "/4"),
    ]);
    assert_eq!(
        sorted.iter().map(|ap| ap.ssid.as_str()).collect::<Vec<_>>(),
        ["joined", "strong", "stronger", "weak"],
        "active first, then strength, then name"
    );
}

#[test]
fn ssids_are_bytes_to_text_lossily_but_empties_are_dropped() {
    assert_eq!(decode_ssid(b"Home"), Some("Home".to_string()));
    assert_eq!(decode_ssid(b""), None);
    assert_eq!(decode_ssid(&[0, 0, 0, 0]), None, "all-zero placeholder");
    assert_eq!(
        decode_ssid(&[b'C', b'a', b'f', 0xC3, 0xA9]),
        Some("Café".to_string())
    );
    // Invalid UTF-8 keeps a replacement character rather than hiding the
    // network entirely.
    let lossy = decode_ssid(&[b'x', 0xFF]).unwrap();
    assert!(lossy.starts_with('x'));
    assert!(lossy.contains('\u{FFFD}'));
}

#[test]
fn passphrases_follow_the_wpa_length_rule() {
    assert!(validate_psk("12345678").is_ok(), "8 is the minimum");
    assert!(validate_psk(&"a".repeat(63)).is_ok(), "63 is the maximum");
    assert!(validate_psk(&"f".repeat(64)).is_ok(), "64 hex is a raw key");
    assert!(validate_psk("").unwrap_err().contains("Enter"));
    assert!(validate_psk("short").unwrap_err().contains("8 to 63"));
    assert!(
        validate_psk(&"z".repeat(64)).is_err(),
        "64 non-hex characters is neither a passphrase nor a raw key"
    );
    assert!(validate_psk("pass\tword").is_err(), "control characters");
}

#[test]
fn strength_maps_to_five_bars() {
    let ap = |strength: u8, frequency: u32| AccessPoint {
        path: "/ap".to_string(),
        ssid: "x".to_string(),
        strength,
        security: Security::Open,
        frequency,
        active: false,
    };
    assert_eq!(ap(0, 2412).bars(), 1);
    assert_eq!(ap(20, 2412).bars(), 1);
    assert_eq!(ap(21, 2412).bars(), 2);
    assert_eq!(ap(60, 2412).bars(), 3);
    assert_eq!(ap(80, 2412).bars(), 4);
    assert_eq!(ap(81, 2412).bars(), 5);
    assert_eq!(ap(0, 2412).band(), "2.4 GHz");
    assert_eq!(ap(0, 5180).band(), "5 GHz");
}

#[test]
fn the_summary_prefers_a_working_link_over_a_disabled_radio() {
    let wifi = |state: DeviceState, ssid: Option<&str>| DeviceSummary {
        name: "wlan0".to_string(),
        kind: DeviceKind::Wifi,
        state,
        ssid: ssid.map(str::to_string),
        strength: None,
    };
    let wired = |state: DeviceState| DeviceSummary {
        name: "eth0".to_string(),
        kind: DeviceKind::Wired,
        state,
        ssid: None,
        strength: None,
    };

    assert_eq!(
        summary_line(false, &[wifi(DeviceState::Connected, Some("Home"))]),
        "Wi-Fi · Home",
        "a connected radio is connected even if the property reads off"
    );
    assert_eq!(
        summary_line(true, &[wired(DeviceState::Connected)]),
        "Wired · eth0"
    );
    assert_eq!(
        summary_line(false, &[wifi(DeviceState::Disconnected, None)]),
        "Wi-Fi off"
    );
    assert_eq!(
        summary_line(true, &[wifi(DeviceState::Disconnected, None)]),
        "Wi-Fi · wlan0 (off)"
    );
    assert_eq!(summary_line(true, &[]), "Offline");
    // Wi-Fi wins over wired when both are up, matching the panel icon.
    assert_eq!(
        summary_line(
            true,
            &[
                wired(DeviceState::Connected),
                wifi(DeviceState::Connected, Some("Home"))
            ]
        ),
        "Wi-Fi · Home"
    );
}

#[test]
fn device_detail_says_connecting_while_the_link_is_in_flight() {
    let device = DeviceSummary {
        name: "wlan0".to_string(),
        kind: DeviceKind::Wifi,
        state: DeviceState::Connecting,
        ssid: Some("Home".to_string()),
        strength: None,
    };
    assert_eq!(device.detail(), "Connecting · Home");
}

#[test]
fn connection_uuids_are_stable_and_shaped_like_uuids() {
    let uuid = connection_uuid("Home");
    assert_eq!(uuid, connection_uuid("Home"), "same seed, same uuid");
    assert_ne!(uuid, connection_uuid("Other"));
    assert_eq!(uuid.len(), 36, "8-4-4-4-12: {uuid}");
    let groups: Vec<&str> = uuid.split('-').collect();
    assert_eq!(
        groups.iter().map(|group| group.len()).collect::<Vec<_>>(),
        [8, 4, 4, 4, 12]
    );
    assert!(uuid.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
}
