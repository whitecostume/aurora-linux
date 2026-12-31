//! The non-UI half of Aurora's PolicyKit authentication agent.
//!
//! The agent is an ordinary unprivileged session process. It registers on the
//! **system** bus for the current session, exports
//! `org.freedesktop.PolicyKit1.AuthenticationAgent`, and shows a password
//! dialog when polkit asks for authentication.
//!
//! The password is never checked here: the setuid `polkit-agent-helper-1`
//! authenticates it with PAM and reports success to polkitd itself. The helper
//! protocol is deliberately small (CVE-2015-4625 moved the cookie from argv to
//! the first line of stdin):
//!
//! ```text
//! agent -> helper:  <cookie>\n
//! helper -> agent:  PAM_PROMPT_ECHO_OFF Password:\n
//! agent -> helper:  <password>\n
//! helper -> agent:  SUCCESS\n | FAILURE\n
//! ```
//!
//! Parsing, identity extraction and the helper conversation are unit tested;
//! `main.rs` owns the D-Bus object and the Wayland dialog.

use std::{
    collections::HashMap,
    env,
    ffi::CStr,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
};

use zbus::zvariant::OwnedValue;

pub const SERVICE: &str = "org.freedesktop.PolicyKit1";
pub const AUTHORITY_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
pub const AUTHORITY_INTERFACE: &str = "org.freedesktop.PolicyKit1.Authority";
pub const AGENT_INTERFACE: &str = "org.freedesktop.PolicyKit1.AuthenticationAgent";
pub const AGENT_PATH: &str = "/org/aurora/PolicyKit1/AuthenticationAgent";

/// The helper the polkit package installs as setuid root.
pub const DEFAULT_HELPER: &str = "/usr/lib/polkit-1/polkit-agent-helper-1";

/// The identity a request wants to authenticate. Aurora accounts are local, so
/// `unix-user` is the only kind the agent handles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub uid: u32,
    pub username: String,
}

/// Prefer the desktop account when polkit offers it as an eligible identity.
pub fn identity_from_request(
    identities: &[(String, HashMap<String, OwnedValue>)],
    desktop_uid: u32,
) -> Option<Identity> {
    let mut eligible = identities.iter().filter_map(|(kind, details)| {
        if kind != "unix-user" {
            return None;
        }
        let uid = details.get("uid")?.downcast_ref::<u32>().ok()?;
        Some(Identity {
            uid,
            username: username_for_uid(uid)?,
        })
    });
    let first = eligible.next()?;
    if first.uid == desktop_uid {
        return Some(first);
    }
    eligible
        .find(|identity| identity.uid == desktop_uid)
        .or(Some(first))
}

/// Resolve a uid through `getpwuid_r` rather than the non-reentrant
/// `getpwuid`, because the D-Bus executor calls this from its own thread.
pub fn username_for_uid(uid: u32) -> Option<String> {
    let mut buffer = vec![0u8; 1024];
    let mut passwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    let status = unsafe {
        libc::getpwuid_r(
            uid,
            &mut passwd,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut result,
        )
    };
    if status != 0 || result.is_null() {
        return None;
    }
    let name = unsafe { CStr::from_ptr(passwd.pw_name) };
    name.to_str().ok().map(str::to_string)
}

/// The process start time in clock ticks since boot, field 22 of
/// `/proc/<pid>/stat`. `comm` can contain spaces and parentheses, so split
/// after the last `)` before indexing.
pub fn process_start_time(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = stat.rsplit_once(')')?.1;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // `rest` starts at field 3 (state); overall field 22 is index 19.
    fields.get(19)?.parse().ok()
}

/// The helper binary, with a test/development override.
pub fn helper_path() -> PathBuf {
    env::var_os("AURORA_POLKIT_HELPER")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| PathBuf::from(DEFAULT_HELPER))
}

/// One line from the helper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HelperEvent {
    Prompt { echo: bool, text: String },
    Error(String),
    Info(String),
    Success,
    Failure,
}

/// Parse a helper line. Unknown lines are ignored by the caller.
pub fn parse_helper_line(line: &str) -> Option<HelperEvent> {
    let (tag, text) = line.split_once(' ').unwrap_or((line, ""));
    Some(match tag {
        "PAM_PROMPT_ECHO_OFF" => HelperEvent::Prompt {
            echo: false,
            text: text.to_string(),
        },
        "PAM_PROMPT_ECHO_ON" => HelperEvent::Prompt {
            echo: true,
            text: text.to_string(),
        },
        "PAM_ERROR_MSG" => HelperEvent::Error(text.to_string()),
        "PAM_TEXT_INFO" => HelperEvent::Info(text.to_string()),
        "SUCCESS" => HelperEvent::Success,
        "FAILURE" => HelperEvent::Failure,
        _ => return None,
    })
}

/// A running `polkit-agent-helper-1`.
pub struct Helper {
    child: Child,
    stdin: ChildStdin,
    events: Receiver<HelperEvent>,
}

impl Helper {
    /// Start the helper for `username` and hand it the cookie on stdin. The
    /// helper authenticates with PAM and calls polkitd itself, so the agent
    /// never sends the password anywhere else.
    pub fn start(username: &str, cookie: &str) -> Result<Self, String> {
        let path = helper_path();
        let mut child = Command::new(&path)
            .arg(username)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|err| format!("could not run {}: {err}", path.display()))?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "the polkit helper has no stdin".to_string())?;
        writeln!(stdin, "{cookie}")
            .and_then(|()| stdin.flush())
            .map_err(|err| format!("could not send the cookie to the helper: {err}"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "the polkit helper has no stdout".to_string())?;

        let (sender, events) = mpsc::channel();
        std::thread::spawn(move || {
            let mut finished = false;
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else {
                    break;
                };
                let Some(event) = parse_helper_line(&line) else {
                    continue;
                };
                finished = matches!(event, HelperEvent::Success | HelperEvent::Failure);
                if sender.send(event).is_err() || finished {
                    return;
                }
            }
            if !finished {
                // An exit without a verdict (killed, PAM failure before the
                // conversation) is a failure to the dialog.
                let _ = sender.send(HelperEvent::Failure);
            }
        });

        Ok(Self {
            child,
            stdin,
            events,
        })
    }

    pub fn send_password(&mut self, password: &str) -> Result<(), String> {
        writeln!(self.stdin, "{password}")
            .and_then(|()| self.stdin.flush())
            .map_err(|err| format!("could not send the password to the helper: {err}"))
    }

    pub fn try_next(&self) -> Option<HelperEvent> {
        self.events.try_recv().ok()
    }

    #[cfg(test)]
    pub fn wait_next(&self, timeout: std::time::Duration) -> Option<HelperEvent> {
        self.events.recv_timeout(timeout).ok()
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
#[path = "tests/lib.rs"]
mod tests;
