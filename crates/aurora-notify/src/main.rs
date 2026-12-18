//! Send a notification to the running Aurora session.

use std::{env, io::Write, os::unix::net::UnixStream, path::PathBuf};

use anyhow::{Context, Result};
use aurora_common::ipc::{NOTIFY_SOCKET_NAME, NotifyMessage};
use clap::Parser;

#[derive(Parser)]
#[command(
    name = "aurora-notify",
    about = "Show a desktop notification or an on-screen display"
)]
struct Args {
    /// Report exhausted IME restarts in the session language.
    #[arg(long)]
    ime_failed: bool,
    /// Notification title.
    #[arg(long, default_value = "Aurora")]
    title: String,
    /// Notification body.
    #[arg(long, default_value = "")]
    body: String,
    /// Render a transient level bar instead: `volume`, `brightness` or `mute`.
    #[arg(long, default_value = "")]
    kind: String,
    /// Level for `--kind`, 0..=100.
    #[arg(long, default_value_t = 0)]
    value: u8,
}

fn main() -> Result<()> {
    let mut args = Args::parse();
    if args.ime_failed {
        use aurora_common::{
            i18n::{self, TextKey},
            settings::Settings,
        };
        args.body = i18n::text(Settings::load().language, TextKey::ImeUnavailable).into();
    }
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .context("XDG_RUNTIME_DIR is not set")?;
    let path = runtime.join(NOTIFY_SOCKET_NAME);
    let mut stream =
        UnixStream::connect(&path).with_context(|| format!("connecting to {}", path.display()))?;
    let message = NotifyMessage {
        title: args.title,
        body: args.body,
        kind: args.kind,
        value: args.value.min(100),
    };
    serde_json::to_writer(&mut stream, &message).context("encoding notification")?;
    stream.write_all(b"\n").context("sending notification")?;
    stream.flush().context("flushing notification")?;
    Ok(())
}
