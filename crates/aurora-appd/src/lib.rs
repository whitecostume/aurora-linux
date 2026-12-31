//! Application-space sandboxing for Aurora.
//!
//! `aurora-appd` turns a manifest-free default policy into a bubblewrap
//! invocation that:
//!
//! * makes `/usr` and a small allow-list of `/etc` files read-only,
//! * exposes only the app's own data/cache/config/home directories writable,
//! * gives the app a private `/tmp`, PID and network namespace,
//! * passes through exactly one Wayland socket (if present),
//! * drops every capability and disables session-bus access.
//!
//! This is the first enforcement layer. The full policy daemon, portals and
//! cgroup limits build on the same [`AppSpace`] and [`AppPolicy`] types.

use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    fmt, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::OnceLock,
    time::Duration,
};

use seccompiler::{BpfProgram, SeccompAction, SeccompFilter, TargetArch};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

pub mod capture_compat;
mod gpu;
pub mod ime_engine;
pub mod screenshot_grants;
pub mod sni_gate;

/// A validated reverse-DNS-ish application identifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppId(String);

impl AppId {
    pub fn parse(value: &str) -> Result<Self> {
        if value.is_empty() {
            bail!("app id must not be empty");
        }
        if value.len() > 200 {
            bail!("app id is longer than 200 bytes");
        }
        if value.starts_with('.') || value.contains("..") {
            bail!("app id must not contain empty path segments");
        }
        if !value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || ".-_".contains(character))
        {
            bail!("app id may only contain ASCII letters, digits, '.', '-' and '_'");
        }
        Ok(Self(value.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AppId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Trust tier declared by a policy manifest.
///
/// `System` is only honoured for a manifest whose Ed25519 signature verifies
/// against the image's policy key. A modified or unsigned manifest is forced
/// back to `User` before any launch decision is made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrustTier {
    #[default]
    User,
    System,
}

impl fmt::Display for TrustTier {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::User => "user",
            Self::System => "system",
        })
    }
}

/// Per-application permission policy.
///
/// Defaults are deny-by-default: no network, no GPU device access beyond the
/// compositor's own surface, and only the app space writable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppPolicy {
    /// Trust tier requested by the manifest; only a valid signature can grant
    /// `system`.
    pub tier: TrustTier,
    /// Allow outbound network access (creates a network namespace otherwise).
    pub network: bool,
    /// Pass the session's Wayland socket into the sandbox.
    pub wayland: bool,
    /// Expose `/dev/dri` for hardware rendering (works on real hardware only).
    pub gpu: bool,
    /// cgroup v2 memory ceiling in MiB.
    pub memory_max_mb: u64,
    /// Maximum number of tasks (threads) in the app's cgroup.
    pub pids_max: u64,
    /// Total CPU quota in percent (100 = one full core).
    pub cpu_quota_percent: u32,
    /// Expose a filtered session bus with access to the XDG portals.
    pub portals: bool,
    /// Additional bus names the filtered bus may talk to.
    pub dbus_talk: Vec<String>,
}

impl Default for AppPolicy {
    fn default() -> Self {
        Self {
            tier: TrustTier::User,
            network: false,
            wayland: true,
            gpu: true,
            memory_max_mb: 2048,
            pids_max: 512,
            cpu_quota_percent: 200,
            portals: false,
            dbus_talk: Vec::new(),
        }
    }
}

impl AppPolicy {
    pub fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path)
            .with_context(|| format!("reading policy {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("parsing policy {}", path.display()))
    }

    /// The current user's policy directory, whether or not it exists yet.
    pub fn user_directory() -> Option<PathBuf> {
        let base = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
        Some(base.join("aurora").join("policies"))
    }

    /// `$XDG_CONFIG_HOME/aurora/policies/<id>.json`.
    pub fn path_for(id: &AppId) -> Option<PathBuf> {
        Some(Self::user_directory()?.join(format!("{id}.json")))
    }

    /// Load the installed policy for an app, falling back to deny-by-default.
    pub fn for_app(id: &AppId) -> Result<Self> {
        match Self::path_for(id) {
            Some(path) if path.exists() => Self::load(&path),
            _ => Ok(Self::default()),
        }
    }

    /// Write this policy to an explicit path with owner-only permissions.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("creating policy directory {}", parent.display()))?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).ok();
        }
        let text = serde_json::to_string_pretty(self).context("serializing policy")?;
        fs::write(path, text).with_context(|| format!("writing policy {}", path.display()))?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .with_context(|| format!("securing policy {}", path.display()))?;
        Ok(())
    }

    /// Persist the policy for an app under `~/.config/aurora/policies`.
    pub fn save_for(&self, id: &AppId) -> Result<Option<PathBuf>> {
        let Some(path) = Self::path_for(id) else {
            return Ok(None);
        };
        self.save_to(&path)?;
        Ok(Some(path))
    }
}

/// Result of checking a policy manifest's signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignatureState {
    /// No signature file is installed (only valid for user-level policy).
    Unsigned,
    /// The Ed25519 signature matches the configured image key.
    Valid,
    /// A signature exists but does not verify (or no key is configured).
    Invalid(String),
}

impl SignatureState {
    pub fn label(&self) -> String {
        match self {
            Self::Unsigned => "unsigned".to_string(),
            Self::Valid => "valid".to_string(),
            Self::Invalid(reason) => format!("invalid: {reason}"),
        }
    }

    pub fn is_valid(&self) -> bool {
        matches!(self, Self::Valid)
    }
}

/// A policy after signature checking and tier enforcement.
pub struct ResolvedPolicy {
    pub policy: AppPolicy,
    pub source: Option<PathBuf>,
    pub signature: SignatureState,
    /// The manifest requested `system` but could not prove it; the tier was
    /// forced back to `user`.
    pub tier_denied: bool,
}

impl AppPolicy {
    /// System manifest directory (`AURORA_POLICY_DIR` in development).
    pub fn system_dir() -> PathBuf {
        env::var_os("AURORA_POLICY_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/usr/lib/aurora/policies"))
    }

    /// Image policy public key (`AURORA_POLICY_PUBKEY` in development).
    pub fn public_key_path() -> PathBuf {
        env::var_os("AURORA_POLICY_PUBKEY")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/etc/aurora/policy.pub"))
    }

    /// Administrator policy directory (`AURORA_ADMIN_POLICY_DIR` in
    /// development).
    ///
    /// The image directory is read-only and updated only with the image. This
    /// one lets an administrator add or override a manifest on a running
    /// system without rebuilding it; it is root-owned and must not be
    /// writable by group or others.
    pub fn admin_dir() -> PathBuf {
        env::var_os("AURORA_ADMIN_POLICY_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/etc/aurora/policies"))
    }

    fn admin_dir_is_overridden() -> bool {
        env::var_os("AURORA_ADMIN_POLICY_DIR").is_some()
    }

    /// Parse and verify a manifest against an Ed25519 key.
    pub fn verify_signed(bytes: &[u8], signature_hex: &str, key_hex: &str) -> Result<()> {
        use ed25519_dalek::{Signature, VerifyingKey};

        let key: [u8; 32] = hex::decode(key_hex.trim())
            .context("policy public key is not valid hex")?
            .try_into()
            .map_err(|_| anyhow::anyhow!("policy public key must be 32 bytes"))?;
        let verifying = VerifyingKey::from_bytes(&key).context("invalid policy public key")?;
        let signature: [u8; 64] = hex::decode(signature_hex.trim())
            .context("policy signature is not valid hex")?
            .try_into()
            .map_err(|_| anyhow::anyhow!("policy signature must be 64 bytes"))?;
        verifying
            .verify_strict(bytes, &Signature::from_bytes(&signature))
            .context("policy signature does not match the manifest")
    }

    /// Sign manifest bytes with a 32-byte Ed25519 seed. Returns
    /// `(signature hex, public key hex)`.
    pub fn sign_manifest(seed_hex: &str, bytes: &[u8]) -> Result<(String, String)> {
        use ed25519_dalek::{Signer, SigningKey};

        let seed: [u8; 32] = hex::decode(seed_hex.trim())
            .context("signing key is not valid hex")?
            .try_into()
            .map_err(|_| anyhow::anyhow!("signing key must be a 32-byte seed"))?;
        let signing = SigningKey::from_bytes(&seed);
        let signature = signing.sign(bytes);
        Ok((
            hex::encode(signature.to_bytes()),
            hex::encode(signing.verifying_key().to_bytes()),
        ))
    }

    fn verify_manifest_file(bytes: &[u8], signature_path: &Path, key_path: &Path) -> Result<()> {
        let signature = fs::read_to_string(signature_path)
            .with_context(|| format!("reading policy signature {}", signature_path.display()))?;
        let key = fs::read_to_string(key_path).with_context(|| {
            format!(
                "reading policy public key {} (set AURORA_POLICY_PUBKEY in development)",
                key_path.display()
            )
        })?;
        Self::verify_signed(bytes, &signature, &key)
    }

    /// Resolve the effective policy for an app from the paths in the
    /// environment.
    pub fn resolve(id: &AppId, explicit: Option<&Path>) -> Result<ResolvedPolicy> {
        Self::resolve_with(id, explicit, &PolicyInputs::from_env(id))
    }

    /// Resolve the effective policy for an app from explicit paths.
    ///
    /// Precedence: the image manifest, then an administrator manifest from
    /// the admin directory, then the user file. Both system sources must
    /// carry a valid Ed25519 signature from the image policy key; an
    /// unverifiable source is ignored and grants nothing. The user file may
    /// adjust ordinary permissions but never promotes the trust tier.
    pub fn resolve_with(
        id: &AppId,
        explicit: Option<&Path>,
        inputs: &PolicyInputs,
    ) -> Result<ResolvedPolicy> {
        if let Some(path) = explicit {
            let bytes =
                fs::read(path).with_context(|| format!("reading policy {}", path.display()))?;
            let mut policy: AppPolicy = serde_json::from_slice(&bytes)
                .with_context(|| format!("parsing policy {}", path.display()))?;
            let signature_path = path.with_extension("sig");
            let signature = if signature_path.exists() {
                match Self::verify_manifest_file(&bytes, &signature_path, &inputs.public_key) {
                    Ok(()) => SignatureState::Valid,
                    Err(err) => SignatureState::Invalid(format!("{err:#}")),
                }
            } else {
                SignatureState::Unsigned
            };
            let mut tier_denied = false;
            if policy.tier == TrustTier::System && !signature.is_valid() {
                policy.tier = TrustTier::User;
                tier_denied = true;
            }
            return Ok(ResolvedPolicy {
                policy,
                source: Some(path.to_path_buf()),
                signature,
                tier_denied,
            });
        }

        let mut policy = AppPolicy::default();
        let mut source = None;
        let mut signature = SignatureState::Unsigned;
        let mut tier_denied = false;

        let mut manifests = vec![(inputs.system_dir.clone(), false)];
        if let Some(admin) = &inputs.admin_dir {
            manifests.push((admin.clone(), true));
        }
        for (directory, is_admin) in manifests {
            let path = directory.join(format!("{id}.json"));
            if !path.exists() {
                continue;
            }
            if is_admin && inputs.check_admin_ownership && !admin_manifest_trusted(&path) {
                // An admin directory that anyone can write is not an admin
                // directory. Keep any valid image policy, but never trust
                // this file.
                if !signature.is_valid() {
                    signature = SignatureState::Invalid(format!(
                        "administrator policy {} is not root-owned and not group/world writable",
                        path.display()
                    ));
                }
                continue;
            }
            let bytes =
                fs::read(&path).with_context(|| format!("reading policy {}", path.display()))?;
            let parsed: AppPolicy = match serde_json::from_slice(&bytes) {
                Ok(parsed) => parsed,
                Err(err) => {
                    // A malformed administrator file must not brick launches;
                    // ignore it and keep the image policy.
                    if is_admin {
                        if !signature.is_valid() {
                            signature = SignatureState::Invalid(format!(
                                "parsing {}: {err}",
                                path.display()
                            ));
                        }
                        continue;
                    }
                    return Err(err).with_context(|| format!("parsing policy {}", path.display()));
                }
            };
            match Self::verify_manifest_file(
                &bytes,
                &path.with_extension("sig"),
                &inputs.public_key,
            ) {
                Ok(()) => {
                    policy = parsed;
                    source = Some(path);
                    signature = SignatureState::Valid;
                }
                Err(err) => {
                    // Do not trust a single field of an unverifiable manifest.
                    if parsed.tier == TrustTier::System {
                        tier_denied = true;
                    }
                    if !signature.is_valid() {
                        signature = SignatureState::Invalid(format!("{err:#}"));
                    }
                }
            }
        }

        if let Some(user_path) = inputs.user_policy.as_ref().filter(|path| path.exists()) {
            let mut user = Self::load(user_path)?;
            if user.tier == TrustTier::System && !signature.is_valid() {
                tier_denied = true;
            }
            // The verified manifest alone decides whether this component is
            // system-tier; a user-writable file cannot promote itself.
            user.tier = policy.tier;
            policy = user;
            source = Some(user_path.clone());
        }

        Ok(ResolvedPolicy {
            policy,
            source,
            signature,
            tier_denied,
        })
    }
}

/// Where a policy is read from.
///
/// The image directory is read-only and replaced only with the image. The
/// administrator directory lives in `/etc` and lets root add or override a
/// manifest on a running system. Both are signature-checked; only the admin
/// directory additionally needs an ownership check, because the image is
/// protected by its read-only mount.
pub struct PolicyInputs {
    pub system_dir: PathBuf,
    pub admin_dir: Option<PathBuf>,
    pub public_key: PathBuf,
    pub user_policy: Option<PathBuf>,
    /// Whether the admin directory and its manifest must be root-owned and
    /// not group/world writable. A development override points at a writable
    /// temporary directory and skips the check.
    pub check_admin_ownership: bool,
}

impl PolicyInputs {
    pub fn from_env(id: &AppId) -> Self {
        Self {
            system_dir: AppPolicy::system_dir(),
            admin_dir: Some(AppPolicy::admin_dir()),
            public_key: AppPolicy::public_key_path(),
            user_policy: AppPolicy::path_for(id),
            check_admin_ownership: !AppPolicy::admin_dir_is_overridden(),
        }
    }
}

/// Root-owned and not writable by group or others. `mode` may include the
/// file-type bits; only the permission bits are inspected.
fn admin_metadata_trusted(uid: u32, mode: u32) -> bool {
    uid == 0 && mode & 0o022 == 0
}

/// Whether an administrator manifest may be trusted at all.
fn admin_manifest_trusted(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    let Ok(file) = fs::symlink_metadata(path) else {
        return false;
    };
    if !file.file_type().is_file() {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    let Ok(directory) = fs::symlink_metadata(parent) else {
        return false;
    };
    directory.file_type().is_dir()
        && admin_metadata_trusted(file.uid(), file.mode())
        && admin_metadata_trusted(directory.uid(), directory.mode())
}

/// A filtered session bus exposing only the portal service and any
/// explicitly allowed names.
///
/// The proxy lives outside the sandbox; the app only sees the proxy's Unix
/// socket, bound at `/run/app/bus`.
pub struct DbusProxy {
    child: Child,
    socket: PathBuf,
    gate: Option<sni_gate::SniBusGate>,
    _private_dir: Option<tempfile::TempDir>,
}

impl DbusProxy {
    pub fn start(space: &AppSpace, extra_talk: &[String]) -> Result<Self> {
        let address = env::var_os("DBUS_SESSION_BUS_ADDRESS")
            .context("portals requested but DBUS_SESSION_BUS_ADDRESS is not set")?;
        let socket = space.runtime().join("bus");
        let _ = fs::remove_file(&socket);
        let child = spawn_xdg_dbus_proxy(&address, &socket, true, None, None, extra_talk)?;
        Ok(Self {
            child,
            socket,
            gate: None,
            _private_dir: None,
        })
    }

    /// Start a per-launch filtered bus for a sandboxed AppImage exposing
    /// `org.kde.StatusNotifierWatcher`, strictly gated
    /// `org.kde.StatusNotifierItem-<pid>-<seq>` ownership, MPRIS, and (when
    /// enabled) XDG portals.
    ///
    /// Returns `Ok(None)` when the session has no `DBUS_SESSION_BUS_ADDRESS`
    /// or `xdg-dbus-proxy` is unavailable, so offline/headless tests still run.
    pub fn start_for_appimage(
        id: &AppId,
        desktop_id: Option<&str>,
        image: &Path,
        policy: &AppPolicy,
    ) -> Result<Option<Self>> {
        let Some(address) = env::var_os("DBUS_SESSION_BUS_ADDRESS") else {
            return Ok(None);
        };
        if address.is_empty() {
            return Ok(None);
        }
        // Keep the upstream proxy socket in a private per-launch host tempdir
        // that is never mounted into the sandbox; the sandbox only ever sees
        // `gate_socket` through `SniBusGate`.
        let private_dir = tempfile::Builder::new()
            .prefix("aurora-appd-bus-")
            .tempdir()
            .context("creating private AppImage D-Bus proxy directory")?;
        let _ = fs::set_permissions(private_dir.path(), fs::Permissions::from_mode(0o700));
        let upstream_socket = private_dir.path().join("upstream.sock");
        let gate_socket = private_dir.path().join("bus");
        let own_app_id = desktop_id.filter(|name| is_safe_own_app_bus_name(name));
        let child = match spawn_xdg_dbus_proxy(
            &address,
            &upstream_socket,
            policy.portals,
            Some((id, image)),
            own_app_id,
            &policy.dbus_talk,
        ) {
            Ok(child) => child,
            Err(err) if !policy.portals => {
                eprintln!("aurora-appd: AppImage tray/MPRIS bus proxy unavailable: {err:#}");
                return Ok(None);
            }
            Err(err) => return Err(err),
        };
        let gate_app_id = desktop_id
            .filter(|name| validate_bus_name(name).is_ok())
            .unwrap_or(id.as_str())
            .to_string();
        let gate_policy = sni_gate::SniGatePolicy {
            app_id: Some(gate_app_id),
            extra_talk: policy.dbus_talk.clone(),
            web_access: (!policy.portals)
                .then(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(policy.network))),
        };
        let gate = sni_gate::SniBusGate::start(gate_socket.clone(), upstream_socket, gate_policy)?;
        Ok(Some(Self {
            child,
            socket: gate_socket,
            gate: Some(gate),
            _private_dir: Some(private_dir),
        }))
    }

    pub fn allow_web_links(&self) {
        if let Some(gate) = &self.gate {
            gate.allow_web_links();
        }
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    pub fn stop(&mut self) {
        if let Some(mut gate) = self.gate.take() {
            gate.stop();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.socket);
    }
}

/// Tie a host helper to its owner even if SIGKILL skips the normal Drop path.
pub fn child_lifetime(command: &mut Command) {
    use std::{io, os::unix::process::CommandExt};

    let parent = std::process::id();
    // SAFETY: the hook uses only Linux syscalls and constructs errors without
    // allocation. Recheck the parent to cover its death between fork and prctl.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() as u32 != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
}

fn spawn_xdg_dbus_proxy(
    address: &OsStr,
    socket: &Path,
    portals: bool,
    appimage: Option<(&AppId, &Path)>,
    own_app_id: Option<&str>,
    extra_talk: &[String],
) -> Result<Child> {
    let proxy =
        env::var_os("AURORA_DBUS_PROXY").unwrap_or_else(|| OsString::from("xdg-dbus-proxy"));
    let mut command = Command::new(proxy);
    command.arg(address).arg(socket).arg("--filter");
    if portals {
        command
            .arg("--talk=org.freedesktop.portal.Desktop")
            .arg("--see=org.freedesktop.portal.Desktop");
    }
    if let Some((id, image)) = appimage {
        // Electron probes FileChooser.version before deciding between
        // the desktop picker and its in-process GTK fallback.
        if !portals {
            // The portal hands out a scoped PipeWire fd only after Start
            // receives consent. Never mount pipewire-0 or grant RemoteDesktop.
            for member in [
                "CreateSession",
                "SelectSources",
                "Start",
                "OpenPipeWireRemote",
            ] {
                command.arg(format!("--call=org.freedesktop.portal.Desktop=org.freedesktop.portal.ScreenCast.{member}@/org/freedesktop/portal/desktop"));
            }
            command
                .arg("--call=org.freedesktop.portal.Desktop=org.freedesktop.portal.Session.Close@/org/freedesktop/portal/desktop/session/*")
                .arg("--call=org.freedesktop.portal.Desktop=org.freedesktop.portal.Request.Close@/org/freedesktop/portal/desktop/request/*")
                .arg("--broadcast=org.freedesktop.portal.Desktop=org.freedesktop.portal.Session.Closed@/org/freedesktop/portal/desktop/session/*")
                .arg("--call=org.freedesktop.portal.Desktop=org.freedesktop.DBus.Properties.Get@/org/freedesktop/portal/desktop")
                .arg("--call=org.freedesktop.portal.Desktop=org.freedesktop.DBus.Properties.GetAll@/org/freedesktop/portal/desktop")
                .arg("--call=org.freedesktop.portal.Desktop=org.freedesktop.portal.OpenURI.OpenURI@/org/freedesktop/portal/desktop")
                .arg("--call=org.freedesktop.portal.Desktop=org.freedesktop.portal.Settings.ReadAll@/org/freedesktop/portal/desktop")
                .arg("--call=org.freedesktop.portal.Desktop=org.freedesktop.portal.Screenshot.Screenshot@/org/freedesktop/portal/desktop")
                .arg("--call=org.freedesktop.portal.Desktop=org.freedesktop.portal.FileChooser.OpenFile@/org/freedesktop/portal/desktop")
                .arg("--call=org.freedesktop.portal.Desktop=org.freedesktop.portal.FileChooser.SaveFile@/org/freedesktop/portal/desktop")
                .arg("--broadcast=org.freedesktop.portal.Desktop=org.freedesktop.portal.Request.Response@/org/freedesktop/portal/desktop/request/*");
        }
        capture_method(&mut command, id, image)?;
        command
            .arg("--talk=org.kde.StatusNotifierWatcher")
            .arg("--see=org.kde.StatusNotifierWatcher")
            // `SniBusGate` strictly restricts `org.kde.*` ownership to
            // `org.kde.StatusNotifierItem-<pid>-<seq>` before forwarding here.
            .arg("--own=org.kde.*")
            .arg("--own=org.mpris.MediaPlayer2.*");
    }
    if let Some(app_id) = own_app_id {
        // Allow GApplication / GtkApplication AppImages to register their own
        // reverse-DNS desktop ID while blocking all reserved system namespaces.
        validate_bus_name(app_id)?;
        command.arg(format!("--own={app_id}"));
    }
    for name in extra_talk {
        validate_bus_name(name)?;
        command.arg(format!("--talk={name}"));
        command.arg(format!("--see={name}"));
    }
    start_proxy(command, socket)
}

fn capture_method(command: &mut Command, id: &AppId, image: &Path) -> Result<()> {
    // Identify the launch on the host proxy, never from the message body.
    command.env("AURORA_CAPTURE_ID", id.as_str())
            .env("AURORA_CAPTURE_IMAGE", image)
            .env("AURORA_CAPTURE_GENERATION", screenshot_grants::generation(image)?)
            .arg("--call=org.freedesktop.impl.portal.desktop.aurora=org.aurora.AppImageScreenshot.Capture@/org/freedesktop/portal/desktop")
            .arg("--call=org.freedesktop.impl.portal.desktop.aurora=org.aurora.AppImageScreenshot.CaptureSelection@/org/freedesktop/portal/desktop");
    Ok(())
}

fn start_proxy(mut command: Command, socket: &Path) -> Result<Child> {
    command.stdout(Stdio::null()).stderr(Stdio::null());
    child_lifetime(&mut command);
    let mut child = command.spawn().context("starting xdg-dbus-proxy")?;
    for _ in 0..200 {
        if socket.exists() {
            return Ok(child);
        }
        if let Some(status) = child.try_wait().context("polling xdg-dbus-proxy")? {
            bail!("xdg-dbus-proxy exited during startup: {status}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = child.kill();
    let _ = child.wait();
    bail!(
        "xdg-dbus-proxy did not create its socket at {}",
        socket.display()
    );
}

impl Drop for DbusProxy {
    fn drop(&mut self) {
        self.stop();
    }
}

fn validate_bus_name(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > 255 {
        bail!("invalid D-Bus name length: {name:?}");
    }
    if name.starts_with(':') || name.starts_with('.') {
        bail!("invalid D-Bus name: {name}");
    }
    if !name
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || ".-_".contains(character))
    {
        bail!("invalid D-Bus name: {name}");
    }
    Ok(())
}

/// Whether an AppImage's `desktop_id` is safe to grant `--own=<desktop_id>` on
/// `xdg-dbus-proxy` so `GApplication` / `GtkApplication` apps can register
/// their own single-instance name without reaching any system/desktop service.
fn is_safe_own_app_bus_name(name: &str) -> bool {
    if validate_bus_name(name).is_err() {
        return false;
    }
    let segments: Vec<&str> = name.split('.').collect();
    if segments.len() < 3
        || segments
            .iter()
            .any(|seg| seg.is_empty() || seg.as_bytes()[0].is_ascii_digit())
    {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    let blocked_prefixes = [
        "org.freedesktop.",
        "org.aurora.",
        "io.aurora.",
        "org.kde.",
        "org.fcitx.",
        "org.ibus.",
        "org.maliit.",
        "org.gtk.",
        "org.a11y.",
        "ca.desrt.dconf",
        "org.bluez.",
        "org.pipewire.",
        "org.pulseaudio.",
        "com.canonical.",
    ];
    if blocked_prefixes.iter().any(|p| lower.starts_with(p)) {
        return false;
    }
    if let Some(tail) = lower.strip_prefix("org.gnome.") {
        let head = tail.split(['.', '-']).next().unwrap_or("");
        if matches!(
            head,
            "" | "shell"
                | "sessionmanager"
                | "settingsdaemon"
                | "keyring"
                | "mutter"
                | "screensaver"
                | "panel"
                | "desktop"
                | "onlineaccounts"
                | "gdm"
                | "evolution"
                | "controlcenter"
        ) {
            return false;
        }
    }
    true
}

/// Session audit trail for application launches.
///
/// Records identity, resolved policy and the executable name. Deliberately
/// does not record arguments (they can contain secrets).
pub struct AuditLog;

/// Result of walking the audit log's hash chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditVerification {
    pub entries: usize,
    /// 1-based line number of the first entry that does not match the chain.
    pub broken_at: Option<usize>,
    pub reason: Option<String>,
}

impl AuditVerification {
    pub fn is_ok(&self) -> bool {
        self.broken_at.is_none()
    }
}

impl AuditLog {
    pub fn path() -> Option<PathBuf> {
        let base = env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("state"))
            })?;
        Some(base.join("aurora").join("audit").join("apps.log"))
    }

    pub fn record(
        space: &AppSpace,
        id: &AppId,
        policy: &AppPolicy,
        program: &OsStr,
        signature: &SignatureState,
    ) -> Result<()> {
        let program = Path::new(program)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "?".to_string());
        let mut entry = serde_json::Map::new();
        entry.insert("time".into(), serde_json::json!(timestamp()));
        entry.insert("event".into(), serde_json::json!("launch"));
        entry.insert("id".into(), serde_json::json!(id.as_str()));
        entry.insert("app_space".into(), serde_json::json!(space.root()));
        entry.insert("program".into(), serde_json::json!(program));
        entry.insert("policy".into(), serde_json::json!(policy));
        entry.insert(
            "policy_signature".into(),
            serde_json::json!(signature.label()),
        );
        Self::append(entry)
    }

    /// Record a user-initiated policy change (for example a network grant).
    pub fn record_policy(id: &AppId, policy: &AppPolicy) -> Result<()> {
        let mut entry = serde_json::Map::new();
        entry.insert("time".into(), serde_json::json!(timestamp()));
        entry.insert("event".into(), serde_json::json!("policy"));
        entry.insert("id".into(), serde_json::json!(id.as_str()));
        entry.insert("policy".into(), serde_json::json!(policy));
        Self::append(entry)
    }

    /// Record a user-completed drag-and-drop portal authorization into a sandbox.
    ///
    /// Records only sanitized basenames (never host directory paths) so the
    /// audit trail documents which files were granted without leaking host
    /// filesystem layout.
    pub fn record_dnd_share(id: &AppId, mode: &str, names: &[String]) -> Result<()> {
        let mut entry = serde_json::Map::new();
        entry.insert("time".into(), serde_json::json!(timestamp()));
        entry.insert("event".into(), serde_json::json!("dnd_portal_share"));
        entry.insert("id".into(), serde_json::json!(id.as_str()));
        entry.insert("mode".into(), serde_json::json!(mode));
        entry.insert("count".into(), serde_json::json!(names.len()));
        entry.insert("names".into(), serde_json::json!(names));
        Self::append(entry)
    }

    fn append(entry: serde_json::Map<String, serde_json::Value>) -> Result<()> {
        let Some(path) = Self::path() else {
            return Ok(());
        };
        let line = Self::append_entry(&path, entry)?;
        // Forwarding is best effort: a host without journald (a development
        // container or WSL) must still be able to launch apps.
        Self::forward(&line);
        Ok(())
    }

    /// Append one entry to `path`, extending the hash chain.
    ///
    /// Each entry carries `seq`, `prev` (the previous entry's hash) and its
    /// own `hash`, computed over `prev` plus the serialized entry without
    /// `hash`. Removing a line, editing one, reordering two or truncating the
    /// middle all break the chain at a detectable point.
    pub fn append_to(path: &Path, entry: serde_json::Map<String, serde_json::Value>) -> Result<()> {
        Self::append_entry(path, entry).map(|_| ())
    }

    fn append_entry(
        path: &Path,
        mut entry: serde_json::Map<String, serde_json::Value>,
    ) -> Result<Vec<u8>> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("creating audit directory {}", parent.display()))?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).ok();
        }
        use std::os::unix::fs::OpenOptionsExt;
        // Concurrent launches and Settings changes share a single chain.
        // Lock before reading the tail and keep the same inode until commit.
        let mut file = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
            .with_context(|| format!("opening audit log {}", path.display()))?;
        file.lock().context("locking the audit log")?;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        let (seq, previous) = Self::tail(&mut file)?;
        let next = seq.checked_add(1).context("audit sequence exhausted")?;
        entry.insert("seq".into(), serde_json::json!(next));
        entry.insert("prev".into(), serde_json::json!(previous));
        let body = serde_json::to_vec(&serde_json::Value::Object(entry.clone()))
            .context("serializing audit entry")?;
        let mut chain_input = Vec::with_capacity(previous.len() + body.len());
        chain_input.extend_from_slice(previous.as_bytes());
        chain_input.extend_from_slice(&body);
        let hash = aurora_common::trust::sha256_bytes(&chain_input);
        entry.insert("hash".into(), serde_json::json!(hash));
        let line = serde_json::to_vec(&serde_json::Value::Object(entry))
            .context("encoding audit entry")?;

        use std::io::Write;
        file.write_all(&line).context("writing audit entry")?;
        file.write_all(b"\n").context("terminating audit entry")?;
        Ok(line)
    }

    /// The last entry's `(seq, hash)`, or `(0, "")` for an empty log.
    fn tail(file: &mut fs::File) -> Result<(u64, String)> {
        use std::io::{Read, Seek, SeekFrom};
        // Chained appends only need the last entry. Reading a bounded tail
        // keeps appending O(1) as the log grows; a log line is far smaller
        // than this window.
        let length = file.metadata()?.len();
        let window = 64 * 1024;
        if length > window {
            file.seek(SeekFrom::Start(length - window))?;
        }
        let mut buffer = Vec::new();
        file.read_to_end(&mut buffer).context("reading audit log")?;
        if !buffer.is_empty() && !buffer.ends_with(b"\n") {
            bail!("the last audit entry is incomplete");
        }
        let text = String::from_utf8_lossy(&buffer);
        let Some(last) = text.lines().rev().find(|line| !line.trim().is_empty()) else {
            return Ok((0, String::new()));
        };
        let value: serde_json::Value = serde_json::from_str(last)
            .context("the last audit entry is unreadable; refusing to extend a broken chain")?;
        let seq = value
            .get("seq")
            .and_then(|value| value.as_u64())
            .context("the last audit entry has no seq")?;
        let hash = value
            .get("hash")
            .and_then(|value| value.as_str())
            .context("the last audit entry has no hash")?;
        Ok((seq, hash.to_string()))
    }

    /// Walk the hash chain and report the first mismatch.
    pub fn verify_file(path: &Path) -> Result<AuditVerification> {
        if !path.exists() {
            return Ok(AuditVerification {
                entries: 0,
                broken_at: None,
                reason: None,
            });
        }
        let text = {
            use std::io::Read;
            let mut file = fs::File::open(path)?;
            file.lock_shared()
                .context("locking the audit log for verification")?;
            let mut text = String::new();
            file.read_to_string(&mut text)
                .with_context(|| format!("reading audit log {}", path.display()))?;
            text
        };
        let mut entries = 0usize;
        let mut expected_seq = 1u64;
        let mut expected_prev = String::new();
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            entries += 1;
            let broken = |reason: String| AuditVerification {
                entries,
                broken_at: Some(index + 1),
                reason: Some(reason),
            };
            let value: serde_json::Value = match serde_json::from_str(line) {
                Ok(value) => value,
                Err(err) => return Ok(broken(format!("not JSON: {err}"))),
            };
            let Some(seq) = value.get("seq").and_then(|value| value.as_u64()) else {
                return Ok(broken("missing seq".to_string()));
            };
            let Some(previous) = value.get("prev").and_then(|value| value.as_str()) else {
                return Ok(broken("missing prev".to_string()));
            };
            let Some(hash) = value.get("hash").and_then(|value| value.as_str()) else {
                return Ok(broken("missing hash".to_string()));
            };
            if seq != expected_seq {
                return Ok(broken(format!("seq is {seq}, expected {expected_seq}")));
            }
            if previous != expected_prev {
                return Ok(broken(
                    "prev does not match the previous entry's hash".to_string(),
                ));
            }
            let mut body = value.clone();
            if let Some(object) = body.as_object_mut() {
                object.remove("hash");
            }
            let body_bytes = serde_json::to_vec(&body).context("serializing audit entry")?;
            let mut chain_input = Vec::with_capacity(previous.len() + body_bytes.len());
            chain_input.extend_from_slice(previous.as_bytes());
            chain_input.extend_from_slice(&body_bytes);
            let computed = aurora_common::trust::sha256_bytes(&chain_input);
            if computed != hash {
                return Ok(broken("entry hash does not match its contents".to_string()));
            }
            expected_prev = hash.to_string();
            expected_seq += 1;
        }
        Ok(AuditVerification {
            entries,
            broken_at: None,
            reason: None,
        })
    }

    /// Forward one entry to the journal, best effort.
    pub fn forward(line: &[u8]) {
        let socket = env::var_os("AURORA_JOURNAL_SOCKET")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/run/systemd/journal/socket"));
        let _ = Self::forward_to(&socket, line);
    }

    /// Send one native-protocol journal datagram. Public so the test can
    /// capture it on a private socket.
    pub fn forward_to(socket: &Path, line: &[u8]) -> Result<()> {
        use std::os::unix::net::UnixDatagram;

        let datagram = UnixDatagram::unbound().context("creating a journal datagram socket")?;
        let mut message = Vec::with_capacity(line.len() + 96);
        message.extend_from_slice(b"MESSAGE=");
        message.extend_from_slice(line);
        message.extend_from_slice(b"\nSYSLOG_IDENTIFIER=aurora-appd\nAURORA_AUDIT=1\nPRIORITY=5\n");
        datagram
            .send_to(&message, socket)
            .with_context(|| format!("forwarding an audit entry to {}", socket.display()))?;
        Ok(())
    }
}

fn timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// The writable directory tree owned by one application.
#[derive(Clone, Debug)]
pub struct AppSpace {
    root: PathBuf,
}

impl AppSpace {
    /// The parent directory of Aurora-managed app spaces.
    pub fn user_directory() -> Option<PathBuf> {
        let base = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"))
            })?;
        Some(base.join("aurora").join("apps"))
    }

    /// `$XDG_DATA_HOME/aurora/apps/<id>` (or `~/.local/share/...`).
    pub fn for_current_user(id: &AppId) -> Result<Self> {
        let base = Self::user_directory().context("neither XDG_DATA_HOME nor HOME is set")?;
        Ok(Self::at(base.join(id.as_str())))
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    pub fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    pub fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }

    pub fn config(&self) -> PathBuf {
        self.root.join("config")
    }

    pub fn runtime(&self) -> PathBuf {
        self.root.join("runtime")
    }

    /// The parent directory of Flatpak-managed app spaces.
    pub fn flatpak_user_directory() -> Option<PathBuf> {
        env::var_os("HOME").map(|home| PathBuf::from(home).join(".var/app"))
    }

    /// Flatpak's own per-app writable directory: `~/.var/app/<id>`.
    ///
    /// Used for auditing and reporting only; Flatpak sets up and mounts this
    /// tree itself, so it must not be rewritten by appd.
    pub fn flatpak_for_current_user(id: &AppId) -> Result<Self> {
        let base = Self::flatpak_user_directory().context("HOME is not set")?;
        Ok(Self::at(base.join(id.as_str())))
    }

    /// The application id encoded in the app-space path.
    pub fn id(&self) -> Option<AppId> {
        self.root
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| AppId::parse(name).ok())
    }

    /// Create the app space with owner-only permissions.
    ///
    /// Refuses symlinks for the app directory and every app-space
    /// subdirectory: a pre-planted link could otherwise redirect a writable
    /// bind mount at an unrelated path.
    pub fn ensure(&self) -> Result<()> {
        for directory in [
            self.root.clone(),
            self.home(),
            self.data(),
            self.cache(),
            self.config(),
            self.runtime(),
        ] {
            if let Ok(metadata) = fs::symlink_metadata(&directory) {
                if metadata.file_type().is_symlink() {
                    bail!("refusing symlinked app-space path {}", directory.display());
                }
                if !metadata.is_dir() {
                    bail!("app-space path is not a directory: {}", directory.display());
                }
            }
            fs::create_dir_all(&directory)
                .with_context(|| format!("creating {}", directory.display()))?;
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
                .with_context(|| format!("securing {}", directory.display()))?;
        }
        Ok(())
    }
}

struct DocumentBinding {
    documents: PathBuf,
}

/// Location of the read-only package inside an AppImage sandbox.
pub const APPIMAGE_PAYLOAD: &str = "/app/payload.AppImage";

/// A fully described sandbox invocation.
pub struct Sandbox {
    capture_compat: Option<tempfile::TempDir>,
    space: AppSpace,
    policy: AppPolicy,
    managed_network: bool,
    host_runtime: Option<PathBuf>,
    bus_socket: Option<PathBuf>,
    /// The trusted input method: same filesystem/network sandbox, but it keeps
    /// the caller's cgroup (a user service, not an app scope) because the
    /// compositor only grants the IME capability outside app scopes, and its
    /// engines are pinned to the signed image.
    trusted_ime: bool,
}

/// Use the installed resolver for the isolated link. Keeping it separate from
/// the host resolver also works on systems where /etc/resolv.conf is mounted.
pub fn managed_network_resolver() -> Result<PathBuf> {
    Ok(env::current_exe()?
        .parent()
        .and_then(Path::parent)
        .context("finding the Aurora installation prefix")?
        .join("share/aurora/network-resolv.conf"))
}

impl Sandbox {
    pub fn new(space: AppSpace, policy: AppPolicy) -> Self {
        let host_runtime = env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        let bus_socket = policy.portals.then(|| space.runtime().join("bus"));
        Self {
            space,
            policy,
            capture_compat: None,
            managed_network: false,
            host_runtime,
            bus_socket,
            trusted_ime: false,
        }
    }

    /// The trusted input method's sandbox.
    ///
    /// No network, no GPU, Wayland only. The process stays in the unit's own
    /// cgroup instead of a transient `aurora-app-*.scope`; an application
    /// cannot start a user unit, and the app-scope check still refuses a
    /// sandboxed app that executes fcitx5 inside its own scope.
    pub fn ime(space: AppSpace) -> Self {
        let host_runtime = env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        Self {
            space,
            capture_compat: None,
            managed_network: false,
            policy: AppPolicy {
                network: false,
                wayland: true,
                gpu: false,
                portals: false,
                ..AppPolicy::default()
            },
            host_runtime,
            bus_socket: None,
            trusted_ime: true,
        }
    }

    pub fn space(&self) -> &AppSpace {
        &self.space
    }

    pub fn policy(&self) -> &AppPolicy {
        &self.policy
    }

    /// The caller has already placed the payload in a private network namespace.
    pub fn set_managed_network(&mut self, managed: bool) {
        self.managed_network = managed;
    }

    /// Override the filtered D-Bus socket bound at `/run/app/bus`.
    pub fn set_bus_socket(&mut self, socket: Option<PathBuf>) {
        self.bus_socket = socket;
    }

    /// Resolve the FUSE document directory for this app when the portal has
    /// mounted it. The marker tells the portal that this sandbox has the
    /// current mount bound, so it can share originals instead of copying.
    fn document_binding(&self) -> Option<DocumentBinding> {
        let runtime = self.host_runtime.as_ref()?;
        let id = self.space.id()?;
        let marker = runtime
            .join("aurora")
            .join("doc-bindings")
            .join(id.as_str());
        let binding = self.try_document_binding(runtime, &id);
        if binding.is_none() {
            // Never leave a marker from an earlier mount behind: the portal
            // would treat this launch as bound to a dead filesystem.
            let _ = fs::remove_file(marker);
        }
        binding
    }

    fn try_document_binding(&self, runtime: &Path, id: &AppId) -> Option<DocumentBinding> {
        let mount_id = fs::read_to_string(runtime.join("aurora").join("doc-ready")).ok()?;
        let mount_id = mount_id.trim();
        if mount_id.is_empty() {
            return None;
        }
        let documents = runtime.join("aurora").join("doc").join(id.as_str());
        // This lookup also materializes the app directory inside the FUSE
        // filesystem. A dead mount fails here and we fall back to the app's
        // regular portal directory.
        if !fs::metadata(&documents)
            .map(|metadata| metadata.is_dir())
            .unwrap_or(false)
        {
            return None;
        }
        let markers = runtime.join("aurora").join("doc-bindings");
        fs::create_dir_all(&markers).ok()?;
        fs::set_permissions(&markers, fs::Permissions::from_mode(0o700)).ok()?;
        let marker = markers.join(id.as_str());
        // The first line is the mount identity; the second lets the portal
        // detect an appd that was SIGKILLed and close its documents.
        fs::write(&marker, format!("{mount_id}\n{}\n", std::process::id())).ok()?;
        fs::set_permissions(&marker, fs::Permissions::from_mode(0o600)).ok()?;
        Some(DocumentBinding { documents })
    }

    /// Remove this launch's binding marker after the sandbox exits. The portal
    /// then revokes the app's documents immediately instead of waiting for a
    /// portal restart.
    pub fn cleanup_document_binding(&self) {
        let (Some(runtime), Some(id)) = (&self.host_runtime, self.space.id()) else {
            return;
        };
        let marker = runtime
            .join("aurora")
            .join("doc-bindings")
            .join(id.as_str());
        let _ = fs::remove_file(marker);
    }

    /// Build the `bwrap` command for `program args...`.
    pub fn command(&self, program: &OsStr, args: &[OsString]) -> Result<Command> {
        self.command_with_appimage(program, args, None, None)
    }

    pub fn command_with_appimage(
        &self,
        program: &OsStr,
        args: &[OsString],
        appimage: Option<&Path>,
        exec_result: Option<&OsStr>,
    ) -> Result<Command> {
        let bwrap = env::var_os("AURORA_BWRAP").unwrap_or_else(|| OsString::from("bwrap"));
        let mut command = Command::new(&bwrap);

        command
            .arg("--unshare-user")
            .arg("--unshare-pid")
            .arg("--unshare-ipc")
            .arg("--unshare-uts")
            .arg("--unshare-cgroup")
            .arg("--die-with-parent")
            .arg("--new-session")
            .arg("--cap-drop")
            .arg("ALL");
        if !self.policy.network && !self.managed_network {
            command.arg("--unshare-net");
        }

        command.arg("--ro-bind").arg("/usr").arg("/usr");
        for link in ["bin", "sbin", "lib", "lib64"] {
            let target = Path::new("/usr").join(link);
            if target.exists() {
                command
                    .arg("--symlink")
                    .arg(format!("usr/{link}"))
                    .arg(format!("/{link}"));
            }
        }
        command
            .arg("--proc")
            .arg("/proc")
            .arg("--dev")
            .arg("/dev")
            .arg("--tmpfs")
            .arg("/tmp");

        // A deliberately small /etc allow-list: enough for the dynamic loader,
        // fonts, time zone and passwd lookups, but no machine secrets. A
        // private tmpfs plus the read-only remount below also prevents apps
        // from writing plausible-looking system config.
        command.arg("--tmpfs").arg("/etc");
        for path in [
            "/etc/ld.so.cache",
            "/etc/fonts",
            "/etc/localtime",
            "/etc/passwd",
            "/etc/group",
            "/etc/nsswitch.conf",
            // Distro-managed symlinks under /usr/bin (such as /usr/bin/awk ->
            // /etc/alternatives/awk -> /usr/bin/gawk) and Fedora's NSS trust
            // link resolve through /etc/alternatives; it holds no secrets.
            "/etc/alternatives",
        ] {
            if Path::new(path).exists() {
                command.arg("--ro-bind").arg(path).arg(path);
            }
        }
        if self.policy.network || self.managed_network {
            // Networked apps (including Electron/Chromium AppImages using NSS
            // and OpenSSL) need loopback resolution and the system's public CA
            // trust store. `/etc/ssl/cert.pem` symlinks into `/etc/pki/ca-trust`.
            // Deliberately skip `/etc/pki/tls/private` and machine secrets.
            for path in [
                "/etc/hosts",
                "/etc/ssl",
                "/etc/ca-certificates",
                "/etc/ca-certificates.conf",
                "/etc/pki/ca-trust",
                "/etc/pki/nssdb",
                "/etc/pki/tls/certs",
                "/etc/pki/tls/cert.pem",
                "/etc/pki/tls/openssl.cnf",
                "/etc/pki/tls/openssl.d",
                "/etc/pki/tls/ct_log_list.cnf",
                "/etc/pki/tls/fips_local.cnf",
                "/etc/crypto-policies",
                "/etc/pkcs11",
            ] {
                if Path::new(path).exists() {
                    command.arg("--ro-bind").arg(path).arg(path);
                }
            }
        }
        if self.managed_network {
            command
                .arg("--ro-bind")
                .arg(managed_network_resolver()?)
                .arg("/etc/resolv.conf");
        } else if self.policy.network && Path::new("/etc/resolv.conf").exists() {
            command
                .arg("--ro-bind")
                .arg("/etc/resolv.conf")
                .arg("/etc/resolv.conf");
        }

        command.arg("--dir").arg("/app").arg("--dir").arg("/run");
        if let Some(path) = appimage {
            // The rest of the installation directory can contain other apps' files.
            command.arg("--ro-bind").arg(path).arg(APPIMAGE_PAYLOAD);
        }

        for (host, guest) in [
            (self.space.home(), "/app/home"),
            (self.space.data(), "/app/data"),
            (self.space.cache(), "/app/cache"),
            (self.space.config(), "/app/config"),
        ] {
            command.arg("--bind").arg(host).arg(guest);
        }
        // Fontconfig reads XDG_DATA_HOME/fonts. Share only the installer’s
        // directory so the app sees the account's fonts without the host home.
        if !self.trusted_ime
            && let Some(fonts) = aurora_common::installed_font_dir()
            && fonts
                .symlink_metadata()
                .is_ok_and(|metadata| metadata.is_dir())
        {
            command
                .arg("--ro-bind")
                .arg(fonts)
                .arg("/app/data/fonts/aurora-user");
        }
        command
            .arg("--bind")
            .arg(self.space.runtime())
            .arg("/run/app");

        // The trusted IME loads engines from the signed image only. fcitx5
        // searches `$XDG_DATA_HOME/fcitx5/addon`, which is writable app space;
        // bind the image's addon directory over it so a file dropped there
        // can never become code running inside the trusted IME process.
        // Dictionaries and configuration stay writable.
        if self.trusted_ime && Path::new("/usr/share/fcitx5/addon").is_dir() {
            // Use the sandbox path, not the host path: the app-space bind
            // makes /app/data a separate mount from the host directory, and a
            // mount over the host path would not be visible inside it.
            command
                .arg("--dir")
                .arg("/app/data/fcitx5")
                .arg("--dir")
                .arg("/app/data/fcitx5/addon")
                .arg("--ro-bind")
                .arg("/usr/share/fcitx5/addon")
                .arg("/app/data/fcitx5/addon");
        }
        // Expose the image's verified rime-ice + Octagram LM tree read-only at
        // `/usr/share/rime-data` inside the sandbox when present.
        if self.trusted_ime && Path::new("/usr/share/aurora/rime-data").is_dir() {
            command
                .arg("--ro-bind")
                .arg("/usr/share/aurora/rime-data")
                .arg("/usr/share/rime-data");

            // Rime Lua searches the user directory before the shared data.
            // Use the same image scripts in both locations so a learned
            // dictionary can remain writable without shadowing IME code.
            if Path::new("/usr/share/aurora/rime-data/lua").is_dir() {
                command
                    .arg("--dir")
                    .arg("/app/data/fcitx5/rime")
                    .arg("--ro-bind")
                    .arg("/usr/share/aurora/rime-data/lua")
                    .arg("/app/data/fcitx5/rime/lua")
                    .arg("--ro-bind")
                    .arg("/dev/null")
                    .arg("/app/data/fcitx5/rime/rime.lua")
                    .arg("--setenv")
                    .arg("LUA_CPATH")
                    .arg("");
            }
        }

        // When the portal's FUSE document filesystem is mounted before this
        // app starts, bind only this app's virtual directory over the regular
        // portal folder. Files added later appear here immediately because
        // the whole FUSE mount is already visible inside the sandbox.
        if let Some(binding) = self.document_binding() {
            command
                .arg("--bind")
                .arg(&binding.documents)
                .arg("/app/home/portal");
        }

        // The seccomp helper is the same binary, bound read-only inside the
        // sandbox. It installs the syscall deny-list and then execs the app.
        let helper = std::env::current_exe().context("locating seccomp helper")?;
        let helper = helper.canonicalize().unwrap_or(helper);
        command
            .arg("--ro-bind")
            .arg(&helper)
            .arg("/run/aurora-exec");
        // Glycin normally starts its decoder with a nested bwrap, which
        // cannot mount or unshare under our application seccomp profile.
        let glycin = appimage.is_some() && Path::new("/usr/libexec/glycin-loaders/2+").is_dir();
        if glycin {
            command.args(["--symlink", "/run/aurora-exec", "/run/aurora-tools/bwrap"]);
        }

        let desktop_tools = appimage.is_some() && self.bus_socket.is_some() && self.policy.wayland;
        if desktop_tools && let Some(dir) = &self.capture_compat {
            command
                .arg("--ro-bind")
                .arg(dir.path())
                .arg("/run/aurora-capture");
        }
        if desktop_tools {
            for tool in ["grim", "xdg-open"] {
                command.args([
                    "--symlink",
                    "/run/aurora-exec",
                    &format!("/run/aurora-tools/{tool}"),
                ]);
            }
        }
        let wayland = if self.policy.wayland {
            self.wayland_socket()
        } else {
            None
        };
        if let Some(socket) = &wayland {
            command
                .arg("--ro-bind")
                .arg(socket)
                .arg("/run/app/wayland-0");
        }

        if let Some(bus) = &self.bus_socket {
            command.arg("--ro-bind").arg(bus).arg("/run/app/bus");
        }

        if self.policy.gpu {
            gpu::apply_sandbox_gpu_mounts(&mut command);
        }

        // Everything outside the app-space mounts is read-only: the sandbox
        // root and its private /etc. Submounts (app space, /tmp, /dev) stay
        // writable because this remount is not recursive.
        command
            .arg("--remount-ro")
            .arg("/etc")
            .arg("--remount-ro")
            .arg("/");

        command.arg("--clearenv");
        let mut set = |key: &str, value: &OsStr| {
            command.arg("--setenv").arg(key).arg(value);
        };
        let path = if glycin || desktop_tools {
            "/run/aurora-tools:/usr/bin:/usr/sbin:/bin:/sbin"
        } else {
            "/usr/bin:/usr/sbin:/bin:/sbin"
        };
        set("PATH", OsStr::new(path));
        set("HOME", OsStr::new("/app/home"));
        set("XDG_DATA_HOME", OsStr::new("/app/data"));
        set("XDG_CACHE_HOME", OsStr::new("/app/cache"));
        set("XDG_CONFIG_HOME", OsStr::new("/app/config"));
        set("XDG_RUNTIME_DIR", OsStr::new("/run/app"));
        set("XDG_SESSION_TYPE", OsStr::new("wayland"));
        set("XDG_CURRENT_DESKTOP", OsStr::new("Aurora"));
        if let Some(user) = env::var_os("USER") {
            set("USER", &user);
        }
        if let Some(logname) = env::var_os("LOGNAME") {
            set("LOGNAME", &logname);
        }
        if let Some(lang) = env::var_os("LANG") {
            set("LANG", &lang);
        } else {
            set("LANG", OsStr::new("C.UTF-8"));
        }
        if let Some(term) = env::var_os("TERM") {
            set("TERM", &term);
        }
        if wayland.is_some() {
            set("WAYLAND_DISPLAY", OsStr::new("wayland-0"));
            if !self.trusted_ime {
                // Guide cross-platform toolkits inside AppImages to prefer
                // native Wayland while preserving automatic X11 fallback for
                // X11-only packages.
                set("QT_QPA_PLATFORM", OsStr::new("wayland;xcb"));
                set("ELECTRON_OZONE_PLATFORM_HINT", OsStr::new("auto"));
                set("GDK_BACKEND", OsStr::new("wayland,x11"));
                if let Some(backend) = env::var_os("WGPU_BACKEND").filter(|v| !v.is_empty()) {
                    set("WGPU_BACKEND", &backend);
                } else if self.policy.gpu
                    && gpu::prefer_wgpu_vulkan(true, None, Path::new("/sys/class/drm"))
                {
                    set("WGPU_BACKEND", OsStr::new("vulkan"));
                }
            }
        }
        if desktop_tools {
            set("GTK_USE_PORTAL", OsStr::new("1"));
        }
        if self.bus_socket.is_some() {
            set(
                "DBUS_SESSION_BUS_ADDRESS",
                OsStr::new("unix:path=/run/app/bus"),
            );
        }
        if let Some(image) = appimage {
            // Keep per-app temporary sockets (such as Chromium's SingletonSocket)
            // inside the app's own isolated runtime directory so a second launch
            // can hand off to the existing instance without sharing host `/tmp`.
            let app_tmp = self.space.runtime().join("tmp");
            use std::os::unix::fs::OpenOptionsExt;
            fs::create_dir_all(&app_tmp)?;
            let tmp = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
                .open(&app_tmp)?;
            tmp.set_permissions(fs::Permissions::from_mode(0o700))?;
            let (available, executable) = aurora_apps::compatibility::filesystem(&app_tmp)?;
            if !executable {
                return Err(std::io::Error::from_raw_os_error(libc::EACCES))
                    .context("AppImage TMPDIR is mounted noexec");
            }
            // Compressed size is a lower-bound estimate, not a reservation.
            let needed = fs::metadata(image)?.len();
            if available < needed {
                return Err(std::io::Error::from_raw_os_error(libc::ENOSPC))
                    .context("insufficient space in AppImage TMPDIR");
            }
            // Child Type 2 runtimes cannot rely on a host FUSE mount.
            set("APPIMAGE_EXTRACT_AND_RUN", OsStr::new("1"));
            set("TMPDIR", OsStr::new("/run/app/tmp"));
        }
        if self.trusted_ime {
            // Remove user-writable data directories from the addon search
            // path; engines are signed image content.
            set("XDG_DATA_DIRS", OsStr::new("/usr/share"));
        }

        // libxcb tries the abstract X11 address before the filesystem socket.
        // Even an app granted network access must not share the host's
        // abstract sockets when it is given a private DISPLAY.
        let private_x11 = appimage.is_some()
            && wayland.is_some()
            && (!self.policy.network || self.managed_network);
        command
            .arg("--chdir")
            .arg("/app/home")
            .arg("--")
            .arg("/run/aurora-exec")
            .arg("seccomp-exec");
        if private_x11 {
            command.args(["--", "/run/aurora-exec", "app-image-exec"]);
        }
        if appimage.is_some() {
            // Keep private X11 outside the payload tree so it cannot delay shutdown.
            command.args(["--", "/run/aurora-exec", "supervise"]);
        }
        if let Some(name) = exec_result {
            command.arg("--exec-result").arg(name);
        }
        command.arg("--").arg(program).args(args);

        let key = self
            .space
            .root()
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("app");
        if self.trusted_ime {
            // The unit's cgroup is the identity the compositor trusts; a
            // transient app scope would make it look like an application.
            return Ok(command);
        }
        Ok(wrap_in_user_scope(command, key, &self.policy))
    }

    fn wayland_socket(&self) -> Option<PathBuf> {
        let runtime = self.host_runtime.as_ref()?;
        let display = env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| OsString::from("wayland-0"));
        let socket = runtime.join(display);
        socket.exists().then_some(socket)
    }
}

/// Wrap a command in a transient systemd user scope with the policy's
/// resource ceilings. Scopes are preferred over services: they cannot outlive
/// the session and need no unit files.
fn wrap_in_user_scope(command: Command, key: &str, policy: &AppPolicy) -> Command {
    if !cgroup_available() {
        return command;
    }
    let program = command.get_program().to_os_string();
    let arguments: Vec<OsString> = command.get_args().map(OsStr::to_os_string).collect();
    let unit = app_scope_name(key);
    let memory = policy.memory_max_mb.clamp(64, 65_536);
    let tasks = policy.pids_max.clamp(32, 65_536);
    let cpu = policy.cpu_quota_percent.clamp(10, 1_600);
    let mut wrapped = Command::new("systemd-run");
    wrapped
        .arg("--user")
        .arg("--scope")
        .arg("--quiet")
        .arg("--collect")
        .arg("-p")
        .arg(format!("MemoryMax={memory}M"))
        .arg("-p")
        .arg("MemorySwapMax=0")
        .arg("-p")
        .arg(format!("TasksMax={tasks}"))
        .arg("-p")
        .arg(format!("CPUQuota={cpu}%"))
        .arg("--unit")
        .arg(&unit)
        .arg("--")
        .arg(program)
        .args(arguments);
    wrapped
}

pub fn app_scope_name(key: &str) -> String {
    launch_scope(key, std::process::id())
}

/// The portal knows the appd pid from its authenticated proxy peer.
pub fn launch_scope(key: &str, appd_pid: u32) -> String {
    let key = key.replace('.', "-");
    format!("aurora-app-{key}-{appd_pid}.scope")
}

/// Select the installed ref while resolving policy by the application ID.
#[derive(Clone, Copy, Default)]
pub struct FlatpakTarget<'a> {
    pub capture: Option<&'a capture_compat::FlatpakCapture>,
    pub user: bool,
    pub system: bool,
    pub arch: Option<&'a str>,
    pub branch: Option<&'a str>,
}

/// Build a `flatpak run` invocation.
///
/// Flatpak owns the filesystem sandbox for these applications; Aurora's layer
/// contributes the network decision, the resource scope, audit and the
/// compositor's refusal to hand any trusted Wayland capability to the app.
pub fn flatpak_command(
    id: &AppId,
    policy: &AppPolicy,
    arguments: &[OsString],
    file: Option<&Path>,
    target: FlatpakTarget<'_>,
) -> Command {
    build_flatpak_command(id, policy, arguments, file, target, false)
}

/// Allow the Flatpak portal to spawn offline subsandboxes while preventing
/// requests to its separate host command API during a managed launch.
pub fn isolated_flatpak_command(
    id: &AppId,
    policy: &AppPolicy,
    arguments: &[OsString],
    file: Option<&Path>,
    target: FlatpakTarget<'_>,
) -> Command {
    build_flatpak_command(id, policy, arguments, file, target, true)
}

fn build_flatpak_command(
    id: &AppId,
    policy: &AppPolicy,
    arguments: &[OsString],
    file: Option<&Path>,
    target: FlatpakTarget<'_>,
    managed_network: bool,
) -> Command {
    build_flatpak_command_with_drm(
        id,
        policy,
        arguments,
        file,
        target,
        managed_network,
        env::var_os("WGPU_BACKEND").as_deref(),
        Path::new("/sys/class/drm"),
    )
}

#[allow(clippy::too_many_arguments)]
fn build_flatpak_command_with_drm(
    id: &AppId,
    policy: &AppPolicy,
    arguments: &[OsString],
    file: Option<&Path>,
    target: FlatpakTarget<'_>,
    managed_network: bool,
    wgpu_backend: Option<&OsStr>,
    drm_sysfs: &Path,
) -> Command {
    let flatpak = env::var_os("AURORA_FLATPAK").unwrap_or_else(|| OsString::from("flatpak"));
    // Run flatpak through appd's OOM shim so the whole application tree starts
    // at oom_score_adj=500 and is killed before the session. flatpak's own
    // bwrap must keep mount/unshare, so this is not the seccomp wrapper.
    let runner = env::current_exe().unwrap_or_else(|_| PathBuf::from("aurora-appd"));
    let mut command = Command::new(&runner);
    command
        .arg("oom-exec")
        .arg("--")
        .arg(flatpak)
        .arg("run")
        .arg("--die-with-parent");
    if target.user {
        command.arg("--user");
    } else if target.system {
        command.arg("--system");
    }
    if let Some(arch) = target.arch {
        command.arg(format!("--arch={arch}"));
    }
    if let Some(branch) = target.branch {
        command.arg(format!("--branch={branch}"));
    }
    if managed_network {
        command
            .arg("--unshare=network")
            .arg("--nosocket=session-bus")
            .arg("--no-talk-name=org.freedesktop.Flatpak");
    } else {
        if policy.network {
            command.arg("--share=network");
        } else {
            command.arg("--unshare=network");
        }
        for name in &policy.dbus_talk {
            if validate_bus_name(name).is_ok() {
                command.arg(format!("--talk-name={name}"));
            }
        }
    }
    // Grant the hardened shell tray watcher universally (including under
    // managed-network consent launches) so third-party Flatpaks can register
    // via their unique bus name. Never interpose a host-side D-Bus proxy in
    // front of `flatpak run` (and never widen to `--own-name=org.kde.*`):
    // `flatpak-portal`, `xdg-desktop-portal` and `xdg-document-portal` resolve
    // `/proc/<peer-pid>/root/.flatpak-info` from the direct `SO_PEERCRED` peer
    // on the session bus, so proxying through host `aurora-appd` makes
    // `org.freedesktop.portal.Flatpak.Spawn` reject every Chromium/Electron
    // and glycin Flatpak and strips portal app-ID isolation.
    command.arg("--talk-name=org.kde.StatusNotifierWatcher");
    if policy.wayland {
        command
            .arg("--socket=wayland")
            .arg("--env=GTK_USE_PORTAL=1")
            .arg("--env=ELECTRON_OZONE_PLATFORM_HINT=auto");
    } else {
        command.arg("--nosocket=wayland");
    }
    if file.is_some() {
        command.arg("--file-forwarding");
    }
    if policy.wayland
        && let Some(capture) = target.capture
    {
        capture.options(&mut command);
    }
    command.arg("--env=XDG_CURRENT_DESKTOP=Aurora");
    if gpu::prefer_wgpu_vulkan(policy.wayland, wgpu_backend, drm_sysfs) {
        // wgpu-hal's Wayland GLES path uses EGL_SINGLE_BUFFER, resizes via
        // wl_egl_window_resize without recreating the EGLSurface, and presents
        // with a Y-flipped glBlitFramebuffer onto framebuffer 0. Under Mesa's
        // SVGA3D (vmwgfx) OpenGL driver in VirtualBox/VMware guests, wgpu apps
        // that prefer non-CPU adapters over software Vulkan pick SVGA3D GL and
        // stay deformed after interactive resize. Steering wgpu to Vulkan uses
        // the Flatpak runtime's llvmpipe Vulkan ICD while leaving SVGA3D 3D
        // acceleration intact for Chromium, GTK4 and other non-wgpu apps.
        command.arg("--env=WGPU_BACKEND=vulkan");
    }
    command.arg(id.as_str());
    if id.as_str() == "org.ppsspp.PPSSPP"
        && fs::read_to_string("/sys/class/dmi/id/product_name")
            .is_ok_and(|name| name.trim() == "VirtualBox")
        && !arguments.iter().any(|argument| {
            argument == "--graphics" || argument.as_encoded_bytes().starts_with(b"--graphics=")
        })
    {
        // PPSSPP's SDL OpenGL initialization can fail on the VirtualBox
        // guest even with a usable Vulkan device (including software Vulkan).
        command.arg("--graphics=vulkan");
    }
    command.args(arguments);
    if let Some(file) = file {
        command.arg("@@").arg(file).arg("@@");
    }
    let mut command = wrap_in_user_scope(command, id.as_str(), policy);
    command.env("FLATPAK_BWRAP", runner);
    // Flatpak uses the host DISPLAY to locate the XWayland socket only for
    // packages whose existing permissions allow it.
    if let Some(display) = session_xwayland_display() {
        command.env("DISPLAY", display);
    }
    command
}

fn session_xwayland_display() -> Option<String> {
    let configured = env::var_os("AURORA_XWAYLAND_DISPLAY_FILE").map(PathBuf::from);
    let display = configured.as_deref().and_then(read_xwayland_display);
    if display.is_some()
        || env::var_os("DISPLAY").is_some_and(|value| !value.is_empty())
        || !env::var("WAYLAND_DISPLAY").is_ok_and(|value| value.starts_with("wayland-aurora-"))
    {
        return display;
    }

    // A terminal or store activated on D-Bus can inherit Wayland without the
    // compositor's private environment variable. The session already
    // publishes the display number for those launches.
    // greetd publishes the display inside the authenticated user's runtime
    // directory. D-Bus activation can lose the explicit marker variable.
    if let Some(runtime) = env::var_os("XDG_RUNTIME_DIR")
        && let Some(display) = read_xwayland_display(&Path::new(&runtime).join("xwayland-display"))
    {
        return Some(display);
    }
    let runtime = env::var_os("AURORA_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run/aurora"));
    let uid = unsafe { libc::geteuid() };
    read_xwayland_display(&runtime.join(format!("xwayland-display-{uid}")))
}

fn read_xwayland_display(path: &Path) -> Option<String> {
    let value = fs::read_to_string(path).ok()?;
    let display = value.trim();
    let number = display.strip_prefix(':')?;
    if !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    number.parse::<u32>().ok()?;
    Some(display.to_owned())
}

/// True when a transient systemd user scope can be created.
///
/// Set `AURORA_APPD_NO_CGROUP=1` to test the filesystem sandbox on systems
/// without a running user manager.
pub fn cgroup_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        if env::var_os("AURORA_APPD_NO_CGROUP").is_some() {
            return false;
        }
        Command::new("systemd-run")
            .args([
                "--user",
                "--scope",
                "--quiet",
                "-p",
                "MemoryMax=64M",
                "--",
                "true",
            ])
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    })
}

/// Install the app syscall deny-list.
///
/// The filter allows everything except the kernel surfaces an ordinary
/// application has no business touching: mounts, namespaces, ptrace, BPF,
/// keyrings, perf, module loading, reboot, swap, chroot/mknod and
/// open_by_handle_at. It is installed after the sandbox is built and inherited
/// across exec.
pub fn apply_seccomp() -> Result<()> {
    let mut rules = BTreeMap::new();
    for syscall in [
        libc::SYS_mount,
        libc::SYS_umount2,
        libc::SYS_pivot_root,
        libc::SYS_chroot,
        libc::SYS_unshare,
        libc::SYS_setns,
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
        libc::SYS_bpf,
        libc::SYS_keyctl,
        libc::SYS_add_key,
        libc::SYS_request_key,
        libc::SYS_perf_event_open,
        libc::SYS_init_module,
        libc::SYS_finit_module,
        libc::SYS_delete_module,
        libc::SYS_kexec_load,
        libc::SYS_kexec_file_load,
        libc::SYS_reboot,
        libc::SYS_swapon,
        libc::SYS_swapoff,
        libc::SYS_open_by_handle_at,
        libc::SYS_name_to_handle_at,
        libc::SYS_mknod,
        libc::SYS_mknodat,
        // io_uring and userfaultfd are kernel attack surfaces an application
        // sandbox has no use for. Apps that rely on io_uring fall back to
        // epoll/threads when setup fails.
        libc::SYS_io_uring_setup,
        libc::SYS_io_uring_enter,
        libc::SYS_io_uring_register,
        libc::SYS_userfaultfd,
    ] {
        rules.insert(syscall, Vec::new());
    }
    let arch = if cfg!(target_arch = "x86_64") {
        TargetArch::x86_64
    } else if cfg!(target_arch = "aarch64") {
        TargetArch::aarch64
    } else {
        bail!("unsupported architecture for the seccomp profile");
    };
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EPERM as u32),
        arch,
    )
    .map_err(|error| anyhow::anyhow!("building seccomp filter: {error:?}"))?;
    let program: BpfProgram = filter
        .try_into()
        .map_err(|error| anyhow::anyhow!("compiling seccomp filter: {error:?}"))?;
    seccompiler::apply_filter(&program)
        .map_err(|error| anyhow::anyhow!("installing seccomp filter: {error:?}"))?;
    Ok(())
}

/// Only appd and trusted desktop clients see the host path. The IME gets
/// this socket alone, mounted read-only at /run/app/bus.
pub fn ime_bus_path() -> Result<PathBuf> {
    let dir = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").context("missing runtime directory")?);
    anyhow::ensure!(
        dir.is_absolute()
            && dir.to_str().is_some_and(|s| s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(&b))),
        "invalid IME runtime directory"
    );
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(&dir)?;
    // SAFETY: geteuid has no preconditions.
    anyhow::ensure!(
        meta.is_dir() && meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0,
        "unsafe IME runtime directory"
    );
    Ok(dir.join("aurora-ime.bus"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_ids_are_validated() {
        assert!(AppId::parse("org.aurora.Terminal").is_ok());
        assert!(AppId::parse("com.example-app_2").is_ok());
        assert!(AppId::parse("").is_err());
        assert!(AppId::parse("../escape").is_err());
        assert!(AppId::parse("org/aurora").is_err());
        assert!(AppId::parse("org aurora").is_err());
        assert!(AppId::parse(".hidden").is_err());
    }

    #[test]
    fn app_space_has_separate_directories() {
        let space = AppSpace::at("/tmp/aurora-appd-test/org.example.App");
        assert_eq!(
            space.home(),
            Path::new("/tmp/aurora-appd-test/org.example.App/home")
        );
        assert_eq!(
            space.data(),
            Path::new("/tmp/aurora-appd-test/org.example.App/data")
        );
        assert_eq!(
            space.cache(),
            Path::new("/tmp/aurora-appd-test/org.example.App/cache")
        );
        assert_eq!(
            space.config(),
            Path::new("/tmp/aurora-appd-test/org.example.App/config")
        );
        assert_eq!(
            space.runtime(),
            Path::new("/tmp/aurora-appd-test/org.example.App/runtime")
        );
    }

    #[test]
    fn default_policy_isolates_the_network_and_app_space() {
        let space = AppSpace::at("/tmp/aurora-appd-test/org.example.App");
        let sandbox = Sandbox::new(space, AppPolicy::default());
        let command = sandbox.command(OsStr::new("/bin/sh"), &[]).unwrap();
        let arguments = command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();

        assert!(arguments.contains(&"--unshare-net".to_string()));
        assert!(arguments.contains(&"--clearenv".to_string()));
        assert!(arguments.windows(3).any(|window| {
            window[0] == "--bind"
                && window[1] == "/tmp/aurora-appd-test/org.example.App/home"
                && window[2] == "/app/home"
        }));
        assert!(
            arguments
                .windows(2)
                .any(|window| window[0] == "--remount-ro" && window[1] == "/")
        );
        if Path::new("/etc/alternatives").exists() {
            assert!(arguments.windows(3).any(|w| {
                w[0] == "--ro-bind" && w[1] == "/etc/alternatives" && w[2] == "/etc/alternatives"
            }));
        }
    }

    #[test]
    fn wayland_toolkit_hints_follow_wayland_socket_availability() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("wayland-0");
        fs::write(&sock, b"").unwrap();
        let space = AppSpace::at(dir.path().join("app"));
        let mut sandbox = Sandbox::new(space, AppPolicy::default());
        sandbox.host_runtime = Some(dir.path().to_path_buf());
        let command = sandbox.command(OsStr::new("/bin/sh"), &[]).unwrap();
        let args: Vec<String> = command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        for (k, v) in [
            ("QT_QPA_PLATFORM", "wayland;xcb"),
            ("ELECTRON_OZONE_PLATFORM_HINT", "auto"),
            ("GDK_BACKEND", "wayland,x11"),
        ] {
            assert!(
                args.windows(3)
                    .any(|w| w[0] == "--setenv" && w[1] == k && w[2] == v),
                "missing {k}={v} in {args:?}"
            );
        }
    }

    #[test]
    fn policy_round_trips_through_disk() {
        let dir = std::env::temp_dir().join(format!("aurora-policy-test-{}", std::process::id()));
        let path = dir.join("org.example.App.json");
        let policy = AppPolicy {
            network: true,
            wayland: false,
            gpu: false,
            memory_max_mb: 768,
            pids_max: 128,
            cpu_quota_percent: 75,
            portals: true,
            dbus_talk: vec!["org.example.Service".to_string()],
            ..AppPolicy::default()
        };
        policy.save_to(&path).unwrap();
        assert_eq!(AppPolicy::load(&path).unwrap(), policy);
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn portals_add_a_filtered_bus_bind() {
        let space = AppSpace::at("/tmp/aurora-appd-test/org.example.App");
        let policy = AppPolicy {
            portals: true,
            dbus_talk: vec!["org.example.Service".to_string()],
            ..AppPolicy::default()
        };
        let sandbox = Sandbox::new(space, policy);
        let command = sandbox.command(OsStr::new("/bin/sh"), &[]).unwrap();
        let arguments = command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(arguments.windows(3).any(|window| {
            window[0] == "--ro-bind"
                && window[1] == "/tmp/aurora-appd-test/org.example.App/runtime/bus"
                && window[2] == "/run/app/bus"
        }));
        assert!(
            arguments
                .iter()
                .any(|argument| argument == "unix:path=/run/app/bus")
        );
    }

    #[test]
    fn dbus_names_are_validated() {
        assert!(validate_bus_name("org.example.Service").is_ok());
        assert!(validate_bus_name("").is_err());
        assert!(validate_bus_name(":1.42").is_err());
        assert!(validate_bus_name("org example").is_err());
        assert!(validate_bus_name("--talk=everything").is_err());
    }

    #[test]
    fn network_policy_can_opt_out_of_network_namespace() {
        let space = AppSpace::at("/tmp/aurora-appd-test/org.example.App");
        let policy = AppPolicy {
            network: true,
            ..AppPolicy::default()
        };
        let sandbox = Sandbox::new(space, policy);
        let command = sandbox.command(OsStr::new("/bin/sh"), &[]).unwrap();
        let arguments = command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(!arguments.contains(&"--unshare-net".to_string()));
        if Path::new("/etc/hosts").exists() {
            assert!(
                arguments.windows(3).any(|w| {
                    w[0] == "--ro-bind" && w[1] == "/etc/hosts" && w[2] == "/etc/hosts"
                })
            );
        }
        if Path::new("/etc/ssl").exists() {
            assert!(
                arguments
                    .windows(3)
                    .any(|w| { w[0] == "--ro-bind" && w[1] == "/etc/ssl" && w[2] == "/etc/ssl" })
            );
        }
        if Path::new("/etc/resolv.conf").exists() {
            assert!(arguments.windows(3).any(|w| {
                w[0] == "--ro-bind" && w[1] == "/etc/resolv.conf" && w[2] == "/etc/resolv.conf"
            }));
        }
    }

    #[test]
    fn offline_policy_omits_network_etc_files() {
        let space = AppSpace::at("/tmp/aurora-appd-test/org.example.Offline");
        let sandbox = Sandbox::new(space, AppPolicy::default());
        let command = sandbox.command(OsStr::new("/bin/sh"), &[]).unwrap();
        let arguments = command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(arguments.contains(&"--unshare-net".to_string()));
        assert!(!arguments.iter().any(|arg| arg == "/etc/resolv.conf"));
        assert!(!arguments.iter().any(|arg| arg == "/etc/ssl"));
        assert!(!arguments.iter().any(|arg| arg == "/etc/pki/ca-trust"));
    }

    #[test]
    fn policy_signatures_round_trip_and_detect_tampering() {
        // Fixed seed so the test is deterministic; the signature is over the
        // exact manifest bytes.
        let seed = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        let manifest = br#"{"tier":"system","network":true}"#;
        let (signature, public_key) = AppPolicy::sign_manifest(seed, manifest).unwrap();
        assert_eq!(signature.len(), 128);
        assert_eq!(public_key.len(), 64);
        AppPolicy::verify_signed(manifest, &signature, &public_key).unwrap();

        let tampered = br#"{"tier":"system","network":false}"#;
        assert!(AppPolicy::verify_signed(tampered, &signature, &public_key).is_err());
        assert!(AppPolicy::verify_signed(manifest, &signature, "00").is_err());
    }

    #[test]
    fn flatpak_command_follows_network_policy() {
        let id = AppId::parse("org.example.Flatpak").unwrap();
        let command = flatpak_command(
            &id,
            &AppPolicy::default(),
            &[],
            None,
            FlatpakTarget::default(),
        );
        let arguments = command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(arguments.contains(&"run".to_string()));
        assert!(arguments.contains(&"--unshare=network".to_string()));
        assert!(arguments.contains(&"--socket=wayland".to_string()));
        assert!(arguments.contains(&"--die-with-parent".to_string()));
        assert!(arguments.contains(&"org.example.Flatpak".to_string()));
        assert!(!arguments.iter().any(|argument| argument == "--unshare-net"));

        let policy = AppPolicy {
            network: true,
            ..AppPolicy::default()
        };
        let command = flatpak_command(&id, &policy, &[], None, FlatpakTarget::default());
        let arguments = command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(arguments.contains(&"--share=network".to_string()));
        assert!(!arguments.contains(&"--unshare=network".to_string()));
        assert!(arguments.contains(&"--talk-name=org.kde.StatusNotifierWatcher".to_string()));
    }

    #[test]
    fn flatpak_command_forwards_policy_dbus_talk_except_when_isolated() {
        let id = AppId::parse("org.example.TrayApp").unwrap();
        let policy = AppPolicy {
            dbus_talk: vec!["org.example.Helper".to_string()],
            ..AppPolicy::default()
        };
        let normal = flatpak_command(&id, &policy, &[], None, FlatpakTarget::default());
        let normal_args: Vec<String> = normal
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(normal_args.contains(&"--talk-name=org.kde.StatusNotifierWatcher".to_string()));
        assert!(normal_args.contains(&"--talk-name=org.example.Helper".to_string()));
        assert!(!normal_args.contains(&"--own-name=org.kde.*".to_string()));

        let isolated = isolated_flatpak_command(&id, &policy, &[], None, FlatpakTarget::default());
        let isolated_args: Vec<String> = isolated
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(isolated_args.contains(&"--talk-name=org.kde.StatusNotifierWatcher".to_string()));
        assert!(!isolated_args.contains(&"--talk-name=org.example.Helper".to_string()));
        assert!(!isolated_args.contains(&"--own-name=org.kde.*".to_string()));
        assert!(!isolated_args.contains(&"--bus-address".to_string()));
    }

    #[test]
    fn flatpak_command_prefers_wgpu_vulkan_on_vmwgfx_unless_overridden() {
        use std::os::unix::fs::symlink;

        let vmwgfx_dir = policy_test_dir("flatpak-vmwgfx");
        fs::create_dir_all(vmwgfx_dir.join("card0/device")).unwrap();
        symlink(
            "../../../bus/pci/drivers/vmwgfx",
            vmwgfx_dir.join("card0/device/driver"),
        )
        .unwrap();

        let amd_dir = policy_test_dir("flatpak-amdgpu");
        fs::create_dir_all(amd_dir.join("card0/device")).unwrap();
        symlink(
            "../../../bus/pci/drivers/amdgpu",
            amd_dir.join("card0/device/driver"),
        )
        .unwrap();

        let id = AppId::parse("ai.storyteller.artcraft-launcher").unwrap();
        let command = build_flatpak_command_with_drm(
            &id,
            &AppPolicy::default(),
            &[],
            None,
            FlatpakTarget::default(),
            false,
            None,
            &vmwgfx_dir,
        );
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let env_pos = args
            .iter()
            .position(|arg| arg == "--env=WGPU_BACKEND=vulkan")
            .expect("vmwgfx Wayland Flatpak must pass --env=WGPU_BACKEND=vulkan");
        let id_pos = args
            .iter()
            .position(|arg| arg == id.as_str())
            .expect("app id must appear in flatpak run args");
        assert!(
            env_pos < id_pos,
            "--env=WGPU_BACKEND=vulkan must be a flatpak run option before the app id"
        );

        // Explicit caller override, non-Wayland policy, and non-vmwgfx DRM must not inject it.
        for (wayland, override_env, drm_dir) in [
            (true, Some(OsStr::new("gl")), &vmwgfx_dir),
            (false, None, &vmwgfx_dir),
            (true, None, &amd_dir),
        ] {
            let policy = AppPolicy {
                wayland,
                ..AppPolicy::default()
            };
            let command = build_flatpak_command_with_drm(
                &id,
                &policy,
                &[],
                None,
                FlatpakTarget::default(),
                false,
                override_env,
                drm_dir,
            );
            assert!(
                !command
                    .get_args()
                    .any(|arg| arg == "--env=WGPU_BACKEND=vulkan")
            );
        }

        fs::remove_dir_all(&vmwgfx_dir).unwrap();
        fs::remove_dir_all(&amd_dir).unwrap();
    }

    const TEST_SEED: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn policy_test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-appd-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Write a manifest, optionally signing it. The public key is written
    /// next to it so the returned inputs can point at it.
    fn write_manifest(
        dir: &Path,
        id: &AppId,
        policy: &AppPolicy,
        key_path: &Path,
        seed: Option<&str>,
    ) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let path = dir.join(format!("{id}.json"));
        let bytes = serde_json::to_vec(policy).unwrap();
        fs::write(&path, &bytes).unwrap();
        if let Some(seed) = seed {
            let (signature, public) = AppPolicy::sign_manifest(seed, &bytes).unwrap();
            fs::write(path.with_extension("sig"), signature).unwrap();
            fs::write(key_path, public).unwrap();
        }
        path
    }

    fn test_inputs(
        system: &Path,
        admin: Option<&Path>,
        user: Option<&Path>,
        key: &Path,
    ) -> PolicyInputs {
        PolicyInputs {
            system_dir: system.to_path_buf(),
            admin_dir: admin.map(Path::to_path_buf),
            public_key: key.to_path_buf(),
            user_policy: user.map(Path::to_path_buf),
            check_admin_ownership: false,
        }
    }

    #[test]
    fn an_admin_manifest_overrides_the_image_manifest() {
        let root = policy_test_dir("admin-override");
        let system = root.join("image");
        let admin = root.join("admin");
        let key = root.join("policy.pub");
        let id = AppId::parse("org.example.App").unwrap();
        write_manifest(
            &system,
            &id,
            &AppPolicy {
                network: false,
                ..AppPolicy::default()
            },
            &key,
            Some(TEST_SEED),
        );
        let admin_path = write_manifest(
            &admin,
            &id,
            &AppPolicy {
                tier: TrustTier::System,
                network: true,
                ..AppPolicy::default()
            },
            &key,
            Some(TEST_SEED),
        );
        let inputs = test_inputs(&system, Some(&admin), None, &key);
        let resolved = AppPolicy::resolve_with(&id, None, &inputs).unwrap();
        assert!(resolved.policy.network, "the admin manifest must win");
        assert_eq!(resolved.policy.tier, TrustTier::System);
        assert_eq!(resolved.source.as_deref(), Some(admin_path.as_path()));
        assert!(resolved.signature.is_valid());
        assert!(!resolved.tier_denied);
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn an_unsigned_admin_manifest_is_ignored() {
        let root = policy_test_dir("admin-unsigned");
        let system = root.join("image");
        let admin = root.join("admin");
        let key = root.join("policy.pub");
        let id = AppId::parse("org.example.App").unwrap();
        let image_path = write_manifest(
            &system,
            &id,
            &AppPolicy {
                network: false,
                ..AppPolicy::default()
            },
            &key,
            Some(TEST_SEED),
        );
        write_manifest(
            &admin,
            &id,
            &AppPolicy {
                tier: TrustTier::System,
                network: true,
                ..AppPolicy::default()
            },
            &key,
            None,
        );
        let inputs = test_inputs(&system, Some(&admin), None, &key);
        let resolved = AppPolicy::resolve_with(&id, None, &inputs).unwrap();
        assert!(
            !resolved.policy.network,
            "an unsigned admin manifest grants nothing"
        );
        assert_eq!(resolved.source.as_deref(), Some(image_path.as_path()));
        assert!(
            resolved.signature.is_valid(),
            "the image manifest is still the winner"
        );
        assert!(
            resolved.tier_denied,
            "the admin request for system tier is recorded"
        );
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_malformed_admin_manifest_keeps_the_image_policy() {
        let root = policy_test_dir("admin-malformed");
        let system = root.join("image");
        let admin = root.join("admin");
        let key = root.join("policy.pub");
        let id = AppId::parse("org.example.App").unwrap();
        write_manifest(
            &system,
            &id,
            &AppPolicy {
                network: false,
                ..AppPolicy::default()
            },
            &key,
            Some(TEST_SEED),
        );
        fs::create_dir_all(&admin).unwrap();
        fs::write(admin.join(format!("{id}.json")), b"{ not json").unwrap();
        let inputs = test_inputs(&system, Some(&admin), None, &key);
        let resolved = AppPolicy::resolve_with(&id, None, &inputs).unwrap();
        assert!(!resolved.policy.network);
        assert!(resolved.signature.is_valid());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_user_manifest_cannot_promote_the_trust_tier() {
        let root = policy_test_dir("user-tier");
        let system = root.join("image");
        let key = root.join("policy.pub");
        let id = AppId::parse("org.example.App").unwrap();
        let user_path = root.join("user.json");
        fs::write(
            &user_path,
            serde_json::to_vec(&AppPolicy {
                tier: TrustTier::System,
                network: true,
                ..AppPolicy::default()
            })
            .unwrap(),
        )
        .unwrap();
        // No system manifest and no key: the user file is the only source.
        let inputs = test_inputs(&system, None, Some(&user_path), &key);
        let resolved = AppPolicy::resolve_with(&id, None, &inputs).unwrap();
        assert_eq!(resolved.policy.tier, TrustTier::User);
        assert!(resolved.tier_denied);
        assert!(
            resolved.policy.network,
            "ordinary permissions in the user file still apply"
        );
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn only_root_owned_directories_are_admin_policy_directories() {
        assert!(admin_metadata_trusted(0, 0o644));
        assert!(admin_metadata_trusted(0, 0o755));
        assert!(!admin_metadata_trusted(1000, 0o644));
        assert!(!admin_metadata_trusted(0, 0o664));
        assert!(!admin_metadata_trusted(0, 0o646));
        assert!(!admin_metadata_trusted(0, 0o777));
    }

    #[test]
    fn concurrent_launches_extend_one_audit_chain() {
        let root = policy_test_dir("audit-concurrent");
        let path = root.join("apps.log");
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    start.wait();
                    for _ in 0..32 {
                        AuditLog::append_to(&path, serde_json::Map::new()).unwrap();
                    }
                });
            }
        });
        let report = AuditLog::verify_file(&path).unwrap();
        assert!(report.is_ok(), "{report:?}");
        assert_eq!(report.entries, 256);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let bytes = fs::read(&path).unwrap();
        fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
        assert!(AuditLog::append_to(&path, serde_json::Map::new()).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_audit_chain_detects_edits() {
        let root = policy_test_dir("audit-chain");
        let path = root.join("apps.log");
        let entry = |event: &str| {
            let mut map = serde_json::Map::new();
            map.insert("event".into(), serde_json::json!(event));
            map
        };
        AuditLog::append_to(&path, entry("first")).unwrap();
        AuditLog::append_to(&path, entry("second")).unwrap();
        let report = AuditLog::verify_file(&path).unwrap();
        assert!(report.is_ok());
        assert_eq!(report.entries, 2);

        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replace("\"second\"", "\"third\"")).unwrap();
        let report = AuditLog::verify_file(&path).unwrap();
        assert!(!report.is_ok());
        assert_eq!(report.broken_at, Some(2));

        // A corrupted tail stops the chain instead of being papered over.
        fs::write(&path, "{ not json\n").unwrap();
        assert!(AuditLog::append_to(&path, entry("fourth")).is_err());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn an_audit_entry_is_forwarded_to_the_journal_socket() {
        use std::os::unix::net::UnixDatagram;

        let root = policy_test_dir("audit-journal");
        let socket_path = root.join("journal.sock");
        let socket = UnixDatagram::bind(&socket_path).unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(1)))
            .unwrap();
        AuditLog::forward_to(&socket_path, br#"{"event":"launch"}"#).unwrap();
        let mut buffer = [0u8; 1024];
        let read = socket.recv(&mut buffer).unwrap();
        let datagram = String::from_utf8_lossy(&buffer[..read]);
        assert!(datagram.starts_with("MESSAGE={\"event\":\"launch\"}"));
        assert!(datagram.contains("SYSLOG_IDENTIFIER=aurora-appd"));
        assert!(datagram.contains("AURORA_AUDIT=1"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn appimage_own_dbus_name_allows_app_ids_and_blocks_system_services() {
        assert!(is_safe_own_app_bus_name("com.mitchellh.ghostty"));
        assert!(is_safe_own_app_bus_name("io.github.example_app"));
        assert!(is_safe_own_app_bus_name("org.gnome.Loupe"));

        // Must never allow non-reverse-DNS or reserved system/desktop names.
        assert!(!is_safe_own_app_bus_name("ghostty"));
        assert!(!is_safe_own_app_bus_name("com.1bad.app"));
        assert!(!is_safe_own_app_bus_name("org.freedesktop.portal.Desktop"));
        assert!(!is_safe_own_app_bus_name("org.freedesktop.secrets"));
        assert!(!is_safe_own_app_bus_name("org.aurora.Settings"));
        assert!(!is_safe_own_app_bus_name("org.kde.kwalletd6"));
        assert!(!is_safe_own_app_bus_name("org.gnome.Shell"));
        assert!(!is_safe_own_app_bus_name("org.gnome.keyring"));
        assert!(!is_safe_own_app_bus_name("org.fcitx.Fcitx5"));
        assert!(!is_safe_own_app_bus_name("org.gtk.vfs.Daemon"));
    }
}
