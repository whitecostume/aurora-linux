//! Aurora audio control, PipeWire device/stream management, and resident sound
//! effect engine (UF38–UF41).
//!
//! - Volume & routing operations talk to WirePlumber (`wpctl`) and `pw-dump`
//!   (both overridable via `AURORA_WPCTL` / `AURORA_PW_DUMP` for deterministic
//!   headless tests without a PipeWire daemon).
//! - System sound effects (`engine`) link `libpipewire` directly through a
//!   resident in-memory mixer stream (`<= 15 ms` trigger-to-write, zero
//!   `fork/exec`, zero idle CPU wakeups).

use std::{env, path::PathBuf, process::Command};

use anyhow::{Context, Result, bail};

pub mod devices;
pub mod engine;
pub mod policy;

pub use devices::{AppStream, AudioDevice, AudioState, DeviceKind, parse_pw_dump};
pub use engine::{MAX_SHUTDOWN_TIMEOUT, MixerCore, SoundBank, SoundEngine, play_blocking};
pub use policy::{SoundContext, evaluate as evaluate_sound_policy, evaluate_preview};

/// The identifier `wpctl` uses for whatever sink PipeWire picked by default.
pub const DEFAULT_SINK: &str = "@DEFAULT_AUDIO_SINK@";
/// The identifier `wpctl` uses for whatever source (microphone) PipeWire picked.
pub const DEFAULT_SOURCE: &str = "@DEFAULT_AUDIO_SOURCE@";

/// A sink or source's level, as sliders and OSD need it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// 0..=100. `wpctl` reports a 0.0..1.0 fraction.
    pub volume: u8,
    pub muted: bool,
}

impl Snapshot {
    pub fn summary(&self) -> String {
        if self.muted {
            aurora_i18n::common::t(aurora_i18n::common::Key::AudioMuted)
        } else {
            format!("{}%", self.volume)
        }
    }
}

/// Parse `wpctl get-volume <target>` output.
///
/// Real output is one line: `Volume: 0.42` or `Volume: 0.42 [MUTED]`. The
/// fraction is clamped because `wpctl` allows values above 1.0, and a slider
/// that can exceed its own track would be a bug in the other direction.
pub fn parse_get_volume(stdout: &str) -> Option<Snapshot> {
    let line = stdout.lines().find(|line| {
        line.trim_start()
            .to_ascii_lowercase()
            .starts_with("volume:")
    })?;
    let rest = line.split_once(':')?.1.trim_start();
    let fraction: f32 = rest.split_whitespace().next()?.parse().ok()?;
    if !fraction.is_finite() {
        return None;
    }
    Some(Snapshot {
        volume: (fraction.clamp(0.0, 1.0) * 100.0).round() as u8,
        muted: line.to_ascii_uppercase().contains("[MUTED]"),
    })
}

// WirePlumber marks important properties with '*'. Prefer the description
// even if a less readable node name came first in the property list.
fn sink_label(properties: &str) -> Option<&str> {
    ["node.description", "node.nick", "node.name"]
        .into_iter()
        .find_map(|key| {
            properties.lines().find_map(|line| {
                let (field, value) = line.trim_start().trim_start_matches('*').split_once('=')?;
                let value = value.trim().trim_matches('"').trim();
                (field.trim() == key && !value.is_empty()).then_some(value)
            })
        })
}

/// Parse a user-facing percentage: `50`, `50%` or `0.5` is ambiguous, so only
/// the first two are accepted and the fraction form is rejected.
pub fn parse_percent(text: &str) -> Option<u8> {
    let trimmed = text.trim().trim_end_matches('%');
    let value: u32 = trimmed.parse().ok()?;
    Some(value.min(100) as u8)
}

/// WirePlumber (`wpctl`) + PipeWire (`pw-dump`) audio controller.
///
/// `AURORA_WPCTL` and `AURORA_PW_DUMP` exist for the test suite: they point at
/// fixture scripts so parsing, exit codes and command shapes are exercised on a
/// host with no PipeWire.
#[derive(Clone, Debug)]
pub struct Audio {
    program: PathBuf,
    pw_dump: PathBuf,
}

impl Default for Audio {
    fn default() -> Self {
        Self::new()
    }
}

impl Audio {
    pub fn new() -> Self {
        let program = env::var_os("AURORA_WPCTL")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("wpctl"));
        let pw_dump = env::var_os("AURORA_PW_DUMP")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("pw-dump"));
        Self { program, pw_dump }
    }

    /// Query all PipeWire sinks, sources, per-app streams and active mic users
    /// in a single `pw-dump` call, falling back to `wpctl` if `pw-dump` is
    /// unavailable.
    pub fn full_state(&self) -> Result<AudioState> {
        if let Ok(output) = Command::new(&self.pw_dump).env("LC_ALL", "C").output()
            && output.status.success()
            && let Some(mut state) = parse_pw_dump(&String::from_utf8_lossy(&output.stdout))
        {
            // Keep default sink/source volume in sync with wpctl when available
            // (some PipeWire nodes omit Props until first volume touch).
            if let Ok(snap) = self.status()
                && let Some(sink) = state.sinks.iter_mut().find(|d| d.is_default)
            {
                sink.volume = snap.volume;
                sink.muted = snap.muted;
            }
            if let Ok(snap) = self.source_status()
                && let Some(src) = state.sources.iter_mut().find(|d| d.is_default)
            {
                src.volume = snap.volume;
                src.muted = snap.muted;
            }
            return Ok(state);
        }

        // Graceful fallback when `pw-dump` is missing (e.g. legacy `AURORA_WPCTL` fixtures).
        let mut state = AudioState::default();
        if let Ok(snap) = self.status() {
            let desc = self.sink_name().unwrap_or_else(|_| "Default Output".into());
            state.sinks.push(AudioDevice {
                id: 0,
                name: DEFAULT_SINK.to_owned(),
                description: desc,
                kind: DeviceKind::Speakers,
                is_default: true,
                volume: snap.volume,
                muted: snap.muted,
            });
        }
        if let Ok(snap) = self.source_status() {
            let desc = self
                .source_name()
                .unwrap_or_else(|_| "Default Input".into());
            state.sources.push(AudioDevice {
                id: 0,
                name: DEFAULT_SOURCE.to_owned(),
                description: desc,
                kind: DeviceKind::Microphone,
                is_default: true,
                volume: snap.volume,
                muted: snap.muted,
            });
        }
        if state.sinks.is_empty() && state.sources.is_empty() {
            bail!("no PipeWire audio devices available");
        }
        Ok(state)
    }

    /// Names of applications currently recording from a microphone.
    pub fn active_mic_apps(&self) -> Vec<String> {
        self.full_state()
            .map(|state| state.active_mic_apps)
            .unwrap_or_default()
    }

    /// The same default output as the quick-settings slider.
    pub fn sink_name(&self) -> Result<String> {
        self.inspect_label(DEFAULT_SINK)
    }

    /// Description of the default audio source (microphone).
    pub fn source_name(&self) -> Result<String> {
        self.inspect_label(DEFAULT_SOURCE)
    }

    fn inspect_label(&self, target: &str) -> Result<String> {
        let output = Command::new(&self.program)
            .args(["inspect", target])
            .output()
            .with_context(|| format!("inspecting {target}"))?;
        if !output.status.success() {
            bail!("no audio node for {target}");
        }
        sink_label(&String::from_utf8_lossy(&output.stdout))
            .map(str::to_owned)
            .with_context(|| format!("missing audio node name for {target}"))
    }

    /// `wpctl get-volume @DEFAULT_AUDIO_SINK@`, or an error when absent.
    pub fn status(&self) -> Result<Snapshot> {
        self.target_status(DEFAULT_SINK)
    }

    /// `wpctl get-volume @DEFAULT_AUDIO_SOURCE@` (microphone gain and mute).
    pub fn source_status(&self) -> Result<Snapshot> {
        self.target_status(DEFAULT_SOURCE)
    }

    fn target_status(&self, target: &str) -> Result<Snapshot> {
        let output = Command::new(&self.program)
            .args(["get-volume", target])
            .env("LC_ALL", "C")
            .output()
            .with_context(|| format!("running {} get-volume {target}", self.program.display()))?;
        if !output.status.success() {
            bail!(
                "no audio node {target} ({})",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_get_volume(&stdout).with_context(|| format!("unrecognised wpctl output: {stdout:?}"))
    }

    /// Set the default sink's volume to `percent` (0..=100).
    pub fn set_volume(&self, percent: u8) -> Result<()> {
        self.set_target_volume(DEFAULT_SINK, percent)
    }

    /// Set the default microphone's gain to `percent` (0..=100).
    pub fn set_source_volume(&self, percent: u8) -> Result<()> {
        self.set_target_volume(DEFAULT_SOURCE, percent)
    }

    /// Set any PipeWire sink, source or per-app stream volume by node ID.
    pub fn set_node_volume(&self, node_id: u32, percent: u8) -> Result<()> {
        let id = node_id.to_string();
        self.set_target_volume(&id, percent)
    }

    fn set_target_volume(&self, target: &str, percent: u8) -> Result<()> {
        let fraction = f32::from(percent.min(100)) / 100.0;
        self.run(&["set-volume", target, &format!("{fraction:.2}")])
    }

    /// Switch the default output sink or input source to PipeWire `node_id`.
    pub fn set_default_node(&self, node_id: u32) -> Result<()> {
        let id = node_id.to_string();
        self.run(&["set-default", &id])
    }

    /// Flip mute on the default sink.
    pub fn toggle_mute(&self) -> Result<()> {
        self.run(&["set-mute", DEFAULT_SINK, "toggle"])
    }

    /// Flip mute on the default microphone.
    pub fn toggle_source_mute(&self) -> Result<()> {
        self.run(&["set-mute", DEFAULT_SOURCE, "toggle"])
    }

    /// Flip mute on a specific PipeWire node (sink, source, or per-app stream).
    pub fn toggle_node_mute(&self, node_id: u32) -> Result<()> {
        let id = node_id.to_string();
        self.run(&["set-mute", &id, "toggle"])
    }

    /// Make sure sound is audible: used by "volume up" so a keypress on a
    /// muted sink turns the sound back on instead of silently raising a level
    /// nobody can hear.
    pub fn unmute(&self) -> Result<()> {
        self.run(&["set-mute", DEFAULT_SINK, "0"])
    }

    fn run(&self, arguments: &[&str]) -> Result<()> {
        let output = Command::new(&self.program)
            .args(arguments)
            .output()
            .with_context(|| format!("running {} {}", self.program.display(), arguments[0]))?;
        if !output.status.success() {
            bail!(
                "{} {} failed: {}",
                self.program.display(),
                arguments[0],
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sink_labels_prefer_descriptions_and_ignore_unrelated_nodes() {
        let properties = " * node.name = \"alsa_output.0\"\n * node.description = \"USB 耳机\"";
        assert_eq!(sink_label(properties), Some("USB 耳机"));
        assert_eq!(
            sink_label("node.description = \"\"\nnode.nick = HDMI"),
            Some("HDMI")
        );
        assert_eq!(sink_label("node.name = output.1"), Some("output.1"));
        assert_eq!(sink_label("device.name = card.0"), None);
    }

    #[test]
    fn a_plain_volume_line_parses() {
        assert_eq!(
            parse_get_volume("Volume: 0.42\n"),
            Some(Snapshot {
                volume: 42,
                muted: false
            })
        );
        assert_eq!(
            parse_get_volume("Volume: 1.00"),
            Some(Snapshot {
                volume: 100,
                muted: false
            })
        );
        assert_eq!(
            parse_get_volume("Volume: 0.00"),
            Some(Snapshot {
                volume: 0,
                muted: false
            })
        );
    }

    #[test]
    fn the_muted_marker_is_recognised() {
        assert_eq!(
            parse_get_volume("Volume: 0.30 [MUTED]\n"),
            Some(Snapshot {
                volume: 30,
                muted: true
            })
        );
    }

    #[test]
    fn a_fraction_above_one_is_clamped() {
        assert_eq!(
            parse_get_volume("Volume: 1.50"),
            Some(Snapshot {
                volume: 100,
                muted: false
            })
        );
    }

    #[test]
    fn garbage_is_not_a_level() {
        assert_eq!(parse_get_volume(""), None);
        assert_eq!(parse_get_volume("no such object"), None);
        assert_eq!(parse_get_volume("0.5"), None);
        assert_eq!(parse_get_volume("Volume: loud"), None);
        assert_eq!(parse_get_volume("Volume: NaN"), None);
    }

    #[test]
    fn percentages_accept_a_trailing_sign_but_not_a_fraction() {
        assert_eq!(parse_percent("50"), Some(50));
        assert_eq!(parse_percent(" 50% "), Some(50));
        assert_eq!(parse_percent("0"), Some(0));
        assert_eq!(
            parse_percent("250"),
            Some(100),
            "a hand-edited value clamps"
        );
        assert_eq!(parse_percent("0.5"), None, "a fraction is not a percentage");
        assert_eq!(parse_percent(""), None);
        assert_eq!(parse_percent("loud"), None);
    }

    #[test]
    fn the_summary_says_muted_rather_than_a_number() {
        let muted = Snapshot {
            volume: 30,
            muted: true,
        };
        assert_eq!(muted.summary(), "已静音");
        assert_eq!(
            Snapshot {
                volume: 30,
                muted: false
            }
            .summary(),
            "30%"
        );
    }

    #[test]
    fn a_missing_sink_is_an_error_not_a_zero_level() {
        let audio = Audio {
            program: PathBuf::from("/nonexistent/wpctl-for-test"),
            pw_dump: PathBuf::from("/nonexistent/pw-dump-for-test"),
        };
        assert!(audio.status().is_err());
        assert!(audio.set_volume(50).is_err());
        assert!(audio.full_state().is_err());
    }
}
