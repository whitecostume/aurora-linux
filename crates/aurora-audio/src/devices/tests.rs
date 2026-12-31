use super::*;

const SAMPLE_DUMP: &str = r#"[
      {
        "id": 1,
        "type": "PipeWire:Interface:Metadata",
        "metadata": [
          {"subject": 0, "key": "default.audio.sink", "value": {"name": "bluez_output.AA_BB"}},
          {"subject": 0, "key": "default.audio.source", "value": {"name": "alsa_input.pci.mic"}}
        ]
      },
      {
        "id": 42,
        "type": "PipeWire:Interface:Node",
        "info": {
          "state": "running",
          "props": {
            "media.class": "Audio/Sink",
            "node.name": "alsa_output.pci.analog-stereo",
            "node.description": "Built-in Speakers"
          },
          "params": { "Props": [ { "mute": false, "channelVolumes": [0.216, 0.216] } ] }
        }
      },
      {
        "id": 43,
        "type": "PipeWire:Interface:Node",
        "info": {
          "state": "running",
          "props": {
            "media.class": "Audio/Sink",
            "node.name": "bluez_output.AA_BB",
            "node.description": "Aurora Buds",
            "api.bluez5.profile": "a2dp-sink"
          },
          "params": { "Props": [ { "mute": false, "channelVolumes": [0.512, 0.512] } ] }
        }
      },
      {
        "id": 50,
        "type": "PipeWire:Interface:Node",
        "info": {
          "state": "running",
          "props": {
            "media.class": "Audio/Source",
            "node.name": "alsa_input.pci.mic",
            "node.description": "Internal Microphone"
          },
          "params": { "Props": [ { "mute": true, "channelVolumes": [0.343] } ] }
        }
      },
      {
        "id": 60,
        "type": "PipeWire:Interface:Node",
        "info": {
          "state": "running",
          "props": {
            "media.class": "Stream/Output/Audio",
            "application.name": "Chromium",
            "media.name": "Aurora Promo",
            "application.process.binary": "chrome"
          },
          "params": { "Props": [ { "mute": false, "channelVolumes": [0.125, 0.125] } ] }
        }
      },
      {
        "id": 61,
        "type": "PipeWire:Interface:Node",
        "info": {
          "state": "running",
          "props": {
            "media.class": "Stream/Output/Audio",
            "node.name": "aurora-system-sounds",
            "media.role": "Notification"
          },
          "params": { "Props": [ { "mute": false, "channelVolumes": [1.0, 1.0] } ] }
        }
      },
      {
        "id": 70,
        "type": "PipeWire:Interface:Node",
        "info": {
          "state": "running",
          "props": {
            "media.class": "Stream/Input/Audio",
            "application.name": "OBS Studio"
          }
        }
      }
    ]"#;

#[test]
fn parses_sinks_sources_per_app_streams_and_mic_privacy() {
    let state = parse_pw_dump(SAMPLE_DUMP).expect("valid pw-dump");
    assert_eq!(state.sinks.len(), 2);
    // Default sink sorted first (Bluetooth 0.512^(1/3) = 0.80 -> 80%).
    assert_eq!(state.sinks[0].id, 43);
    assert!(state.sinks[0].is_default);
    assert_eq!(state.sinks[0].kind, DeviceKind::Bluetooth);
    assert_eq!(state.sinks[0].volume, 80);

    assert_eq!(state.sinks[1].id, 42);
    assert!(!state.sinks[1].is_default);
    assert_eq!(state.sinks[1].kind, DeviceKind::Speakers);
    assert_eq!(state.sinks[1].volume, 60);

    assert_eq!(state.sources.len(), 1);
    assert_eq!(state.sources[0].id, 50);
    assert!(state.sources[0].is_default);
    assert!(state.sources[0].muted);
    assert_eq!(state.sources[0].volume, 70);

    // aurora-system-sounds is filtered out; Chromium remains at 50%.
    assert_eq!(state.streams.len(), 1);
    assert_eq!(state.streams[0].app_name, "Chromium");
    assert_eq!(state.streams[0].volume, 50);
    assert!(state.streams[0].running);

    assert_eq!(state.active_mic_apps, vec!["OBS Studio".to_string()]);
}
