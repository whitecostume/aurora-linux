//! Narrow D-Bus gatekeeper for sandboxed AppImage and Flatpak tray
//! (`StatusNotifierItem`) and media (`MPRIS`) access.
//!
//! `xdg-dbus-proxy` only matches dot-separated well-known name prefixes, so it
//! cannot allow `org.kde.StatusNotifierItem-<pid>-<seq>` (requested by
//! Electron/Chromium and Qt clients) without opening all of `org.kde.*` (which
//! in `xdg-dbus-proxy` implies `own`, `talk`, and `see` for every `org.kde.*`
//! service). This gatekeeper sits on the session bus socket used by the
//! sandboxed proxy:
//!
//! - Every `org.freedesktop.DBus` ownership/activation request targeting
//!   `org.kde.*` is permitted only for [`aurora_sni::is_sni_item_bus_name`] or
//!   the app's own `org.kde.<app>` identifier.
//! - Every direct method call targeting an `org.kde.*` destination is
//!   permitted only for `org.kde.StatusNotifierWatcher`, valid
//!   `StatusNotifierItem` names, the app's own identifier, or names explicitly
//!   granted in `policy.dbus_talk`.
//! - Everything else under `org.kde.*` is rejected with `AccessDenied` before
//!   it can reach the session bus.
//! - Unix file descriptors (`NEGOTIATE_UNIX_FD` / `SCM_RIGHTS`) are forwarded
//!   transparently in both directions so Flatpak and AppImage portals
//!   (`OpenURI`, `FileChooser`, `ScreenCast`, `Secret`) keep working.

use std::{
    collections::VecDeque,
    fs,
    io::{self, Write},
    mem::size_of,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result};
use aurora_sni::{WATCHER_NAME, is_sni_item_bus_name};

const MAX_DBUS_MESSAGE: usize = 16 * 1024 * 1024;
const MSG_TYPE_METHOD_CALL: u8 = 1;
const MSG_TYPE_ERROR: u8 = 3;
const MAX_FDS_PER_MSG: usize = 32;

/// Per-launch filtering policy for [`SniBusGate`].
#[derive(Clone, Debug, Default)]
pub struct SniGatePolicy {
    /// The sandboxed application's own reverse-DNS identifier (for example
    /// `org.kde.okular`). If it begins with `org.kde.`, the application keeps
    /// ownership and talk access to `<app_id>` and `<app_id>.*`.
    pub app_id: Option<String>,
    /// Additional well-known names explicitly permitted for talk by policy.
    pub extra_talk: Vec<String>,
    /// AppImages without general portal access can only open web links
    /// after the same launch was approved for networking.
    pub web_access: Option<Arc<AtomicBool>>,
}

/// Active Unix-socket gatekeeper forwarding to an upstream D-Bus socket.
pub struct SniBusGate {
    socket: PathBuf,
    web_access: Option<Arc<AtomicBool>>,
    stop: Arc<AtomicBool>,
    accept_thread: Option<thread::JoinHandle<()>>,
}

impl SniBusGate {
    /// Listen on `client_socket` and forward validated traffic (including
    /// `SCM_RIGHTS` file descriptors) to `upstream_socket`.
    pub fn start(
        client_socket: PathBuf,
        upstream_socket: PathBuf,
        policy: SniGatePolicy,
    ) -> Result<Self> {
        let _ = fs::remove_file(&client_socket);
        let listener = UnixListener::bind(&client_socket)
            .with_context(|| format!("binding SNI bus gate at {}", client_socket.display()))?;
        let _ = fs::set_permissions(&client_socket, fs::Permissions::from_mode(0o600));
        listener
            .set_nonblocking(true)
            .context("setting SNI bus gate non-blocking")?;

        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let web_access = policy.web_access.clone();
        let policy = Arc::new(policy);
        let handle = thread::Builder::new()
            .name("aurora-sni-gate".to_string())
            .spawn(move || accept_loop(listener, upstream_socket, policy, thread_stop))
            .context("starting SNI bus gate thread")?;

        Ok(Self {
            socket: client_socket,
            web_access,
            stop,
            accept_thread: Some(handle),
        })
    }

    pub fn allow_web_links(&self) {
        if let Some(access) = &self.web_access {
            access.store(true, Ordering::Release);
        }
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

/// Extract the filesystem socket path from a `DBUS_SESSION_BUS_ADDRESS` string
/// (for example `unix:path=/run/user/1000/bus,guid=...`).
pub fn parse_unix_session_bus_path(address: &str) -> Option<PathBuf> {
    for entry in address.split(';') {
        let Some(rest) = entry.trim().strip_prefix("unix:") else {
            continue;
        };
        for param in rest.split(',') {
            if let Some(raw) = param.strip_prefix("path=") {
                let decoded = percent_decode(raw)?;
                if !decoded.is_empty() {
                    return Some(PathBuf::from(decoded));
                }
            }
        }
    }
    None
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            let byte = u8::from_str_radix(hex, 16).ok()?;
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn accept_loop(
    listener: UnixListener,
    upstream_socket: PathBuf,
    policy: Arc<SniGatePolicy>,
    stop: Arc<AtomicBool>,
) {
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((client, _)) => {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let upstream = upstream_socket.clone();
                let conn_policy = Arc::clone(&policy);
                let _ = thread::Builder::new()
                    .name("aurora-sni-conn".to_string())
                    .spawn(move || {
                        let _ = bridge_connection(client, &upstream, &conn_policy);
                    });
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break,
        }
    }
}

fn bridge_connection(
    client: UnixStream,
    upstream_socket: &Path,
    policy: &SniGatePolicy,
) -> io::Result<()> {
    client.set_nonblocking(false)?;
    let upstream = UnixStream::connect(upstream_socket)?;
    upstream.set_nonblocking(false)?;

    let client_writer = Arc::new(Mutex::new(client.try_clone()?));
    let client_writer_for_server = Arc::clone(&client_writer);
    let upstream_read = upstream.try_clone()?;

    // Server -> Client: forward bytes and SCM_RIGHTS FDs verbatim.
    let server_to_client = thread::spawn(move || {
        let mut buf = [0u8; 16384];
        loop {
            match recv_with_fds(&upstream_read, &mut buf) {
                Ok((0, _)) | Err(_) => break,
                Ok((n, fds)) => {
                    let guard = client_writer_for_server
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if send_all_with_fds(&guard, &buf[..n], &fds).is_err() {
                        break;
                    }
                }
            }
        }
        let guard = client_writer_for_server
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _ = guard.shutdown(std::net::Shutdown::Write);
    });

    // Client -> Server: pass SASL handshake, then inspect D-Bus binary frames.
    let (mut pending, mut pending_fds) = forward_sasl_handshake(&client, &upstream)?;
    let mut read_buf = [0u8; 16384];
    let mut error_serial: u32 = 0x7000_0000;

    loop {
        while let Some(msg_len) = dbus_message_len(&pending)? {
            let message: Vec<u8> = pending.drain(..msg_len).collect();
            let header = parse_header_info(&message);
            let fd_count = header
                .as_ref()
                .map_or(0, |info| info.unix_fds as usize)
                .min(pending_fds.len());
            let msg_fds: Vec<OwnedFd> = pending_fds.drain(..fd_count).collect();

            if let Some(denied) = check_disallowed_message(&message, header.as_ref(), policy) {
                // Dropping `msg_fds` closes any attached descriptors cleanly.
                drop(msg_fds);
                error_serial = error_serial.wrapping_add(1);
                let reply = build_access_denied_error(error_serial, denied.serial, &denied.reason);
                let guard = client_writer.lock().unwrap_or_else(|e| e.into_inner());
                send_all_with_fds(&guard, &reply, &[])?;
            } else {
                send_all_with_fds(&upstream, &message, &msg_fds)?;
            }
        }
        let (n, fds) = recv_with_fds(&client, &mut read_buf)?;
        if n == 0 {
            break;
        }
        pending.extend_from_slice(&read_buf[..n]);
        pending_fds.extend(fds);
    }

    let _ = upstream.shutdown(std::net::Shutdown::Write);
    let _ = server_to_client.join();
    Ok(())
}

/// Forward the D-Bus SASL text preamble (`\0` + lines up to `BEGIN\r\n`) and
/// return any already-read binary bytes and FDs that arrived after `BEGIN\r\n`.
fn forward_sasl_handshake(
    client: &UnixStream,
    upstream: &UnixStream,
) -> io::Result<(Vec<u8>, VecDeque<OwnedFd>)> {
    let mut buf = Vec::with_capacity(256);
    let mut fds = VecDeque::new();
    let mut chunk = [0u8; 1024];
    let mut sent_nul = false;
    let mut upstream_writer = upstream;

    loop {
        if !sent_nul && !buf.is_empty() {
            if buf[0] == 0 {
                upstream_writer.write_all(&[0])?;
                buf.drain(..1);
            }
            sent_nul = true;
        }

        if sent_nul {
            while let Some(pos) = find_crlf(&buf) {
                let line: Vec<u8> = buf.drain(..pos + 2).collect();
                upstream_writer.write_all(&line)?;
                if line
                    .strip_suffix(b"\r\n")
                    .is_some_and(|s| s.eq_ignore_ascii_case(b"BEGIN"))
                {
                    return Ok((buf, fds));
                }
            }
        }

        let (n, received_fds) = recv_with_fds(client, &mut chunk)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "EOF during D-Bus SASL handshake",
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
        fds.extend(received_fds);
        if buf.len() > 16384 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "oversized D-Bus SASL handshake",
            ));
        }
    }
}

fn recv_with_fds(stream: &UnixStream, buf: &mut [u8]) -> io::Result<(usize, Vec<OwnedFd>)> {
    let cmsg_space =
        unsafe { libc::CMSG_SPACE((MAX_FDS_PER_MSG * size_of::<RawFd>()) as u32) as usize };
    let mut cmsg_buf = vec![0u64; cmsg_space.div_ceil(size_of::<u64>())];
    let mut iov = libc::iovec {
        iov_base: buf.as_mut_ptr().cast(),
        iov_len: buf.len(),
    };
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cmsg_buf.as_mut_ptr().cast();
    msg.msg_controllen = cmsg_space;

    let n = loop {
        let rc = unsafe { libc::recvmsg(stream.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC) };
        if rc < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        break rc as usize;
    };

    let mut fds = Vec::new();
    let mut cmsg = unsafe { libc::CMSG_FIRSTHDR(&msg) };
    while !cmsg.is_null() {
        let hdr = unsafe { &*cmsg };
        if hdr.cmsg_level == libc::SOL_SOCKET && hdr.cmsg_type == libc::SCM_RIGHTS {
            let data = unsafe { libc::CMSG_DATA(cmsg) };
            let header_offset = (data as usize).saturating_sub(cmsg as usize);
            let payload_len = (hdr.cmsg_len as usize).saturating_sub(header_offset);
            let count = payload_len / size_of::<RawFd>();
            for i in 0..count {
                let raw = unsafe { ptr::read_unaligned(data.cast::<RawFd>().add(i)) };
                if raw >= 0 {
                    // SAFETY: kernel just created this descriptor with MSG_CMSG_CLOEXEC.
                    fds.push(unsafe { OwnedFd::from_raw_fd(raw) });
                }
            }
        }
        cmsg = unsafe { libc::CMSG_NXTHDR(&msg, cmsg) };
    }

    Ok((n, fds))
}

fn send_all_with_fds(stream: &UnixStream, mut bytes: &[u8], fds: &[OwnedFd]) -> io::Result<()> {
    let mut first = true;
    while !bytes.is_empty() {
        let attach_fds = first && !fds.is_empty();
        let mut cmsg_buf = if attach_fds {
            let space = unsafe { libc::CMSG_SPACE((fds.len() * size_of::<RawFd>()) as u32) };
            vec![0u64; (space as usize).div_ceil(size_of::<u64>())]
        } else {
            Vec::new()
        };

        let mut iov = libc::iovec {
            iov_base: bytes.as_ptr().cast_mut().cast(),
            iov_len: bytes.len(),
        };
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;

        if attach_fds {
            let raw_fds: Vec<RawFd> = fds.iter().map(AsRawFd::as_raw_fd).collect();
            let payload_bytes = raw_fds.len() * size_of::<RawFd>();
            msg.msg_control = cmsg_buf.as_mut_ptr().cast();
            msg.msg_controllen = unsafe { libc::CMSG_SPACE(payload_bytes as u32) as usize };
            let cmsg = unsafe { libc::CMSG_FIRSTHDR(&msg) };
            unsafe {
                (*cmsg).cmsg_level = libc::SOL_SOCKET;
                (*cmsg).cmsg_type = libc::SCM_RIGHTS;
                (*cmsg).cmsg_len = libc::CMSG_LEN(payload_bytes as u32) as usize;
                let data = libc::CMSG_DATA(cmsg);
                ptr::copy_nonoverlapping(raw_fds.as_ptr().cast::<u8>(), data, payload_bytes);
            }
        }

        let n = loop {
            let rc = unsafe { libc::sendmsg(stream.as_raw_fd(), &msg, libc::MSG_NOSIGNAL) };
            if rc < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            if rc == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "sendmsg wrote zero bytes",
                ));
            }
            break rc as usize;
        };

        bytes = &bytes[n..];
        first = false;
    }
    Ok(())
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

#[derive(Debug, Default)]
struct HeaderInfo {
    member: Option<String>,
    destination: Option<String>,
    unix_fds: u32,
}

fn parse_header_info(msg: &[u8]) -> Option<HeaderInfo> {
    if msg.len() < 16 {
        return None;
    }
    let le = msg[0] == b'l';
    let fields_len = read_u32(&msg[12..16], le) as usize;
    let fields_end = 16usize.checked_add(fields_len)?;
    if fields_end > msg.len() {
        return None;
    }
    let fields = &msg[16..fields_end];
    let mut info = HeaderInfo::default();
    let mut pos = 0usize;
    while pos < fields.len() {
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
        pos += sig_len + 1;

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
                if (code == 3 || code == 6)
                    && let Ok(value) = std::str::from_utf8(&fields[pos..pos + slen])
                {
                    if code == 3 {
                        info.member = Some(value.to_string());
                    } else {
                        info.destination = Some(value.to_string());
                    }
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
                if pos + 4 > fields.len() {
                    return None;
                }
                let val = read_u32(&fields[pos..pos + 4], le);
                if code == 9 {
                    info.unix_fds = val;
                }
                pos += 4;
            }
            _ => return None,
        }
    }
    Some(info)
}

#[derive(Debug, PartialEq, Eq)]
struct DeniedRequest {
    serial: u32,
    name: String,
    reason: String,
}

/// System/desktop/IME/wallet/tray services under `org.kde.*` that an ordinary
/// sandboxed application must never be allowed to claim via its own `desktop_id`.
fn is_reserved_kde_service(id: &str) -> bool {
    let Some(tail) = id.strip_prefix("org.kde.") else {
        return false;
    };
    let head = tail.split(['.', '-']).next().unwrap_or("");
    let lower = head.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "" | "statusnotifierwatcher"
            | "statusnotifierhost"
            | "statusnotifieritem"
            | "impanel"
            | "impanel2"
            | "kwalletd"
            | "kwalletd5"
            | "kwalletd6"
            | "plasmashell"
            | "kwin"
            | "kded"
            | "kded5"
            | "kded6"
            | "kglobalaccel"
            | "klauncher"
            | "ksplash"
            | "shutdown"
            | "logoutprompt"
            | "solid"
            | "activitymanager"
            | "screensaver"
            | "klipper"
    )
}

fn is_own_app_bus_name(name: &str, app_id: Option<&str>) -> bool {
    app_id.is_some_and(|id| {
        !id.is_empty()
            && id.split('.').count() >= 3
            && !is_reserved_kde_service(id)
            && (name == id
                || name.strip_prefix(id).is_some_and(|rest| {
                    rest.starts_with('.')
                        || rest.strip_prefix('-').is_some_and(|pid| {
                            !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())
                        })
                }))
    })
}

/// Apply launch-specific web access and KDE name restrictions.
fn check_disallowed_message(
    msg: &[u8],
    header: Option<&HeaderInfo>,
    policy: &SniGatePolicy,
) -> Option<DeniedRequest> {
    if msg.len() < 16 || msg[1] != MSG_TYPE_METHOD_CALL {
        return None;
    }
    let le = msg[0] == b'l';
    if let Some(access) = &policy.web_access
        && (header.is_none() || header.and_then(|h| h.member.as_deref()) == Some("OpenURI"))
        && !(access.load(Ordering::Acquire) && web_request(msg))
    {
        return Some(DeniedRequest {
            serial: read_u32(&msg[8..12], le),
            name: "OpenURI".into(),
            reason: "Web links require network access and an HTTP(S) URL".into(),
        });
    }
    let header = header?;
    let body_len = read_u32(&msg[4..8], le) as usize;
    let serial = read_u32(&msg[8..12], le);
    let fields_len = read_u32(&msg[12..16], le) as usize;
    let fields_end = 16usize.checked_add(fields_len)?;
    let body_offset = align8(fields_end);
    if body_offset > msg.len() || body_offset + body_len > msg.len() {
        return None;
    }

    // 1) Block direct method calls to any `org.kde.*` destination other than
    //    StatusNotifierWatcher, StatusNotifierItem, the app's own bus name, or
    //    an explicitly allowed policy.dbus_talk entry.
    if let Some(dest) = header.destination.as_deref()
        && dest.starts_with("org.kde.")
    {
        let allowed = dest == WATCHER_NAME
            || is_sni_item_bus_name(dest)
            || is_own_app_bus_name(dest, policy.app_id.as_deref())
            || policy.extra_talk.iter().any(|name| name == dest);
        if !allowed {
            return Some(DeniedRequest {
                serial,
                name: dest.to_string(),
                reason: format!("Aurora sandbox denied D-Bus call to {dest}"),
            });
        }
    }

    // 2) Block bus-name ownership/activation requests for any `org.kde.*` name
    //    other than `org.kde.StatusNotifierItem-<pid>-<seq>` or the app's own
    //    bus name.
    let member = header.member.as_deref()?;
    if !matches!(member, "RequestName" | "ReleaseName" | "StartServiceByName") {
        return None;
    }
    if header
        .destination
        .as_deref()
        .is_some_and(|dest| dest != "org.freedesktop.DBus")
    {
        return None;
    }

    let arg0 = read_dbus_string(&msg[body_offset..body_offset + body_len], le)?;
    if arg0.starts_with("org.kde.")
        && !is_sni_item_bus_name(&arg0)
        && !is_own_app_bus_name(&arg0, policy.app_id.as_deref())
    {
        return Some(DeniedRequest {
            serial,
            reason: format!("Aurora sandbox denied {member} for {arg0}"),
            name: arg0,
        });
    }
    None
}

/// Inspect the decoded arguments even when addressed to a unique bus
/// name. The upstream proxy restricts the interface, member and object path.
fn web_request(msg: &[u8]) -> bool {
    let Ok(call) = gio::DBusMessage::from_blob(msg, gio::DBusCapabilityFlags::NONE) else {
        return false;
    };
    call.member().as_deref() == Some("OpenURI")
        && call.body().is_some_and(|body| {
            body.type_().as_str() == "(ssa{sv})" && body.child_value(1).str().is_some_and(web_url)
        })
}

pub fn web_url(raw: &str) -> bool {
    use gio::glib::{Uri, UriFlags};
    raw.len() <= 65536
        && !raw.chars().any(char::is_control)
        && Uri::parse(raw, UriFlags::NONE).is_ok_and(|u| {
            matches!(u.scheme().as_str(), "http" | "https")
                && u.host().is_some_and(|host| !host.is_empty())
        })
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
fn build_access_denied_error(serial: u32, reply_serial: u32, body_text: &str) -> Vec<u8> {
    let error_name = b"org.freedesktop.DBus.Error.AccessDenied";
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
    use std::io::Read;

    fn append_string_field(fields: &mut Vec<u8>, code: u8, value: &str) {
        pad_to(fields, 8);
        fields.push(code);
        fields.push(1u8);
        fields.push(b's');
        fields.push(0u8);
        pad_to(fields, 4);
        fields.extend_from_slice(&(value.len() as u32).to_le_bytes());
        fields.extend_from_slice(value.as_bytes());
        fields.push(0u8);
    }

    fn append_u32_field(fields: &mut Vec<u8>, code: u8, value: u32) {
        pad_to(fields, 8);
        fields.push(code);
        fields.push(1u8);
        fields.push(b'u');
        fields.push(0u8);
        pad_to(fields, 4);
        fields.extend_from_slice(&value.to_le_bytes());
    }

    fn build_method_call(
        serial: u32,
        dest: Option<&str>,
        member: &str,
        body: Vec<u8>,
        unix_fds: u32,
    ) -> Vec<u8> {
        let mut fields = Vec::new();
        append_string_field(&mut fields, 3, member);
        if let Some(dest) = dest {
            append_string_field(&mut fields, 6, dest);
        }
        if unix_fds > 0 {
            append_u32_field(&mut fields, 9, unix_fds);
        }

        let mut msg = vec![b'l', MSG_TYPE_METHOD_CALL, 0, 1];
        msg.extend_from_slice(&(body.len() as u32).to_le_bytes());
        msg.extend_from_slice(&serial.to_le_bytes());
        msg.extend_from_slice(&(fields.len() as u32).to_le_bytes());
        msg.extend_from_slice(&fields);
        pad_to(&mut msg, 8);
        msg.extend_from_slice(&body);
        msg
    }

    fn build_request_name_call(serial: u32, name: &str) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&(name.len() as u32).to_le_bytes());
        body.extend_from_slice(name.as_bytes());
        body.push(0);
        pad_to(&mut body, 4);
        body.extend_from_slice(&0u32.to_le_bytes());
        build_method_call(serial, Some("org.freedesktop.DBus"), "RequestName", body, 0)
    }

    #[test]
    fn only_absolute_web_links_reach_the_browser() {
        for raw in [
            "https://example.invalid/a?x=1&y=2#section",
            "http://example.invalid",
        ] {
            assert!(web_url(raw));
        }
        for raw in [
            "file:///tmp/demo",
            "javascript:alert(1)",
            "https:///broken",
            "https://",
            "https://example.invalid/\nfile",
            "relative/path",
            "mailto:person@example.invalid",
        ] {
            assert!(!web_url(raw));
        }
    }

    #[test]
    fn permits_only_strict_sni_item_names_under_org_kde() {
        let policy = SniGatePolicy {
            app_id: Some("com.qq.QQ".to_string()),
            extra_talk: Vec::new(),
            web_access: None,
        };

        let allowed = build_request_name_call(7, "org.kde.StatusNotifierItem-1234-1");
        assert_eq!(dbus_message_len(&allowed).unwrap(), Some(allowed.len()));
        assert!(
            check_disallowed_message(&allowed, parse_header_info(&allowed).as_ref(), &policy)
                .is_none()
        );

        let allowed_mpris = build_request_name_call(8, "org.mpris.MediaPlayer2.qqmusic");
        assert!(
            check_disallowed_message(
                &allowed_mpris,
                parse_header_info(&allowed_mpris).as_ref(),
                &policy
            )
            .is_none()
        );

        let denied_watcher = build_request_name_call(9, "org.kde.StatusNotifierWatcher");
        let denied = check_disallowed_message(
            &denied_watcher,
            parse_header_info(&denied_watcher).as_ref(),
            &policy,
        )
        .unwrap();
        assert_eq!(denied.serial, 9);
        assert_eq!(denied.name, "org.kde.StatusNotifierWatcher");

        let denied_wallet = build_request_name_call(10, "org.kde.kwalletd5");
        assert!(
            check_disallowed_message(
                &denied_wallet,
                parse_header_info(&denied_wallet).as_ref(),
                &policy
            )
            .is_some()
        );

        // Talking to StatusNotifierWatcher is allowed; talking to kwalletd5 is denied.
        let watcher_call = build_method_call(
            11,
            Some("org.kde.StatusNotifierWatcher"),
            "RegisterStatusNotifierItem",
            Vec::new(),
            0,
        );
        assert!(
            check_disallowed_message(
                &watcher_call,
                parse_header_info(&watcher_call).as_ref(),
                &policy
            )
            .is_none()
        );

        let wallet_call = build_method_call(12, Some("org.kde.kwalletd5"), "open", Vec::new(), 0);
        let denied_call = check_disallowed_message(
            &wallet_call,
            parse_header_info(&wallet_call).as_ref(),
            &policy,
        )
        .unwrap();
        assert_eq!(denied_call.serial, 12);
        assert_eq!(denied_call.name, "org.kde.kwalletd5");

        // A KDE Flatpak may still own and talk to its own reverse-DNS app ID.
        let kde_policy = SniGatePolicy {
            app_id: Some("org.kde.okular".to_string()),
            extra_talk: Vec::new(),
            web_access: None,
        };
        let own_req = build_request_name_call(13, "org.kde.okular");
        let own_sub = build_request_name_call(14, "org.kde.okular.instance1");
        let other_kde = build_request_name_call(15, "org.kde.kwalletd5");
        assert!(
            check_disallowed_message(&own_req, parse_header_info(&own_req).as_ref(), &kde_policy)
                .is_none()
        );
        assert!(
            check_disallowed_message(&own_sub, parse_header_info(&own_sub).as_ref(), &kde_policy)
                .is_none()
        );
        assert!(
            check_disallowed_message(
                &other_kde,
                parse_header_info(&other_kde).as_ref(),
                &kde_policy
            )
            .is_some()
        );
    }

    #[test]
    fn synthesized_error_message_has_valid_framing() {
        let err = build_access_denied_error(100, 9, "denied");
        assert_eq!(err[0], b'l');
        assert_eq!(err[1], MSG_TYPE_ERROR);
        assert_eq!(dbus_message_len(&err).unwrap(), Some(err.len()));
    }

    #[test]
    fn parses_unix_session_bus_addresses() {
        assert_eq!(
            parse_unix_session_bus_path("unix:path=/run/user/1000/bus"),
            Some(PathBuf::from("/run/user/1000/bus"))
        );
        assert_eq!(
            parse_unix_session_bus_path("unix:path=/tmp/my%20bus/sock,guid=1234"),
            Some(PathBuf::from("/tmp/my bus/sock"))
        );
        assert_eq!(parse_unix_session_bus_path("unix:abstract=/tmp/foo"), None);
        assert_eq!(
            parse_unix_session_bus_path("tcp:host=127.0.0.1,port=99"),
            None
        );
    }

    #[test]
    fn unix_fd_passthrough_round_trips_through_gate() {
        let dir = tempfile::Builder::new()
            .prefix("aurora-sni-gate-fd-")
            .tempdir()
            .unwrap();
        let upstream_path = dir.path().join("upstream.sock");
        let gate_path = dir.path().join("gate.sock");
        let upstream_listener = UnixListener::bind(&upstream_path).unwrap();

        let _gate =
            SniBusGate::start(gate_path.clone(), upstream_path, SniGatePolicy::default()).unwrap();

        let server = thread::spawn(move || {
            let (mut conn, _) = upstream_listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let mut got = Vec::new();
            let mut fds = Vec::new();
            let mut agreed = false;
            let begin_end = loop {
                if !agreed && got.windows(19).any(|w| w == b"NEGOTIATE_UNIX_FD\r\n") {
                    conn.write_all(b"AGREE_UNIX_FD\r\n").unwrap();
                    agreed = true;
                }
                if let Some(pos) = got.windows(7).position(|w| w == b"BEGIN\r\n") {
                    break pos + 7;
                }
                let (n, chunk_fds) = recv_with_fds(&conn, &mut buf).unwrap();
                assert!(n > 0);
                got.extend_from_slice(&buf[..n]);
                fds.extend(chunk_fds);
            };
            // Receive client D-Bus frame with 1 attached Unix FD.
            let mut frame = got.split_off(begin_end);
            while fds.is_empty() || frame.is_empty() {
                let (n, chunk_fds) = recv_with_fds(&conn, &mut buf).unwrap();
                assert!(n > 0);
                frame.extend_from_slice(&buf[..n]);
                fds.extend(chunk_fds);
            }
            assert!(!frame.is_empty());
            assert_eq!(fds.len(), 1);
            let mut file = fs::File::from(fds.into_iter().next().unwrap());
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            assert_eq!(text, "portal-fd-ok");

            // Send a reply back with a new Unix FD to verify Server -> Client.
            let (r_end, mut w_end) = UnixStream::pair().unwrap();
            w_end.write_all(b"reply-fd-ok").unwrap();
            drop(w_end);
            let reply_fd: OwnedFd = r_end.into();
            send_all_with_fds(&conn, b"OK", &[reply_fd]).unwrap();
        });

        let mut client = UnixStream::connect(&gate_path).unwrap();
        client.write_all(b"\0NEGOTIATE_UNIX_FD\r\n").unwrap();
        let mut resp = [0u8; 32];
        let n = client.read(&mut resp).unwrap();
        assert_eq!(&resp[..n], b"AGREE_UNIX_FD\r\n");
        client.write_all(b"BEGIN\r\n").unwrap();

        let (r_end, mut w_end) = UnixStream::pair().unwrap();
        w_end.write_all(b"portal-fd-ok").unwrap();
        drop(w_end);
        let fd: OwnedFd = r_end.into();
        let call = build_method_call(
            1,
            Some("org.freedesktop.portal.Desktop"),
            "OpenFile",
            Vec::new(),
            1,
        );
        send_all_with_fds(&client, &call, &[fd]).unwrap();

        let mut reply_buf = [0u8; 32];
        let (rn, rfds) = recv_with_fds(&client, &mut reply_buf).unwrap();
        assert_eq!(&reply_buf[..rn], b"OK");
        assert_eq!(rfds.len(), 1);
        let mut reply_file = fs::File::from(rfds.into_iter().next().unwrap());
        let mut reply_text = String::new();
        reply_file.read_to_string(&mut reply_text).unwrap();
        assert_eq!(reply_text, "reply-fd-ok");

        server.join().unwrap();
    }

    #[test]
    fn own_kde_app_bus_name_allows_kdbusservice_pid_suffix_and_blocks_reserved() {
        assert!(is_own_app_bus_name(
            "org.kde.kdenlive",
            Some("org.kde.kdenlive")
        ));
        assert!(is_own_app_bus_name(
            "org.kde.kdenlive-42",
            Some("org.kde.kdenlive")
        ));
        assert!(is_own_app_bus_name(
            "org.kde.kdenlive.helper",
            Some("org.kde.kdenlive")
        ));
        assert!(!is_own_app_bus_name(
            "org.kde.kdenlive-abc",
            Some("org.kde.kdenlive")
        ));
        assert!(!is_own_app_bus_name(
            "org.kde.kwalletd5",
            Some("org.kde.kdenlive")
        ));
        assert!(!is_own_app_bus_name(
            "org.kde.StatusNotifierWatcher",
            Some("org.kde.StatusNotifierWatcher")
        ));
        assert!(!is_own_app_bus_name(
            "org.kde.impanel",
            Some("org.kde.impanel")
        ));
        assert!(!is_own_app_bus_name(
            "org.kde.kwalletd6",
            Some("org.kde.kwalletd6")
        ));
    }
}
