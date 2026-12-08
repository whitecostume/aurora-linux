//! `aurora-bt` — a small CLI over the BlueZ client.
//!
//! The settings window and the panel call this instead of linking the client,
//! for the same reason as `aurora-net`: a hung daemon cannot freeze the UI and
//! every action is visible in the journal. Pairing is the exception that makes
//! this mandatory rather than merely tidy — BlueZ's pairing agent lives on the
//! connection that registered it, so the process that pairs must be the process
//! that owns the agent.
//!
//! ```text
//! aurora-bt status                 # JSON snapshot
//! aurora-bt list                   # adopted and discovered devices
//! aurora-bt power on|off
//! aurora-bt scan [seconds]         # start discovery and wait
//! aurora-bt pair <address|name>    # pair, and connect an audio device
//! aurora-bt connect <address|name>
//! aurora-bt disconnect <address|name>
//! aurora-bt forget <address|name>
//! ```
//!
//! `--bus <address>` (or `AURORA_BT_BUS`) targets another bus; the integration
//! test uses it to run a fake BlueZ.

use std::{env, process::ExitCode, thread, time::Duration};

use anyhow::{Context, Result};
use aurora_bt::{Status, bluez::Bluetooth, find_device, signal_bars};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Json,
    Human,
}

/// "Valid request, the daemon refused it" — no adapter, device not found, a
/// device that cannot pair. The UI shows these inline.
const EXIT_REFUSED: u8 = 3;

fn main() -> ExitCode {
    match run(env::args().skip(1).collect()) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("aurora-bt: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(mut arguments: Vec<String>) -> Result<ExitCode> {
    let mut bus = None;
    if let Some(index) = arguments.iter().position(|argument| argument == "--bus") {
        if index + 1 >= arguments.len() {
            anyhow::bail!("--bus needs an address");
        }
        bus = Some(arguments.remove(index + 1));
        arguments.remove(index);
    }
    let mut mode = Mode::Human;
    arguments.retain(|argument| {
        if argument == "--json" {
            mode = Mode::Json;
            false
        } else {
            true
        }
    });

    let Some(command) = arguments.first().cloned() else {
        usage();
        return Ok(ExitCode::from(2));
    };
    if command == "--help" || command == "-h" || command == "help" {
        usage();
        return Ok(ExitCode::SUCCESS);
    }

    let bluetooth = Bluetooth::connect(bus.as_deref())?;
    match command.as_str() {
        "status" => {
            let status = bluetooth.status()?;
            match mode {
                Mode::Json => println!("{}", serde_json::to_string_pretty(&status)?),
                Mode::Human => print_status(&status),
            }
            Ok(ExitCode::SUCCESS)
        }
        "list" => {
            let status = bluetooth.status()?;
            if status.adapters.is_empty() {
                eprintln!("aurora-bt: no Bluetooth adapter");
                return Ok(ExitCode::from(EXIT_REFUSED));
            }
            match mode {
                Mode::Json => println!("{}", serde_json::to_string_pretty(&status.devices)?),
                Mode::Human => {
                    for device in &status.devices {
                        let bars = signal_bars(device.rssi)
                            .map(|bars| "#".repeat(bars as usize))
                            .unwrap_or_else(|| "-".to_string());
                        println!(
                            "{bars:<5} {:<10} {:<9} {}",
                            device.kind.label(),
                            device.detail(),
                            device.name
                        );
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "power" => {
            let Some(state) = arguments.get(1) else {
                anyhow::bail!("power needs on or off");
            };
            let powered = match state.as_str() {
                "on" => true,
                "off" => false,
                other => anyhow::bail!("power takes on or off, not {other}"),
            };
            bluetooth.set_powered(None, powered)?;
            println!("Bluetooth {}", if powered { "on" } else { "off" });
            Ok(ExitCode::SUCCESS)
        }
        "scan" => {
            // Discovery runs in the daemon; the CLI waits so its output is a
            // finished list. `scan 0` only starts the scan and returns, which
            // is what the settings window wants.
            let seconds: u64 = arguments
                .get(1)
                .map(|value| value.parse())
                .transpose()
                .context("scan takes a number of seconds")?
                .unwrap_or(5);
            // The power check is a refusal: the request is fine, the adapter
            // is simply switched off. Surfacing it through the generic error
            // path would exit 1 and make the UI blame the bus.
            if !bluetooth.status()?.powered() {
                eprintln!("aurora-bt: turn Bluetooth on before scanning");
                return Ok(ExitCode::from(EXIT_REFUSED));
            }
            bluetooth.start_discovery(None)?;
            if seconds == 0 {
                println!("scanning");
                return Ok(ExitCode::SUCCESS);
            }
            thread::sleep(Duration::from_secs(seconds));
            let _ = bluetooth.stop_discovery(None);
            let status = bluetooth.status()?;
            match mode {
                Mode::Json => println!("{}", serde_json::to_string_pretty(&status.devices)?),
                Mode::Human => {
                    for device in &status.devices {
                        println!("{:<9} {}", device.detail(), device.name);
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "pair" => {
            let Some(query) = arguments.get(1) else {
                anyhow::bail!("pair needs an address or name");
            };
            let status = bluetooth.status()?;
            let Some(device) = find_device(&status.devices, query).cloned() else {
                eprintln!("aurora-bt: no device named {query}");
                return Ok(ExitCode::from(EXIT_REFUSED));
            };
            if device.paired {
                eprintln!("aurora-bt: {} is already paired", device.name);
                return Ok(ExitCode::from(EXIT_REFUSED));
            }
            match bluetooth.pair_and_connect(&device.path) {
                Ok(()) => {
                    let action = if device.kind.is_audio() {
                        "paired and connected"
                    } else {
                        "paired"
                    };
                    if mode == Mode::Json {
                        println!(
                            "{}",
                            serde_json::json!({"paired": device.address, "name": device.name, "action": action})
                        );
                    } else {
                        println!("{action} to {}", device.name);
                    }
                    Ok(ExitCode::SUCCESS)
                }
                Err(err) => {
                    // A device that refused or went out of range is a refusal,
                    // not a crash.
                    if is_pairing_failure(&err) {
                        eprintln!(
                            "aurora-bt: {} did not accept the pairing: {err:#}",
                            device.name
                        );
                        Ok(ExitCode::from(EXIT_REFUSED))
                    } else {
                        Err(err)
                    }
                }
            }
        }
        "connect" | "disconnect" | "forget" => {
            let Some(query) = arguments.get(1) else {
                anyhow::bail!("{command} needs an address or name");
            };
            let status = bluetooth.status()?;
            let Some(device) = find_device(&status.devices, query).cloned() else {
                eprintln!("aurora-bt: no device named {query}");
                return Ok(ExitCode::from(EXIT_REFUSED));
            };
            let result = match command.as_str() {
                "connect" => {
                    if !device.paired {
                        eprintln!("aurora-bt: {} is not paired yet", device.name);
                        return Ok(ExitCode::from(EXIT_REFUSED));
                    }
                    bluetooth.connect_device(&device.path)
                }
                "disconnect" => {
                    if !device.connected {
                        eprintln!("aurora-bt: {} is not connected", device.name);
                        return Ok(ExitCode::from(EXIT_REFUSED));
                    }
                    bluetooth.disconnect_device(&device.path)
                }
                _ => {
                    if !device.paired {
                        eprintln!("aurora-bt: {} is not paired", device.name);
                        return Ok(ExitCode::from(EXIT_REFUSED));
                    }
                    bluetooth.forget(&device.path)
                }
            };
            if let Err(err) = result {
                if is_pairing_failure(&err) {
                    eprintln!(
                        "aurora-bt: {} did not accept {}: {err:#}",
                        device.name, command
                    );
                    return Ok(ExitCode::from(EXIT_REFUSED));
                }
                return Err(err);
            }
            println!(
                "{} {}",
                match command.as_str() {
                    "connect" => "connected to",
                    "disconnect" => "disconnected from",
                    _ => "forgot",
                },
                device.name
            );
            Ok(ExitCode::SUCCESS)
        }
        other => {
            eprintln!("aurora-bt: unknown command {other}");
            usage();
            Ok(ExitCode::from(2))
        }
    }
}

fn usage() {
    eprintln!(
        "usage: aurora-bt [--bus ADDRESS] [--json] <status|list|power on|off|scan [seconds]|pair|connect|disconnect|forget> <address|name>"
    );
}

fn print_status(status: &Status) {
    match status.summary() {
        Some(line) => println!("{line}"),
        None => println!("No Bluetooth adapter"),
    }
    for adapter in &status.adapters {
        println!("  {:<8} {}", adapter.short_name(), adapter.detail());
    }
    for device in &status.devices {
        println!("    {:<9} {}", device.detail(), device.name);
    }
}

/// BlueZ's error names for a device that refused, timed out or left range,
/// plus the adapter-off case (BlueZ reports that as a generic Failed).
fn is_pairing_failure(error: &anyhow::Error) -> bool {
    let text = format!("{error:#}");
    text.contains("not powered")
        || text.contains("org.bluez.Error.AuthenticationFailed")
        || text.contains("org.bluez.Error.AuthenticationTimeout")
        || text.contains("org.bluez.Error.AuthenticationRejected")
        || text.contains("org.bluez.Error.AuthenticationCanceled")
        || text.contains("org.bluez.Error.ConnectionAttemptFailed")
        || text.contains("org.bluez.Error.Failed")
}
