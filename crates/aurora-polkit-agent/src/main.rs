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
use aurora_text::{
    InputRect, InputStyle, RasterSurface, TextColor, TextInput, TextRenderer, TextStyle,
    WEIGHT_LABEL, WEIGHT_TITLE, draw_text_input,
};
use aurora_ui::{
    Region,
    cursor::CursorShapeClient,
    scene::{CursorHint, SceneSurface},
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::EventLoop,
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Dispatch, QueueHandle, delegate_noop,
            globals::registry_queue_init,
            protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler},
};
use wayland_protocols::wp::{
    cursor_shape::v1::client::{
        wp_cursor_shape_device_v1::WpCursorShapeDeviceV1,
        wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    },
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use zbus::zvariant::{OwnedValue, Str};

/// Attempts before the dialog closes; PAM's own retry limits still apply.
const MAX_ATTEMPTS: u32 = 3;
const UPDATE_ACTION: &str = "org.aurora.update.apply";

// The standalone authentication dialog follows the hierarchy and trailing
// actions in states.html (.dialog / .dialog .actions), at desktop size.
const WIDTH: u32 = 460;
const HEIGHT: u32 = 286;
const INSET: i32 = 24;
const BUTTON_GAP: i32 = 8;
const BUTTON_RADIUS: f32 = 8.0;
const FAMILY: &str = "Inter";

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
    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init(&connection)?;
    let qh = event_queue.handle();
    let mut event_loop: EventLoop<Dialog> = EventLoop::try_new()?;

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let xdg_shell = XdgShell::bind(&globals, &qh).context("xdg-shell")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;
    let surface = compositor.create_surface(&qh);
    let window = xdg_shell.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_title(tr::t(tr::Key::Title));
    window.set_app_id("org.aurora.PolkitAgent");
    window.set_min_size(Some((width, height)));
    window.set_max_size(Some((width, height)));
    window.commit();

    let scene = SceneSurface::new(
        &globals,
        &qh,
        &shm,
        window.wl_surface(),
        (width * height * 4) as usize,
    )
    .context("creating the dialog scene surface")?;
    let cursor_shape = CursorShapeClient::bind(&globals, &qh);
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);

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
    let mut dialog = Dialog {
        theme: aurora_common::theme::Theme::from(&settings),
        feedback: aurora_ui::Feedback::default(),
        registry_state: RegistryState::new(&globals),
        compositor_state: compositor,
        output_state,
        seat_state,
        shm,
        window,
        scene,
        cursor_shape,
        width,
        height,
        scale,
        configured: false,
        exit: false,
        dirty: true,
        prompt,
        helper,
        error: helper_error,
        info: String::new(),
        prompt_text: preview.then(String::new),
        checking: false,
        attempts: 0,
        password: TextInput::new().with_masked(true).with_max_chars(256),
        text: TextRenderer::new(),
        regions: Vec::new(),
        focus: Action::Cancel,
        pointer: None,
        keyboard: None,
        modifiers: Modifiers::default(),
        preview,
        outcome: Outcome::Cancelled,
    };

    WaylandSource::new(connection.clone(), event_queue).insert(event_loop.handle())?;
    while !dialog.exit {
        event_loop.dispatch(
            dialog.feedback.timeout(Duration::from_millis(100)),
            &mut dialog,
        )?;
        dialog.dirty |= dialog.feedback.animating();
        dialog.poll();
        if dialog.dirty && dialog.configured {
            dialog.draw(&qh)?;
            dialog.dirty = false;
        }
    }
    Ok(dialog.outcome)
}

fn dialog_size(scale: f32) -> (u32, u32) {
    (
        WIDTH + ((scale - 1.0) * 200.0).round() as u32,
        HEIGHT + ((scale - 1.0) * 228.0).round() as u32,
    )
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

struct Dialog {
    theme: aurora_common::theme::Theme,
    feedback: aurora_ui::Feedback,
    registry_state: RegistryState,
    #[allow(dead_code)]
    compositor_state: CompositorState,
    output_state: OutputState,
    seat_state: SeatState,
    shm: Shm,
    window: Window,
    scene: SceneSurface,
    cursor_shape: CursorShapeClient,
    width: u32,
    height: u32,
    scale: f32,
    configured: bool,
    exit: bool,
    dirty: bool,
    prompt: Prompt,
    helper: Option<Helper>,
    /// An empty prompt string denotes the standard password prompt.
    prompt_text: Option<String>,
    checking: bool,
    attempts: u32,
    error: Option<tr::Key>,
    info: String,
    password: TextInput,
    text: TextRenderer,
    regions: Vec<(Region, Action)>,
    focus: Action,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    modifiers: Modifiers,
    preview: bool,
    outcome: Outcome,
}

impl Dialog {
    fn poll(&mut self) {
        if self.prompt.cancelled.load(Ordering::Relaxed) {
            self.cancel();
            return;
        }
        let mut events = Vec::new();
        if let Some(helper) = self.helper.as_ref() {
            while let Some(event) = helper.try_next() {
                events.push(event);
            }
        }
        for event in events {
            self.handle(event);
        }
    }

    fn handle(&mut self, event: HelperEvent) {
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
                self.dirty = true;
            }
            HelperEvent::Error(text) => {
                eprintln!("aurora-polkit-agent: PAM: {text}");
                self.error = Some(tr::Key::Retry);
                self.dirty = true;
            }
            HelperEvent::Info(text) => {
                self.info = text;
                self.dirty = true;
            }
            HelperEvent::Success => {
                self.outcome = Outcome::Success;
                self.exit = true;
            }
            HelperEvent::Failure => self.failure(),
        }
    }

    fn failure(&mut self) {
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
        self.dirty = true;
    }

    fn can_submit(&self) -> bool {
        self.prompt_text.is_some() && !self.password.text().is_empty()
    }

    fn submit(&mut self) {
        if self.preview || self.exit || !self.can_submit() {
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
                self.failure();
            }
            None => self.error = Some(tr::Key::Unavailable),
        }
        self.dirty = true;
    }

    fn cancel(&mut self) {
        self.helper = None;
        self.exit = true;
    }

    fn move_focus(&mut self, backwards: bool) {
        let next = |focus| match (focus, backwards) {
            (Action::Password, false) | (Action::Authenticate, true) => Action::Cancel,
            (Action::Cancel, false) | (Action::Password, true) => Action::Authenticate,
            _ => Action::Password,
        };
        self.focus = next(self.focus);
        if self.focus == Action::Authenticate && !self.can_submit() {
            self.focus = next(self.focus);
        }
        self.dirty = true;
    }

    fn activate(&mut self) {
        match self.focus {
            Action::Cancel => self.cancel(),
            Action::Password | Action::Authenticate => self.submit(),
        }
    }

    fn draw(&mut self, _qh: &QueueHandle<Self>) -> Result<()> {
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        self.regions.clear();

        let rgba = |[r, g, b, a]: [u8; 4]| TextColor::rgba(r, g, b, a);
        let theme = &self.theme;
        let scale = self.scale;
        let px = |value: f32| (value * scale).round() as i32;
        let body = TextStyle::new(13.0 * scale, px(19.0) as f32, FAMILY);
        let label = TextStyle::new(12.0 * scale, px(18.0) as f32, FAMILY).weight(WEIGHT_LABEL);
        let heading = TextStyle::new(20.0 * scale, px(26.0) as f32, FAMILY).weight(WEIGHT_TITLE);
        let left = INSET;
        let content_width = width - 2 * INSET;
        let content = content_width as f32;

        let mut canvas = RasterSurface::new_transparent(width, height);
        canvas.fill_rect(0, 0, width, height, rgba(theme.surface));

        let (title, message) = if self.prompt.action_id == UPDATE_ACTION {
            (tr::t(tr::Key::UpdateTitle), tr::t(tr::Key::UpdateMessage))
        } else {
            (tr::t(tr::Key::Title), self.prompt.message.clone())
        };
        let (title, title_lines) = self
            .text
            .rasterize_wrapped_styled(&title, heading, theme.text, content, 2);
        canvas.blend_bitmap(&title, left, INSET);
        let message_top = INSET + title_lines as i32 * px(26.0) + 8;
        let (message, message_lines) =
            self.text
                .rasterize_wrapped_styled(&message, body, theme.text_2, content, 2);
        canvas.blend_bitmap(&message, left, message_top);

        let account_top = message_top + message_lines as i32 * px(19.0) + 16;
        let account = tr::one(tr::Key::Account, &self.prompt.identity.username);
        let label_bitmap = self
            .text
            .rasterize_styled(&account, label, theme.text, content);
        canvas.blend_bitmap(&label_bitmap, left, account_top);
        let field = InputRect::new(left, account_top + px(18.0) + 6, content_width, px(38.0));
        let placeholder = self
            .prompt_text
            .clone()
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| tr::t(tr::Key::Password));
        draw_text_input(
            &mut canvas,
            &mut self.text,
            &mut self.password,
            field,
            &InputStyle {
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
            },
            self.focus == Action::Password,
            &placeholder,
        );
        self.regions.push((Region::from(field), Action::Password));

        let (status, status_color) = if let Some(error) = self.error {
            (tr::t(error), theme.danger)
        } else if self.checking {
            (tr::t(tr::Key::Checking), theme.text_2)
        } else {
            (self.info.clone(), theme.text_2)
        };
        if !status.is_empty() {
            let bitmap = self
                .text
                .rasterize_styled(&status, body, status_color, content);
            canvas.blend_bitmap(&bitmap, left, field.y + field.height + 8);
        }

        let button_height = px(34.0);
        let button_y = height - INSET - button_height;
        let buttons = [
            (Action::Cancel, tr::t(tr::Key::Cancel)),
            (Action::Authenticate, tr::t(tr::Key::Authenticate)),
        ];
        let widths = [
            (self.text.measure_styled(&buttons[0].1, label).ceil() as i32 + 32).max(84),
            (self.text.measure_styled(&buttons[1].1, label).ceil() as i32 + 32).max(84),
        ];
        let cells = aurora_ui::action_row(
            InputRect::new(left, button_y, content_width, button_height),
            widths,
            BUTTON_GAP,
        );
        let can_submit = self.can_submit();
        for ((action, title), cell) in buttons.into_iter().zip(cells) {
            let (fill, ink) = match action {
                Action::Authenticate if can_submit => (theme.accent, theme.on_accent),
                Action::Authenticate => (theme.surface_2, theme.text_3),
                _ => (theme.surface_2, theme.text),
            };
            canvas.fill_rounded_rect(
                cell.x as f32,
                cell.y as f32,
                cell.width as f32,
                cell.height as f32,
                BUTTON_RADIUS,
                rgba(fill),
            );
            canvas.stroke_rounded_rect(
                cell.x as f32,
                cell.y as f32,
                cell.width as f32,
                cell.height as f32,
                BUTTON_RADIUS,
                rgba(if self.focus == action {
                    theme.focus
                } else {
                    theme.hairline
                }),
            );
            let text_width = self.text.measure_styled(&title, label).ceil() as i32;
            self.text.draw_styled(
                &mut canvas,
                &title,
                cell.x + (cell.width - text_width) / 2,
                cell.y + (cell.height - px(18.0)) / 2,
                cell.width as f32,
                label,
                rgba(ink),
            );
            if action != Action::Authenticate || can_submit {
                self.regions.push((Region::from(cell), action));
            }
        }
        if env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!(
                "polkit-dialog size={width}x{height} inset={left} field={}+{} actions={button_y}+{button_height} focus={:?} enabled={can_submit}",
                field.y, field.height, self.focus,
            );
        }

        self.feedback.paint(
            &mut canvas,
            &self.theme,
            self.regions
                .iter()
                .filter(|(_, action)| *action != Action::Password)
                .map(|(r, _)| r.rounded(BUTTON_RADIUS)),
        );
        self.scene
            .present_canvas_with_overlay(
                self.window.wl_surface(),
                &canvas,
                &self.theme,
                Some(&self.text),
                width,
                height,
                Vec::new(),
            )
            .context("presenting the dialog frame")?;
        Ok(())
    }
}

impl WindowHandler for Dialog {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.cancel();
    }

    fn configure(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &Window,
        configure: WindowConfigure,
        _: u32,
    ) {
        // Aurora's first floating configure suggests the normal application
        // size. The dialog keeps its own size until tiled or maximized.
        (self.width, self.height) =
            if configure.is_tiled() || configure.is_maximized() || configure.is_fullscreen() {
                configure.new_size.0.zip(configure.new_size.1).map_or_else(
                    || dialog_size(self.scale),
                    |(width, height)| (width.get(), height.get()),
                )
            } else {
                dialog_size(self.scale)
            };
        self.configured = true;
        self.dirty = true;
        if let Err(err) = self.draw(qh) {
            eprintln!("aurora-polkit-agent: draw failed: {err:?}");
            self.exit = true;
        }
    }
}

impl CompositorHandler for Dialog {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if self.scene.set_integer_scale(new_factor) {
            self.dirty = true;
        }
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for Dialog {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl SeatHandler for Dialog {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            if let Some(pointer) = self.pointer.as_ref() {
                self.cursor_shape.attach_pointer(pointer, qh);
            }
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer
            && let Some(pointer) = self.pointer.take()
        {
            self.cursor_shape.detach_pointer();
            pointer.release();
        }
        if capability == Capability::Keyboard
            && let Some(keyboard) = self.keyboard.take()
        {
            keyboard.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for Dialog {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if &event.surface != self.window.wl_surface() {
                continue;
            }
            self.feedback.pointer(&event.kind, event.position);
            let (x, y) = event.position;
            let hovered = self
                .regions
                .iter()
                .find(|(region, _)| region.contains(x, y))
                .map(|(_, action)| *action);
            let hint = match hovered {
                Some(Action::Password) => CursorHint::Text,
                Some(_) => CursorHint::Pointer,
                None => CursorHint::Default,
            };
            self.cursor_shape.sync_pointer(&event.kind, hint);
            let PointerEventKind::Press { button: 0x110, .. } = event.kind else {
                continue;
            };
            if let Some(action) = hovered {
                self.focus = action;
                if action != Action::Password {
                    self.activate();
                }
            }
            if !self.exit
                && let Err(err) = self.draw(qh)
            {
                eprintln!("aurora-polkit-agent: draw failed: {err:?}");
                self.exit = true;
            }
        }
    }
}

impl KeyboardHandler for Dialog {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }
    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        match event.keysym {
            Keysym::Escape => self.cancel(),
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                self.move_focus(self.modifiers.shift || event.keysym == Keysym::ISO_Left_Tab);
            }
            Keysym::Return | Keysym::KP_Enter => self.activate(),
            Keysym::space if self.focus != Action::Password => self.activate(),
            Keysym::BackSpace if self.focus == Action::Password => {
                if self.password.backspace() {
                    self.dirty = true;
                }
            }
            _ if self.focus == Action::Password => {
                if let Some(character) = event.utf8.as_deref().and_then(|text| text.chars().next())
                    && !character.is_control()
                    && self.password.insert(character)
                {
                    self.dirty = true;
                }
            }
            _ => {}
        }
        if !self.exit
            && let Err(err) = self.draw(qh)
        {
            eprintln!("aurora-polkit-agent: draw failed: {err:?}");
            self.exit = true;
        }
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }
}

impl ShmHandler for Dialog {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Dialog {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

impl Dispatch<WpFractionalScaleV1, ()> for Dialog {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && state.scene.set_preferred_scale(scale)
        {
            state.dirty = true;
        }
    }
}

delegate_noop!(Dialog: ignore WpFractionalScaleManagerV1);
delegate_noop!(Dialog: ignore WpViewporter);
delegate_noop!(Dialog: ignore WpViewport);
delegate_noop!(Dialog: ignore WpCursorShapeManagerV1);
delegate_noop!(Dialog: ignore WpCursorShapeDeviceV1);

delegate_compositor!(Dialog);
delegate_registry!(Dialog);
delegate_output!(Dialog);
delegate_seat!(Dialog);
delegate_keyboard!(Dialog);
delegate_pointer!(Dialog);
delegate_shm!(Dialog);
delegate_xdg_shell!(Dialog);
delegate_xdg_window!(Dialog);
