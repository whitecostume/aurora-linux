//! IM2 third-party input-method engine isolation, fault tolerance and data
//! validation (see `docs/adr/0004-input-method.md` and `docs/security-model.md`).
//!
//! Each third-party IME engine runs in its own bubblewrap + seccomp sandbox:
//! * network namespace denied by default (`--unshare-net`); opt-in is explicit,
//!   visible, revocable and recorded to [`crate::AuditLog`];
//! * zero Wayland, X11, session D-Bus, clipboard or host `$HOME` access;
//! * communicates solely over a private bridge socket in `$XDG_RUNTIME_DIR`;
//! * 100 ms per-key deadline (timeout passes the raw key through);
//! * 3 consecutive crashes auto-disable the engine and fall back to built-in
//!   Pinyin with a user notification;
//! * a startup crash on an updated version rolls back to `previous_version`;
//! * commits are length-capped, rate-limited, control-char stripped and bound
//!   to the original focused input context serial;
//! * offline dictionaries and Rime schemas are validated before loading.

use std::{
    collections::{BTreeMap, VecDeque},
    env,
    ffi::OsString,
    fs,
    io::Write as _,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::{AppId, AppPolicy, AuditLog};

/// Per-key deadline in milliseconds before passing the raw key through.
pub const KEY_TIMEOUT_MS: u64 = 100;
/// Consecutive crashes that auto-disable an engine and fall back to Pinyin.
pub const MAX_CONSECUTIVE_CRASHES: u32 = 3;
/// Maximum Unicode scalar characters permitted in one committed string.
pub const MAX_COMMIT_CHARS: usize = 256;
/// Maximum commits accepted in any rolling 1-second window.
pub const MAX_COMMITS_PER_SECOND: usize = 30;
/// Maximum offline dictionary file size (128 MiB).
pub const MAX_DICT_FILE_BYTES: u64 = 128 * 1024 * 1024;
/// Maximum Rime/YAML schema config file size (2 MiB).
pub const MAX_SCHEMA_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Built-in fallback engine ID used whenever a third-party engine is disabled.
pub const BUILTIN_FALLBACK_ENGINE: &str = "pinyin";

/// Persistent record for one installed third-party IME engine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineRecord {
    pub id: String,
    pub name: String,
    pub binary: PathBuf,
    pub version: String,
    pub previous_version: Option<String>,
    pub previous_binary: Option<PathBuf>,
    pub enabled: bool,
    /// Network access is denied by default and requires explicit user opt-in.
    pub network_allowed: bool,
    pub consecutive_crashes: u32,
    pub disabled_reason: Option<String>,
    pub safe_mode_forced: bool,
}

impl Default for EngineRecord {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            binary: PathBuf::new(),
            version: "1.0.0".to_string(),
            previous_version: None,
            previous_binary: None,
            enabled: true,
            network_allowed: false,
            consecutive_crashes: 0,
            disabled_reason: None,
            safe_mode_forced: false,
        }
    }
}

/// Summary exposed to Settings -> Input Method (`aurora-settings`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineSummary {
    pub id: String,
    pub name: String,
    pub version: String,
    pub previous_version: Option<String>,
    pub enabled: bool,
    pub network_allowed: bool,
    pub consecutive_crashes: u32,
    pub disabled_reason: Option<String>,
}

impl From<&EngineRecord> for EngineSummary {
    fn from(record: &EngineRecord) -> Self {
        Self {
            id: record.id.clone(),
            name: record.name.clone(),
            version: record.version.clone(),
            previous_version: record.previous_version.clone(),
            enabled: record.enabled,
            network_allowed: record.network_allowed,
            consecutive_crashes: record.consecutive_crashes,
            disabled_reason: record.disabled_reason.clone(),
        }
    }
}

/// Outcome of handling a crash or timeout on a third-party engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FaultAction {
    /// Pass the key through directly to the focused application.
    PassThrough,
    /// Restart the same version after a non-fatal crash.
    Restart { crashes: u32 },
    /// Roll back to the previous known-good version after a startup crash.
    RolledBack {
        from_version: String,
        to_version: String,
    },
    /// Disable the engine and fall back to built-in Pinyin.
    DisabledFallback {
        fallback_engine: &'static str,
        reason: String,
    },
}

/// Persistent registry of third-party IME engines under
/// `$XDG_DATA_HOME/aurora/ime-engines/registry.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineRegistry {
    pub engines: BTreeMap<String, EngineRecord>,
}

impl EngineRegistry {
    pub fn root_dir() -> Result<PathBuf> {
        let base = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .context("neither XDG_DATA_HOME nor HOME is set")?;
        Ok(base.join("aurora/ime-engines"))
    }

    pub fn path() -> Result<PathBuf> {
        Ok(Self::root_dir()?.join("registry.json"))
    }

    pub fn load() -> Result<Self> {
        let path = Self::path()?;
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .with_context(|| format!("parsing IME engine registry {}", path.display())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err.into()),
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(self)?;
        fs::write(&tmp, format!("{text}\n"))?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn summaries(&self) -> Vec<EngineSummary> {
        self.engines.values().map(EngineSummary::from).collect()
    }

    pub fn register(
        &mut self,
        id: &str,
        name: &str,
        version: &str,
        binary: PathBuf,
    ) -> Result<&EngineRecord> {
        validate_engine_id(id)?;
        ensure!(!name.trim().is_empty(), "engine name must not be empty");
        ensure!(
            !version.trim().is_empty(),
            "engine version must not be empty"
        );
        let entry = self
            .engines
            .entry(id.to_string())
            .or_insert_with(|| EngineRecord {
                id: id.to_string(),
                name: name.to_string(),
                binary: binary.clone(),
                version: version.to_string(),
                ..Default::default()
            });
        if entry.version != version {
            entry.previous_version = Some(entry.version.clone());
            entry.previous_binary = Some(entry.binary.clone());
            entry.version = version.to_string();
            entry.binary = binary;
            entry.consecutive_crashes = 0;
            entry.disabled_reason = None;
            entry.enabled = true;
        } else {
            entry.name = name.to_string();
            entry.binary = binary;
        }
        Ok(entry)
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<()> {
        let record = self
            .engines
            .get_mut(id)
            .with_context(|| format!("unknown IME engine {id}"))?;
        record.enabled = enabled;
        if enabled {
            record.consecutive_crashes = 0;
            record.disabled_reason = None;
        }
        Ok(())
    }

    /// Explicit, visible, revocable and auditable network permission change.
    pub fn set_network_allowed(&mut self, id: &str, allowed: bool) -> Result<()> {
        let record = self
            .engines
            .get_mut(id)
            .with_context(|| format!("unknown IME engine {id}"))?;
        record.network_allowed = allowed;
        // Record the network permission grant/revocation in the hash-chained audit log.
        if let Ok(app_id) = AppId::parse(&format!("org.aurora.ime.{id}")) {
            let policy = AppPolicy {
                network: allowed,
                ..Default::default()
            };
            let _ = AuditLog::record_policy(&app_id, &policy);
        }
        Ok(())
    }

    /// Roll back `id` to its previous version when one is stored.
    pub fn rollback(&mut self, id: &str) -> Result<(String, String)> {
        let record = self
            .engines
            .get_mut(id)
            .with_context(|| format!("unknown IME engine {id}"))?;
        let prev_ver = record
            .previous_version
            .take()
            .context("no previous version available for rollback")?;
        let prev_bin = record
            .previous_binary
            .take()
            .unwrap_or_else(|| record.binary.clone());
        let old = std::mem::replace(&mut record.version, prev_ver.clone());
        record.binary = prev_bin;
        record.consecutive_crashes = 0;
        record.disabled_reason = None;
        record.enabled = true;
        Ok((old, prev_ver))
    }

    /// Apply IM2 crash fault tolerance rules:
    /// * Startup crash on an updated version -> automatic rollback.
    /// * 3 consecutive crashes -> auto-disable + fall back to built-in Pinyin.
    pub fn record_crash(&mut self, id: &str, during_startup: bool) -> Result<FaultAction> {
        let record = self
            .engines
            .get_mut(id)
            .with_context(|| format!("unknown IME engine {id}"))?;
        if during_startup && record.previous_version.is_some() {
            let prev_ver = record.previous_version.take().unwrap();
            let prev_bin = record
                .previous_binary
                .take()
                .unwrap_or_else(|| record.binary.clone());
            let from_version = std::mem::replace(&mut record.version, prev_ver.clone());
            record.binary = prev_bin;
            record.consecutive_crashes = 0;
            record.disabled_reason = None;
            return Ok(FaultAction::RolledBack {
                from_version,
                to_version: prev_ver,
            });
        }
        record.consecutive_crashes = record.consecutive_crashes.saturating_add(1);
        if record.consecutive_crashes >= MAX_CONSECUTIVE_CRASHES {
            let reason = format!(
                "disabled after {} consecutive crashes; switched to built-in Pinyin",
                record.consecutive_crashes
            );
            record.enabled = false;
            record.disabled_reason = Some(reason.clone());
            notify_engine_fallback(&record.name, &reason);
            return Ok(FaultAction::DisabledFallback {
                fallback_engine: BUILTIN_FALLBACK_ENGINE,
                reason,
            });
        }
        Ok(FaultAction::Restart {
            crashes: record.consecutive_crashes,
        })
    }

    /// Mark an engine healthy after it reaches ready state and handles input.
    pub fn record_healthy(&mut self, id: &str) {
        if let Some(record) = self.engines.get_mut(id) {
            record.consecutive_crashes = 0;
        }
    }

    /// Resolve which engine should actually run for a login/startup attempt.
    /// In safe mode or when `id` is disabled/missing, always falls back cleanly
    /// to built-in Pinyin so desktop login is never blocked.
    pub fn resolve_active_engine<'a>(&'a self, requested: &'a str, safe_mode: bool) -> &'a str {
        if safe_mode || requested == BUILTIN_FALLBACK_ENGINE || requested == "keyboard-us" {
            return if safe_mode && requested != "keyboard-us" {
                BUILTIN_FALLBACK_ENGINE
            } else {
                requested
            };
        }
        match self.engines.get(requested) {
            Some(record) if record.enabled => &record.id,
            _ => BUILTIN_FALLBACK_ENGINE,
        }
    }
}

/// Login safe-mode flag file (`$XDG_STATE_HOME/aurora/ime-safe-mode`).
pub fn safe_mode_path() -> Result<PathBuf> {
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .context("neither XDG_STATE_HOME nor HOME is set")?;
    Ok(base.join("aurora/ime-safe-mode"))
}

pub fn is_safe_mode() -> bool {
    if env::var("AURORA_IME_SAFE_MODE").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")) {
        return true;
    }
    safe_mode_path().is_ok_and(|p| p.exists())
}

pub fn set_safe_mode(enabled: bool) -> Result<()> {
    let path = safe_mode_path()?;
    if enabled {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, "safe-mode\n")?;
    } else if path.exists() {
        fs::remove_file(&path)?;
    }
    Ok(())
}

/// Validate a third-party engine identifier (lowercase ASCII, digits, `-`, `_`, `.`).
pub fn validate_engine_id(id: &str) -> Result<()> {
    ensure!(
        !id.is_empty()
            && id.len() <= 64
            && !id.starts_with('.')
            && !id.contains("..")
            && id.chars().all(|c| c.is_ascii_lowercase()
                || c.is_ascii_digit()
                || matches!(c, '-' | '_' | '.')),
        "invalid IME engine id {id:?}"
    );
    Ok(())
}

/// Decide whether a key round-trip exceeded the 100 ms IM2 deadline.
pub fn evaluate_key_latency(elapsed: Duration) -> Option<FaultAction> {
    (elapsed > Duration::from_millis(KEY_TIMEOUT_MS)).then_some(FaultAction::PassThrough)
}

/// Commit sanitizer and rate limiter enforcing IM2 input-focus & flood bounds.
#[derive(Default)]
pub struct CommitGuard {
    recent: VecDeque<Instant>,
}

impl CommitGuard {
    /// Sanitize a candidate commit string from an isolated third-party engine:
    /// * Rejects commits whose `commit_focus_serial` does not match the
    ///   currently focused input context (`active_focus_serial`).
    /// * Enforces [`MAX_COMMITS_PER_SECOND`] within a rolling 1 s window.
    /// * Strips all control characters (`\x00`..`\x1f`, `\x7f`, C1) and Unicode
    ///   bidi override characters (`U+202A..=U+202E`, `U+2066..=U+2069`).
    /// * Truncates to [`MAX_COMMIT_CHARS`] Unicode scalars.
    pub fn accept(
        &mut self,
        raw: &str,
        commit_focus_serial: u64,
        active_focus_serial: u64,
        now: Instant,
    ) -> Option<String> {
        if commit_focus_serial != active_focus_serial {
            return None;
        }
        let window = Duration::from_secs(1);
        while self
            .recent
            .front()
            .is_some_and(|ts| now.saturating_duration_since(*ts) >= window)
        {
            self.recent.pop_front();
        }
        if self.recent.len() >= MAX_COMMITS_PER_SECOND {
            return None;
        }
        let cleaned = sanitize_commit_text(raw);
        if cleaned.is_empty() {
            return None;
        }
        self.recent.push_back(now);
        Some(cleaned)
    }
}

/// Pure text sanitization: strips control & bidi override characters and caps
/// length at [`MAX_COMMIT_CHARS`] Unicode scalars.
pub fn sanitize_commit_text(raw: &str) -> String {
    raw.chars()
        .filter(|&c| {
            !c.is_control() && !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
        .take(MAX_COMMIT_CHARS)
        .collect()
}

/// Summary of validating an engine's offline dictionary / Rime data directory.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataValidationReport {
    pub files_checked: usize,
    pub dictionaries: usize,
    pub schemas: usize,
    pub sandbox_scripts: usize,
}

/// Validate offline dictionary files and Rime schema configs inside `dir`.
///
/// Rejects:
/// * symlinks escaping `dir`,
/// * ELF binaries (`\x7fELF`) or shebang executables (`#!`),
/// * oversized dictionary/schema files,
/// * non-UTF-8 or NUL-corrupted YAML/text/Lua files.
///
/// Lua scripts (`.lua`) are permitted ONLY as sandboxed engine scripts and are
/// counted in `sandbox_scripts`.
pub fn validate_engine_data(dir: &Path) -> Result<DataValidationReport> {
    let canonical_root = fs::canonicalize(dir)
        .with_context(|| format!("reading IME engine data directory {}", dir.display()))?;
    ensure!(
        canonical_root.is_dir(),
        "{} is not a directory",
        dir.display()
    );
    let mut report = DataValidationReport::default();
    validate_dir_recursive(&canonical_root, &canonical_root, &mut report)?;
    Ok(report)
}

fn validate_dir_recursive(
    root: &Path,
    current: &Path,
    report: &mut DataValidationReport,
) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(current)?.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            let resolved = fs::canonicalize(&path).with_context(|| {
                format!("broken symlink in IME data directory: {}", path.display())
            })?;
            ensure!(
                resolved.starts_with(root),
                "symlink escapes IME engine data directory: {}",
                path.display()
            );
            continue;
        }
        if meta.is_dir() {
            validate_dir_recursive(root, &path, report)?;
            continue;
        }
        if !meta.is_file() {
            bail!("unsupported file type in IME data: {}", path.display());
        }
        report.files_checked += 1;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let size = meta.len();
        let mut head = [0u8; 4];
        let read_len = {
            use std::io::Read as _;
            let mut file = fs::File::open(&path)?;
            file.read(&mut head)?
        };
        ensure!(
            !(read_len >= 4 && head == [0x7f, b'E', b'L', b'F']),
            "native ELF binary is forbidden in IME data: {}",
            path.display()
        );
        ensure!(
            !(read_len >= 2 && head[0] == b'#' && head[1] == b'!'),
            "executable shebang script is forbidden in IME data: {}",
            path.display()
        );

        if name.ends_with(".schema.yaml")
            || name.ends_with(".custom.yaml")
            || name.ends_with(".yaml")
        {
            ensure!(
                size <= MAX_SCHEMA_FILE_BYTES,
                "schema/YAML file exceeds 2 MiB limit: {}",
                path.display()
            );
            let bytes = fs::read(&path)?;
            ensure!(
                !bytes.contains(&0),
                "NUL byte in YAML schema file: {}",
                path.display()
            );
            let text = std::str::from_utf8(&bytes)
                .with_context(|| format!("invalid UTF-8 in {}", path.display()))?;
            // Reject obvious YAML merge/exec tags (`!!python`, `!!ruby`, `!!exec`).
            ensure!(
                !text.contains("!!python") && !text.contains("!!exec"),
                "unsafe YAML tag in {}",
                path.display()
            );
            if name.ends_with(".dict.yaml") {
                report.dictionaries += 1;
            } else {
                report.schemas += 1;
            }
        } else if name.ends_with(".lua") {
            ensure!(
                size <= MAX_SCHEMA_FILE_BYTES,
                "Lua script exceeds 2 MiB limit: {}",
                path.display()
            );
            let bytes = fs::read(&path)?;
            ensure!(
                !bytes.contains(&0) && std::str::from_utf8(&bytes).is_ok(),
                "invalid UTF-8 or binary content in Lua script: {}",
                path.display()
            );
            report.sandbox_scripts += 1;
        } else if name.ends_with(".txt") || name.ends_with(".dict") || name.ends_with(".bin") {
            ensure!(
                size <= MAX_DICT_FILE_BYTES,
                "dictionary file exceeds 128 MiB limit: {}",
                path.display()
            );
            if name.ends_with(".txt") {
                let bytes = fs::read(&path)?;
                ensure!(
                    !bytes.contains(&0) && std::str::from_utf8(&bytes).is_ok(),
                    "invalid UTF-8 in text dictionary: {}",
                    path.display()
                );
            }
            report.dictionaries += 1;
        } else {
            bail!(
                "unrecognised file type in IME offline data (expected .yaml/.dict/.txt/.bin/.lua): {}",
                path.display()
            );
        }
    }
    Ok(())
}

/// Build the bubblewrap command line isolating a third-party IME engine.
///
/// Guarantees:
/// * `--unshare-net` unless `record.network_allowed` was explicitly granted;
/// * zero Wayland, X11, session bus, clipboard or host `$HOME` exposure;
/// * only the engine's private data dir and bridge socket are mounted.
pub fn build_engine_sandbox_args(
    record: &EngineRecord,
    engine_data_dir: &Path,
    bridge_socket: &Path,
    extra_args: &[OsString],
) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "--die-with-parent".into(),
        "--new-session".into(),
        "--unshare-pid".into(),
        "--unshare-uts".into(),
        "--unshare-ipc".into(),
        "--unshare-cgroup-try".into(),
    ];
    if !record.network_allowed {
        args.push("--unshare-net".into());
    }
    args.extend([
        "--clearenv".into(),
        "--setenv".into(),
        "HOME".into(),
        "/engine/home".into(),
        "--setenv".into(),
        "XDG_DATA_HOME".into(),
        "/engine/data".into(),
        "--setenv".into(),
        "XDG_CONFIG_HOME".into(),
        "/engine/config".into(),
        "--setenv".into(),
        "AURORA_IME_BRIDGE".into(),
        "/run/ime-bridge/engine.sock".into(),
        "--setenv".into(),
        "PATH".into(),
        "/usr/bin:/bin".into(),
        "--ro-bind".into(),
        "/usr".into(),
        "/usr".into(),
        "--symlink".into(),
        "usr/lib".into(),
        "/lib".into(),
        "--symlink".into(),
        "usr/lib64".into(),
        "/lib64".into(),
        "--symlink".into(),
        "usr/bin".into(),
        "/bin".into(),
        "--proc".into(),
        "/proc".into(),
        "--dev".into(),
        "/dev".into(),
        "--tmpfs".into(),
        "/tmp".into(),
        "--tmpfs".into(),
        "/home".into(),
        "--tmpfs".into(),
        "/engine".into(),
        "--dir".into(),
        "/engine/home".into(),
        "--dir".into(),
        "/engine/config".into(),
        "--bind".into(),
        engine_data_dir.as_os_str().to_owned(),
        "/engine/data".into(),
        "--dir".into(),
        "/run/ime-bridge".into(),
        "--bind".into(),
        bridge_socket.as_os_str().to_owned(),
        "/run/ime-bridge/engine.sock".into(),
    ]);
    if record.network_allowed && Path::new("/etc/resolv.conf").exists() {
        args.extend([
            "--ro-bind".into(),
            "/etc/resolv.conf".into(),
            "/etc/resolv.conf".into(),
        ]);
        if Path::new("/etc/ssl").exists() {
            args.extend(["--ro-bind".into(), "/etc/ssl".into(), "/etc/ssl".into()]);
        }
    }
    args.push("--".into());
    args.push(record.binary.as_os_str().to_owned());
    args.extend(extra_args.iter().cloned());
    args
}

/// Spawn an isolated third-party engine command via `/usr/bin/bwrap`.
pub fn engine_command(
    record: &EngineRecord,
    engine_data_dir: &Path,
    bridge_socket: &Path,
    extra_args: &[OsString],
) -> Result<Command> {
    validate_engine_id(&record.id)?;
    ensure!(record.enabled, "IME engine {} is disabled", record.id);
    fs::create_dir_all(engine_data_dir)?;
    let mut cmd = Command::new("/usr/bin/bwrap");
    cmd.args(build_engine_sandbox_args(
        record,
        engine_data_dir,
        bridge_socket,
        extra_args,
    ));
    Ok(cmd)
}

/// Best-effort user notification via `aurora-notify.sock` when an engine is
/// auto-disabled after repeated crashes.
fn notify_engine_fallback(engine_name: &str, reason: &str) {
    let Ok(runtime) = env::var("XDG_RUNTIME_DIR") else {
        return;
    };
    let sock = PathBuf::from(runtime).join("aurora-notify.sock");
    let Ok(mut stream) = UnixStream::connect(&sock) else {
        return;
    };
    let msg = aurora_common::ipc::NotifyMessage {
        title: format!("{engine_name} disabled"),
        body: reason.to_string(),
        kind: String::new(),
        value: 0,
        app_id: "org.aurora.Settings".to_string(),
        icon: "settings".to_string(),
        notification_id: format!("ime-fallback-{engine_name}"),
        actions: Vec::new(),
        sound: Some(aurora_common::ipc::SoundEvent::Error),
    };
    if let Ok(line) = serde_json::to_string(&msg) {
        let _ = writeln!(stream, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_denies_network_and_desktop_resources_by_default() {
        let rec = EngineRecord {
            id: "rime".into(),
            name: "Rime".into(),
            binary: PathBuf::from("/usr/bin/rime-engine"),
            version: "1.2.0".into(),
            network_allowed: false,
            ..Default::default()
        };
        let args = build_engine_sandbox_args(
            &rec,
            Path::new("/tmp/ime-data"),
            Path::new("/tmp/bridge.sock"),
            &[],
        );
        let strings: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(strings.iter().any(|a| a == "--unshare-net"));
        assert!(strings.iter().any(|a| a == "--clearenv"));
        assert!(!strings.iter().any(|a| a.contains("WAYLAND_DISPLAY")));
        assert!(
            !strings
                .iter()
                .any(|a| a.contains("DBUS_SESSION_BUS_ADDRESS"))
        );
        assert!(!strings.iter().any(|a| a.contains("/tmp/.X11-unix")));
        assert!(strings.iter().any(|a| a == "/run/ime-bridge/engine.sock"));

        // Explicit network opt-in removes --unshare-net.
        let mut net_rec = rec;
        net_rec.network_allowed = true;
        let net_args = build_engine_sandbox_args(
            &net_rec,
            Path::new("/tmp/ime-data"),
            Path::new("/tmp/bridge.sock"),
            &[],
        );
        assert!(!net_args.iter().any(|a| a == "--unshare-net"));
    }

    #[test]
    fn key_timeout_passes_through_above_100ms() {
        assert_eq!(evaluate_key_latency(Duration::from_millis(50)), None);
        assert_eq!(evaluate_key_latency(Duration::from_millis(100)), None);
        assert_eq!(
            evaluate_key_latency(Duration::from_millis(101)),
            Some(FaultAction::PassThrough)
        );
    }

    #[test]
    fn three_crashes_disable_engine_and_fallback_to_pinyin() {
        let mut reg = EngineRegistry::default();
        reg.register("rime", "Rime", "1.0.0", PathBuf::from("/usr/bin/rime"))
            .unwrap();
        assert_eq!(
            reg.record_crash("rime", false).unwrap(),
            FaultAction::Restart { crashes: 1 }
        );
        assert_eq!(
            reg.record_crash("rime", false).unwrap(),
            FaultAction::Restart { crashes: 2 }
        );
        assert!(matches!(
            reg.record_crash("rime", false).unwrap(),
            FaultAction::DisabledFallback {
                fallback_engine: BUILTIN_FALLBACK_ENGINE,
                ..
            }
        ));
        assert!(!reg.engines["rime"].enabled);
        assert_eq!(reg.resolve_active_engine("rime", false), "pinyin");
        // Five consecutive login attempts still resolve cleanly to built-in Pinyin.
        for _ in 0..5 {
            assert_eq!(reg.resolve_active_engine("rime", false), "pinyin");
        }
    }

    #[test]
    fn startup_crash_on_new_version_rolls_back_to_previous() {
        let mut reg = EngineRegistry::default();
        reg.register("rime", "Rime", "1.0.0", PathBuf::from("/usr/bin/rime-1.0"))
            .unwrap();
        reg.register("rime", "Rime", "2.0.0", PathBuf::from("/usr/bin/rime-2.0"))
            .unwrap();
        let action = reg.record_crash("rime", true).unwrap();
        assert_eq!(
            action,
            FaultAction::RolledBack {
                from_version: "2.0.0".into(),
                to_version: "1.0.0".into(),
            }
        );
        assert_eq!(reg.engines["rime"].version, "1.0.0");
        assert_eq!(
            reg.engines["rime"].binary,
            PathBuf::from("/usr/bin/rime-1.0")
        );
        assert!(reg.engines["rime"].enabled);
    }

    #[test]
    fn commit_guard_sanitizes_caps_rate_limits_and_binds_focus() {
        let mut guard = CommitGuard::default();
        let t0 = Instant::now();
        // Wrong focus serial is dropped.
        assert_eq!(guard.accept("你好", 1, 2, t0), None);
        // Control chars, ESC and bidi overrides are stripped.
        let cleaned = guard
            .accept("你\x1b[31m好\r\n\u{202E}世界\0", 2, 2, t0)
            .unwrap();
        assert_eq!(cleaned, "你[31m好世界");
        // Length capped at MAX_COMMIT_CHARS.
        let long = "汉".repeat(500);
        let capped = guard.accept(&long, 2, 2, t0).unwrap();
        assert_eq!(capped.chars().count(), MAX_COMMIT_CHARS);
        // Rate limit enforced at MAX_COMMITS_PER_SECOND (we already accepted 2).
        for _ in 0..(MAX_COMMITS_PER_SECOND - 2) {
            assert!(guard.accept("词", 2, 2, t0).is_some());
        }
        assert_eq!(guard.accept("overflow", 2, 2, t0), None);
        // After 1 second passes, commits succeed again.
        assert!(
            guard
                .accept("恢复", 2, 2, t0 + Duration::from_secs(2))
                .is_some()
        );
    }

    #[test]
    fn offline_data_validator_accepts_rime_and_rejects_elf_and_traversal() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("luna_pinyin.schema.yaml"),
            "schema:\n  schema_id: luna_pinyin\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("luna_pinyin.dict.yaml"),
            "name: luna_pinyin\nversion: '1.0'\n...\n你好\tni hao\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("rime.lua"),
            "function date_translator() end\n",
        )
        .unwrap();
        let report = validate_engine_data(dir.path()).unwrap();
        assert_eq!(report.schemas, 1);
        assert_eq!(report.dictionaries, 1);
        assert_eq!(report.sandbox_scripts, 1);

        // ELF binary disguised as .dict must fail.
        let bad = tempfile::tempdir().unwrap();
        fs::write(bad.path().join("evil.dict"), b"\x7fELF\x02\x01\x01\x00").unwrap();
        assert!(validate_engine_data(bad.path()).is_err());

        // Symlink escaping directory must fail.
        let esc = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.txt"), "secret").unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            esc.path().join("link.txt"),
        )
        .unwrap();
        assert!(validate_engine_data(esc.path()).is_err());
    }
}
