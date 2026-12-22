//! Volume control through WirePlumber's `wpctl`.
//!
//! Why not link `libpipewire` directly: reading one number means a registry
//! round-trip, a param enumeration and a main loop in whatever process asks,
//! and a hung daemon would then hang the caller. Every PipeWire client in this
//! tree that needs a *stream* (the screencast service) links the library
//! because it has to; a desktop asking "what is the default sink's volume"
//! only needs the CLI, which ships with the WirePlumber the image already
//! installs, answers in one line, and cannot wedge the shell's frame loop.
//!
//! The trade is a process spawn per query. Callers are expected to poll (the
//! shell refreshes at most every couple of seconds) and to commit a slider
//! drag once on release instead of per pixel.

use std::{env, path::PathBuf, process::Command};

use anyhow::{Context, Result, bail};

/// The identifier `wpctl` uses for whatever sink PipeWire picked by default.
pub const DEFAULT_SINK: &str = "@DEFAULT_AUDIO_SINK@";

/// The default sink's level, as the quick-settings slider needs it.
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

/// Parse `wpctl get-volume @DEFAULT_AUDIO_SINK@` output.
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

/// A `wpctl` invocation, with the binary's path overridable.
///
/// `AURORA_WPCTL` exists for the test suite: it points at a fixture script so
/// the parsing, the exit codes and the command shape are exercised on a host
/// with no PipeWire. It is not a user-facing setting.
#[derive(Clone, Debug)]
pub struct Audio {
    program: PathBuf,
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
        Self { program }
    }

    /// The same default output as the quick-settings slider.
    pub fn sink_name(&self) -> Result<String> {
        let output = Command::new(&self.program)
            .args(["inspect", DEFAULT_SINK])
            .output()
            .context("inspecting default audio sink")?;
        if !output.status.success() {
            bail!("no default audio sink");
        }
        sink_label(&String::from_utf8_lossy(&output.stdout))
            .map(str::to_owned)
            .context("missing audio sink name")
    }

    /// `wpctl get-volume`, or an error when there is no default sink.
    pub fn status(&self) -> Result<Snapshot> {
        let output = Command::new(&self.program)
            .args(["get-volume", DEFAULT_SINK])
            .env("LC_ALL", "C")
            .output()
            .with_context(|| format!("running {} get-volume", self.program.display()))?;
        if !output.status.success() {
            // The common case is "no default sink", which is not a program
            // error: the caller shows the slider as unavailable.
            bail!(
                "no default audio sink ({})",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_get_volume(&stdout).with_context(|| format!("unrecognised wpctl output: {stdout:?}"))
    }

    /// Set the default sink's volume to `percent` (0..=100).
    pub fn set_volume(&self, percent: u8) -> Result<()> {
        let fraction = f32::from(percent.min(100)) / 100.0;
        self.run(&[
            "set-volume",
            DEFAULT_SINK,
            // `wpctl` takes a bare fraction; writing `50%` would be rejected.
            &format!("{fraction:.2}"),
        ])
    }

    /// Flip mute on the default sink, whatever it currently is.
    pub fn toggle_mute(&self) -> Result<()> {
        self.run(&["set-mute", DEFAULT_SINK, "toggle"])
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
        // `wpctl` appends the marker on the same line.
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
        // `wpctl set-volume @DEFAULT_SINK@ 1.5` is legal, so a read can return
        // more than 1.0 and the slider must not overflow its track.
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
        // The prefix is required: a random "Volume:"-less line must not parse
        // as a level, or a changed `wpctl` banner would silently read as 0 %.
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
        // The fixture named here does not exist, which is how the shell detects
        // "no audio device" versus "volume is 0": they must not be confused.
        let audio = Audio {
            program: PathBuf::from("/nonexistent/wpctl-for-test"),
        };
        assert!(audio.status().is_err());
        assert!(audio.set_volume(50).is_err());
    }
}
