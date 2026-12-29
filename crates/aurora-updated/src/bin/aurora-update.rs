//! Command-line client for `org.aurora.Update1`.
//!
//! Mutating commands are still authorized by the service (polkit); the CLI
//! only carries the request and renders progress.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use aurora_updated::{
    BusKind, INTERFACE, OBJECT_PATH, SERVICE_NAME, UpdateStatus, wait_for_completion,
};
use clap::{Parser, Subcommand};
use serde::{Serialize, de::DeserializeOwned};
use zbus::{Connection, zvariant::DynamicType};

#[derive(Parser)]
#[command(
    name = "aurora-update",
    about = "Query and apply Aurora system updates"
)]
struct Args {
    /// Print the raw JSON status.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show the last known update state.
    Status,
    /// Ask bootc whether a newer image is available.
    Check,
    /// Download and stage the update in the background.
    Download {
        /// Seconds to wait for the download to finish.
        #[arg(long, default_value_t = 600)]
        timeout: u64,
    },
    /// Confirm that the downloaded update is staged.
    Stage,
    /// Reboot into the staged update.
    Apply {
        /// Keep running; do not reboot now.
        #[arg(long)]
        no_reboot: bool,
    },
    /// Update Flatpak applications and runtimes in place.
    Apps {
        /// Seconds to wait for the update to finish.
        #[arg(long, default_value_t = 900)]
        timeout: u64,
    },
    /// Stage a rollback and reboot.
    Rollback,
    /// Cancel an in-flight download.
    Cancel,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let bus = BusKind::from_env();
    let connection = async_io::block_on(bus.connect())?;
    let result = async_io::block_on(run(&connection, &args, bus));
    if let Err(err) = &result {
        eprintln!("aurora-update: {err:#}");
    }
    result?;
    Ok(())
}

async fn run(connection: &Connection, args: &Args, bus: BusKind) -> Result<()> {
    match &args.command {
        Command::Status => {
            let status: UpdateStatus = decode(&call(connection, "GetStatus", &()).await?)?;
            print_status(&status, args.json)?;
        }
        Command::Check => {
            let status: UpdateStatus = decode(&call(connection, "Check", &()).await?)?;
            print_status(&status, args.json)?;
        }
        Command::Download { timeout } => {
            call(connection, "Download", &()).await?;
            let status = wait_for_completion(connection, Duration::from_secs(*timeout))
                .await
                .context("waiting for the download")?;
            print_status(&status, args.json)?;
        }
        Command::Stage => {
            let status: UpdateStatus = decode(&call(connection, "Stage", &()).await?)?;
            print_status(&status, args.json)?;
        }
        Command::Apply { no_reboot } => {
            let status: UpdateStatus = decode(&call(connection, "Apply", &(!no_reboot,)).await?)?;
            print_status(&status, args.json)?;
        }
        Command::Apps { timeout } => {
            call(connection, "ApplyApps", &()).await?;
            let status =
                aurora_updated::wait_for_operation(connection, Duration::from_secs(*timeout), true)
                    .await
                    .context("waiting for the application update")?;
            print_status(&status, args.json)?;
        }
        Command::Rollback => {
            let status: UpdateStatus = decode(&call(connection, "Rollback", &()).await?)?;
            print_status(&status, args.json)?;
        }
        Command::Cancel => {
            let status: UpdateStatus = decode(&call(connection, "Cancel", &()).await?)?;
            print_status(&status, args.json)?;
        }
    }
    let _ = bus;
    Ok(())
}

async fn call<B>(connection: &Connection, method: &str, body: &B) -> Result<String>
where
    B: Serialize + DynamicType,
{
    let reply = connection
        .call_method(
            Some(SERVICE_NAME),
            OBJECT_PATH,
            Some(INTERFACE),
            method,
            body,
        )
        .await
        .with_context(|| format!("calling {method}"))?;
    reply
        .body()
        .deserialize()
        .with_context(|| format!("decoding the {method} reply"))
}

fn decode<T: DeserializeOwned>(json: &str) -> Result<T> {
    serde_json::from_str(json).context("parsing the update status")
}

fn print_status(status: &UpdateStatus, json: bool) -> Result<()> {
    if json {
        println!("{}", status.json());
        return Ok(());
    }
    let current = status.current.as_deref().unwrap_or("unknown");
    let staged = status.staged.as_deref().unwrap_or("none");
    if !status.apps_message.is_empty() {
        println!("apps: {}", status.apps_message);
    }
    println!("phase:   {:?}", status.phase);
    println!("current: {current}");
    println!("staged:  {staged}");
    println!(
        "update:  {}",
        if status.update_available {
            match &status.available {
                Some(version) => format!("available ({version})"),
                None => "available".to_string(),
            }
        } else {
            "up to date".to_string()
        }
    );
    if let Some(aurora_updated::Download::Pulling { bytes, total }) = status.download {
        if total > 0 {
            println!(
                "progress: {}% ({bytes}/{total} B)",
                (status.progress * 100.0).floor()
            );
        } else {
            println!("downloaded: {bytes} B");
        }
    }
    if status.flatpak_updates > 0 {
        println!(
            "apps:    {} pending",
            status
                .flatpak_updates
                .saturating_sub(status.flatpak_runtime_updates)
        );
        println!("runtimes: {} pending", status.flatpak_runtime_updates);
    }
    if !status.flatpak_message.is_empty() {
        println!("flatpak: {}", status.flatpak_message);
    }
    println!("message: {}", status.message);
    if let Some(checked) = status.last_checked {
        println!("checked: {checked}");
    }
    if status.phase == aurora_updated::Phase::Failed {
        bail!("the update service reported a failure");
    }
    Ok(())
}
