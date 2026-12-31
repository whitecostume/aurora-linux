use super::*;

#[test]
fn system_mute_and_silent_theme_silence_everything() {
    let settings = SoundSettings::default();
    let muted = SoundContext {
        system_muted: true,
        ..Default::default()
    };
    for event in SoundEvent::ALL {
        assert_eq!(evaluate(&settings, muted, event, Some(60)), None);
    }
    let silent = SoundSettings {
        theme: SoundTheme::Silent,
        ..Default::default()
    };
    for event in SoundEvent::ALL {
        assert_eq!(
            evaluate(&silent, SoundContext::default(), event, Some(60)),
            None
        );
    }
}

#[test]
fn dnd_and_fullscreen_suppress_non_critical_cues() {
    let settings = SoundSettings {
        rich_animations: true,
        ..Default::default()
    };
    let dnd = SoundContext {
        dnd: true,
        ..Default::default()
    };
    assert_eq!(
        evaluate(&settings, dnd, SoundEvent::Notification, None),
        None
    );
    assert_eq!(
        evaluate(&settings, dnd, SoundEvent::ButtonClick, None),
        None
    );
    assert!(evaluate(&settings, dnd, SoundEvent::VolumeFeedback, Some(50)).is_some());
    assert!(evaluate(&settings, dnd, SoundEvent::BatteryLow, None).is_some());

    let fs = SoundContext {
        fullscreen: true,
        ..Default::default()
    };
    assert_eq!(evaluate(&settings, fs, SoundEvent::ButtonClick, None), None);
    assert_eq!(
        evaluate(&settings, fs, SoundEvent::Notification, None),
        None
    );
    assert_eq!(
        evaluate(&settings, fs, SoundEvent::WindowAnimation, None),
        None
    );
    assert!(evaluate(&settings, fs, SoundEvent::VolumeFeedback, Some(70)).is_some());
    assert!(evaluate(&settings, fs, SoundEvent::BatteryLow, None).is_some());
    assert!(evaluate(&settings, fs, SoundEvent::NotificationUrgent, None).is_some());
}

#[test]
fn rich_animations_are_off_by_default_and_category_toggles_gate_cues() {
    let mut settings = SoundSettings::default();
    let ctx = SoundContext::default();
    assert_eq!(
        evaluate(&settings, ctx, SoundEvent::WindowAnimation, None),
        None
    );
    settings.rich_animations = true;
    assert!(evaluate(&settings, ctx, SoundEvent::WindowAnimation, None).is_some());

    settings.interaction = false;
    assert_eq!(
        evaluate(&settings, ctx, SoundEvent::ButtonClick, None),
        None
    );
    assert!(evaluate(&settings, ctx, SoundEvent::Notification, None).is_some());
}

#[test]
fn volume_feedback_scales_monotonically_with_volume_hint() {
    let settings = SoundSettings::default();
    let ctx = SoundContext::default();
    assert_eq!(
        evaluate(&settings, ctx, SoundEvent::VolumeFeedback, Some(0)),
        None
    );
    let low = evaluate(&settings, ctx, SoundEvent::VolumeFeedback, Some(20)).unwrap();
    let high = evaluate(&settings, ctx, SoundEvent::VolumeFeedback, Some(90)).unwrap();
    assert!(low > 0.0 && high > low && high <= 1.0);
}
