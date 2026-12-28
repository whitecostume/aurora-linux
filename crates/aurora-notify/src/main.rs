//! Send a notification to the running Aurora session.

use std::{env, io::Write, os::unix::net::UnixStream, path::PathBuf};

use anyhow::{Context, Result};
use aurora_common::ipc::{
    NOTIFY_SOCKET_NAME, NotificationAction, NotifyMessage, SOUND_KIND, SoundEvent,
};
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
    /// Originating application ID (e.g. `org.aurora.Files`).
    #[arg(long, default_value = "")]
    app_id: String,
    /// Icon name or theme key.
    #[arg(long, default_value = "")]
    icon: String,
    /// Notification identifier for action callbacks.
    #[arg(long, default_value = "")]
    id: String,
    /// Action button as `id:label` (repeatable).
    #[arg(long = "action")]
    actions: Vec<String>,
    /// Trigger a semantic system sound event (e.g. `notification`, `screenshot`).
    #[arg(long)]
    sound: Option<String>,
}

fn main() -> Result<()> {
    let mut args = Args::parse();
    if args.ime_failed {
        use aurora_common::settings::Settings;
        args.body = aurora_i18n::common::ime_unavailable_for(Settings::load().language);
    }
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .context("XDG_RUNTIME_DIR is not set")?;
    let path = runtime.join(NOTIFY_SOCKET_NAME);
    let mut stream =
        UnixStream::connect(&path).with_context(|| format!("connecting to {}", path.display()))?;
    let actions = args
        .actions
        .into_iter()
        .filter_map(|raw| {
            let (id, label) = raw.split_once(':')?;
            (!id.is_empty() && !label.is_empty()).then(|| NotificationAction {
                id: id.to_string(),
                label: label.to_string(),
            })
        })
        .collect();
    let sound = args
        .sound
        .as_deref()
        .map(|raw| SoundEvent::parse(raw).with_context(|| format!("unknown sound event {raw:?}")))
        .transpose()?;
    let kind = if sound.is_some() && args.kind.is_empty() && args.body.is_empty() {
        SOUND_KIND.to_owned()
    } else {
        args.kind
    };
    let message = NotifyMessage {
        title: args.title,
        body: args.body,
        kind,
        value: args.value.min(100),
        app_id: args.app_id,
        icon: args.icon,
        notification_id: args.id,
        actions,
        sound,
    };
    serde_json::to_writer(&mut stream, &message).context("encoding notification")?;
    stream.write_all(b"\n").context("sending notification")?;
    stream.flush().context("flushing notification")?;
    Ok(())
}
