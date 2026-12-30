//! Some Flatpak xdg-open implementations omit activation_token. GIO still
//! announces the chosen handler when the desktop portal launches a web URL.
//! Keep all bus calls and desktop-file lookup off the compositor thread.
use super::*;
use std::sync::mpsc::{self, Receiver};
use zbus::{
    blocking::{Connection, MessageIterator, fdo::DBusProxy},
    names::BusName,
    zvariant::OwnedValue,
};

pub(super) struct Launch {
    handler: aurora_apps::AppEntry,
    time: Instant,
}

fn handler(bus: &DBusProxy<'_>, message: &zbus::Message) -> Option<aurora_apps::AppEntry> {
    let header = message.header();
    let sender = header.sender()?;
    let owner = bus
        .get_name_owner(BusName::try_from("org.freedesktop.portal.Desktop").ok()?)
        .ok()?;
    if sender.as_str() != owner.as_str() {
        return None;
    }
    let pid = bus
        .get_connection_unix_process_id(BusName::Unique(sender.clone()))
        .ok()?;
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    if exe != std::fs::canonicalize("/usr/libexec/xdg-desktop-portal").ok()? {
        return None;
    }
    type Launched = (
        Vec<u8>,
        String,
        i64,
        Vec<String>,
        std::collections::HashMap<String, OwnedValue>,
    );
    let (file, _, _, urls, _) = message.body().deserialize::<Launched>().ok()?;
    if !urls
        .iter()
        .any(|u| u.starts_with("https://") || u.starts_with("http://"))
    {
        return None;
    }
    let file = std::str::from_utf8(&file).ok()?.trim_end_matches('\0');
    let id = std::path::Path::new(file).file_stem()?.to_str()?;
    let registry = aurora_apps::Registry::load();
    registry.get(id).cloned()
}

fn monitor(tx: mpsc::SyncSender<Launch>) -> zbus::Result<()> {
    let conn = Connection::session()?;
    let rule = concat!(
        "type='signal',interface='org.gtk.gio.DesktopAppInfo',",
        "member='Launched',path='/org/gtk/gio/DesktopAppInfo'"
    );
    let messages = MessageIterator::for_match_rule(rule, &conn, Some(8))?;
    let bus = DBusProxy::new(&conn)?;
    for msg in messages {
        let time = Instant::now();
        if let Some(handler) = handler(&bus, &msg?) {
            let _ = tx.try_send(Launch { handler, time });
        }
    }
    Ok(())
}

pub(super) fn subscribe() -> Receiver<Launch> {
    let (tx, rx) = mpsc::sync_channel(4);
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() {
        let _ = std::thread::Builder::new()
            .name("web-launch".into())
            .spawn(move || {
                if let Err(err) = monitor(tx) {
                    debug!(%err,"desktop launch monitor unavailable");
                }
            });
    }
    rx
}

fn matches_handler(handler: &aurora_apps::AppEntry, window: &ManagedWindow) -> bool {
    if let aurora_apps::AppSource::Flatpak { app_id } = &handler.source
        && let Some(client) = window.surface().client()
        && let Some(peer) = client.get_data::<ClientState>()
    {
        if let Some(ctx) = &peer.security_context
            && ctx.sandbox_engine.as_deref() == Some("flatpak")
            && let Some(id) = &ctx.app_id
        {
            return id == app_id;
        }
        if let Some(scope) = peer.app_scope.as_deref()
            && let Some(name) = scope
                .strip_prefix("app-flatpak-")
                .and_then(|s| s.strip_suffix(".scope"))
            && let Some((id, _)) = name.rsplit_once('-')
        {
            return id == app_id;
        }
    }
    handler.matches_window_id(&window.app_id)
}

impl App {
    pub(crate) fn poll_web_launches(&mut self) {
        while let Ok(launch) = self.compat.web.try_recv() {
            if self.locked || launch.time.elapsed() > Duration::from_secs(3) {
                continue;
            }
            // Do not resurrect another window if a visible instance already
            // handles the URL. Stack order selects the last raised instance.
            let mut candidate = None;
            for window in self
                .windows
                .iter()
                .rev()
                .filter(|w| w.listed() && matches_handler(&launch.handler, w))
            {
                if !window.minimized() {
                    candidate = None;
                    break;
                }
                candidate.get_or_insert(window.id);
            }
            if let Some(id) = candidate {
                self.apply_shell_command(ShellCommand::Activate { id });
            }
        }
    }
}
