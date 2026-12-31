use super::*;
use aurora_audio::DeviceKind;

#[test]
fn sound_page_builds_all_cards_and_controls_across_sizes_and_scales() {
    let text = TextRenderer::new();
    let sinks = vec![
        AudioDevice {
            id: 10,
            name: "alsa_output.speakers".into(),
            description: "Built-in Speakers".into(),
            kind: DeviceKind::Speakers,
            is_default: true,
            volume: 62,
            muted: false,
        },
        AudioDevice {
            id: 11,
            name: "bluez_output.buds".into(),
            description: "Aurora Buds".into(),
            kind: DeviceKind::Bluetooth,
            is_default: false,
            volume: 80,
            muted: false,
        },
    ];
    let sources = vec![AudioDevice {
        id: 20,
        name: "alsa_input.mic".into(),
        description: "Internal Microphone".into(),
        kind: DeviceKind::Microphone,
        is_default: true,
        volume: 75,
        muted: false,
    }];
    let streams = vec![AppStream {
        id: 30,
        app_name: "Chromium".into(),
        media_name: "Aurora Demo".into(),
        binary: "chrome".into(),
        volume: 50,
        muted: false,
        running: true,
    }];
    let active_mic = vec!["OBS Studio".to_string()];
    let sound_settings = SoundSettings::default();

    for (width, compact, text_size, scale) in [
        (780, false, TextSize::Normal, 1.0),
        (780, false, TextSize::Large, 1.25),
        (780, false, TextSize::Larger, 1.5),
        (520, true, TextSize::Large, 2.0),
    ] {
        let theme = Theme::from(&aurora_common::settings::Settings::default());
        let data = SoundData {
            sink: None,
            sinks: &sinks,
            sources: &sources,
            streams: &streams,
            active_mic_apps: &active_mic,
            cards: &[],
            sound_settings: &sound_settings,
            compact,
            text_size,
            output_scale: scale,
        };
        let layout = build_sound_page(
            &data,
            &theme,
            &text,
            Rect {
                x: 24,
                y: 80,
                width,
                height: 0,
            },
        );
        assert!(layout.height > 400);
        assert!(layout.controls.len() >= 18);
        for (rect, _) in &layout.controls {
            assert!(rect.width > 0 && rect.height > 0);
            assert!(
                rect.x >= 24 && rect.x + rect.width <= 24 + width + 2,
                "control overflowed bounds at width={width}: {rect:?}"
            );
        }
    }
}
