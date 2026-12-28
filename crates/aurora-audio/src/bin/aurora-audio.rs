//! `aurora-audio` — volume control, PipeWire routing, per-app mixer and system
//! sound playback CLI (UF39/UF41).
//!
//! ```text
//! aurora-audio status                   # "42%" or "已静音"
//! aurora-audio status --json            # {"volume":42,"muted":false}
//! aurora-audio set 50                   # set the default sink to 50 %
//! aurora-audio up [--step 5]            # raise it, unmuting first
//! aurora-audio down [--step 5]          # lower it
//! aurora-audio mute                     # toggle mute
//! aurora-audio play <event> [--timeout-ms 1200] [--volume N]
//! aurora-audio devices [--json]         # list PipeWire outputs & inputs
//! aurora-audio set-output <id>          # switch default output sink
//! aurora-audio set-input <id>           # switch default input source
//! aurora-audio mic-status [--json]      # default microphone gain/mute
//! aurora-audio mic-set <percent>        # set microphone gain
//! aurora-audio mic-mute                 # toggle microphone mute
//! aurora-audio streams [--json]         # list per-app playback streams
//! aurora-audio stream-set <id> <pct>    # set one app stream volume
//! aurora-audio stream-mute <id>         # toggle one app stream mute
//! ```

use std::{env, process::ExitCode, time::Duration};

use anyhow::{Context, Result, bail};
use aurora_audio::{
    Audio, MAX_SHUTDOWN_TIMEOUT, SoundContext, evaluate_sound_policy, parse_percent, play_blocking,
};
use aurora_common::{ipc::SoundEvent, settings::Settings};
use serde::Serialize;

const DEFAULT_STEP: u8 = 5;

#[derive(Serialize)]
struct StatusJson {
    volume: u8,
    muted: bool,
}

fn main() -> Result<ExitCode> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let Some(command) = arguments.first().map(String::as_str) else {
        bail!("no command; expected status, set, up, down, mute, play, devices or streams");
    };
    let rest = &arguments[1..];
    let json = rest.iter().any(|argument| argument == "--json");
    let step = flag_value(rest, "--step")
        .as_deref()
        .map(parse_percent)
        .transpose_option()?
        .unwrap_or(DEFAULT_STEP);
    let audio = Audio::new();

    match command {
        "-h" | "--help" | "help" => {
            println!(
                "aurora-audio <status|set <pct>|up|down|mute|play <event>|devices|\
                 set-output <id>|set-input <id>|mic-status|mic-set <pct>|mic-mute|\
                 streams|stream-set <id> <pct>|stream-mute <id>>"
            );
            return Ok(ExitCode::SUCCESS);
        }
        "play" => {
            let Some(raw_event) = positional(rest, 0) else {
                bail!("play needs a sound event name, e.g. `aurora-audio play desktop-logout`");
            };
            let event = SoundEvent::parse(raw_event)
                .with_context(|| format!("unknown sound event {raw_event:?}"))?;
            let timeout_ms: u64 = flag_value(rest, "--timeout-ms")
                .as_deref()
                .map(|v| v.parse::<u64>().context("--timeout-ms needs milliseconds"))
                .transpose()?
                .unwrap_or(MAX_SHUTDOWN_TIMEOUT.as_millis() as u64);
            let vol_hint = flag_value(rest, "--volume")
                .as_deref()
                .map(parse_percent)
                .transpose_option()?;
            let settings = Settings::load();
            let sink_muted = audio.status().map(|s| s.muted).unwrap_or(false);
            let ctx = SoundContext {
                system_muted: sink_muted,
                dnd: settings.dnd,
                fullscreen: false,
            };
            if let Some(gain) = evaluate_sound_policy(&settings.sound, ctx, event, vol_hint) {
                play_blocking(
                    event,
                    settings.sound.theme,
                    gain,
                    Duration::from_millis(timeout_ms),
                )?;
            }
        }
        "status" => {
            let snapshot = audio.status()?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string(&StatusJson {
                        volume: snapshot.volume,
                        muted: snapshot.muted,
                    })?
                );
            } else {
                println!("{}", snapshot.summary());
            }
        }
        "set" => {
            let Some(percent) = positional(rest, 0) else {
                bail!("set needs a percentage, e.g. `aurora-audio set 50`");
            };
            let percent = parse_percent(percent)
                .with_context(|| format!("{percent:?} is not a percentage"))?;
            audio.set_volume(percent)?;
            if !json {
                println!("{percent}%");
            }
        }
        "up" | "down" => {
            let current = audio.status()?;
            if current.muted && command == "up" {
                audio.unmute()?;
            }
            let next = if command == "up" {
                current.volume.saturating_add(step).min(100)
            } else {
                current.volume.saturating_sub(step)
            };
            audio.set_volume(next)?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string(&StatusJson {
                        volume: next,
                        muted: false
                    })?
                );
            } else {
                println!("{next}%");
            }
        }
        "mute" => {
            audio.toggle_mute()?;
            let after = audio.status()?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string(&StatusJson {
                        volume: after.volume,
                        muted: after.muted
                    })?
                );
            } else {
                println!("{}", after.summary());
            }
        }
        "devices" => {
            let state = audio.full_state()?;
            if json {
                println!("{}", serde_json::to_string(&state)?);
            } else {
                for sink in &state.sinks {
                    let star = if sink.is_default { "*" } else { " " };
                    println!(
                        "out {star} {:>4}  {:>3}%  {}",
                        sink.id, sink.volume, sink.description
                    );
                }
                for src in &state.sources {
                    let star = if src.is_default { "*" } else { " " };
                    println!(
                        "in  {star} {:>4}  {:>3}%  {}",
                        src.id, src.volume, src.description
                    );
                }
            }
        }
        "set-output" | "set-input" => {
            let Some(raw_id) = positional(rest, 0) else {
                bail!("{command} needs a PipeWire node id");
            };
            let id: u32 = raw_id.parse().context("node id must be an integer")?;
            audio.set_default_node(id)?;
        }
        "mic-status" => {
            let snapshot = audio.source_status()?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string(&StatusJson {
                        volume: snapshot.volume,
                        muted: snapshot.muted,
                    })?
                );
            } else {
                println!("{}", snapshot.summary());
            }
        }
        "mic-set" => {
            let Some(percent) = positional(rest, 0) else {
                bail!("mic-set needs a percentage");
            };
            let percent = parse_percent(percent)
                .with_context(|| format!("{percent:?} is not a percentage"))?;
            audio.set_source_volume(percent)?;
            if !json {
                println!("{percent}%");
            }
        }
        "mic-mute" => {
            audio.toggle_source_mute()?;
            let after = audio.source_status()?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string(&StatusJson {
                        volume: after.volume,
                        muted: after.muted,
                    })?
                );
            } else {
                println!("{}", after.summary());
            }
        }
        "streams" => {
            let state = audio.full_state()?;
            if json {
                println!("{}", serde_json::to_string(&state.streams)?);
            } else {
                for s in &state.streams {
                    let m = if s.muted { " [MUTED]" } else { "" };
                    println!("{:>4}  {:>3}%{m}  {}", s.id, s.volume, s.app_name);
                }
            }
        }
        "stream-set" => {
            let Some(raw_id) = positional(rest, 0) else {
                bail!("stream-set needs <id> <percent>");
            };
            let Some(raw_pct) = positional(rest, 1) else {
                bail!("stream-set needs <id> <percent>");
            };
            let id: u32 = raw_id.parse().context("stream id must be an integer")?;
            let percent = parse_percent(raw_pct)
                .with_context(|| format!("{raw_pct:?} is not a percentage"))?;
            audio.set_node_volume(id, percent)?;
        }
        "stream-mute" => {
            let Some(raw_id) = positional(rest, 0) else {
                bail!("stream-mute needs <id>");
            };
            let id: u32 = raw_id.parse().context("stream id must be an integer")?;
            audio.toggle_node_mute(id)?;
        }
        other => bail!("unknown command {other:?}"),
    }
    Ok(ExitCode::SUCCESS)
}

fn positional(arguments: &[String], index: usize) -> Option<&str> {
    let mut skip_next = false;
    let mut seen = 0usize;
    for arg in arguments {
        if skip_next {
            skip_next = false;
            continue;
        }
        if matches!(arg.as_str(), "--step" | "--timeout-ms" | "--volume") {
            skip_next = true;
            continue;
        }
        if arg.starts_with("--") {
            continue;
        }
        if seen == index {
            return Some(arg.as_str());
        }
        seen += 1;
    }
    None
}

fn flag_value(arguments: &[String], flag: &str) -> Option<String> {
    let position = arguments.iter().position(|argument| argument == flag)?;
    arguments.get(position + 1).cloned()
}

trait TransposeOption<T> {
    fn transpose_option(self) -> Result<Option<T>>;
}

impl TransposeOption<u8> for Option<Option<u8>> {
    fn transpose_option(self) -> Result<Option<u8>> {
        match self {
            None => Ok(None),
            Some(None) => bail!("flag needs a numeric percentage"),
            Some(Some(value)) => Ok(Some(value)),
        }
    }
}
