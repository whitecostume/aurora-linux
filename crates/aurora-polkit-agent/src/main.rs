//! Aurora's PolicyKit authentication agent.
//!
//! The process is an ordinary unprivileged session service. It registers with
//! polkit for the current session on the system bus, then waits for
//! `BeginAuthentication`. A request opens a small Wayland window asking for the
//! account password; the password goes only to the setuid
//! `polkit-agent-helper-1`, which authenticates it with PAM and reports the
//! result to polkitd (see `aurora_polkit_agent` for the protocol).
//!
//! Preview mode (`--preview`) shows the dialog without polkit or a helper; the
//! headless screenshot test uses it, and it needs a compositor.

use std::{
    collections::HashMap,
    env,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use anyhow::{Context, Result};
use aurora_common::{i18n, settings::Settings};

mod tr {
    include!(concat!(env!("OUT_DIR"), "/i18n_polkit.rs"));
}
use aurora_polkit_agent::{
    AGENT_PATH, AUTHORITY_INTERFACE, AUTHORITY_PATH, Helper, HelperEvent, Identity, SERVICE,
    identity_from_request, process_start_time, username_for_uid,
};
use aurora_text::{InputStyle, TextColor, TextInput, TextStyle, WEIGHT_LABEL, WEIGHT_TITLE};
use aurora_ui::{
    app::{
        AppConfig, AppContext, AppKeysym, AppPointerKind, AuroraApp, KeyInput, PointerInput,
        run_app,
    },
    flex::{Element, LayoutJustify, layout_to_scene},
    scene::{PresentBackend, SceneNode},
    widgets::{ButtonVariant, ControlOpts, button, text_input},
};
use zbus::zvariant::{OwnedValue, Str};

/// Attempts before the dialog closes; PAM's own retry limits still apply.
const MAX_ATTEMPTS: u32 = 3;
const UPDATE_ACTION: &str = "org.aurora.update.apply";

// The standalone authentication dialog follows the hierarchy and trailing
// actions in states.html (.dialog / .dialog .actions), at desktop size.
const WIDTH: i32 = 460;
const HEIGHT: i32 = 286;
const INSET: i32 = 24;
const BUTTON_GAP: f32 = 8.0;
const BUTTON_RADIUS: f32 = 8.0;
const FAMILY: &str = "Inter";

const NAME_PASSWORD: &str = "polkit.password";
const NAME_CANCEL: &str = "polkit.cancel";
const NAME_AUTHENTICATE: &str = "polkit.authenticate";
const NAME_ACTIONS: &str = "polkit.actions";

/// One authentication request, handed from the D-Bus object to the UI thread.
struct Prompt {
    action_id: String,
    message: String,
    cookie: String,
    identity: Identity,
    cancelled: Arc<AtomicBool>,
    completed: Option<async_channel::Sender<Outcome>>,
}

/// The `org.freedesktop.PolicyKit1.AuthenticationAgent` object.
struct Agent {
    requests: mpsc::Sender<Prompt>,
    pending: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
enum AuthenticationError {
    Cancelled(String),
    Failed(String),
    #[zbus(error)]
    ZBus(zbus::Error),
}

async fn require_authority(
    connection: &zbus::Connection,
    header: &zbus::message::Header<'_>,
) -> Result<(), AuthenticationError> {
    let bus = zbus::fdo::DBusProxy::new(connection).await?;
    let authority = bus
        .get_name_owner(SERVICE.try_into().expect("valid polkit bus name"))
        .await
        .map_err(|err| AuthenticationError::Failed(err.to_string()))?;
    if header.sender() != Some(&authority) {
        return Err(AuthenticationError::Failed("caller is not polkit".into()));
    }
    Ok(())
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Agent {
    // polkit ends the authorization request as soon as this method replies.
    // Only reply after the dialog finishes and PAM has reported its verdict.
    #[allow(clippy::too_many_arguments)]
    async fn begin_authentication(
        &self,
        action_id: String,
        message: String,
        _icon_name: String,
        _details: HashMap<String, String>,
        cookie: String,
        identities: Vec<(String, HashMap<String, OwnedValue>)>,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> Result<(), AuthenticationError> {
        require_authority(connection, &header).await?;
        let desktop_uid = unsafe { libc::getuid() };
        let Some(identity) = identity_from_request(&identities, desktop_uid) else {
            return Err(AuthenticationError::Failed(
                "no eligible local account".into(),
            ));
        };
        let (completed, outcome) = async_channel::bounded(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.pending
            .lock()
            .unwrap()
            .insert(cookie.clone(), cancelled.clone());
        let prompt = Prompt {
            action_id,
            message,
            cookie: cookie.clone(),
            identity,
            cancelled,
            completed: Some(completed),
        };
        let result = if self.requests.send(prompt).is_ok() {
            outcome.recv().await.ok()
        } else {
            None
        };
        self.pending.lock().unwrap().remove(&cookie);
        match result {
            Some(Outcome::Success) => Ok(()),
            Some(Outcome::Cancelled) => Err(AuthenticationError::Cancelled(
                "authentication cancelled".into(),
            )),
            _ => Err(AuthenticationError::Failed("authentication failed".into())),
        }
    }

    async fn cancel_authentication(
        &self,
        cookie: String,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> Result<(), AuthenticationError> {
        require_authority(connection, &header).await?;
        if let Some(cancelled) = self.pending.lock().unwrap().get(&cookie) {
            cancelled.store(true, Ordering::Relaxed);
        }
        Ok(())
    }
}

fn main() -> Result<()> {
    if env::args().any(|argument| argument == "--help" || argument == "-h") {
        println!(
            "aurora-polkit-agent\n\
             \n\
             Registers with PolicyKit for the current session and shows a\n\
             password dialog when an action needs authentication.\n\
             \n\
             --preview   show the dialog with a sample request and no polkit\n\
                         (needs a compositor; used by the screenshot test)"
        );
        return Ok(());
    }
    let preview = env::args().any(|argument| argument == "--preview");

    let (requests, receiver) = mpsc::channel();
    let _connection = if preview {
        let uid = unsafe { libc::getuid() };
        requests
            .send(Prompt {
                action_id: UPDATE_ACTION.to_string(),
                message: String::new(),
                cookie: "preview".to_string(),
                identity: Identity {
                    uid,
                    username: username_for_uid(uid).unwrap_or_else(|| "user".to_string()),
                },
                cancelled: Arc::new(AtomicBool::new(false)),
                completed: None,
            })
            .expect("the preview channel is open");
        None
    } else {
        Some(register_agent(Agent {
            requests,
            pending: Mutex::new(HashMap::new()),
        })?)
    };

    for mut prompt in receiver {
        let action = prompt.action_id.clone();
        let completed = prompt.completed.take();
        let outcome = if prompt.cancelled.load(Ordering::Relaxed) {
            Outcome::Cancelled
        } else {
            match show_dialog(prompt, preview) {
                Ok(outcome) => outcome,
                Err(err) => {
                    eprintln!("aurora-polkit-agent: {action}: dialog failed: {err:?}");
                    Outcome::Failed
                }
            }
        };
        eprintln!("aurora-polkit-agent: {action}: {outcome}");
        if let Some(completed) = completed {
            let _ = completed.try_send(outcome);
        }
        if preview {
            break;
        }
    }
    Ok(())
}

/// Register the agent object and hand polkit the subject it belongs to. The
/// connection must stay alive for as long as the process serves requests.
fn register_agent(agent: Agent) -> Result<zbus::blocking::Connection> {
    let connection =
        zbus::blocking::Connection::system().context("connecting to the system bus")?;
    connection
        .object_server()
        .at(AGENT_PATH, agent)
        .context("exporting the authentication agent object")?;

    let (kind, details) = subject();
    let locale = env::var("LC_MESSAGES")
        .or_else(|_| env::var("LANG"))
        .unwrap_or_default();
    connection
        .call_method(
            Some(SERVICE),
            AUTHORITY_PATH,
            Some(AUTHORITY_INTERFACE),
            "RegisterAuthenticationAgent",
            &((kind, details), locale, AGENT_PATH),
        )
        .context("registering with polkit")?;
    eprintln!("aurora-polkit-agent: registered at {AGENT_PATH}");
    Ok(connection)
}

/// The session subject when logind exported an id, otherwise this process:
/// polkit derives the session from either.
fn subject() -> (&'static str, HashMap<String, OwnedValue>) {
    if let Ok(session) = env::var("XDG_SESSION_ID")
        && !session.trim().is_empty()
    {
        return (
            "unix-session",
            HashMap::from([(
                "session-id".to_string(),
                OwnedValue::from(Str::from(session.trim())),
            )]),
        );
    }
    let pid = std::process::id();
    let start = process_start_time(pid).unwrap_or(0);
    (
        "unix-process",
        HashMap::from([
            ("pid".to_string(), OwnedValue::from(pid)),
            ("start-time".to_string(), OwnedValue::from(start)),
        ]),
    )
}

fn show_dialog(prompt: Prompt, preview: bool) -> Result<Outcome> {
    let settings = Settings::load();
    i18n::set_language(settings.language);
    let scale = settings.text_size.factor();
    let (width, height) = dialog_size(scale);

    let (helper, helper_error) = if preview {
        (None, None)
    } else {
        match Helper::start(&prompt.identity.username, &prompt.cookie) {
            Ok(helper) => (Some(helper), None),
            Err(err) => {
                eprintln!("aurora-polkit-agent: {err}");
                (None, Some(tr::Key::Unavailable))
            }
        }
    };

    let dialog = Dialog {
        scale,
        prompt,
        helper,
        error: helper_error,
        info: String::new(),
        prompt_text: preview.then(String::new),
        checking: false,
        attempts: 0,
        password: TextInput::new().with_masked(true).with_max_chars(256),
        focus: Action::Cancel,
        hovered: None,
        preview,
        outcome: Outcome::Cancelled,
        pending_dump: None,
    };

    let mut config = AppConfig::new(
        "org.aurora.PolkitAgent",
        tr::t(tr::Key::Title),
        width,
        height,
    );
    config.min_size = Some((width, height));
    config.max_size = Some((width, height));
    config.fixed_floating_size = true;
    // Per ADR-0003, security prompts default to deterministic CPU rasterization
    // (still overridable with AURORA_UI_BACKEND=egl).
    config.backend = PresentBackend::ForceShm;
    config.tick_interval = Duration::from_millis(80);
    config.watch_settings = false;
    config.settings = Some(settings);

    let finished = run_app(config, dialog)?;
    Ok(finished.outcome)
}

fn dialog_size(scale: f32) -> (i32, i32) {
    (
        WIDTH + ((scale - 1.0) * 200.0).round() as i32,
        HEIGHT + ((scale - 1.0) * 228.0).round() as i32,
    )
}

#[derive(Clone, Copy, Debug)]
enum Outcome {
    Success,
    Cancelled,
    Failed,
}

impl std::fmt::Display for Outcome {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Outcome::Success => "authenticated",
            Outcome::Cancelled => "cancelled",
            Outcome::Failed => "failed",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Password,
    Cancel,
    Authenticate,
}

impl Action {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            NAME_PASSWORD => Some(Self::Password),
            NAME_CANCEL => Some(Self::Cancel),
            NAME_AUTHENTICATE => Some(Self::Authenticate),
            _ => None,
        }
    }
}

struct Dialog {
    scale: f32,
    prompt: Prompt,
    helper: Option<Helper>,
    /// An empty prompt string denotes the standard password prompt.
    prompt_text: Option<String>,
    checking: bool,
    attempts: u32,
    error: Option<tr::Key>,
    info: String,
    password: TextInput,
    focus: Action,
    hovered: Option<Action>,
    preview: bool,
    outcome: Outcome,
    pending_dump: Option<String>,
}

impl Dialog {
    fn handle_helper(&mut self, event: HelperEvent, ctx: &mut AppContext<'_>) {
        match event {
            HelperEvent::Prompt { echo, text } => {
                self.prompt_text =
                    Some(if !echo && text.trim().eq_ignore_ascii_case("password:") {
                        String::new()
                    } else {
                        text
                    });
                self.checking = false;
                self.info.clear();
                ctx.request_redraw();
            }
            HelperEvent::Error(text) => {
                eprintln!("aurora-polkit-agent: PAM: {text}");
                self.error = Some(tr::Key::Retry);
                ctx.request_redraw();
            }
            HelperEvent::Info(text) => {
                self.info = text;
                ctx.request_redraw();
            }
            HelperEvent::Success => {
                self.outcome = Outcome::Success;
                ctx.request_exit();
            }
            HelperEvent::Failure => self.failure(ctx),
        }
    }

    fn failure(&mut self, ctx: &mut AppContext<'_>) {
        self.attempts += 1;
        self.password.clear();
        self.prompt_text = None;
        self.checking = false;
        self.error = Some(tr::Key::Retry);
        self.info.clear();
        self.focus = Action::Password;
        if self.attempts >= MAX_ATTEMPTS {
            // Keep the final failure visible while the user dismisses it.
            self.helper = None;
            self.outcome = Outcome::Failed;
            self.error = Some(tr::Key::Failed);
            self.focus = Action::Cancel;
        } else {
            self.helper = Helper::start(&self.prompt.identity.username, &self.prompt.cookie)
                .inspect_err(|err| {
                    eprintln!("aurora-polkit-agent: {err}");
                    self.error = Some(tr::Key::Unavailable);
                })
                .ok();
        }
        ctx.request_redraw();
    }

    fn can_submit(&self) -> bool {
        self.prompt_text.is_some() && !self.password.text().is_empty()
    }

    fn submit(&mut self, ctx: &mut AppContext<'_>) {
        if self.preview || !self.can_submit() {
            return;
        }
        let result = self
            .helper
            .as_mut()
            .map(|helper| helper.send_password(self.password.text()));
        self.password.clear();
        self.error = None;
        self.prompt_text = None;
        self.focus = Action::Password;
        match result {
            Some(Ok(())) => self.checking = true,
            Some(Err(err)) => {
                eprintln!("aurora-polkit-agent: {err}");
                self.failure(ctx);
                return;
            }
            None => self.error = Some(tr::Key::Unavailable),
        }
        ctx.request_redraw();
    }

    fn cancel(&mut self, ctx: &mut AppContext<'_>) {
        self.helper = None;
        ctx.request_exit();
    }

    fn move_focus(&mut self, backwards: bool, ctx: &mut AppContext<'_>) {
        let next = |focus| match (focus, backwards) {
            (Action::Password, false) | (Action::Authenticate, true) => Action::Cancel,
            (Action::Cancel, false) | (Action::Password, true) => Action::Authenticate,
            _ => Action::Password,
        };
        self.focus = next(self.focus);
        if self.focus == Action::Authenticate && !self.can_submit() {
            self.focus = next(self.focus);
        }
        ctx.request_redraw();
    }

    fn activate(&mut self, ctx: &mut AppContext<'_>) {
        match self.focus {
            Action::Cancel => self.cancel(ctx),
            Action::Password | Action::Authenticate => self.submit(ctx),
        }
    }
}

impl AuroraApp for Dialog {
    fn build(&mut self, ctx: &mut AppContext<'_>) -> SceneNode {
        let width = ctx.width().max(1);
        let height = ctx.height().max(1);
        let theme = *ctx.theme();
        let scale = self.scale;
        let px = |value: f32| (value * scale).round();
        let rgba = |[r, g, b, a]: [u8; 4]| TextColor::rgba(r, g, b, a);

        let body = TextStyle::new(13.0 * scale, px(19.0), FAMILY);
        let label = TextStyle::new(12.0 * scale, px(18.0), FAMILY).weight(WEIGHT_LABEL);
        let heading = TextStyle::new(20.0 * scale, px(26.0), FAMILY).weight(WEIGHT_TITLE);

        let (title, message) = if self.prompt.action_id == UPDATE_ACTION {
            (tr::t(tr::Key::UpdateTitle), tr::t(tr::Key::UpdateMessage))
        } else {
            (tr::t(tr::Key::Title), self.prompt.message.clone())
        };
        let account = tr::one(tr::Key::Account, &self.prompt.identity.username);
        let placeholder = self
            .prompt_text
            .clone()
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| tr::t(tr::Key::Password));

        let (status, status_color) = if let Some(error) = self.error {
            (tr::t(error), theme.danger)
        } else if self.checking {
            (tr::t(tr::Key::Checking), theme.text_2)
        } else {
            (self.info.clone(), theme.text_2)
        };

        let can_submit = self.can_submit();
        let field_style = InputStyle {
            font_size: body.font_size,
            line_height: body.line_height,
            family: FAMILY,
            text: rgba(theme.text),
            placeholder: rgba(theme.text_3),
            background: rgba(theme.surface_2),
            border: rgba(theme.hairline),
            accent: rgba(theme.focus),
            radius: BUTTON_RADIUS,
            padding: 12.0,
        };

        let status_el = (!status.is_empty()).then(|| {
            Element::text(status, body)
                .text_color(status_color)
                .single_line()
        });

        let root_el = Element::column()
            .size(width as f32, height as f32)
            .p(INSET as f32)
            .bg(theme.surface)
            .child(
                Element::column()
                    .w_full()
                    .gap(8.0)
                    .child(
                        Element::text(title, heading)
                            .text_color(theme.text)
                            .max_lines(2),
                    )
                    .child(
                        Element::text(message, body)
                            .text_color(theme.text_2)
                            .max_lines(2),
                    ),
            )
            .child(
                Element::column()
                    .w_full()
                    .margin(16.0, 0.0, 0.0, 0.0)
                    .gap(6.0)
                    .child(
                        Element::text(account, label)
                            .text_color(theme.text)
                            .single_line(),
                    )
                    .child(text_input(
                        &self.password,
                        field_style,
                        self.focus == Action::Password,
                        placeholder,
                        None,
                        px(38.0),
                        Some(NAME_PASSWORD.to_string()),
                    ))
                    .maybe_child(status_el),
            )
            .child(Element::spacer())
            .child(
                Element::row()
                    .w_full()
                    .justify_content(LayoutJustify::END)
                    .gap(BUTTON_GAP)
                    .name(NAME_ACTIONS)
                    .child(button(
                        &theme,
                        tr::t(tr::Key::Cancel),
                        ButtonVariant::Secondary,
                        scale,
                        ControlOpts::named(NAME_CANCEL)
                            .focused(self.focus == Action::Cancel)
                            .hovered(self.hovered == Some(Action::Cancel)),
                    ))
                    .child(button(
                        &theme,
                        tr::t(tr::Key::Authenticate),
                        ButtonVariant::Primary,
                        scale,
                        ControlOpts::named(NAME_AUTHENTICATE)
                            .disabled(!can_submit)
                            .focused(self.focus == Action::Authenticate)
                            .hovered(self.hovered == Some(Action::Authenticate)),
                    )),
            );

        let out = layout_to_scene(root_el, width, height, Some(ctx.fonts()));
        self.pending_dump = if env::var_os("AURORA_LAYOUT_DUMP").is_some()
            && let (Some(field), Some(actions)) = (out.rect(NAME_PASSWORD), out.rect(NAME_ACTIONS))
        {
            Some(format!(
                "polkit-dialog size={width}x{height} inset={INSET} field={}+{} actions={}+{} focus={:?} enabled={can_submit}",
                field.top,
                field.height(),
                actions.top,
                actions.height(),
                self.focus,
            ))
        } else {
            None
        };
        out.root
    }

    fn after_present(&mut self, _ctx: &mut AppContext<'_>) {
        if let Some(line) = self.pending_dump.take() {
            eprintln!("{line}");
        }
    }

    fn on_tick(&mut self, ctx: &mut AppContext<'_>) {
        if self.prompt.cancelled.load(Ordering::Relaxed) {
            self.cancel(ctx);
            return;
        }
        let mut events = Vec::new();
        if let Some(helper) = self.helper.as_ref() {
            while let Some(event) = helper.try_next() {
                events.push(event);
            }
        }
        for event in events {
            self.handle_helper(event, ctx);
        }
    }

    fn on_pointer(&mut self, ctx: &mut AppContext<'_>, event: PointerInput) {
        let hovered = event
            .hit
            .as_ref()
            .and_then(|hit| hit.name.as_deref())
            .and_then(Action::from_name);
        match event.kind {
            AppPointerKind::Enter { .. } | AppPointerKind::Motion { .. } => {
                if self.hovered != hovered {
                    self.hovered = hovered;
                    ctx.request_redraw();
                }
            }
            AppPointerKind::Leave { .. } => {
                if self.hovered.take().is_some() {
                    ctx.request_redraw();
                }
            }
            AppPointerKind::Press { button: 0x110, .. } => {
                if let Some(action) = hovered {
                    self.focus = action;
                    if action != Action::Password {
                        self.activate(ctx);
                    } else {
                        ctx.request_redraw();
                    }
                }
            }
            _ => {}
        }
    }

    fn on_key(&mut self, ctx: &mut AppContext<'_>, event: KeyInput) {
        if !event.pressed {
            return;
        }
        match event.keysym {
            AppKeysym::Escape => self.cancel(ctx),
            AppKeysym::Tab | AppKeysym::ISO_Left_Tab => {
                self.move_focus(
                    event.modifiers.shift || event.keysym == AppKeysym::ISO_Left_Tab,
                    ctx,
                );
            }
            AppKeysym::Return | AppKeysym::KP_Enter => self.activate(ctx),
            AppKeysym::space if self.focus != Action::Password => self.activate(ctx),
            AppKeysym::BackSpace if self.focus == Action::Password => {
                if self.password.backspace() {
                    ctx.request_redraw();
                }
            }
            _ if self.focus == Action::Password => {
                if let Some(character) = event.utf8.as_deref().and_then(|text| text.chars().next())
                    && !character.is_control()
                    && self.password.insert(character)
                {
                    ctx.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn on_close_requested(&mut self, ctx: &mut AppContext<'_>) -> bool {
        self.cancel(ctx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        process::{Child, Command, Stdio},
    };
    use zbus::blocking::connection::Builder;

    #[test]
    fn begin_authentication_waits_for_the_dialog_and_allows_cancellation() {
        struct Bus(Child);
        impl Drop for Bus {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        let mut bus = Bus(Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("start the private test bus"));
        let mut address = String::new();
        BufReader::new(bus.0.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let build = || Builder::address(address.trim()).unwrap();
        let authority = build().name(SERVICE).unwrap().build().unwrap();
        let (requests, prompts) = mpsc::channel();
        let agent = build()
            .serve_at(
                AGENT_PATH,
                Agent {
                    requests,
                    pending: Mutex::new(HashMap::new()),
                },
            )
            .unwrap()
            .build()
            .unwrap();

        let destination = agent.unique_name().unwrap().as_str().to_owned();
        for (cookie, cancelled) in [("success", false), ("cancelled", true)] {
            let caller = authority.clone();
            let agent = destination.clone();
            let (reply, received) = mpsc::channel();
            let call = std::thread::spawn(move || {
                let uid = unsafe { libc::getuid() };
                let identities =
                    vec![("unix-user", HashMap::from([("uid", OwnedValue::from(uid))]))];
                let result = caller.call_method(
                    Some(agent.as_str()),
                    AGENT_PATH,
                    Some(aurora_polkit_agent::AGENT_INTERFACE),
                    "BeginAuthentication",
                    &(
                        UPDATE_ACTION,
                        "",
                        "",
                        HashMap::<&str, &str>::new(),
                        cookie,
                        identities,
                    ),
                );
                let _ = reply.send(result);
            });
            let prompt = prompts
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|err| {
                    panic!("dialog request failed: {err}, {:?}", received.try_recv())
                });
            assert!(matches!(
                received.recv_timeout(Duration::from_millis(150)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ));
            if cancelled {
                authority
                    .call_method(
                        Some(destination.as_str()),
                        AGENT_PATH,
                        Some(aurora_polkit_agent::AGENT_INTERFACE),
                        "CancelAuthentication",
                        &(cookie,),
                    )
                    .unwrap();
                assert!(prompt.cancelled.load(Ordering::Relaxed));
            }
            prompt
                .completed
                .unwrap()
                .try_send(if cancelled {
                    Outcome::Cancelled
                } else {
                    Outcome::Success
                })
                .unwrap();
            let result = received.recv_timeout(Duration::from_secs(5)).unwrap();
            if cancelled {
                assert!(matches!(
                    result,
                    Err(zbus::Error::MethodError(name, _, _))
                      if name.as_str() == "org.freedesktop.PolicyKit1.Error.Cancelled"
                ));
            } else {
                result.unwrap();
            }
            call.join().unwrap();
        }
    }
}
