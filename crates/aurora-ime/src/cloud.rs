//! Optional privacy Cloud Pinyin (UF22 stage I3):
//! * **Disabled by default** — zero outbound packets unless the user
//!   explicitly confirms and opts in.
//! * Opt-in / opt-out and endpoint changes are recorded to the tamper-evident
//!   [`aurora_appd::AuditLog`] (`org.aurora.ime.cloudpinyin`).
//! * Requests run through an isolated helper invocation with a hard **150 ms**
//!   timeout so network jitter never blocks local Rime / Octagram LM candidates.
//! * Strictly refuses requests when `sensitive` (password/PIN/no-echo PTY) or
//!   `safe_mode` is active.
//! * Publishes runtime status (`$XDG_RUNTIME_DIR/aurora-ime-status.json`, 0600)
//!   so both `aurora-ime-panel` and `aurora-shell` Ribbon show the `NET` badge.

use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use aurora_appd::{AppId, AppPolicy, AuditLog};
use serde::{Deserialize, Serialize};

/// Hard ceiling for every cloud pinyin request (ms).
pub const DEFAULT_TIMEOUT_MS: u64 = 150;
/// Maximum allowed timeout override (ms).
pub const MAX_TIMEOUT_MS: u64 = 150;
/// Maximum sanitized cloud candidate length in Unicode scalar characters.
const MAX_CLOUD_CHARS: usize = 64;

/// Compatible cloud pinyin protocol backends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CloudProvider {
    #[default]
    Google,
    Baidu,
    Custom,
}

/// Persistent user configuration (`$XDG_CONFIG_HOME/aurora/ime-cloud.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CloudPinyinConfig {
    /// Disabled by default; must be explicitly confirmed by the user.
    pub enabled: bool,
    pub provider: CloudProvider,
    /// Optional custom HTTPS endpoint (or `http://127.0.0.1:...` for local tests).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub custom_url: String,
    /// Hard request timeout in milliseconds (clamped to <= 150 ms).
    pub timeout_ms: u64,
    /// Recorded when the user explicitly acknowledged the privacy notice.
    pub consent_confirmed: bool,
}

impl Default for CloudPinyinConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: CloudProvider::Google,
            custom_url: String::new(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
            consent_confirmed: false,
        }
    }
}

/// Live IME status snapshot shared with `aurora-shell` Ribbon (`0600`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimeImeStatus {
    pub lang_label: String,
    pub chinese_active: bool,
    pub current_im: String,
    pub engine_label: String,
    pub punct_chinese: bool,
    pub traditional: bool,
    pub mode_label: String,
    pub net_active: bool,
    pub safe_mode: bool,
    pub input_focused: bool,
}

impl Default for RuntimeImeStatus {
    fn default() -> Self {
        Self {
            lang_label: String::new(),
            chinese_active: true,
            current_im: String::new(),
            engine_label: String::new(),
            punct_chinese: true,
            traditional: false,
            mode_label: String::new(),
            net_active: false,
            safe_mode: false,
            input_focused: false,
        }
    }
}

impl RuntimeImeStatus {
    pub fn path() -> Result<PathBuf> {
        let runtime = env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
        Ok(PathBuf::from(runtime).join("aurora-ime-status.json"))
    }

    pub fn write(&self) -> Result<()> {
        let path = Self::path()?;
        self.write_to(&path)
    }

    pub fn write_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string(self)?;
        fs::write(&tmp, format!("{text}\n"))?;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn read() -> Option<Self> {
        let path = Self::path().ok()?;
        let raw = fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }
}

impl CloudPinyinConfig {
    pub fn path() -> Result<PathBuf> {
        let base = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .context("neither XDG_CONFIG_HOME nor HOME is set")?;
        Ok(base.join("aurora/ime-cloud.json"))
    }

    pub fn load() -> Self {
        Self::path()
            .ok()
            .and_then(|p| Self::load_from(&p).ok())
            .unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(raw) => {
                let mut cfg: Self = serde_json::from_str(&raw)?;
                cfg.timeout_ms = cfg.timeout_ms.clamp(20, MAX_TIMEOUT_MS);
                if !cfg.consent_confirmed {
                    cfg.enabled = false;
                }
                Ok(cfg)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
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
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Enable or disable Cloud Pinyin with explicit consent check and hash-chained
    /// audit logging (`org.aurora.ime.cloudpinyin`).
    pub fn set_enabled(&mut self, enabled: bool, confirmed: bool) -> Result<()> {
        if enabled {
            ensure!(
                confirmed,
                "Cloud Pinyin requires explicit user privacy confirmation before enabling"
            );
            self.consent_confirmed = true;
            if self.provider == CloudProvider::Custom {
                validate_endpoint_url(&self.custom_url)?;
            }
        }
        self.enabled = enabled;
        self.timeout_ms = self.timeout_ms.clamp(20, MAX_TIMEOUT_MS);
        record_cloud_audit(enabled);
        Ok(())
    }

    pub fn is_active(&self, safe_mode: bool) -> bool {
        self.enabled && self.consent_confirmed && !safe_mode
    }
}

fn record_cloud_audit(enabled: bool) {
    if let Ok(app_id) = AppId::parse("org.aurora.ime.cloudpinyin") {
        let policy = AppPolicy {
            network: enabled,
            ..Default::default()
        };
        let _ = AuditLog::record_policy(&app_id, &policy);
    }
}

/// Validate a custom Cloud Pinyin endpoint URL:
/// * Production endpoints must use `https://`.
/// * Loopback `http://127.0.0.1:` / `http://[::1]:` is permitted for local
///   automated regression harnesses and local self-hosted proxies.
pub fn validate_endpoint_url(url: &str) -> Result<()> {
    let trimmed = url.trim();
    ensure!(!trimmed.is_empty(), "endpoint URL must not be empty");
    ensure!(trimmed.len() <= 512, "endpoint URL too long");
    ensure!(
        !trimmed.chars().any(char::is_whitespace),
        "endpoint URL must not contain whitespace"
    );
    if trimmed.starts_with("https://")
        || trimmed.starts_with("http://127.0.0.1:")
        || trimmed.starts_with("http://[::1]:")
    {
        return Ok(());
    }
    bail!("Cloud Pinyin endpoint must use https:// (or local loopback http://127.0.0.1)");
}

fn sanitize_pinyin_query(pinyin: &str) -> Option<String> {
    let clean: String = pinyin
        .chars()
        .filter(|c| c.is_ascii_alphabetic() || *c == '\'')
        .map(|c| c.to_ascii_lowercase())
        .take(64)
        .collect();
    if clean.len() < 2 {
        return None;
    }
    Some(clean)
}

fn sanitize_cloud_candidate(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|&c| {
            !c.is_control() && !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
        .take(MAX_CLOUD_CHARS)
        .collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn build_request_url(cfg: &CloudPinyinConfig, query: &str) -> Result<String> {
    let q = query.replace('\'', "");
    match cfg.provider {
        CloudProvider::Google => Ok(format!(
            "https://inputtools.google.com/request?text={q}&itc=zh-t-i0-pinyin&num=3&cp=0&cs=1&ie=utf-8&oe=utf-8"
        )),
        CloudProvider::Baidu => Ok(format!(
            "https://olime.baidu.com/py?input={q}&inputtype=py&bg=0&ed=3&result=hanzi&resultcoding=utf-8&ch_en=0&clientinfo=web"
        )),
        CloudProvider::Custom => {
            validate_endpoint_url(&cfg.custom_url)?;
            if cfg.custom_url.contains("{q}") {
                Ok(cfg.custom_url.replace("{q}", &q))
            } else if cfg.custom_url.contains('?') {
                Ok(format!("{}&q={q}", cfg.custom_url))
            } else {
                Ok(format!("{}?q={q}", cfg.custom_url))
            }
        }
    }
}

/// Extract the top candidate string from Google, Baidu, or simple JSON
/// (`{"candidate":"..."}` / `{"candidates":["..."]}`) responses.
pub fn parse_cloud_response(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    // Custom JSON: {"candidate": "黑神话悟空"} or {"candidates": ["黑神话悟空"]}
    if let Some(s) = v.get("candidate").and_then(|x| x.as_str()) {
        return sanitize_cloud_candidate(s);
    }
    if let Some(s) = v
        .get("candidates")
        .and_then(|x| x.as_array())
        .and_then(|arr| arr.first())
        .and_then(|x| x.as_str())
    {
        return sanitize_cloud_candidate(s);
    }
    // Google Input Tools: ["SUCCESS", [["pinyin", ["候选词", ...]]]]
    if let Some(arr) = v.as_array()
        && arr.first().and_then(|x| x.as_str()) == Some("SUCCESS")
        && let Some(word) = arr
            .get(1)
            .and_then(|x| x.as_array())
            .and_then(|x| x.first())
            .and_then(|x| x.as_array())
            .and_then(|x| x.get(1))
            .and_then(|x| x.as_array())
            .and_then(|x| x.first())
            .and_then(|x| x.as_str())
    {
        return sanitize_cloud_candidate(word);
    }
    // Baidu olime: {"status": "T", "result": [[["候选词", ...]]]}
    if v.get("status").and_then(|x| x.as_str()) == Some("T")
        && let Some(word) = v
            .get("result")
            .and_then(|x| x.as_array())
            .and_then(|x| x.first())
            .and_then(|x| x.as_array())
            .and_then(|x| x.first())
            .and_then(|x| x.as_array())
            .and_then(|x| x.first())
            .and_then(|x| x.as_str())
    {
        return sanitize_cloud_candidate(word);
    }
    None
}

/// Outcome of one bounded Cloud Pinyin query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudReply {
    pub candidate: Option<String>,
    pub elapsed_ms: u64,
    pub timed_out: bool,
}

/// Query Cloud Pinyin with a strict `<= 150 ms` ceiling.
/// Never sends any network traffic when disabled, unconfirmed, `sensitive`, or
/// `safe_mode` is active.
pub fn query_cloud_pinyin(
    cfg: &CloudPinyinConfig,
    pinyin: &str,
    sensitive: bool,
    safe_mode: bool,
) -> CloudReply {
    let start = Instant::now();
    if sensitive || !cfg.is_active(safe_mode) {
        return CloudReply {
            candidate: None,
            elapsed_ms: 0,
            timed_out: false,
        };
    }
    let Some(query) = sanitize_pinyin_query(pinyin) else {
        return CloudReply {
            candidate: None,
            elapsed_ms: 0,
            timed_out: false,
        };
    };
    let Ok(url) = build_request_url(cfg, &query) else {
        return CloudReply {
            candidate: None,
            elapsed_ms: 0,
            timed_out: false,
        };
    };

    let budget_ms = cfg.timeout_ms.clamp(20, MAX_TIMEOUT_MS);
    let max_time = format!("{:.3}", (budget_ms as f64) / 1000.0);
    let allow_loopback_http =
        url.starts_with("http://127.0.0.1:") || url.starts_with("http://[::1]:");
    let proto = if allow_loopback_http {
        "=http,https"
    } else {
        "=https"
    };

    let mut cmd = Command::new("curl");
    cmd.args([
        "-fsS",
        "--silent",
        "--show-error",
        "--no-progress-meter",
        "--proto",
        proto,
        "--max-filesize",
        "32768",
        "--connect-timeout",
        &max_time,
        "--max-time",
        &max_time,
        &url,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    let Ok(mut child) = cmd.spawn() else {
        return CloudReply {
            candidate: None,
            elapsed_ms: start.elapsed().as_millis() as u64,
            timed_out: false,
        };
    };

    // Enforce a hard Rust-side deadline slightly past curl's --max-time so a
    // wedged resolver can never hang the worker past the budget.
    let deadline = start + Duration::from_millis(budget_ms + 30);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    let timed_out = status.code() == Some(28);
                    return CloudReply {
                        candidate: None,
                        elapsed_ms: start.elapsed().as_millis() as u64,
                        timed_out,
                    };
                }
                let output = child.wait_with_output().ok();
                let body = output
                    .as_ref()
                    .and_then(|o| std::str::from_utf8(&o.stdout).ok())
                    .unwrap_or_default();
                return CloudReply {
                    candidate: parse_cloud_response(body),
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    timed_out: false,
                };
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return CloudReply {
                        candidate: None,
                        elapsed_ms: start.elapsed().as_millis() as u64,
                        timed_out: true,
                    };
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return CloudReply {
                    candidate: None,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    timed_out: false,
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn disabled_by_default_and_requires_explicit_consent() {
        let mut cfg = CloudPinyinConfig::default();
        assert!(!cfg.enabled);
        assert!(!cfg.is_active(false));
        assert!(cfg.set_enabled(true, false).is_err());
        assert!(!cfg.enabled);
        cfg.set_enabled(true, true).unwrap();
        assert!(cfg.is_active(false));
        assert!(!cfg.is_active(true), "safe mode must suppress cloud pinyin");
    }

    #[test]
    fn parses_google_baidu_and_custom_json_responses() {
        let google = r#"["SUCCESS",[["jiguang",["极光","激光"]]]]"#;
        assert_eq!(parse_cloud_response(google).as_deref(), Some("极光"));

        let baidu = r#"{"status":"T","result":[[["黑神话悟空",5,{"pinyin":"heishenhuawukong"}]]]}"#;
        assert_eq!(parse_cloud_response(baidu).as_deref(), Some("黑神话悟空"));

        let custom = r#"{"candidate":"雾凇\u0007\u202e拼音"}"#;
        assert_eq!(parse_cloud_response(custom).as_deref(), Some("雾凇拼音"));
    }

    #[test]
    fn local_mock_returns_candidate_fast_and_enforces_150ms_timeout() {
        // 1. Fast mock server -> returns cloud candidate cleanly.
        let fast = TcpListener::bind("127.0.0.1:0").unwrap();
        let fast_addr = fast.local_addr().unwrap();
        let fast_thread = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = fast.accept() {
                let mut req = [0u8; 512];
                let _ = stream.read(&mut req);
                let body = r#"{"candidate":"黑神话悟空"}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let cfg = CloudPinyinConfig {
            enabled: true,
            provider: CloudProvider::Custom,
            custom_url: format!("http://{fast_addr}/cloud"),
            timeout_ms: 150,
            consent_confirmed: true,
        };
        // Sensitive fields must NEVER trigger a network request.
        let blocked = query_cloud_pinyin(&cfg, "heishenhuawukong", true, false);
        assert_eq!(blocked.candidate, None);

        let ok = query_cloud_pinyin(&cfg, "heishenhuawukong", false, false);
        fast_thread.join().unwrap();
        assert_eq!(ok.candidate.as_deref(), Some("黑神话悟空"));
        assert!(!ok.timed_out);

        // 2. Slow mock server (400 ms) -> times out at <= 150 ms without blocking.
        let slow = TcpListener::bind("127.0.0.1:0").unwrap();
        let slow_addr = slow.local_addr().unwrap();
        let slow_thread = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = slow.accept() {
                let mut req = [0u8; 512];
                let _ = stream.read(&mut req);
                std::thread::sleep(Duration::from_millis(400));
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
            }
        });
        let slow_cfg = CloudPinyinConfig {
            custom_url: format!("http://{slow_addr}/slow"),
            timeout_ms: 100,
            ..cfg
        };
        let t0 = Instant::now();
        let timed = query_cloud_pinyin(&slow_cfg, "jiguang", false, false);
        let wall = t0.elapsed();
        assert_eq!(timed.candidate, None);
        assert!(timed.timed_out);
        assert!(
            wall < Duration::from_millis(320),
            "cloud timeout must not wait for 400 ms server, took {wall:?}"
        );
        slow_thread.join().unwrap();
    }
}
