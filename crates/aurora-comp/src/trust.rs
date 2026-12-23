//! Peer identity, cgroup app scopes and Ed25519 trust gates.

use super::*;

/// Resolve a Wayland client's executable through `/proc`, canonicalized so
/// symlinked binaries compare consistently.
pub(super) fn client_executable(
    client: &Client,
    display_handle: &DisplayHandle,
) -> Option<PathBuf> {
    let credentials = client.get_credentials(display_handle).ok()?;
    std::fs::read_link(format!("/proc/{}/exe", credentials.pid))
        .ok()?
        .canonicalize()
        .ok()
}

/// A trusted component shipped next to the compositor.
pub(super) fn sibling_binary(name: &str) -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()?
        .join(name)
        .canonicalize()
        .ok()
}

/// Scope names that mark a process as an application rather than a session
/// component. `aurora-app-*` is appd's transient scope; Flatpak uses
/// `app-flatpak-*`. Both live under `app.slice`.
pub(super) fn is_app_scope(name: &str) -> bool {
    name.ends_with(".scope")
        && (name.starts_with("aurora-app-") || name.starts_with("app-flatpak-"))
}

/// Extract the app scope from `/proc/<pid>/cgroup`. cgroup v2 has a single
/// `0::/path` line. An app may create nested cgroups under its scope, so the
/// whole path is searched from the leaf up.
pub(super) fn app_scope_from_cgroup(contents: &str) -> Option<String> {
    contents.lines().find_map(|line| {
        let path = line.strip_prefix("0::")?;
        path.split('/')
            .rev()
            .find(|component| is_app_scope(component))
            .map(str::to_string)
    })
}

/// The app scope of a peer, if it is a sandboxed application.
pub(super) fn app_scope_for_pid(pid: i32) -> Option<String> {
    if let Some(scope) = test_hooks::forced_app_scope() {
        return Some(scope);
    }
    let contents = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    app_scope_from_cgroup(&contents)
}

pub(super) fn sandboxed_client(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|state| state.app_scope.is_some())
}

pub(super) fn control_executable(stream: &UnixStream) -> Option<PathBuf> {
    let pid = peer_pid(stream)?;
    fs::read_link(format!("/proc/{pid}/exe"))
        .ok()?
        .canonicalize()
        .ok()
}

pub(super) fn control_input_allowed(stream: &UnixStream) -> bool {
    control_executable(stream).is_some_and(|path| executable_matches(&path, "aurora-portal"))
}

pub(super) fn control_screenshot_allowed(stream: &UnixStream) -> bool {
    let Some(path) = control_executable(stream) else {
        return false;
    };
    // Only the isolated scene harness opts in to its capture driver.
    if cfg!(debug_assertions)
        && development_unsigned()
        && std::env::var_os("AURORA_TEST_SCREENSHOT_CLIENT")
            .and_then(|p| fs::canonicalize(p).ok())
            .as_ref()
            == Some(&path)
    {
        return true;
    }
    ["aurora-portal", "aurora-shell", "aurora-ai"]
        .iter()
        .any(|name| executable_matches(&path, name))
}

/// Components allowed to bind screen-capture and acrylic. They are part of
/// the signed system image and, in a development build, the binaries next to
/// the compositor. Ordinary apps never see these globals: the capability
/// bypasses the portal permission prompt, so a compromised app must not be
/// able to read every pixel.
pub(super) const TRUSTED_CAPTURE_BINARIES: &[&str] =
    &["aurora-shell", "aurora-portal", "aurora-screencast"];

/// Components allowed to hold clipboard-control. The screen-cast helper is
/// deliberately absent: it needs pixels, not the clipboard.
pub(super) const TRUSTED_CLIPBOARD_BINARIES: &[&str] = &["aurora-shell", "aurora-portal"];

/// Distribution binaries that may hold clipboard-control. They come from the
/// signed system image rather than from Aurora's build, so the release cannot
/// sign a trust manifest for them; like fcitx5, the gate is the canonical
/// path plus "not in an app scope". VBoxClient is the VirtualBox Guest
/// Additions clipboard bridge: copying between guest and host is its whole
/// purpose, and it only exists in the `virtualbox` image variant. The host
/// side of the bridge is governed by the VM's shared-clipboard setting.
pub(super) const TRUSTED_DISTRO_CLIPBOARD_BINARIES: &[&str] = &["/usr/bin/VBoxClient"];

/// The input-method frameworks shipped by the distribution (see
/// [`trusted_ime_client`]).
pub(super) const TRUSTED_DISTRO_IME_BINARIES: &[&str] =
    &["/usr/bin/fcitx5", "/usr/local/bin/fcitx5"];

/// True when `actual` (already canonical) is one of the distribution binaries
/// in `candidates`. A candidate that is absent on this system never matches,
/// so the grant is inert on images that do not ship the binary.
pub(super) fn distro_binary_matches(actual: &Path, candidates: &[&str]) -> bool {
    candidates
        .iter()
        .filter_map(|candidate| Path::new(candidate).canonicalize().ok())
        .any(|expected| actual == expected)
}

/// True when `path` is the canonical `name` binary shipped with the session,
/// either next to the compositor (development) or in the system bin dirs, and
/// its contents match the signed digest when a trust key is installed.
pub(super) fn executable_matches(path: &Path, name: &str) -> bool {
    let matches_path = sibling_binary(name).is_some_and(|candidate| candidate == path)
        || ["/usr/bin", "/usr/local/bin"]
            .into_iter()
            .filter_map(|directory| Path::new(directory).join(name).canonicalize().ok())
            .any(|candidate| candidate == path);
    matches_path && binary_content_trusted(path, name)
}

/// Directory holding `<name>.trust` manifests (`AURORA_TRUST_DIR` in
/// development).
pub(super) fn trust_dir() -> PathBuf {
    cfg!(debug_assertions)
        .then(|| std::env::var_os("AURORA_TRUST_DIR"))
        .flatten()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/lib/aurora/trust"))
}

/// Public key for the trust manifests (`AURORA_TRUST_PUBKEY` in development).
pub(super) fn trust_public_key_path() -> PathBuf {
    cfg!(debug_assertions)
        .then(|| std::env::var_os("AURORA_TRUST_PUBKEY"))
        .flatten()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/etc/aurora/trust.pub"))
}

/// Verified `(name, path, mtime, size)` results, so a per-bind check never
/// re-hashes a multi-megabyte binary.
pub(super) type TrustCache =
    Mutex<HashMap<(String, String, PathBuf, Option<SystemTime>, u64), bool>>;
pub(super) static TRUST_CACHE: OnceLock<TrustCache> = OnceLock::new();

pub(super) fn development_unsigned() -> bool {
    cfg!(debug_assertions)
        && std::env::var("AURORA_DEV_UNSIGNED").as_deref() == Ok("1")
        && std::env::var_os("AURORA_TRUST_REQUIRE").is_none()
}

// Distribution components are authenticated by the image. Refuse them too
// when the installation has lost its trust anchor.
pub(super) fn trust_anchor() -> Result<Option<String>, ()> {
    let path = trust_public_key_path();
    match fs::read_to_string(&path) {
        Ok(key) if aurora_common::trust::valid_public_key(&key) => Ok(Some(key)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && development_unsigned() => {
            Ok(None)
        }
        _ => {
            warn!(key = %path.display(), "trusted-binary signing is required but the key is missing or invalid");
            Err(())
        }
    }
}

pub(super) fn binary_content_trusted(path: &Path, name: &str) -> bool {
    let key = match trust_anchor() {
        Ok(Some(key)) => key,
        Ok(None) => return true,
        Err(()) => return false,
    };
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    let cache_key = (
        key.clone(),
        name.to_string(),
        path.to_path_buf(),
        metadata.modified().ok(),
        metadata.len(),
    );
    let cache = TRUST_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&cache_key)
    {
        return *cached;
    }
    let manifest = trust_dir().join(format!("{name}.trust"));
    let trusted = aurora_common::trust::SignedBinary::read(&manifest)
        .and_then(|signed| signed.verify_binary(key.trim(), name, path));
    let trusted = match trusted {
        Ok(()) => true,
        Err(err) => {
            warn!(
                %err,
                name,
                path = %path.display(),
                manifest = %manifest.display(),
                "trusted binary rejected"
            );
            false
        }
    };
    if let Ok(mut guard) = cache.lock() {
        guard.insert(cache_key, trusted);
    }
    trusted
}

pub(super) fn trusted_binary_client(client: &Client, binaries: &[&str]) -> bool {
    // A sandboxed app can execute a signed trusted binary (they are all
    // world-executable), so the executable alone is not enough. The appd
    // scope is the identity that cannot be forged from inside the sandbox.
    if sandboxed_client(client) {
        if let Some(scope) = client
            .get_data::<ClientState>()
            .and_then(|state| state.app_scope.as_deref())
        {
            warn!(scope, "refusing trusted capability to a sandboxed client");
        }
        return false;
    }
    client
        .get_data::<ClientState>()
        .and_then(|state| state.executable.as_deref())
        .is_some_and(|path| binaries.iter().any(|name| executable_matches(path, name)))
}

pub(super) fn trusted_capture_client(client: &Client) -> bool {
    trusted_binary_client(client, TRUSTED_CAPTURE_BINARIES)
}

pub(super) fn trusted_clipboard_client(client: &Client) -> bool {
    if trusted_binary_client(client, TRUSTED_CLIPBOARD_BINARIES) {
        return true;
    }
    // `trusted_binary_client` already refused (and logged) a sandboxed
    // client; an app must not gain the clipboard by executing VBoxClient.
    !sandboxed_client(client)
        && client
            .get_data::<ClientState>()
            .and_then(|state| state.executable.as_deref())
            .is_some_and(|path| {
                distro_binary_matches(path, TRUSTED_DISTRO_CLIPBOARD_BINARIES)
                    && trust_anchor().is_ok()
            })
}

/// Only the lock client may own `ext-session-lock-v1`. It is deliberately a
/// narrower list than the screencopy/clipboard capability: the lock UI is the
/// one component that must be able to cover and swallow the whole session.
pub(super) const TRUSTED_LOCK_BINARIES: &[&str] = &["aurora-lock"];

pub(super) fn trusted_lock_client(client: &Client) -> bool {
    if sandboxed_client(client) {
        warn!("refusing session-lock to a sandboxed client");
        return false;
    }
    let Some(actual) = client
        .get_data::<ClientState>()
        .and_then(|state| state.executable.as_deref())
    else {
        return false;
    };
    TRUSTED_LOCK_BINARIES
        .iter()
        .any(|name| executable_matches(actual, name))
}

/// Input methods can observe every keystroke, so the capability is limited to
/// trusted executables: Aurora's own `aurora-ime` and the signed fcitx5 from
/// the system image. This is an executable-identity gate; the system image is
/// read-only and signed, so replacing either binary requires a system
/// compromise. The appd/Flatpak scope is additionally checked: an app must
/// not obtain the IME capability by executing the signed IME binary itself.
pub(super) fn trusted_ime_client(client: &Client, display_handle: &DisplayHandle) -> bool {
    if sandboxed_client(client) {
        warn!("refusing input-method capability to a sandboxed client");
        return false;
    }
    let Some(actual) = client_executable(client, display_handle) else {
        return false;
    };
    if executable_matches(&actual, "aurora-ime") {
        return true;
    }
    // fcitx5 comes from the signed distribution image; its gate is the path
    // plus the app-scope check above, not an Aurora binary trust manifest.
    distro_binary_matches(&actual, TRUSTED_DISTRO_IME_BINARIES) && trust_anchor().is_ok()
}

#[derive(Default)]
pub(super) struct ClientState {
    pub(super) compositor_state: CompositorClientState,
    /// Canonical executable resolved from `SO_PEERCRED` when the client
    /// connected. Registry enumeration is not a safe place to query peer
    /// credentials, so capabilities are keyed on this cached identity.
    pub(super) executable: Option<PathBuf>,
    /// systemd scope when the peer is a sandboxed app (`aurora-app-*` or a
    /// Flatpak `app-flatpak-*` scope). Trusted capabilities are refused for
    /// these clients even when their executable is a signed Aurora binary.
    pub(super) app_scope: Option<String>,
    pub(super) pid: Option<i32>,
    pub(super) pidfd: Option<OwnedFd>,
}

impl ClientState {
    pub(super) fn for_stream(stream: &UnixStream) -> Self {
        let pid = peer_pid(stream);
        let executable = pid
            .and_then(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).ok())
            .and_then(|path| path.canonicalize().ok());
        let app_scope = pid.and_then(app_scope_for_pid);
        Self {
            compositor_state: CompositorClientState::default(),
            executable,
            app_scope,
            pid,
            pidfd: pid.and_then(open_pidfd),
        }
    }
}

/// `SO_PEERCRED` for a Wayland client socket. `UnixStream::peer_cred` is
/// still unstable, so read the kernel's `ucred` directly.
pub(super) fn peer_pid(stream: &UnixStream) -> Option<i32> {
    let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut credentials as *mut libc::ucred as *mut libc::c_void,
            &mut length,
        )
    };
    (result == 0).then_some(credentials.pid)
}

pub(super) fn open_pidfd(pid: i32) -> Option<OwnedFd> {
    if pid <= 1 || pid as u32 == std::process::id() {
        return None;
    }
    // SAFETY: pidfd_open returns a new owned descriptor on success.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

pub(super) fn signal_pidfd(pidfd: &OwnedFd, signal: i32) -> bool {
    // SAFETY: the fd stays open and null siginfo requests normal delivery.
    unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pidfd.as_raw_fd(),
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        ) == 0
    }
}

/// The app scope of a Unix-socket peer, used to keep sandboxed apps off the
/// session's private sockets even if they guess a path that the sandbox hides.
pub(super) fn sandboxed_peer(stream: &UnixStream) -> Option<String> {
    peer_pid(stream).and_then(app_scope_for_pid)
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {
        if let Some(scope) = self.app_scope.as_deref() {
            info!(scope, "client initialized (sandboxed)");
        } else {
            info!("client initialized");
        }
    }

    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {
        info!("client disconnected");
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;

    #[test]
    fn appd_scope_is_recognized() {
        let contents = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                        aurora-app-org-aurora-Term-1234.scope\n";
        assert_eq!(
            app_scope_from_cgroup(contents).as_deref(),
            Some("aurora-app-org-aurora-Term-1234.scope")
        );
    }

    #[test]
    fn flatpak_scope_is_recognized() {
        let contents = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                        app-flatpak-org.example.App-42.scope\n";
        assert_eq!(
            app_scope_from_cgroup(contents).as_deref(),
            Some("app-flatpak-org.example.App-42.scope")
        );
    }

    #[test]
    fn session_components_are_not_app_scopes() {
        for contents in [
            "0::/user.slice/user-1000.slice/session-2.scope\n",
            "0::/user.slice/user-1000.slice/user@1000.service/aurora-shell.service\n",
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\n",
            "",
        ] {
            assert_eq!(app_scope_from_cgroup(contents), None, "{contents:?}");
        }
    }

    #[test]
    fn cgroup_v1_lines_are_ignored() {
        let contents = "12:cpu,cpuacct:/user.slice\n4:memory:/user.slice\n0::/user.slice\n";
        assert_eq!(app_scope_from_cgroup(contents), None);
    }

    #[test]
    fn nested_cgroups_under_a_scope_keep_the_identity() {
        let contents = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                        aurora-app-org-aurora-Term-1.scope/worker\n";
        assert_eq!(
            app_scope_from_cgroup(contents).as_deref(),
            Some("aurora-app-org-aurora-Term-1.scope")
        );
    }

    #[test]
    fn distro_binaries_match_only_their_canonical_path() {
        let dir = std::env::temp_dir().join(format!("aurora-distro-bin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join("VBoxClient");
        std::fs::write(&real, b"\x7fELF").unwrap();
        let link = dir.join("vboxclient-link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let copy = dir.join("copy-of-VBoxClient");
        std::fs::copy(&real, &copy).unwrap();
        let candidate = real.to_str().unwrap();
        let canonical = real.canonicalize().unwrap();

        // The peer path is already canonical; a symlinked candidate resolves
        // to the same file.
        assert!(distro_binary_matches(&canonical, &[candidate]));
        assert!(distro_binary_matches(&canonical, &[link.to_str().unwrap()]));
        // Same bytes elsewhere (e.g. copied into an app space) is not trusted.
        assert!(!distro_binary_matches(
            &copy.canonicalize().unwrap(),
            &[candidate]
        ));
        // A candidate missing on this image never matches anything.
        let missing = dir.join("absent");
        assert!(!distro_binary_matches(
            &canonical,
            &[missing.to_str().unwrap()]
        ));
        assert!(!distro_binary_matches(
            &missing,
            &[missing.to_str().unwrap()]
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn vboxclient_is_a_clipboard_bridge_and_nothing_else() {
        assert_eq!(TRUSTED_DISTRO_CLIPBOARD_BINARIES, ["/usr/bin/VBoxClient"]);
        for list in [
            TRUSTED_CAPTURE_BINARIES,
            TRUSTED_CLIPBOARD_BINARIES,
            TRUSTED_LOCK_BINARIES,
            TRUSTED_DISTRO_IME_BINARIES,
        ] {
            assert!(
                !list.iter().any(|name| name.contains("VBoxClient")),
                "{list:?}"
            );
        }
    }
}
