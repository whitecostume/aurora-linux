use super::*;
use zbus::zvariant::Value;

fn owned(value: Value<'static>) -> OwnedValue {
    OwnedValue::try_from(value).expect("a value")
}

fn text_value(value: &str) -> OwnedValue {
    owned(Value::from(value.to_string()))
}

fn bool_value(value: bool) -> OwnedValue {
    owned(Value::from(value))
}

/// The `{sv}` dictionary `Metadata` carries, in the spelling the bus uses.
fn metadata(entries: Vec<(&'static str, Value<'static>)>) -> OwnedValue {
    let map: HashMap<String, Value<'static>> = entries
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect();
    owned(Value::from(map))
}

/// The `GetAll` dictionary a player publishes for the properties these
/// tests exercise.
fn properties(status: &str, metadata: OwnedValue, can: [bool; 4]) -> HashMap<String, OwnedValue> {
    let mut map = HashMap::new();
    map.insert("PlaybackStatus".to_string(), text_value(status));
    map.insert("Metadata".to_string(), metadata);
    map.insert("CanPlay".to_string(), bool_value(can[0]));
    map.insert("CanPause".to_string(), bool_value(can[1]));
    map.insert("CanGoNext".to_string(), bool_value(can[2]));
    map.insert("CanGoPrevious".to_string(), bool_value(can[3]));
    map.insert("CanControl".to_string(), bool_value(true));
    map
}

#[test]
fn metadata_is_decoded_into_the_card_fields() {
    let map = properties(
        "Playing",
        metadata(vec![
            (METADATA_TITLE, Value::from("Glass Horizon".to_string())),
            (
                METADATA_ARTIST,
                Value::from(vec![
                    "Aurora Sessions".to_string(),
                    "The Studio".to_string(),
                ]),
            ),
            (METADATA_ALBUM, Value::from("Aurora Sessions".to_string())),
            (
                METADATA_ART_URL,
                Value::from("file:///tmp/cover.png".to_string()),
            ),
            (METADATA_LENGTH, Value::from(215_000_000i64)),
        ]),
        [true, true, true, false],
    );
    let snapshot = snapshot_from_properties("org.mpris.MediaPlayer2.mock", &map)
        .expect("a player with a title is eligible");
    assert_eq!(snapshot.title, "Glass Horizon");
    assert_eq!(snapshot.artists, ["Aurora Sessions", "The Studio"]);
    assert_eq!(snapshot.album.as_deref(), Some("Aurora Sessions"));
    assert_eq!(snapshot.art_url.as_deref(), Some("file:///tmp/cover.png"));
    assert_eq!(snapshot.length_us, Some(215_000_000));
    assert_eq!(snapshot.status, PlaybackStatus::Playing);
    assert!(snapshot.can_play && snapshot.can_pause && snapshot.can_go_next);
    assert!(!snapshot.can_go_previous);
    assert_eq!(snapshot.identity, "mock");
    assert_eq!(
        snapshot.subtitle(),
        "Aurora Sessions, The Studio · Aurora Sessions"
    );
}

#[test]
fn a_single_string_artist_is_accepted() {
    let map = properties(
        "Paused",
        metadata(vec![
            (METADATA_TITLE, Value::from("Night Drive".to_string())),
            (METADATA_ARTIST, Value::from("Aurora Sessions".to_string())),
        ]),
        [true, true, false, false],
    );
    let snapshot = snapshot_from_properties("org.mpris.MediaPlayer2.web", &map)
        .expect("a string artist is still metadata");
    assert_eq!(snapshot.artists, ["Aurora Sessions"]);
    assert_eq!(snapshot.subtitle(), "Aurora Sessions");
}

#[test]
fn an_artist_equal_to_the_album_is_not_repeated() {
    let map = properties(
        "Playing",
        metadata(vec![
            (METADATA_TITLE, Value::from("Glass Horizon".to_string())),
            (METADATA_ARTIST, Value::from("Aurora Sessions".to_string())),
            (METADATA_ALBUM, Value::from("Aurora Sessions".to_string())),
        ]),
        [true, true, false, false],
    );
    let snapshot =
        snapshot_from_properties("org.mpris.MediaPlayer2.mock", &map).expect("a title is present");
    assert_eq!(snapshot.subtitle(), "Aurora Sessions");
}

#[test]
fn missing_optional_fields_leave_the_card_usable() {
    let map = properties(
        "Stopped",
        metadata(vec![(METADATA_TITLE, Value::from("Untitled".to_string()))]),
        [true, false, false, false],
    );
    let snapshot = snapshot_from_properties("org.mpris.MediaPlayer2.min", &map)
        .expect("a title is the only required metadata");
    assert!(snapshot.artists.is_empty());
    assert_eq!(snapshot.album, None);
    assert_eq!(snapshot.art_url, None);
    assert_eq!(snapshot.length_us, None);
    assert_eq!(snapshot.subtitle(), "");
}

#[test]
fn a_player_without_metadata_is_not_a_card() {
    // `playerctld` mirrors another player; its aggregate entry is either
    // empty or a duplicate and must never be selected.
    let map = properties("Playing", metadata(Vec::new()), [true, true, true, true]);
    assert!(snapshot_from_properties("org.mpris.MediaPlayer2.playerctld", &map).is_none());
    // The same empty dictionary under a normal name is also skipped.
    assert!(snapshot_from_properties("org.mpris.MediaPlayer2.empty", &map).is_none());
}

#[test]
fn an_empty_title_is_not_a_card() {
    let map = properties(
        "Playing",
        metadata(vec![(METADATA_TITLE, Value::from("   ".to_string()))]),
        [true, true, true, true],
    );
    assert!(snapshot_from_properties("org.mpris.MediaPlayer2.blank", &map).is_none());
}

#[test]
fn selection_prefers_playing_then_paused_then_stopped() {
    let snapshot = |name: &str, status: PlaybackStatus| MediaSnapshot {
        player: name.to_string(),
        identity: name.to_string(),
        status,
        title: name.to_string(),
        artists: Vec::new(),
        album: None,
        art_url: None,
        length_us: None,
        can_play: true,
        can_pause: true,
        can_go_next: true,
        can_go_previous: true,
        can_raise: false,
    };
    let playing = snapshot("org.mpris.MediaPlayer2.b", PlaybackStatus::Playing);
    let paused = snapshot("org.mpris.MediaPlayer2.a", PlaybackStatus::Paused);
    let stopped = snapshot("org.mpris.MediaPlayer2.0", PlaybackStatus::Stopped);
    let chosen = best_player(vec![stopped.clone(), paused.clone(), playing.clone()])
        .expect("three candidates");
    assert_eq!(chosen.player, playing.player);

    let chosen = best_player(vec![stopped.clone(), paused.clone()]).expect("two candidates");
    assert_eq!(chosen.player, paused.player);
}

#[test]
fn a_status_tie_is_broken_by_bus_name_not_list_order() {
    let snapshot = |name: &str| MediaSnapshot {
        player: name.to_string(),
        identity: name.to_string(),
        status: PlaybackStatus::Playing,
        title: name.to_string(),
        artists: Vec::new(),
        album: None,
        art_url: None,
        length_us: None,
        can_play: true,
        can_pause: true,
        can_go_next: false,
        can_go_previous: false,
        can_raise: false,
    };
    let chosen = best_player(vec![
        snapshot("org.mpris.MediaPlayer2.zeta"),
        snapshot("org.mpris.MediaPlayer2.alpha"),
    ])
    .expect("two players");
    assert_eq!(chosen.player, "org.mpris.MediaPlayer2.alpha");
}

#[test]
fn no_players_is_none_not_an_error() {
    assert_eq!(best_player(Vec::new()), None);
}

#[test]
fn the_play_pause_capability_follows_the_state() {
    let mut snapshot = MediaSnapshot {
        player: "org.mpris.MediaPlayer2.mock".to_string(),
        identity: "mock".to_string(),
        status: PlaybackStatus::Playing,
        title: "Glass Horizon".to_string(),
        artists: Vec::new(),
        album: None,
        art_url: None,
        length_us: None,
        can_play: false,
        can_pause: true,
        can_go_next: false,
        can_go_previous: false,
        can_raise: false,
    };
    assert!(snapshot.allows(Control::PlayPause));
    snapshot.status = PlaybackStatus::Paused;
    assert!(!snapshot.allows(Control::PlayPause));
    snapshot.can_play = true;
    assert!(snapshot.allows(Control::PlayPause));
    assert!(!snapshot.allows(Control::Next));
}

#[test]
fn can_control_false_disables_every_transport_button() {
    let mut map = properties(
        "Playing",
        metadata(vec![(
            METADATA_TITLE,
            Value::from("Glass Horizon".to_string()),
        )]),
        [true, true, true, true],
    );
    map.insert("CanControl".to_string(), bool_value(false));
    let snapshot = snapshot_from_properties("org.mpris.MediaPlayer2.locked", &map)
        .expect("metadata is still painted");
    assert!(!snapshot.can_play);
    assert!(!snapshot.can_pause);
    assert!(!snapshot.can_go_next);
    assert!(!snapshot.can_go_previous);
}

#[test]
fn unknown_status_is_stopped() {
    assert_eq!(PlaybackStatus::parse("Buffering"), PlaybackStatus::Stopped);
    assert_eq!(PlaybackStatus::parse("Playing"), PlaybackStatus::Playing);
}

#[test]
fn lengths_in_the_spellings_players_use_are_accepted() {
    assert_eq!(microseconds(&owned(Value::from(1_000i64))), Some(1_000));
    assert_eq!(microseconds(&owned(Value::from(2_000u64))), Some(2_000));
    assert_eq!(microseconds(&owned(Value::from(3_000i32))), Some(3_000));
    assert_eq!(microseconds(&owned(Value::from(4_000u32))), Some(4_000));
    assert_eq!(microseconds(&owned(Value::from(-1i64))), None);
    assert_eq!(microseconds(&text_value("long")), None);
}

#[test]
fn aggregator_detection_is_specific_to_playerctld() {
    assert!(is_aggregator("org.mpris.MediaPlayer2.playerctld"));
    assert!(!is_aggregator("org.mpris.MediaPlayer2.playerctld-extra"));
    assert!(!is_aggregator("org.mpris.MediaPlayer2.mock"));
}

#[test]
fn the_display_name_falls_back_to_the_bus_suffix() {
    assert_eq!(display_name("org.mpris.MediaPlayer2.vlc"), "vlc");
    assert_eq!(display_name("unexpected"), "unexpected");
}
