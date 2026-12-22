//! Narrow D-Bus gatekeeper for sandboxed AppImage tray (`StatusNotifierItem`)
//! and media (`MPRIS`) access.
//!
//! `xdg-dbus-proxy` only matches dot-separated well-known name prefixes, so it
//! cannot allow `org.kde.StatusNotifierItem-<pid>-<seq>` (requested by older
//! Electron/Chromium clients such as Electron 8) without opening all of
//! `org.kde.*`. This gatekeeper keeps the `xdg-dbus-proxy` socket private to
//! `aurora-appd` and sits in front of it: every `org.freedesktop.DBus`
//! ownership request targeting `org.kde.*` is checked against
//! [`aurora_sni::is_sni_item_bus_name`] and rejected with `AccessDenied`
//! before it can ever reach the proxy or the session bus.

use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result};
use aurora_sni::is_sni_item_bus_name;

const MAX_DBUS_MESSAGE: usize = 16 * 1024 * 1024;
const MSG_TYPE_METHOD_CALL: u8 = 1;
const MSG_TYPE_ERROR: u8 = 3;

/// Active Unix-socket gatekeeper forwarding to a private `xdg-dbus-proxy`.
pub struct SniBusGate {
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    accept_thread: Option<thread::JoinHandle<()>>,
}

impl SniBusGate {
    /// Listen on `client_socket` (bound into the sandbox at `/run/app/bus`)
    /// and forward validated traffic to `upstream_socket` (the private
    /// `xdg-dbus-proxy` socket outside the sandbox).
    pub fn start(client_socket: PathBuf, upstream_socket: PathBuf) -> Result<Self> {
        let _ = fs::remove_file(&client_socket);
        let listener = UnixListener::bind(&client_socket)
            .with_context(|| format!("binding SNI bus gate at {}", client_socket.display()))?;
        let _ = fs::set_permissions(&client_socket, fs::Permissions::from_mode(0o600));
        listener
            .set_nonblocking(true)
            .context("setting SNI bus gate non-blocking")?;

        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let handle = thread::Builder::new()
            .name("aurora-sni-gate".to_string())
            .spawn(move || accept_loop(listener, upstream_socket, thread_stop))
            .context("starting SNI bus gate thread")?;

        Ok(Self {
            socket: client_socket,
            stop,
            accept_thread: Some(handle),
        })
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Poke the listener so it exits promptly even if sleeping.
        let _ = UnixStream::connect(&self.socket);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_file(&self.socket);
    }
}

impl Drop for SniBusGate {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept_loop(listener: UnixListener, upstream_socket: PathBuf, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((client, _)) => {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let upstream = upstream_socket.clone();
                let _ = thread::Builder::new()
                    .name("aurora-sni-conn".to_string())
                    .spawn(move || {
                        let _ = bridge_connection(client, &upstream);
                    });
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break,
        }
    }
}

fn bridge_connection(mut client: UnixStream, upstream_socket: &Path) -> io::Result<()> {
    client.set_nonblocking(false)?;
    let mut upstream = UnixStream::connect(upstream_socket)?;
    upstream.set_nonblocking(false)?;

    let mut client_write_for_server = client.try_clone()?;
    let mut upstream_read = upstream.try_clone()?;

    // Server -> Client: forward verbatim.
    let server_to_client = thread::spawn(move || {
        let mut buf = [0u8; 16384];
        loop {
            match upstream_read.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if client_write_for_server.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = client_write_for_server.shutdown(std::net::Shutdown::Write);
    });

    // Client -> Server: pass SASL handshake, then inspect D-Bus binary frames.
    let mut pending = forward_sasl_handshake(&mut client, &mut upstream)?;
    let mut read_buf = [0u8; 16384];
    let mut error_serial: u32 = 0x7000_0000;

    loop {
        while let Some(msg_len) = dbus_message_len(&pending)? {
            let message: Vec<u8> = pending.drain(..msg_len).collect();
            if let Some(denied) = check_disallowed_kde_request(&message) {
                error_serial = error_serial.wrapping_add(1);
                let reply = build_access_denied_error(error_serial, denied.serial, &denied.name);
                client.write_all(&reply)?;
            } else {
                upstream.write_all(&message)?;
            }
        }
        let n = client.read(&mut read_buf)?;
        if n == 0 {
            break;
        }
        pending.extend_from_slice(&read_buf[..n]);
    }

    let _ = upstream.shutdown(std::net::Shutdown::Write);
    let _ = server_to_client.join();
    Ok(())
}

/// Forward the D-Bus SASL text preamble (`\0` + lines up to `BEGIN\r\n`) and
/// return any already-read binary bytes that arrived after `BEGIN\r\n`.
fn forward_sasl_handshake(
    client: &mut UnixStream,
    upstream: &mut UnixStream,
) -> io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(256);
    let mut chunk = [0u8; 1024];
    let mut sent_nul = false;

    loop {
        if !sent_nul && !buf.is_empty() {
            if buf[0] == 0 {
                upstream.write_all(&[0])?;
                buf.drain(..1);
            }
            sent_nul = true;
        }

        if sent_nul {
            while let Some(pos) = find_crlf(&buf) {
                let line: Vec<u8> = buf.drain(..pos + 2).collect();
                // Do not allow FD negotiation through the byte-stream gate; SNI and
                // MPRIS never pass Unix FDs.
                if line
                    .strip_suffix(b"\r\n")
                    .is_some_and(|s| s.eq_ignore_ascii_case(b"NEGOTIATE_UNIX_FD"))
                {
                    client.write_all(b"ERROR \"Unix FD passing disabled on tray gate\"\r\n")?;
                    continue;
                }
                upstream.write_all(&line)?;
                if line
                    .strip_suffix(b"\r\n")
                    .is_some_and(|s| s.eq_ignore_ascii_case(b"BEGIN"))
                {
                    return Ok(buf);
                }
            }
        }

        let n = client.read(&mut chunk)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "EOF during D-Bus SASL handshake",
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > 16384 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "oversized D-Bus SASL handshake",
            ));
        }
    }
}

fn find_crlf(bytes: &[u8]) -> Option<usize> {
    bytes.windows(2).position(|w| w == b"\r\n")
}

/// Return the total byte length of the D-Bus message at the start of `buf`,
/// or `Ok(None)` if more bytes are needed.
fn dbus_message_len(buf: &[u8]) -> io::Result<Option<usize>> {
    if buf.len() < 16 {
        return Ok(None);
    }
    let le = match buf[0] {
        b'l' => true,
        b'B' => false,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid D-Bus endian marker",
            ));
        }
    };
    let body_len = read_u32(&buf[4..8], le) as usize;
    let fields_len = read_u32(&buf[12..16], le) as usize;
    let body_offset = align8(16usize.saturating_add(fields_len));
    let total = body_offset.saturating_add(body_len);
    if total > MAX_DBUS_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "D-Bus message exceeds limit",
        ));
    }
    if buf.len() < total {
        return Ok(None);
    }
    Ok(Some(total))
}

struct DeniedRequest {
    serial: u32,
    name: String,
}

/// Inspect a complete D-Bus message and flag disallowed `org.kde.*` bus-name
/// requests (anything other than `org.kde.StatusNotifierItem-<pid>-<seq>`).
fn check_disallowed_kde_request(msg: &[u8]) -> Option<DeniedRequest> {
    if msg.len() < 16 || msg[1] != MSG_TYPE_METHOD_CALL {
        return None;
    }
    let le = msg[0] == b'l';
    let body_len = read_u32(&msg[4..8], le) as usize;
    let serial = read_u32(&msg[8..12], le);
    let fields_len = read_u32(&msg[12..16], le) as usize;
    let fields_end = 16usize.checked_add(fields_len)?;
    let body_offset = align8(fields_end);
    if body_offset > msg.len() || body_offset + body_len > msg.len() {
        return None;
    }

    let member = extract_member_header(&msg[16..fields_end], le)?;
    if !matches!(
        member.as_str(),
        "RequestName" | "ReleaseName" | "StartServiceByName"
    ) {
        return None;
    }

    let arg0 = read_dbus_string(&msg[body_offset..body_offset + body_len], le)?;
    if arg0.starts_with("org.kde.") && !is_sni_item_bus_name(&arg0) {
        return Some(DeniedRequest { serial, name: arg0 });
    }
    None
}

fn extract_member_header(fields: &[u8], le: bool) -> Option<String> {
    let mut pos = 0usize;
    while pos < fields.len() {
        // Array element `(yv)` starts at 8-byte alignment relative to message start
        // (16 is already 8-byte aligned).
        pos = align8(pos);
        if pos >= fields.len() {
            break;
        }
        let code = fields[pos];
        pos += 1;
        if pos >= fields.len() {
            return None;
        }
        let sig_len = fields[pos] as usize;
        pos += 1;
        if pos + sig_len + 1 > fields.len() {
            return None;
        }
        let sig = &fields[pos..pos + sig_len];
        pos += sig_len + 1; // skip NUL

        match sig {
            b"s" | b"o" => {
                pos = align4(pos);
                if pos + 4 > fields.len() {
                    return None;
                }
                let slen = read_u32(&fields[pos..pos + 4], le) as usize;
                pos += 4;
                if pos + slen + 1 > fields.len() {
                    return None;
                }
                if code == 3 {
                    return std::str::from_utf8(&fields[pos..pos + slen])
                        .ok()
                        .map(str::to_string);
                }
                pos += slen + 1;
            }
            b"g" => {
                if pos >= fields.len() {
                    return None;
                }
                let glen = fields[pos] as usize;
                pos += 1 + glen + 1;
            }
            b"u" => {
                pos = align4(pos);
                pos += 4;
            }
            _ => return None,
        }
    }
    None
}

fn read_dbus_string(body: &[u8], le: bool) -> Option<String> {
    if body.len() < 4 {
        return None;
    }
    let len = read_u32(&body[0..4], le) as usize;
    if 4 + len > body.len() {
        return None;
    }
    std::str::from_utf8(&body[4..4 + len])
        .ok()
        .map(str::to_string)
}

/// Synthesize a minimal little-endian D-Bus `ERROR` reply (`AccessDenied`).
fn build_access_denied_error(serial: u32, reply_serial: u32, denied_name: &str) -> Vec<u8> {
    let error_name = b"org.freedesktop.DBus.Error.AccessDenied";
    let body_text = format!("Aurora sandbox denied RequestName for {denied_name}");
    let mut body = Vec::with_capacity(4 + body_text.len() + 1);
    body.extend_from_slice(&(body_text.len() as u32).to_le_bytes());
    body.extend_from_slice(body_text.as_bytes());
    body.push(0);

    // Field 4: ERROR_NAME (s)
    let mut fields = vec![4u8, 1u8, b's', 0u8];
    pad_to(&mut fields, 4);
    fields.extend_from_slice(&(error_name.len() as u32).to_le_bytes());
    fields.extend_from_slice(error_name);
    fields.push(0u8);
    // Field 5: REPLY_SERIAL (u)
    pad_to(&mut fields, 8);
    fields.push(5u8);
    fields.push(1u8);
    fields.push(b'u');
    fields.push(0u8);
    pad_to(&mut fields, 4);
    fields.extend_from_slice(&reply_serial.to_le_bytes());
    // Field 8: SIGNATURE (g) = "s"
    pad_to(&mut fields, 8);
    fields.push(8u8);
    fields.push(1u8);
    fields.push(b'g');
    fields.push(0u8);
    fields.push(1u8);
    fields.push(b's');
    fields.push(0u8);

    let fields_len = fields.len() as u32;
    let mut msg = Vec::with_capacity(16 + align8(fields.len()) + body.len());
    msg.push(b'l');
    msg.push(MSG_TYPE_ERROR);
    msg.push(0);
    msg.push(1);
    msg.extend_from_slice(&(body.len() as u32).to_le_bytes());
    msg.extend_from_slice(&serial.to_le_bytes());
    msg.extend_from_slice(&fields_len.to_le_bytes());
    msg.extend_from_slice(&fields);
    pad_to(&mut msg, 8);
    msg.extend_from_slice(&body);
    msg
}

fn read_u32(bytes: &[u8], le: bool) -> u32 {
    let arr: [u8; 4] = [bytes[0], bytes[1], bytes[2], bytes[3]];
    if le {
        u32::from_le_bytes(arr)
    } else {
        u32::from_be_bytes(arr)
    }
}

fn align4(n: usize) -> usize {
    (n + 3) & !3
}

fn align8(n: usize) -> usize {
    (n + 7) & !7
}

fn pad_to(buf: &mut Vec<u8>, align: usize) {
    while !buf.len().is_multiple_of(align) {
        buf.push(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_request_name_call(serial: u32, name: &str) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&(name.len() as u32).to_le_bytes());
        body.extend_from_slice(name.as_bytes());
        body.push(0);
        pad_to(&mut body, 4);
        body.extend_from_slice(&0u32.to_le_bytes());

        // Field 3: MEMBER = "RequestName"
        let mut fields = vec![3u8, 1u8, b's', 0u8];
        pad_to(&mut fields, 4);
        let member = b"RequestName";
        fields.extend_from_slice(&(member.len() as u32).to_le_bytes());
        fields.extend_from_slice(member);
        fields.push(0u8);

        let mut msg = Vec::new();
        msg.extend_from_slice(&[b'l', MSG_TYPE_METHOD_CALL, 0, 1]);
        msg.extend_from_slice(&(body.len() as u32).to_le_bytes());
        msg.extend_from_slice(&serial.to_le_bytes());
        msg.extend_from_slice(&(fields.len() as u32).to_le_bytes());
        msg.extend_from_slice(&fields);
        pad_to(&mut msg, 8);
        msg.extend_from_slice(&body);
        msg
    }

    #[test]
    fn permits_only_strict_sni_item_names_under_org_kde() {
        let allowed = build_request_name_call(7, "org.kde.StatusNotifierItem-740462-1");
        assert_eq!(dbus_message_len(&allowed).unwrap(), Some(allowed.len()));
        assert!(check_disallowed_kde_request(&allowed).is_none());

        let allowed_mpris = build_request_name_call(8, "org.mpris.MediaPlayer2.chromium.instance3");
        assert!(check_disallowed_kde_request(&allowed_mpris).is_none());

        let denied_watcher = build_request_name_call(9, "org.kde.StatusNotifierWatcher");
        let denied = check_disallowed_kde_request(&denied_watcher).expect("watcher must be denied");
        assert_eq!(denied.serial, 9);
        assert_eq!(denied.name, "org.kde.StatusNotifierWatcher");

        let denied_wallet = build_request_name_call(10, "org.kde.kwalletd5");
        assert!(check_disallowed_kde_request(&denied_wallet).is_some());
    }

    #[test]
    fn synthesized_error_message_has_valid_framing() {
        let err = build_access_denied_error(100, 9, "org.kde.StatusNotifierWatcher");
        assert_eq!(dbus_message_len(&err).unwrap(), Some(err.len()));
        assert_eq!(err[1], MSG_TYPE_ERROR);
    }
}
