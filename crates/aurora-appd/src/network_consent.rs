//! Rootless, per-launch network isolation. The guest gets an interface and
//! routes immediately, but there is no process forwarding packets until the
//! user approves. A missing or broken helper leaves the app offline.

use std::{
    env,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    mem::{size_of, zeroed},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{ffi::OsStrExt, fs::OpenOptionsExt, net::UnixDatagram, process::CommandExt},
    },
    process::{Child, Command, ExitStatus},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use aurora_appd::{AppId, AppPolicy, AuditLog, ResolvedPolicy, managed_network_resolver};
use aurora_apps::Registry;

pub const FLATPAK_BWRAP: &str = "aurora-flatpak-network-bwrap";
const TAP: &str = "aurora0";
const SETUP_TIMEOUT: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_millis(120);

pub fn enabled(policy: &ResolvedPolicy) -> bool {
    env::var_os("AURORA_NETWORK_PROMPTS").as_deref() == Some("1".as_ref())
        && env::var_os("WAYLAND_DISPLAY").is_some()
        && !policy.policy.network
        && policy.source.is_none()
}

/// `None` means the isolated setup failed before the application was allowed
/// to execute. The caller can then use the ordinary offline launch path.
pub fn run(
    id: &AppId,
    policy: &AppPolicy,
    app: &Command,
    flatpak: bool,
    proxy: Option<&aurora_appd::DbusProxy>,
) -> Result<Option<ExitStatus>> {
    if !managed_network_resolver()?.is_file()
        || flatpak && !env::current_exe()?.with_file_name(FLATPAK_BWRAP).is_file()
    {
        return Ok(None);
    }
    let (host, guest) = UnixDatagram::pair().context("creating network setup channel")?;
    host.set_read_timeout(Some(SETUP_TIMEOUT))?;
    let mut wrapper = Command::new("/usr/bin/unshare");
    wrapper
        .args(["--user", "--map-current-user", "--keep-caps", "--net", "--"])
        .arg(env::current_exe()?)
        .args(["network-enter", "--channel"])
        .arg(guest.as_raw_fd().to_string());
    if flatpak {
        wrapper.arg("--flatpak");
    }
    wrapper
        .arg("--")
        .arg(app.get_program())
        .args(app.get_args());
    // The Flatpak command sets DISPLAY from Aurora's session marker. The
    // payload must inherit it even when it is launched through network consent.
    for (key, value) in app.get_envs() {
        match value {
            Some(value) => wrapper.env(key, value),
            None => wrapper.env_remove(key),
        };
    }
    inherit(&mut wrapper, guest.as_raw_fd());
    let mut application = match wrapper.spawn() {
        Ok(child) => ManagedChild(child),
        Err(error) => {
            eprintln!("aurora-appd: network isolation unavailable for {id}: {error}");
            return Ok(None);
        }
    };
    drop(guest);
    let mut tap = match receive_fd(&host) {
        Ok(fd) => File::from(fd),
        Err(error) => {
            eprintln!("aurora-appd: network isolation setup failed for {id}: {error}");
            return Ok(None);
        }
    };
    let mut forwarder = if policy.network {
        match start_forwarder(tap.as_raw_fd()) {
            Ok(child) => Some(ManagedChild(child)),
            Err(error) => {
                eprintln!("aurora-appd: network forwarding failed for {id}: {error}");
                return Ok(None);
            }
        }
    } else {
        None
    };
    host.send(b"ready")?;
    drop(host);

    let mut prompt = None;
    let mut settled = policy.network;
    loop {
        if let Some(status) = application.0.try_wait()? {
            return Ok(Some(status));
        }
        if !settled && let Some(dialog) = &mut prompt {
            let dialog: &mut ManagedChild = dialog;
            if let Some(result) = dialog.0.try_wait()? {
                settled = true;
                prompt = None;
                let allow = match result.code() {
                    Some(0) => AppPolicy::resolve(id, None)
                        .is_ok_and(|current| current.source.is_none() || current.policy.network),
                    Some(10) => remember(id, policy, true),
                    Some(11) => {
                        remember(id, policy, false);
                        false
                    }
                    _ => false, // cancelled or no trusted UI available
                };
                if allow {
                    match start_forwarder(tap.as_raw_fd()) {
                        Ok(child) => {
                            if let Some(proxy) = proxy {
                                proxy.allow_web_links();
                            }
                            forwarder = Some(ManagedChild(child));
                        }
                        Err(error) => {
                            eprintln!("aurora-appd: network forwarding failed for {id}: {error}")
                        }
                    }
                }
            }
        }
        if forwarder.is_some() {
            std::thread::sleep(TICK);
            continue;
        }
        // Keep draining the offline interface without letting a packet escape.
        // Discovery and link management packets do not open a permission card.
        let mut poll = libc::pollfd {
            fd: tap.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let n = unsafe { libc::poll(&mut poll, 1, TICK.as_millis() as i32) };
        if n > 0 && poll.revents & libc::POLLIN != 0 {
            let mut frame = [0; 2048];
            let length = tap.read(&mut frame)?;
            if !settled && prompt.is_none() && attempts_network(&frame[..length]) {
                match start_prompt(id) {
                    Ok(child) => prompt = Some(ManagedChild(child)),
                    Err(error) => {
                        eprintln!("aurora-appd: cannot ask for network access for {id}: {error}");
                        settled = true;
                    }
                }
            }
        }
    }
}

fn attempts_network(frame: &[u8]) -> bool {
    // IPv4 TCP, UDP or ICMP emitted by the application-facing interface.
    // The private namespace has IPv6 disabled until the forwarder supports it.
    frame.len() >= 34
        && frame[12..14] == [0x08, 0x00]
        && frame[14] >> 4 == 4
        && matches!(frame[23], 1 | 6 | 17)
        && frame[30] < 224
        && frame[30..34] != [10, 0, 2, 255]
}

fn start_prompt(id: &AppId) -> io::Result<Child> {
    let picker = env::current_exe()?.with_file_name("aurora-picker");
    let registry = Registry::load();
    let app = registry
        .get(id.as_str())
        .map(|entry| {
            entry
                .name
                .chars()
                .filter(|c| {
                    !c.is_control()
                        && !matches!(*c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                })
                .take(20)
                .collect::<String>()
        })
        .filter(|name| !name.trim().is_empty())
        .map_or_else(|| id.to_string(), |name| format!("{name} ({id})"));
    let mut command = Command::new(picker);
    command.env(
        "AURORA_PERMISSION_SCOPE",
        aurora_appd::app_scope_name(id.as_str()),
    );
    command.args(["--confirm-network", "--app", &app]);
    child_lifetime(&mut command);
    command.spawn()
}

fn start_forwarder(fd: RawFd) -> io::Result<Child> {
    let mut command = Command::new("/usr/bin/slirp4netns");
    command.args([
        "--netns-type=tapfd",
        "--disable-host-loopback",
        "--enable-seccomp",
        &fd.to_string(),
    ]);
    inherit(&mut command, fd);
    command.spawn()
}

fn remember(id: &AppId, defaults: &AppPolicy, allow: bool) -> bool {
    fn save(id: &AppId, defaults: &AppPolicy, allow: bool) -> Result<bool> {
        let path = AppPolicy::path_for(id).context("no per-user policy directory")?;
        let parent = path.parent().context("no policy parent")?;
        fs::create_dir_all(parent)?;
        let staged = parent.join(format!(".network-consent-{}", std::process::id()));
        let mut policy = defaults.clone();
        policy.network = allow;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staged)?;
        let result = (|| {
            file.write_all(&serde_json::to_vec_pretty(&policy)?)?;
            match fs::hard_link(&staged, &path) {
                Ok(()) => {
                    let _ = AuditLog::record_policy(id, &policy);
                    Ok(allow)
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    // A dialog or Settings recorded a decision while we waited.
                    Ok(AppPolicy::load(&path)?.network)
                }
                Err(error) => Err(error.into()),
            }
        })();
        let _ = fs::remove_file(&staged);
        result
    }

    match save(id, defaults, allow) {
        Ok(allow) => allow,
        Err(error) => {
            eprintln!("aurora-appd: cannot save the network decision for {id}: {error}");
            false
        }
    }
}

struct ManagedChild(Child);

impl Drop for ManagedChild {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub(crate) use aurora_appd::child_lifetime;

fn inherit(command: &mut Command, fd: RawFd) {
    child_lifetime(command);
    // Only this descriptor crosses exec. Other control descriptors stay closed.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Runs inside a fresh user and network namespace, using namespace
/// capabilities only for setup. The payload never inherits those capabilities.
pub fn enter(channel: RawFd, flatpak: bool, argv: &[OsString]) -> Result<()> {
    let (program, arguments) = argv.split_first().context("no network payload")?;
    let socket = unsafe { UnixDatagram::from_raw_fd(channel) };
    socket.set_read_timeout(Some(SETUP_TIMEOUT))?;
    let tap = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/net/tun")?;
    let mut request: libc::ifreq = unsafe { zeroed() };
    for (dst, byte) in request.ifr_name.iter_mut().zip(TAP.bytes()) {
        *dst = byte as libc::c_char;
    }
    request.ifr_ifru.ifru_flags = (libc::IFF_TAP | libc::IFF_NO_PI) as libc::c_short;
    if unsafe { libc::ioctl(tap.as_raw_fd(), libc::TUNSETIFF, &mut request) } < 0 {
        return Err(io::Error::last_os_error()).context("creating a private TAP interface");
    }
    fs::write(format!("/proc/sys/net/ipv6/conf/{TAP}/disable_ipv6"), "1")?;
    for args in [
        &["link", "set", "lo", "up"][..],
        &["address", "add", "10.0.2.100/24", "dev", TAP],
        &["link", "set", TAP, "up"],
        &["route", "add", "default", "via", "10.0.2.2"],
        &[
            "neigh",
            "replace",
            "10.0.2.2",
            "lladdr",
            "52:55:0a:00:02:02",
            "nud",
            "permanent",
            "dev",
            TAP,
        ],
        &[
            "neigh",
            "replace",
            "10.0.2.3",
            "lladdr",
            "52:55:0a:00:02:03",
            "nud",
            "permanent",
            "dev",
            TAP,
        ],
    ] {
        ensure!(
            Command::new("/usr/sbin/ip").args(args).status()?.success(),
            "configuring the private network"
        );
    }
    drop_capabilities()?;
    send_fd(&socket, tap.as_raw_fd())?;
    let mut confirmation = [0; 16];
    let length = socket.recv(&mut confirmation)?;
    ensure!(
        &confirmation[..length] == b"ready",
        "the network supervisor did not confirm setup"
    );
    drop(tap);
    drop(socket);
    let mut target = Command::new(program);
    target.args(arguments);
    if flatpak {
        target.env(
            "FLATPAK_BWRAP",
            env::current_exe()?.with_file_name(FLATPAK_BWRAP),
        );
    }
    let error = target.exec();
    Err(error).context("starting the application in its private network")
}

/// Only the main Flatpak sandbox gets the subreaper. The D-Bus proxy and
/// other helper invocations must keep their original commands and mount sets.
pub fn flatpak_bwrap(managed: bool) -> Result<()> {
    use std::io::Seek;

    let args: Vec<_> = env::args_os().skip(1).collect();
    let mut bwrap = Command::new("/usr/bin/bwrap");
    if let [option, raw_fd, separator, payload @ ..] = args.as_slice()
        && option == "--args"
        && separator == "--"
        && !payload.is_empty()
        && let Some(fd) = raw_fd
            .to_str()
            .and_then(|value| value.parse::<RawFd>().ok())
        && fd > 2
    {
        // Open an independent offset so ordinary launches retain the original
        // sealed Flatpak arguments, including all namespace and portal grants.
        let data = fs::read(format!("/proc/self/fd/{fd}"))?;
        if let Some(data) = data.strip_suffix(&[0]) {
            let source: Vec<_> = data.split(|&byte| byte == 0).collect();
            if source
                .windows(3)
                .any(|args| args[0] == b"--ro-bind-data" && args[2] == b"/.flatpak-info")
            {
                let adjusted = if managed {
                    managed_args(&source)?
                } else {
                    None
                };
                let mut helper = memfd(c"aurora-init")?;
                helper.write_all(include_bytes!(concat!(env!("OUT_DIR"), "/aurora-init")))?;
                helper.rewind()?;
                let helper_fd = helper.as_raw_fd();
                let args_fd = adjusted.as_ref().map_or(fd, AsRawFd::as_raw_fd);
                const INIT: &str = "/run/aurora-init";
                bwrap
                    .args([
                        "--args",
                        &args_fd.to_string(),
                        "--perms",
                        "0555",
                        "--ro-bind-data",
                        &helper_fd.to_string(),
                        INIT,
                        "--",
                        INIT,
                    ])
                    .args(payload);
                // SAFETY: both files live through exec. Only async-signal-safe
                // fcntl calls run in the pre-exec hook.
                unsafe {
                    bwrap.pre_exec(move || {
                        for fd in [args_fd, helper_fd] {
                            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                                return Err(io::Error::last_os_error());
                            }
                        }
                        Ok(())
                    });
                }
                return Err(bwrap.exec()).context("starting the Flatpak sandbox");
            }
        }
    }
    Err(bwrap.args(&args).exec()).context("starting Flatpak's bubblewrap")
}

/// Keep the advertised Flatpak permissions offline. Only the initial sandbox
/// reuses the isolated network namespace where the TAP is still disconnected.
fn managed_args(source: &[&[u8]]) -> Result<Option<File>> {
    use std::io::Seek;
    let Some(network_option) = source.iter().position(|arg| *arg == b"--unshare-net") else {
        return Ok(None);
    };
    let resolver = managed_network_resolver()?;
    let mut adjusted = memfd(c"aurora-bwrap-args")?;
    let mut index = 0;
    while index < source.len() {
        if index == network_option {
            index += 1;
            continue;
        }
        // The host session helper provides a resolver that is
        // normally valid only in its own network namespace.
        if matches!(
            source.get(index..index + 3),
            Some([option, from, to])
                if *to == b"/etc/resolv.conf"
                    && (*option == b"--symlink"
                        && *from == b"/run/host/monitor/resolv.conf"
                        || *option == b"--ro-bind" && *from == b"/etc/resolv.conf")
        ) {
            adjusted.write_all(b"--ro-bind\0")?;
            adjusted.write_all(resolver.as_os_str().as_bytes())?;
            adjusted.write_all(b"\0/etc/resolv.conf\0")?;
            index += 3;
            continue;
        }
        adjusted.write_all(source[index])?;
        adjusted.write_all(&[0])?;
        index += 1;
    }

    adjusted.rewind()?;
    Ok(Some(adjusted))
}

fn memfd(name: &std::ffi::CStr) -> io::Result<File> {
    let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn drop_capabilities() -> Result<()> {
    #[repr(C)]
    struct Header {
        version: u32,
        pid: i32,
    }
    let header = Header {
        version: 0x2008_0522,
        pid: 0,
    };
    // Linux capability ABI v3 has two words of (effective, permitted, inheritable).
    let capabilities = [0u32; 6];
    if unsafe {
        libc::prctl(
            libc::PR_CAP_AMBIENT,
            libc::PR_CAP_AMBIENT_CLEAR_ALL,
            0,
            0,
            0,
        )
    } != 0
        || unsafe { libc::syscall(libc::SYS_capset, &header, capabilities.as_ptr()) } != 0
    {
        return Err(io::Error::last_os_error()).context("dropping network namespace capabilities");
    }
    Ok(())
}

// One descriptor and a one-byte payload over a private socketpair. The buffer
// is built from native words for cmsghdr alignment on all supported targets.
fn send_fd(socket: &UnixDatagram, fd: RawFd) -> io::Result<()> {
    let mut controls = [0usize; 8];
    let mut byte = 0u8;
    let mut iov = libc::iovec {
        iov_base: (&mut byte as *mut u8).cast(),
        iov_len: 1,
    };
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = controls.as_mut_ptr().cast();
    msg.msg_controllen = unsafe { libc::CMSG_SPACE(size_of::<RawFd>() as u32) } as usize;
    unsafe {
        let header = libc::CMSG_FIRSTHDR(&msg);
        (*header).cmsg_len = libc::CMSG_LEN(size_of::<RawFd>() as u32) as usize;
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        libc::CMSG_DATA(header).cast::<RawFd>().write(fd);
        if libc::sendmsg(socket.as_raw_fd(), &msg, libc::MSG_NOSIGNAL) != 1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn receive_fd(socket: &UnixDatagram) -> io::Result<OwnedFd> {
    let mut controls = [0usize; 8];
    let mut byte = 0u8;
    let mut iov = libc::iovec {
        iov_base: (&mut byte as *mut u8).cast(),
        iov_len: 1,
    };
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = controls.as_mut_ptr().cast();
    msg.msg_controllen = unsafe { libc::CMSG_SPACE(size_of::<RawFd>() as u32) } as usize;
    unsafe {
        if libc::recvmsg(socket.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC) != 1 {
            return Err(io::Error::last_os_error());
        }
        let header = libc::CMSG_FIRSTHDR(&msg);
        if header.is_null()
            || (*header).cmsg_level != libc::SOL_SOCKET
            || (*header).cmsg_type != libc::SCM_RIGHTS
            || (*header).cmsg_len != libc::CMSG_LEN(size_of::<RawFd>() as u32) as usize
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "missing setup descriptor",
            ));
        }
        Ok(OwnedFd::from_raw_fd(
            libc::CMSG_DATA(header).cast::<RawFd>().read(),
        ))
    }
}
