use super::*;

#[test]
fn accessibility_preferences_default_and_round_trip_as_percentages() {
    let old: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(old.text_size, TextSize::Large);
    assert!(!old.high_contrast);
    assert!(!old.opaque_panels());
    for size in TextSize::ALL {
        let json = format!(
            r#"{{"high_contrast":true,"text_size":{}}}"#,
            u16::from(size)
        );
        let settings: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(settings.text_size, size);
        assert!(settings.opaque_panels());
        assert!(!settings.reduce_transparency);
        assert_eq!(
            serde_json::to_value(settings).unwrap()["text_size"],
            u16::from(size)
        );
    }
}

#[test]
fn a_calendar_event_skips_a_malformed_date() {
    // A typo must not put an event on 1 January.
    let good = CalendarEvent {
        title: "设计评审".to_string(),
        date: "2026-12-04".to_string(),
        start: "16:00".to_string(),
        end: "17:00".to_string(),
    };
    assert_eq!(good.day(), Some((2026, 12, 4)));
    assert_eq!(good.time_label(), "16:00 – 17:00");
    for bad in [
        "",
        "2026-12",
        "2026-13-01",
        "2026-12-32",
        "2026-12-04-1",
        "x-y-z",
    ] {
        let event = CalendarEvent {
            date: bad.to_string(),
            ..CalendarEvent::default()
        };
        assert_eq!(event.day(), None, "{bad:?} parsed as a date");
    }
}

#[test]
fn an_event_without_an_end_shows_only_its_start() {
    let point = CalendarEvent {
        date: "2026-12-04".to_string(),
        start: "18:00".to_string(),
        ..CalendarEvent::default()
    };
    assert_eq!(point.time_label(), "18:00");
    let untimed = CalendarEvent {
        date: "2026-12-04".to_string(),
        ..CalendarEvent::default()
    };
    assert_eq!(untimed.time_label(), "");
}

#[test]
fn pointer_speed_is_clamped_and_nan_is_neutral() {
    let mut pointer = PointerSettings::default();
    assert_eq!(pointer.clamped_speed(), 0.0);
    pointer.speed = 5.0;
    assert_eq!(pointer.clamped_speed(), 1.0, "out of range clamps high");
    pointer.speed = -5.0;
    assert_eq!(pointer.clamped_speed(), -1.0, "out of range clamps low");
    pointer.speed = f64::NAN;
    assert_eq!(pointer.clamped_speed(), 0.0, "NaN must not reach libinput");
}

#[test]
fn the_slider_and_the_speed_round_trip() {
    let mut pointer = PointerSettings::default();
    assert_eq!(pointer.speed_step(), 10, "defaults to the middle");
    for step in 0..=POINTER_SPEED_STEPS {
        pointer.set_speed_step(step);
        assert_eq!(pointer.speed_step(), step, "step {step} round-trips");
    }
    pointer.set_speed_step(-5);
    assert_eq!(pointer.speed, -1.0, "steps below zero clamp to slowest");
    pointer.set_speed_step(99);
    assert_eq!(pointer.speed, 1.0, "steps above the track clamp to fastest");
}

#[test]
fn speeds_become_readable_labels() {
    let mut pointer = PointerSettings::default();
    assert_eq!(pointer.speed_label(), "Normal");
    assert_eq!(pointer.speed_percent(), 0);
    pointer.speed = 0.5;
    assert_eq!(pointer.speed_label(), "+50%");
    pointer.speed = -0.25;
    assert_eq!(pointer.speed_label(), "-25%");
}

#[test]
fn acceleration_profile_names_itself() {
    let mut pointer = PointerSettings::default();
    assert_eq!(pointer.acceleration_label(), "Adaptive");
    assert!(pointer.is_default());
    pointer.acceleration = false;
    assert_eq!(pointer.acceleration_label(), "Flat");
    assert!(!pointer.is_default(), "flat is not the default");
}

#[test]
fn an_old_settings_file_without_pointer_still_loads() {
    // Files written before N15 have no `pointer` key; the struct-level
    // `#[serde(default)]` must fill it in rather than fail the load and
    // silently reset the user's theme.
    let json = r#"{"dark":false,"accent":2,"reduce_motion":true,"displays":[]}"#;
    let settings: Settings = serde_json::from_str(json).expect("an old file loads");
    assert!(!settings.dark);
    assert_eq!(settings.accent, 2);
    assert_eq!(settings.pointer, PointerSettings::default());
    assert_eq!(settings.language, crate::i18n::Language::ZhCn);
}

#[test]
fn the_language_uses_its_bcp47_spelling_on_disk() {
    // The file is read by third-party session tooling too, so the value is
    // the BCP-47 tag rather than the Rust variant name.
    let settings = Settings {
        language: crate::i18n::Language::En,
        ..Settings::default()
    };
    let json = serde_json::to_string(&settings).unwrap();
    assert!(json.contains("\"language\":\"en\""));
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back.language, crate::i18n::Language::En);
    let zh = json.replace("\"language\":\"en\"", "\"language\":\"zh-CN\"");
    let back: Settings = serde_json::from_str(&zh).unwrap();
    assert_eq!(back.language, crate::i18n::Language::ZhCn);
}

#[test]
fn a_hand_written_speed_survives_a_round_trip() {
    let mut settings = Settings::default();
    settings.pointer.speed = 0.35;
    settings.pointer.acceleration = false;
    let json = serde_json::to_string(&settings).unwrap();
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back.pointer, settings.pointer);
}

#[test]
fn a_fresh_install_starts_on_mint() {
    let settings = Settings::default();
    assert_eq!(settings.accent, 2, "the redesign's default is mint");
    assert_eq!(settings.accent_rgb(true), [0x3D, 0xDB, 0xA0]);
    assert_eq!(
        settings.accent_rgb(false),
        [0x0E, 0x9B, 0x6C],
        "the light theme uses the darker mint so text stays readable"
    );
}

#[test]
fn an_existing_accent_choice_is_not_overwritten() {
    // Someone who picked blue before the redesign must stay on blue: the
    // default only applies to a file with no `accent` key at all.
    let json = r#"{"dark":true,"accent":0}"#;
    let settings: Settings = serde_json::from_str(json).expect("old file loads");
    assert_eq!(settings.accent, 0);
    assert_eq!(settings.accent_rgb(true), [0x40, 0x6E, 0xFF]);
}

#[test]
fn wallpaper_and_dnd_default_and_round_trip() {
    let mut settings = Settings::default();
    assert_eq!(settings.wallpaper_fit, WallpaperFit::Fill);
    assert!(settings.lock_wallpaper_sync && settings.custom_wallpaper.is_none());
    assert_eq!(settings.wallpaper, Wallpaper::Auto);
    assert!(!settings.dnd);
    assert!(
        settings.wallpaper.is_dark(true),
        "auto follows a dark theme"
    );
    assert!(!settings.wallpaper.is_dark(false));

    settings.wallpaper = Wallpaper::Light;
    settings.dark = true;
    assert!(!settings.wallpaper.is_dark(true), "an explicit pick wins");

    settings.custom_wallpaper = Some("my image.webp".into());
    settings.wallpaper_fit = WallpaperFit::Fit;
    settings.lock_wallpaper_sync = false;
    settings.dnd = true;
    let json = serde_json::to_string(&settings).unwrap();
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back.wallpaper, Wallpaper::Light);
    assert_eq!(back.custom_wallpaper, settings.custom_wallpaper);
    assert_eq!(back.wallpaper_fit, WallpaperFit::Fit);
    assert!(!back.lock_wallpaper_sync);
    assert!(back.dnd);
    assert!(
        json.contains("\"wallpaper\":\"light\""),
        "the field is kebab-case on disk: {json}"
    );
}

#[test]
fn a_settings_file_from_before_the_redesign_still_loads() {
    // No `wallpaper`, no `dnd`, no `pointer` — every missing key takes its
    // default rather than failing the parse and resetting the theme.
    let json = r#"{"dark":false,"accent":1,"reduce_motion":true,"reduce_transparency":true,"displays":[]}"#;
    let settings: Settings = serde_json::from_str(json).expect("pre-P0 file loads");
    assert!(!settings.dark);
    assert!(settings.pointer.natural_scroll);
    assert!(settings.pointer.tap_to_click);

    let legacy_pointer: PointerSettings =
        serde_json::from_str(r#"{"speed":0.25,"acceleration":false}"#).unwrap();
    assert!(legacy_pointer.natural_scroll);
    assert!(legacy_pointer.tap_to_click);
    assert!(!legacy_pointer.mouse_natural_scroll);
    assert_eq!(legacy_pointer.wheel_multiplier(), 1.0);
    assert_eq!(settings.keyboard, KeyboardSettings::default());
    assert_eq!(
        KeyboardSettings {
            repeat_rate: 99,
            repeat_delay: -1
        }
        .normalized(),
        KeyboardSettings {
            repeat_rate: 60,
            repeat_delay: 200
        }
    );
    for (scroll_speed, expected) in [(0.0, 0.5), (2.28, 2.3), (8.0, 3.0), (f64::NAN, 1.0)] {
        assert_eq!(
            PointerSettings {
                scroll_speed,
                ..Default::default()
            }
            .wheel_multiplier(),
            expected
        );
    }

    let custom = PointerSettings {
        speed: -0.25,
        acceleration: false,
        natural_scroll: false,
        mouse_natural_scroll: true,
        scroll_speed: 1.5,
        tap_to_click: false,
        touchpad_gestures: false,
        natural_gestures: false,
    };
    let encoded = serde_json::to_string(&custom).unwrap();
    let decoded: PointerSettings = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, custom);
    assert_eq!(settings.accent, 1);
    assert!(settings.reduce_motion);
    assert!(settings.reduce_transparency);
    assert_eq!(settings.wallpaper, Wallpaper::Auto);
    assert!(!settings.dnd);
    assert_eq!(settings.sound, SoundSettings::default());
}

#[test]
fn sound_settings_default_and_round_trip() {
    let mut settings = Settings::default();
    assert!(settings.sound.enabled);
    assert_eq!(settings.sound.effects_volume, 80);
    assert_eq!(settings.sound.theme, SoundTheme::Aurora);
    assert!(settings.sound.startup);
    assert!(settings.sound.shutdown);
    assert!(settings.sound.interaction);
    assert!(settings.sound.notifications);
    assert!(settings.sound.system_events);
    assert!(!settings.sound.rich_animations);

    settings.sound.theme = SoundTheme::Minimal;
    settings.sound.effects_volume = 55;
    settings.sound.rich_animations = true;
    settings.sound.interaction = false;
    let json = serde_json::to_string(&settings).unwrap();
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back.sound, settings.sound);

    // Unknown theme spelling degrades gracefully to the default theme.
    let future: SoundSettings = serde_json::from_str(r#"{"theme":"ocean"}"#).unwrap();
    assert_eq!(future.theme, SoundTheme::Aurora);
}
