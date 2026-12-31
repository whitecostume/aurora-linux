use super::*;

#[test]
fn a_work_area_reserves_the_ribbon_and_the_dock() {
    // The design's 1440x900 desktop.
    let area = WorkArea::for_output(0, 0, 0, 1440, 900, true);
    assert_eq!(area.x, 88, "the Dock band is 88 px wide");
    assert_eq!(area.y, 32, "the ribbon is 32 px tall");
    assert_eq!(area.width, 1440 - 88);
    assert_eq!(area.height, 900 - 32);
}

#[test]
fn an_output_without_a_dock_starts_at_the_left_edge() {
    let area = WorkArea::for_output(1, 1440, 0, 1440, 900, false);
    assert_eq!(
        area.x, 1440,
        "the second output starts where the first ends"
    );
    assert_eq!(area.width, 1440, "no Dock band is reserved");
    assert_eq!(area.y, 32, "the ribbon is still reserved on every output");
}

#[test]
fn a_tiny_output_still_gets_a_positive_area() {
    // A 40 px-wide fake output would otherwise produce a zero or negative
    // width, and every rectangle operation downstream assumes positive.
    let area = WorkArea::for_output(0, 0, 0, 40, 10, true);
    assert!(
        area.width >= 1,
        "width must stay positive, got {}",
        area.width
    );
    assert!(
        area.height >= 1,
        "height must stay positive, got {}",
        area.height
    );
}

#[test]
fn the_new_messages_round_trip_through_json() {
    let events = [
        ShellEvent::FullscreenChanged {
            output_name: "Aurora-0".into(),
            output: 0,
            id: 7,
            active: true,
            app_id: "org.aurora.Editor".to_string(),
            title: "notes.md".to_string(),
        },
        ShellEvent::FullscreenEdge {
            output_name: "Aurora-0".into(),
        },
        ShellEvent::WorkspaceChanged { index: 2, count: 4 },
        ShellEvent::Sound {
            event: SoundEvent::VolumeFeedback,
            volume_hint: Some(65),
        },
        ShellEvent::ToggleLauncherOn { output: 1 },
        ShellEvent::Snapshot {
            windows: Vec::new(),
            active: None,
            workspace: 1,
            workspace_count: 2,
            output_workspaces: vec![1],
            maximized_outputs: Vec::new(),
            workspace_names: vec!["Dev".into(), "".into()],
        },
    ];
    for event in events {
        let json = serde_json::to_string(&event).expect("serialises");
        let back: ShellEvent = serde_json::from_str(&json).expect("deserialises");
        assert_eq!(back, event, "round trip failed for {json}");
    }
}

#[test]
fn snap_zone_tags_are_the_documented_names() {
    // The shell and the compositor agree on these strings; a rename would
    // silently stop snapping instead of failing to compile.
    assert_eq!(
        serde_json::to_string(&SnapZone::TopLeft).unwrap(),
        "\"top_left\""
    );
    assert_eq!(
        serde_json::to_string(&SnapZone::BottomRight).unwrap(),
        "\"bottom_right\""
    );
    let commands = [
        ShellCommand::SetWorkArea(WorkArea::for_output(0, 0, 0, 1440, 900, true)),
        ShellCommand::SetDockTargets {
            targets: vec![DockTarget {
                id: 42,
                output: 1,
                x: 45,
                y: 217,
            }],
        },
        ShellCommand::ToggleOverview { output: None },
        ShellCommand::ToggleOverview { output: Some(1) },
        ShellCommand::SwitchWorkspace {
            index: 2,
            output: Some(1),
        },
        ShellCommand::SetFullscreen {
            id: 7,
            fullscreen: true,
        },
        ShellCommand::SetMaximized {
            id: 7,
            maximized: false,
        },
        ShellCommand::SnapWindow {
            id: 7,
            zone: SnapZone::Right,
        },
        ShellCommand::MoveWindowToWorkspace { id: 7, index: 3 },
        ShellCommand::AddWorkspace,
        ShellCommand::RemoveWorkspace { index: 2 },
        ShellCommand::RenameWorkspace {
            index: 1,
            name: "Design".into(),
        },
        ShellCommand::FocusWindow { id: 7 },
        ShellCommand::ForceClose { ids: vec![7, 8] },
    ];
    for command in commands {
        let json = serde_json::to_string(&command).expect("serialises");
        let back: ShellCommand = serde_json::from_str(&json).expect("deserialises");
        assert_eq!(back, command, "round trip failed for {json}");
    }
}

#[test]
fn an_old_shell_event_still_parses() {
    // A shell binary from before P1 must keep working: the new variants
    // are additive, and the old ones keep their tags.
    let json =
        r#"{"type":"snapshot","windows":[],"active":null,"workspace":0,"workspace_count":3}"#;
    let event: ShellEvent = serde_json::from_str(json).expect("old event parses");
    assert!(matches!(event, ShellEvent::Snapshot { .. }));
    let json = r#"{"type":"switch_workspace","index":1}"#;
    let command: ShellCommand = serde_json::from_str(json).expect("old command parses");
    assert_eq!(
        command,
        ShellCommand::SwitchWorkspace {
            index: 1,
            output: None
        }
    );
}

#[test]
fn window_focus_rank_is_optional_and_round_trips_zero() {
    let legacy = r#"{"id":7,"title":"Editor","app_id":"aurora-editor","workspace":0,"active":false,"minimized":true}"#;
    let mut window: WindowInfo = serde_json::from_str(legacy).unwrap();
    assert_eq!(window.mru_rank, None);
    assert!(
        serde_json::to_value(&window)
            .unwrap()
            .get("mru_rank")
            .is_none()
    );
    window.mru_rank = Some(0);
    let json = serde_json::to_string(&window).unwrap();
    assert_eq!(serde_json::from_str::<WindowInfo>(&json).unwrap(), window);
}

#[test]
fn media_keys_round_trip_with_their_documented_names() {
    // The compositor matches on these tags, so a rename has to be a
    // compile error on both sides rather than a silent no-op.
    let keys = [
        (MediaKey::VolumeUp, "volume_up"),
        (MediaKey::VolumeDown, "volume_down"),
        (MediaKey::VolumeMute, "volume_mute"),
        (MediaKey::BrightnessUp, "brightness_up"),
        (MediaKey::BrightnessDown, "brightness_down"),
    ];
    for (key, tag) in keys {
        let event = ShellEvent::MediaKey { key };
        let json = serde_json::to_string(&event).expect("serialises");
        assert!(
            json.contains(&format!("\"key\":\"{tag}\"")),
            "expected key tag {tag:?} in {json}"
        );
        let back: ShellEvent = serde_json::from_str(&json).expect("deserialises");
        assert_eq!(back, event);
    }
}

#[test]
fn control_request_distinguishes_unknown_and_malformed_requests() {
    let ok = parse_control_request(br#"{"kind":"display.scale","output":"eDP-1","scale":1.5}"#)
        .expect("valid request");
    assert_eq!(
        ok,
        ControlRequest::DisplayScale {
            output: "eDP-1".to_string(),
            scale: 1.5,
        }
    );

    let (code, _) = parse_control_request(br#"{"kind":"no.such.op"}"#).expect_err("unknown kind");
    assert_eq!(code, ControlErrorCode::UnknownRequest);

    for malformed in [
        br#"{"kind":"display.scale","output":"eDP-1"}"#.as_slice(),
        br#"{"kind":"display.scale","output":"eDP-1","scale":"big"}"#.as_slice(),
        br#"{"kind":"snapshot","unexpected":1}"#.as_slice(),
        br#"not json"#.as_slice(),
        br#"[]"#.as_slice(),
    ] {
        let (code, _) = parse_control_request(malformed).expect_err("malformed");
        assert_eq!(code, ControlErrorCode::MalformedRequest);
    }
}

#[test]
fn control_version_negotiation_accepts_overlap_and_rejects_mismatch() {
    assert_eq!(
        negotiate_control_version(CONTROL_PROTOCOL_MIN_VERSION, CONTROL_PROTOCOL_VERSION),
        Ok(CONTROL_PROTOCOL_VERSION)
    );
    assert_eq!(
        negotiate_control_version(1, CONTROL_PROTOCOL_VERSION + 3),
        Ok(CONTROL_PROTOCOL_VERSION)
    );
    assert!(negotiate_control_version(0, CONTROL_PROTOCOL_VERSION).is_err());
    assert!(negotiate_control_version(3, 2).is_err());
    assert!(negotiate_control_version(1, 1).is_err());
    assert!(
        negotiate_control_version(CONTROL_PROTOCOL_VERSION + 1, CONTROL_PROTOCOL_VERSION + 2)
            .is_err()
    );
}

#[test]
fn sound_events_parse_and_round_trip() {
    for event in SoundEvent::ALL {
        assert_eq!(SoundEvent::parse(event.as_str()), Some(event));
        assert_eq!(SoundEvent::parse(event.theme_file()), Some(event));
        let json = serde_json::to_string(&event).unwrap();
        let back: SoundEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(back, event);
    }
    assert_eq!(SoundEvent::parse("unknown-cue"), None);
}
