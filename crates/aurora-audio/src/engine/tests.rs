use super::*;

#[test]
fn loads_all_aurora_and_minimal_ogg_assets_into_memory() {
    let aurora = SoundBank::load(SoundTheme::Aurora);
    assert_eq!(aurora.len(), SoundEvent::ALL.len());
    for event in SoundEvent::ALL {
        let pcm = aurora.get(event).expect("aurora cue loaded");
        assert!(pcm.len() >= 256, "cue {event:?} decoded too short");
        assert_eq!(pcm.len() % CHANNELS, 0, "stereo interleaved");
    }
    let minimal = SoundBank::load(SoundTheme::Minimal);
    assert_eq!(minimal.len(), SoundEvent::ALL.len());
    let silent = SoundBank::load(SoundTheme::Silent);
    assert!(silent.is_empty());
}

#[test]
fn mixer_caps_concurrency_at_four_and_debounces_micro_interactions() {
    let mut mixer = MixerCore::new();
    let t0 = Instant::now();
    let tone: Arc<[f32]> = Arc::from(vec![0.4f32; 400]);

    // Duplicate micro-interaction within 50 ms is debounced.
    assert!(mixer.trigger(SoundEvent::ButtonClick, tone.clone(), 0.5, t0));
    assert!(!mixer.trigger(
        SoundEvent::ButtonClick,
        tone.clone(),
        0.5,
        t0 + Duration::from_millis(20),
    ));
    assert!(mixer.trigger(
        SoundEvent::ButtonClick,
        tone.clone(),
        0.5,
        t0 + Duration::from_millis(55),
    ));

    // Up to MAX_VOICES (4) active; 5th steals oldest without growing.
    assert!(mixer.trigger(SoundEvent::Notification, tone.clone(), 0.5, t0));
    assert!(mixer.trigger(SoundEvent::TrashMove, tone.clone(), 0.5, t0));
    assert!(mixer.trigger(SoundEvent::Screenshot, tone.clone(), 0.5, t0));
    assert_eq!(mixer.active_voices(), MAX_VOICES);

    let mut out = vec![0.0f32; 512];
    let remaining = mixer.mix_into(&mut out, t0 + Duration::from_millis(2));
    assert_eq!(remaining, 0);
    // Soft limiter keeps mixed output strictly within [-1.0, 1.0].
    assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    assert!(mixer.last_latency_micros() <= 15_000);
}

#[test]
fn mixer_enters_idle_suspend_after_drain_tail() {
    let mut mixer = MixerCore::new();
    let t0 = Instant::now();
    let tone: Arc<[f32]> = Arc::from(vec![0.25f32; 128]);
    assert!(mixer.trigger(SoundEvent::TabSwitch, tone, 0.8, t0));
    let mut buf = vec![0.0f32; 512 * CHANNELS];
    mixer.mix_into(&mut buf, t0);
    assert!(!mixer.should_suspend_idle());
    // After ~300 ms of silence frames, mixer requests stream deactivation.
    for _ in 0..30 {
        mixer.mix_into(&mut buf, t0);
    }
    assert!(mixer.should_suspend_idle());
}

#[test]
fn blocking_shutdown_sound_respects_hard_timeout_without_pipewire() {
    let start = Instant::now();
    let result = play_blocking(
        SoundEvent::DesktopLogout,
        SoundTheme::Aurora,
        0.8,
        Duration::from_millis(120),
    );
    assert!(result.is_ok());
    assert!(
        start.elapsed() < Duration::from_millis(800),
        "play_blocking exceeded bounded shutdown timeout: {:?}",
        start.elapsed()
    );
}
