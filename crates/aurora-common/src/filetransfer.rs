//! Cross-app portal file-transfer helpers (`application/vnd.portal.filetransfer`
//! and `org.aurora.DocumentPortal1.ShareDrop`).
//!
//! Security boundary:
//! - Drag sources (`aurora-files`, `aurora-shell` desktop) MUST only call
//!   [`export_portal_file_transfer`] after receiving `dnd_drop_performed`,
//!   never during hover.
//! - The compositor calls [`share_drop_for_app`] only after a validated drop
//!   onto a sandboxed `aurora-appd` client whose unforgeable `app_id` comes
//!   from `wp_security_context_v1` or its systemd app scope.

use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use anyhow::{Context, Result, bail};
use zbus::zvariant::{Fd, OwnedValue, Value};

/// Keep one persistent session D-Bus connection per process for
/// `org.freedesktop.portal.FileTransfer`. `xdg-document-portal` binds each
/// transfer key to the caller's D-Bus unique name and immediately revokes the
/// transfer if that connection drops before the receiver calls `RetrieveFiles`.
fn session_connection() -> Result<&'static zbus::blocking::Connection> {
    static CONN: OnceLock<zbus::blocking::Connection> = OnceLock::new();
    if let Some(conn) = CONN.get() {
        return Ok(conn);
    }
    let conn = zbus::blocking::Connection::session().context("connecting to session D-Bus")?;
    Ok(CONN.get_or_init(|| conn))
}

pub const DOCUMENTS_BUS_NAME: &str = "org.freedesktop.portal.Documents";
pub const DOCUMENTS_OBJECT_PATH: &str = "/org/freedesktop/portal/documents";
pub const FILE_TRANSFER_INTERFACE: &str = "org.freedesktop.portal.FileTransfer";

pub const AURORA_PORTAL_BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.aurora";
pub const AURORA_PORTAL_OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";
pub const AURORA_DOC_PORTAL_INTERFACE: &str = "org.aurora.DocumentPortal1";

/// Maximum file descriptors per D-Bus `AddFiles` message.
const MAX_FDS_PER_BATCH: usize = 16;

/// Export `paths` through `org.freedesktop.portal.FileTransfer` and return the
/// opaque transfer key that the receiver reads from `application/vnd.portal.filetransfer`.
///
/// Prefers the host's `org.freedesktop.portal.Documents` (`xdg-document-portal`,
/// which Flatpak apps such as Chromium and VS Code retrieve from directly).
/// Falls back to `aurora-portal`'s own `org.freedesktop.portal.FileTransfer`
/// interface when `xdg-document-portal` is absent (for example in isolated
/// headless sessions).
pub fn export_portal_file_transfer(paths: &[PathBuf]) -> Result<String> {
    if paths.is_empty() {
        bail!("no paths to export for portal file transfer");
    }
    let conn = session_connection()?;
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        let canonical =
            fs::canonicalize(path).with_context(|| format!("canonicalizing {}", path.display()))?;
        let meta = fs::symlink_metadata(&canonical)
            .with_context(|| format!("stat {}", canonical.display()))?;
        if !meta.is_file() && !meta.is_dir() {
            continue;
        }
        // Open O_RDONLY | O_CLOEXEC | O_NOFOLLOW (works for both files and
        // directories and pins the exact inode without following a last-hop
        // symlink swap).
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
            .open(&canonical)
            .with_context(|| format!("opening {}", canonical.display()))?;
        files.push(file);
    }
    if files.is_empty() {
        bail!("no exportable files or directories in drag selection");
    }

    let targets = [
        (DOCUMENTS_BUS_NAME, DOCUMENTS_OBJECT_PATH),
        (AURORA_PORTAL_BUS_NAME, AURORA_PORTAL_OBJECT_PATH),
    ];
    let mut last_err = None;
    for (bus_name, object_path) in targets {
        match export_via_bus(conn, bus_name, object_path, &files) {
            Ok(key) => return Ok(key),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("portal file transfer unavailable")))
}

fn export_via_bus(
    conn: &zbus::blocking::Connection,
    bus_name: &str,
    object_path: &str,
    files: &[fs::File],
) -> Result<String> {
    let proxy = zbus::blocking::Proxy::new(conn, bus_name, object_path, FILE_TRANSFER_INTERFACE)
        .with_context(|| format!("creating FileTransfer proxy on {bus_name}"))?;
    let mut start_opts: HashMap<&str, Value<'_>> = HashMap::new();
    start_opts.insert("writable", Value::from(false));
    start_opts.insert("autostop", Value::from(true));
    let key: String = proxy
        .call("StartTransfer", &(start_opts,))
        .with_context(|| format!("StartTransfer on {bus_name}"))?;
    let empty_opts: HashMap<&str, Value<'_>> = HashMap::new();
    for chunk in files.chunks(MAX_FDS_PER_BATCH) {
        let fds: Vec<Fd<'_>> = chunk.iter().map(Fd::from).collect();
        let _: () = proxy
            .call("AddFiles", &(&key, fds, &empty_opts))
            .with_context(|| format!("AddFiles on {bus_name}"))?;
    }
    Ok(key)
}

/// Ask `aurora-portal` to expose `paths` to the sandboxed `aurora-appd`
/// application `app_id` through its FUSE document portal (`/app/home/portal/`).
///
/// Returns the sandbox-internal `file:///app/home/portal/...` URIs (percent-encoded)
/// or plain `/app/home/portal/...` paths.
pub fn share_drop_for_app(app_id: &str, paths: &[PathBuf]) -> Result<Vec<String>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let conn = zbus::blocking::Connection::session().context("connecting to session D-Bus")?;
    let proxy = zbus::blocking::Proxy::new(
        &conn,
        AURORA_PORTAL_BUS_NAME,
        AURORA_PORTAL_OBJECT_PATH,
        AURORA_DOC_PORTAL_INTERFACE,
    )
    .context("creating DocumentPortal1 proxy")?;
    let path_strings: Vec<String> = paths
        .iter()
        .filter_map(|p| p.to_str().map(str::to_owned))
        .collect();
    if path_strings.is_empty() {
        return Ok(Vec::new());
    }
    let shared: Vec<String> = proxy
        .call("ShareDrop", &(app_id, path_strings))
        .context("calling DocumentPortal1.ShareDrop")?;
    Ok(shared)
}

/// Retrieve files for a `FileTransfer` key (used by integration tests and
/// portal helpers).
pub fn retrieve_portal_file_transfer(
    bus_name: &str,
    object_path: &str,
    key: &str,
) -> Result<Vec<String>> {
    let conn = zbus::blocking::Connection::session().context("connecting to session D-Bus")?;
    let proxy = zbus::blocking::Proxy::new(&conn, bus_name, object_path, FILE_TRANSFER_INTERFACE)
        .with_context(|| format!("creating FileTransfer proxy on {bus_name}"))?;
    let opts: HashMap<&str, OwnedValue> = HashMap::new();
    let files: Vec<String> = proxy
        .call("RetrieveFiles", &(key, opts))
        .with_context(|| format!("RetrieveFiles on {bus_name}"))?;
    Ok(files)
}

/// Format sandbox-internal `/app/home/portal/...` paths as RFC 2483 `text/uri-list`.
pub fn format_sandbox_uri_list(paths: &[String]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for path in paths {
        if path.starts_with("file://") {
            out.push_str(path);
            out.push_str("\r\n");
            continue;
        }
        out.push_str("file://");
        for &b in path.as_bytes() {
            if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
                out.push(char::from(b));
            } else {
                let _ = write!(out, "%{b:02X}");
            }
        }
        out.push_str("\r\n");
    }
    out
}

/// Format sandbox-internal `/app/home/portal/...` paths as `text/plain`.
pub fn format_sandbox_plain_paths(paths: &[String]) -> String {
    paths
        .iter()
        .map(|p| {
            p.strip_prefix("file://")
                .map(percent_decode_uri_path)
                .unwrap_or_else(|| p.clone())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn percent_decode_uri_path(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (
                char::from(bytes[i + 1]).to_digit(16),
                char::from(bytes[i + 2]).to_digit(16),
            )
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse a `text/uri-list` or newline-separated absolute path list into local paths.
pub fn parse_local_paths(mime: &str, text: &str) -> Vec<PathBuf> {
    let mut result = Vec::new();
    for line in text
        .lines()
        .map(|l| l.trim_end_matches('\r').trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        if let Some(rest) = line
            .get(..7)
            .filter(|p| p.eq_ignore_ascii_case("file://"))
            .map(|_| &line[7..])
        {
            let Some((host, path)) = rest.split_once('/') else {
                continue;
            };
            if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                continue;
            }
            let path = path.split(['?', '#']).next().unwrap_or("");
            if path.is_empty() {
                continue;
            }
            let decoded = percent_decode_uri_path(path);
            let pb = PathBuf::from(format!("/{decoded}"));
            if pb.is_absolute()
                && pb != Path::new("/")
                && !pb
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                result.push(pb);
            }
        } else if mime.starts_with("text/plain") {
            let pb = PathBuf::from(line);
            if pb.is_absolute()
                && pb != Path::new("/")
                && !pb
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                result.push(pb);
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_uri_formatting_encodes_spaces_and_cjk() {
        let paths = vec![
            "/app/home/portal/测试 文档.txt".to_string(),
            "/app/home/portal/hello#1.png".to_string(),
        ];
        let uris = format_sandbox_uri_list(&paths);
        assert!(
            uris.contains(
                "file:///app/home/portal/%E6%B5%8B%E8%AF%95%20%E6%96%87%E6%A1%A3.txt\r\n"
            )
        );
        assert!(uris.contains("file:///app/home/portal/hello%231.png\r\n"));
        let parsed = parse_local_paths("text/uri-list", &uris);
        assert_eq!(
            parsed,
            vec![
                PathBuf::from("/app/home/portal/测试 文档.txt"),
                PathBuf::from("/app/home/portal/hello#1.png"),
            ]
        );
    }
}
