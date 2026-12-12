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
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, sync::Mutex, time::Duration};

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn helper_lines_parse_into_the_dialog_events() {
        assert_eq!(
            parse_helper_line("PAM_PROMPT_ECHO_OFF Password: "),
            Some(HelperEvent::Prompt {
                echo: false,
                text: "Password: ".to_string()
            })
        );
        assert_eq!(
            parse_helper_line("PAM_PROMPT_ECHO_ON Username:"),
            Some(HelperEvent::Prompt {
                echo: true,
                text: "Username:".to_string()
            })
        );
        assert_eq!(
            parse_helper_line("PAM_ERROR_MSG Wrong password"),
            Some(HelperEvent::Error("Wrong password".to_string()))
        );
        assert_eq!(
            parse_helper_line("PAM_TEXT_INFO Checking"),
            Some(HelperEvent::Info("Checking".to_string()))
        );
        assert_eq!(parse_helper_line("SUCCESS"), Some(HelperEvent::Success));
        assert_eq!(parse_helper_line("FAILURE"), Some(HelperEvent::Failure));
        assert_eq!(parse_helper_line("something else"), None);
    }

    #[test]
    fn the_process_start_time_is_read_from_proc() {
        let pid = std::process::id();
        let start = process_start_time(pid).expect("the current process has a stat line");
        assert!(start > 0, "start time {start}");
        // A second read must agree with the first.
        assert_eq!(process_start_time(pid), Some(start));
        assert!(process_start_time(u32::MAX).is_none());
    }

    #[test]
    fn the_identity_is_the_unix_user_entry() {
        let root = username_for_uid(0).expect("uid 0 exists");
        assert!(!root.is_empty());
        let value = OwnedValue::from(0u32);
        let identities = vec![(
            "unix-user".to_string(),
            HashMap::from([("uid".to_string(), value)]),
        )];
        assert_eq!(
            identity_from_request(&identities, 1000),
            Some(Identity {
                uid: 0,
                username: root
            })
        );
        // Unknown identity kinds and requests without a uid are skipped.
        assert!(identity_from_request(&[("unix-group".to_string(), HashMap::new())], 0).is_none());
        assert!(identity_from_request(&[("unix-user".to_string(), HashMap::new())], 0).is_none());
    }

    #[test]
    fn the_desktop_account_wins_over_another_admin_if_offered() {
        let identities = ["nobody", "root"].map(|name| {
            let uid = if name == "root" { 0 } else { 65534 };
            assert_eq!(username_for_uid(uid).as_deref(), Some(name));
            (
                "unix-user".to_string(),
                HashMap::from([("uid".to_string(), OwnedValue::from(uid))]),
            )
        });
        assert_eq!(identity_from_request(&identities, 0).unwrap().uid, 0);
        assert_eq!(identity_from_request(&identities, 1000).unwrap().uid, 65534);
    }

    /// The real helper is setuid and talks to polkitd; a fake one proves the
    /// conversation (cookie, prompt, password, verdict) without either.
    fn fake_helper(root: &std::path::Path) -> PathBuf {
        let path = root.join("helper.sh");
        fs::write(
            &path,
            "#!/bin/sh\n\
             read -r cookie\n\
             [ \"$cookie\" = \"the-cookie\" ] || { echo FAILURE; exit 1; }\n\
             echo 'PAM_PROMPT_ECHO_OFF Password:'\n\
             read -r password\n\
             if [ \"$password\" = \"secret\" ]; then\n\
                 echo SUCCESS\n\
             else\n\
                 echo 'PAM_ERROR_MSG Wrong password'\n\
                 echo FAILURE\n\
                 exit 1\n\
             fi\n",
        )
        .unwrap();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&path, permissions).unwrap();
        path
    }

    #[test]
    fn the_helper_conversation_sends_the_cookie_and_the_password() {
        let _guard = ENV_LOCK.lock().unwrap();
        let root = std::env::temp_dir().join(format!(
            "aurora-polkit-helper-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let helper = fake_helper(&root);
        let previous = env::var_os("AURORA_POLKIT_HELPER");
        // SAFETY: the environment lock serialises the tests that change it.
        unsafe { env::set_var("AURORA_POLKIT_HELPER", &helper) };

        let mut conversation = Helper::start("aurora", "the-cookie").expect("the fake starts");
        let prompt = conversation
            .wait_next(Duration::from_secs(5))
            .expect("the prompt arrives");
        assert!(matches!(prompt, HelperEvent::Prompt { echo: false, .. }));
        conversation.send_password("secret").unwrap();
        let verdict = conversation
            .wait_next(Duration::from_secs(5))
            .expect("the verdict arrives");
        assert_eq!(verdict, HelperEvent::Success);

        let mut failed = Helper::start("aurora", "the-cookie").expect("the fake starts");
        assert!(matches!(
            failed.wait_next(Duration::from_secs(5)),
            Some(HelperEvent::Prompt { .. })
        ));
        failed.send_password("wrong").unwrap();
        assert_eq!(
            failed.wait_next(Duration::from_secs(5)),
            Some(HelperEvent::Error("Wrong password".to_string()))
        );
        assert_eq!(
            failed.wait_next(Duration::from_secs(5)),
            Some(HelperEvent::Failure)
        );

        match previous {
            Some(value) => unsafe { env::set_var("AURORA_POLKIT_HELPER", value) },
            None => unsafe { env::remove_var("AURORA_POLKIT_HELPER") },
        }
        let _ = fs::remove_dir_all(&root);
    }
}
