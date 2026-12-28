//! PipeWire device, microphone and per-application stream management (UF41).
//!
//! Uses `pw-dump` (one JSON snapshot of the PipeWire graph) for enumerating
//! sinks, sources, per-app playback streams and active microphone capture
//! clients, avoiding N subprocess spawns per refresh. `AURORA_PW_DUMP` lets
//! unit and headless tests inject a fixture script or snapshot without a live
//! PipeWire daemon.

use serde::{Deserialize, Serialize};

/// Coarse hardware/transport classification for icon and badge display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeviceKind {
    Speakers,
    Headphones,
    Hdmi,
    Bluetooth,
    Usb,
    Microphone,
    #[default]
    Generic,
}

/// One PipeWire audio sink (output) or source (input).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDevice {
    pub id: u32,
    pub name: String,
    pub description: String,
    pub kind: DeviceKind,
    pub is_default: bool,
    pub volume: u8,
    pub muted: bool,
}

/// One active application audio playback stream (`Stream/Output/Audio`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppStream {
    pub id: u32,
    pub app_name: String,
    pub media_name: String,
    pub binary: String,
    pub volume: u8,
    pub muted: bool,
    pub running: bool,
}

/// Complete PipeWire audio management snapshot for Settings and Quick Settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioState {
    pub sinks: Vec<AudioDevice>,
    pub sources: Vec<AudioDevice>,
    pub streams: Vec<AppStream>,
    /// Applications currently recording from an audio input (`Stream/Input/Audio`
    /// in `"running"` state), used for the top ribbon microphone privacy dot.
    pub active_mic_apps: Vec<String>,
}

impl AudioState {
    pub fn default_sink(&self) -> Option<&AudioDevice> {
        self.sinks
            .iter()
            .find(|d| d.is_default)
            .or_else(|| self.sinks.first())
    }

    pub fn default_source(&self) -> Option<&AudioDevice> {
        self.sources
            .iter()
            .find(|d| d.is_default)
            .or_else(|| self.sources.first())
    }
}

/// Parse `pw-dump` JSON output into structured sinks, sources, per-app streams
/// and active microphone capture clients.
pub fn parse_pw_dump(json: &str) -> Option<AudioState> {
    let entries: Vec<serde_json::Value> = serde_json::from_str(json).ok()?;

    // 1. Discover default sink and source names from PipeWire metadata objects.
    let mut default_sink_name: Option<String> = None;
    let mut default_source_name: Option<String> = None;
    for entry in &entries {
        if entry.get("type").and_then(|v| v.as_str()) != Some("PipeWire:Interface:Metadata") {
            continue;
        }
        let Some(metadata) = entry.get("metadata").and_then(|v| v.as_array()) else {
            continue;
        };
        for item in metadata {
            let key = item.get("key").and_then(|v| v.as_str()).unwrap_or("");
            let name = item
                .get("value")
                .and_then(|v| v.get("name"))
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            match key {
                "default.audio.sink" | "default.configured.audio.sink"
                    if default_sink_name.is_none() =>
                {
                    default_sink_name = name;
                }
                "default.audio.source" | "default.configured.audio.source"
                    if default_source_name.is_none() =>
                {
                    default_source_name = name;
                }
                _ => {}
            }
        }
    }

    let mut state = AudioState::default();
    for entry in &entries {
        if entry.get("type").and_then(|v| v.as_str()) != Some("PipeWire:Interface:Node") {
            continue;
        }
        let Some(id) = entry.get("id").and_then(|v| v.as_u64()).map(|n| n as u32) else {
            continue;
        };
        let Some(info) = entry.get("info") else {
            continue;
        };
        let Some(props) = info.get("props") else {
            continue;
        };
        let media_class = props
            .get("media.class")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let (volume, muted) = extract_props_volume(info);
        let node_state = info.get("state").and_then(|v| v.as_str()).unwrap_or("");
        let running = node_state.eq_ignore_ascii_case("running");

        match media_class {
            "Audio/Sink" => {
                let name = prop_str(props, "node.name").unwrap_or_default();
                let description = prop_str(props, "node.description")
                    .or_else(|| prop_str(props, "node.nick"))
                    .unwrap_or_else(|| name.clone());
                let is_default = default_sink_name.as_deref() == Some(name.as_str());
                state.sinks.push(AudioDevice {
                    id,
                    kind: classify_device(props, false),
                    name,
                    description,
                    is_default,
                    volume,
                    muted,
                });
            }
            "Audio/Source" => {
                let name = prop_str(props, "node.name").unwrap_or_default();
                // Skip monitor pseudo-sources unless explicitly a real mic.
                if name.ends_with(".monitor") {
                    continue;
                }
                let description = prop_str(props, "node.description")
                    .or_else(|| prop_str(props, "node.nick"))
                    .unwrap_or_else(|| name.clone());
                let is_default = default_source_name.as_deref() == Some(name.as_str());
                state.sources.push(AudioDevice {
                    id,
                    kind: classify_device(props, true),
                    name,
                    description,
                    is_default,
                    volume,
                    muted,
                });
            }
            "Stream/Output/Audio" => {
                let node_name = prop_str(props, "node.name").unwrap_or_default();
                // Hide Aurora's own system sound effect mixer stream from the
                // per-app mixer list: system effects have their own slider.
                if node_name == "aurora-system-sounds"
                    || prop_str(props, "media.role").as_deref() == Some("Notification")
                        && node_name.starts_with("aurora-")
                {
                    continue;
                }
                let app_name = prop_str(props, "application.name")
                    .or_else(|| prop_str(props, "node.description"))
                    .or_else(|| prop_str(props, "node.name"))
                    .unwrap_or_else(|| format!("Stream {id}"));
                let media_name = prop_str(props, "media.name").unwrap_or_default();
                let binary = prop_str(props, "application.process.binary").unwrap_or_default();
                state.streams.push(AppStream {
                    id,
                    app_name,
                    media_name,
                    binary,
                    volume,
                    muted,
                    running,
                });
            }
            "Stream/Input/Audio" if running => {
                let app_name = prop_str(props, "application.name")
                    .or_else(|| prop_str(props, "node.name"))
                    .unwrap_or_else(|| format!("App {id}"));
                if !state.active_mic_apps.contains(&app_name) {
                    state.active_mic_apps.push(app_name);
                }
            }
            _ => {}
        }
    }

    // Ensure at least the first sink/source is marked default if metadata lacked it.
    if !state.sinks.is_empty() && !state.sinks.iter().any(|s| s.is_default) {
        state.sinks[0].is_default = true;
    }
    if !state.sources.is_empty() && !state.sources.iter().any(|s| s.is_default) {
        state.sources[0].is_default = true;
    }

    // Sort defaults first, then by description for stable UI ordering.
    state
        .sinks
        .sort_by(|a, b| b.is_default.cmp(&a.is_default).then(a.id.cmp(&b.id)));
    state
        .sources
        .sort_by(|a, b| b.is_default.cmp(&a.is_default).then(a.id.cmp(&b.id)));
    state
        .streams
        .sort_by(|a, b| b.running.cmp(&a.running).then(a.id.cmp(&b.id)));

    Some(state)
}

fn prop_str(props: &serde_json::Value, key: &str) -> Option<String> {
    props
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// PipeWire stores `channelVolumes` as cubic linear amplitude (so `0.5^3 = 0.125`
/// corresponds to `wpctl`'s `0.50` / `50%`). Taking `cbrt` matches `wpctl` and
/// PulseAudio's perceptual slider scale.
fn extract_props_volume(info: &serde_json::Value) -> (u8, bool) {
    let Some(props_arr) = info
        .get("params")
        .and_then(|p| p.get("Props"))
        .and_then(|p| p.as_array())
    else {
        return (100, false);
    };
    let mut muted = false;
    let mut vol: Option<f64> = None;
    for item in props_arr {
        if let Some(m) = item.get("mute").and_then(|v| v.as_bool()) {
            muted = m;
        }
        if let Some(channels) = item.get("channelVolumes").and_then(|v| v.as_array()) {
            let mut sum = 0.0;
            let mut count = 0usize;
            for ch in channels {
                if let Some(raw) = ch.as_f64()
                    && raw.is_finite()
                {
                    sum += raw.max(0.0).cbrt();
                    count += 1;
                }
            }
            if count > 0 {
                vol = Some(sum / count as f64);
            }
        } else if let Some(raw) = item.get("volume").and_then(|v| v.as_f64())
            && raw.is_finite()
            && vol.is_none()
        {
            vol = Some(raw.max(0.0).cbrt());
        }
    }
    let percent = (vol.unwrap_or(1.0).clamp(0.0, 1.0) * 100.0).round() as u8;
    (percent, muted)
}

fn classify_device(props: &serde_json::Value, is_source: bool) -> DeviceKind {
    let blob = [
        prop_str(props, "node.name").unwrap_or_default(),
        prop_str(props, "node.description").unwrap_or_default(),
        prop_str(props, "device.form-factor").unwrap_or_default(),
        prop_str(props, "device.bus").unwrap_or_default(),
        prop_str(props, "api.bluez5.profile").unwrap_or_default(),
    ]
    .join(" ")
    .to_ascii_lowercase();

    if blob.contains("bluez") || blob.contains("bluetooth") || blob.contains("a2dp") {
        DeviceKind::Bluetooth
    } else if blob.contains("hdmi") || blob.contains("displayport") {
        DeviceKind::Hdmi
    } else if blob.contains("headphone") || blob.contains("headset") || blob.contains("earbud") {
        DeviceKind::Headphones
    } else if blob.contains("usb") {
        DeviceKind::Usb
    } else if is_source || blob.contains("mic") {
        DeviceKind::Microphone
    } else if blob.contains("speaker") || blob.contains("analog") || blob.contains("internal") {
        DeviceKind::Speakers
    } else {
        DeviceKind::Generic
    }
}

#[cfg(test)]
mod tests {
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
}
