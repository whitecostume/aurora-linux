//! `aurora-audio` — volume control and the media keys behind it.
//!
//! ```text
//! aurora-audio status            # "42%" or "已静音"
//! aurora-audio status --json     # {"volume":42,"muted":false}
//! aurora-audio set 50            # set the default sink to 50 %
//! aurora-audio up [--step 5]     # raise it, unmuting first
//! aurora-audio down [--step 5]   # lower it
//! aurora-audio mute              # toggle mute
//! ```
//!
//! The shell links the library for the quick-settings slider; this binary
//! exists so the same operations are scriptable and so the test suite can
//! exercise the real command shape without a Wayland session.

use std::{env, process::ExitCode};

use anyhow::{Context, Result, bail};
use aurora_audio::{Audio, parse_percent};
use serde::Serialize;

/// How much one press of a media key moves the level. Five is the step most
/// desktops use: 20 presses sweep the range without feeling coarse.
const DEFAULT_STEP: u8 = 5;

#[derive(Serialize)]
struct StatusJson {
    volume: u8,
    muted: bool,
}

fn main() -> Result<ExitCode> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let Some(command) = arguments.first().map(String::as_str) else {
        bail!("no command; expected status, set, up, down or mute");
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
                "aurora-audio <status|set <percent>|up [--step N]|down [--step N]|mute>\n\
                 \n\
                 The default sink comes from WirePlumber (`wpctl`). A host with no\n\
                 PipeWire answers with an error, which the shell renders as an\n\
                 unavailable slider rather than as a silent zero."
            );
            return Ok(ExitCode::SUCCESS);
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
            let Some(percent) = rest.iter().find(|argument| !argument.starts_with("--")) else {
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
            // Raising the level on a muted sink would "work" and stay silent,
            // which reads as a broken key. Unmute first, like every desktop.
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
        other => bail!("unknown command {other:?}; expected status, set, up, down or mute"),
    }
    Ok(ExitCode::SUCCESS)
}

/// `--flag value` from an argument list, without a full parser.
fn flag_value(arguments: &[String], flag: &str) -> Option<String> {
    let position = arguments.iter().position(|argument| argument == flag)?;
    arguments.get(position + 1).cloned()
}

/// Small helper so `Option<Option<u8>>` does not need `?` twice at the call
/// site: `None` means the flag was absent, `Some(None)` a bad value.
trait TransposeOption<T> {
    fn transpose_option(self) -> Result<Option<T>>;
}

impl TransposeOption<u8> for Option<Option<u8>> {
    fn transpose_option(self) -> Result<Option<u8>> {
        match self {
            None => Ok(None),
            Some(None) => bail!("--step needs a number"),
            Some(Some(value)) => Ok(Some(value)),
        }
    }
}
