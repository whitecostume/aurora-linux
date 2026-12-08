//! `aurora-net` — a small CLI over the NetworkManager client.
//!
//! The settings window and the panel could call the library directly, but a
//! separate process keeps a slow or hung NetworkManager from freezing the UI
//! and makes every action visible in the journal:
//!
//! ```text
//! aurora-net status            # JSON snapshot
//! aurora-net list              # access points on the Wi-Fi device
//! aurora-net connect SSID      # prompts on stdin if a passphrase is needed
//! aurora-net connect SSID --psk-file -   # read the passphrase from stdin
//! aurora-net disconnect
//! aurora-net wifi off          # radio switch
//! aurora-net forget SSID
//! ```
//!
//! `--bus <address>` (or `AURORA_NET_BUS`) targets a bus other than the system
//! one; the integration test uses it to run a fake NetworkManager.

use std::{env, io::Read, process::ExitCode};

use anyhow::{Context, Result};
use aurora_net::{
    Security,
    nm::{NetworkManager, Status},
    validate_psk,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Json,
    Human,
}

fn main() -> ExitCode {
    match run(env::args().skip(1).collect()) {
        Ok(code) => code,
        Err(err) => {
            // The message, not a backtrace: this output goes to a status bar
            // or a settings window that shows one line.
            eprintln!("aurora-net: {err:#}");
            ExitCode::FAILURE
        }
    }
}

/// Exit code for "the request is valid but the network refused it" (wrong
/// password, out of range). The UI distinguishes this from a broken bus: a
/// refusal is shown inline, a broken bus is a bug.
const EXIT_REFUSED: u8 = 3;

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
    let manager = NetworkManager::connect(bus.as_deref())?;
    match command.as_str() {
        "status" => {
            let status = manager.status()?;
            print_status(&status, mode);
            Ok(ExitCode::SUCCESS)
        }
        "list" => {
            let device = match manager.status()?.wifi_device().cloned() {
                Some(device) => device,
                None => anyhow::bail!("no Wi-Fi device"),
            };
            // Scan on demand: `list` is the one place where waiting a moment
            // for fresh results is what the caller wants.
            let _ = manager.request_scan(&device_path(&manager, &device.name)?);
            let points = manager.access_points(&device_path(&manager, &device.name)?)?;
            match mode {
                Mode::Json => println!("{}", serde_json::to_string_pretty(&points)?),
                Mode::Human => {
                    for point in &points {
                        let bars = "#".repeat(point.bars() as usize);
                        println!(
                            "{:<5} {:<12} {:<10} {}",
                            bars,
                            point.security.label(),
                            point.band(),
                            point.ssid
                        );
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "connect" => {
            let Some(ssid) = arguments.get(1) else {
                anyhow::bail!("connect needs a network name");
            };
            let device = manager
                .status()?
                .wifi_device()
                .cloned()
                .context("no Wi-Fi device")?;
            let path = device_path(&manager, &device.name)?;
            let points = manager.access_points(&path)?;
            let Some(point) = points.iter().find(|point| &point.ssid == ssid) else {
                anyhow::bail!("{ssid} is not in range");
            };
            let psk = if point.security.takes_psk() {
                let passphrase = match arguments.iter().position(|argument| argument == "--psk") {
                    Some(index) => arguments
                        .get(index + 1)
                        .cloned()
                        .context("--psk needs a value")?,
                    None => read_stdin_line()?,
                };
                if let Err(reason) = validate_psk(&passphrase) {
                    eprintln!("aurora-net: {reason}");
                    return Ok(ExitCode::from(EXIT_REFUSED));
                }
                Some(passphrase)
            } else if !point.security.is_open() {
                eprintln!(
                    "aurora-net: {} uses {}, which takes no WPA passphrase",
                    point.ssid,
                    point.security.label()
                );
                return Ok(ExitCode::from(EXIT_REFUSED));
            } else {
                None
            };
            match manager.connect_wifi(&path, ssid, psk.as_deref()) {
                Ok(connection) => {
                    if mode == Mode::Json {
                        println!(
                            "{}",
                            serde_json::json!({ "connected": ssid, "connection": connection })
                        );
                    } else {
                        println!("connected to {ssid}");
                    }
                    Ok(ExitCode::SUCCESS)
                }
                Err(err) => {
                    // NM reports a wrong passphrase this way; treating it as a
                    // refusal keeps the UI from blaming the bus.
                    if is_auth_failure(&err) {
                        eprintln!("aurora-net: {ssid} rejected the credentials");
                        Ok(ExitCode::from(EXIT_REFUSED))
                    } else {
                        Err(err)
                    }
                }
            }
        }
        "disconnect" => {
            let device = manager
                .status()?
                .wifi_device()
                .cloned()
                .context("no Wi-Fi device")?;
            manager.disconnect(&device_path(&manager, &device.name)?)?;
            println!("disconnected");
            Ok(ExitCode::SUCCESS)
        }
        "wifi" => {
            let Some(state) = arguments.get(1) else {
                anyhow::bail!("wifi needs on or off");
            };
            let enabled = match state.as_str() {
                "on" => true,
                "off" => false,
                other => anyhow::bail!("wifi takes on or off, not {other}"),
            };
            manager.set_wireless_enabled(enabled)?;
            println!("Wi-Fi {}", if enabled { "on" } else { "off" });
            Ok(ExitCode::SUCCESS)
        }
        "forget" => {
            let Some(ssid) = arguments.get(1) else {
                anyhow::bail!("forget needs a network name");
            };
            let removed = manager.forget(ssid)?;
            if removed == 0 {
                eprintln!("aurora-net: no saved network named {ssid}");
                return Ok(ExitCode::from(EXIT_REFUSED));
            }
            println!("forgot {ssid} ({removed} profile{})", plural(removed));
            Ok(ExitCode::SUCCESS)
        }
        "--help" | "-h" | "help" => {
            usage();
            Ok(ExitCode::SUCCESS)
        }
        other => {
            eprintln!("aurora-net: unknown command {other}");
            usage();
            Ok(ExitCode::from(2))
        }
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

fn usage() {
    eprintln!(
        "usage: aurora-net [--bus ADDRESS] [--json] <status|list|connect SSID|disconnect|wifi on|off|forget SSID>"
    );
}

/// Read one line from stdin without echoing a prompt: the caller (settings or
/// a script) owns the prompt, and this program must not invent UI.
fn read_stdin_line() -> Result<String> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .context("reading the passphrase from stdin")?;
    Ok(input.trim_end_matches(['\n', '\r']).to_string())
}

fn print_status(status: &Status, mode: Mode) {
    match mode {
        Mode::Json => {
            println!(
                "{}",
                serde_json::to_string_pretty(status).unwrap_or_else(|_| "{}".to_string())
            );
        }
        Mode::Human => {
            println!("{}", status.summary());
            for device in &status.devices {
                println!("  {:<8} {}", device.name, device.detail());
            }
        }
    }
}

/// Find the D-Bus object path for a device by interface name.
///
/// `DeviceSummary` deliberately does not carry the path (the panel only needs
/// its name), so commands that act on a device resolve it here.
fn device_path(manager: &NetworkManager, name: &str) -> Result<String> {
    manager
        .devices()?
        .into_iter()
        .find(|device| device.name == name)
        .map(|device| device.path)
        .with_context(|| format!("no device named {name}"))
}

/// NM's error name for a rejected key or a failed association.
fn is_auth_failure(error: &anyhow::Error) -> bool {
    let text = format!("{error:#}");
    text.contains("org.freedesktop.NetworkManager.Device.Wireless")
        || text.contains("Secrets were required")
        || text.contains("no secrets")
        || text.contains("Access point")
}

/// Re-exported for the `list` output's security column; keeps the CLI from
/// needing to name the enum path in two places.
#[allow(dead_code)]
fn security_label(security: Security) -> &'static str {
    security.label()
}
