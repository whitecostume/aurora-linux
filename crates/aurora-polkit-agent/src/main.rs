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
        Arc, Mutex, mpsc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result};
use aurora_polkit_agent::{
    AGENT_PATH, AUTHORITY_INTERFACE, AUTHORITY_PATH, Helper, HelperEvent, Identity, SERVICE,
    identity_from_request, process_start_time, username_for_uid,
};
use aurora_text::{
    Canvas, InputRect, InputStyle, TextColor, TextInput, TextRenderer, TextWeight, draw_text_input,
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
            Connection, QueueHandle,
            globals::registry_queue_init,
            protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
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
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use zbus::zvariant::{OwnedValue, Str};

/// Attempts before the dialog closes; PAM's own retry limits still apply.
const MAX_ATTEMPTS: u32 = 3;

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
            return Err(AuthenticationError::Failed("no eligible local account".into()));
        };
        let (completed, outcome) = async_channel::bounded(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.pending.lock().unwrap().insert(cookie.clone(), cancelled.clone());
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
            Some(Outcome::Cancelled) => {
                Err(AuthenticationError::Cancelled("authentication cancelled".into()))
            }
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
                action_id: "org.aurora.update.apply".to_string(),
                message: "Authentication is required to update the operating system".to_string(),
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
    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init(&connection)?;
    let qh = event_queue.handle();
    let mut event_loop: EventLoop<Dialog> = EventLoop::try_new()?;

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let xdg_shell = XdgShell::bind(&globals, &qh).context("xdg-shell")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;
    let surface = compositor.create_surface(&qh);
    let window = xdg_shell.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_title("Authentication Required");
    window.set_app_id("org.aurora.PolkitAgent");
    window.set_min_size(Some((420, 280)));
    window.commit();

    let pool = SlotPool::new(520 * 360 * 4, &shm).context("creating the shm pool")?;
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);

    let (helper, helper_error) = if preview {
        (None, String::new())
    } else {
        match Helper::start(&prompt.identity.username, &prompt.cookie) {
            Ok(helper) => (Some(helper), String::new()),
            Err(err) => {
                eprintln!("aurora-polkit-agent: {err}");
                (None, err)
            }
        }
    };
    let mut dialog = Dialog {
        theme: aurora_common::theme::Theme::from(&aurora_common::settings::Settings::load()),
        feedback: aurora_ui::Feedback::default(),
        registry_state: RegistryState::new(&globals),
        compositor_state: compositor,
        output_state,
        seat_state,
        shm,
        window,
        pool,
        width: 460,
        height: 300,
        configured: false,
        exit: false,
        dirty: true,
        prompt,
        helper,
        error: helper_error,
        info: String::new(),
        prompt_text: String::new(),
        password_pending: None,
        attempts: 0,
        password: TextInput::new().with_masked(true).with_max_chars(256),
        text: TextRenderer::new(),
        regions: Vec::new(),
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

#[derive(Clone, Copy)]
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

#[derive(Clone)]
enum Action {
    Cancel,
    Authenticate,
}

use aurora_ui::Region;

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
    pool: SlotPool,
    width: u32,
    height: u32,
    configured: bool,
    exit: bool,
    dirty: bool,
    prompt: Prompt,
    helper: Option<Helper>,
    /// PAM's current prompt (usually "Password: "), empty until the helper
    /// asks for input.
    prompt_text: String,
    /// A submitted password waiting for the first PAM prompt.
    password_pending: Option<String>,
    attempts: u32,
    error: String,
    info: String,
    password: TextInput,
    text: TextRenderer,
    regions: Vec<(Region, Action)>,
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
            HelperEvent::Prompt { text, .. } => {
                self.prompt_text = text;
                if let Some(password) = self.password_pending.take() {
                    self.send_password(&password);
                }
                self.dirty = true;
            }
            HelperEvent::Error(text) => {
                self.error = text;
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
        self.prompt_text.clear();
        self.password_pending = None;
        if self.preview || self.attempts >= MAX_ATTEMPTS {
            self.error = "Authentication failed".to_string();
            self.outcome = Outcome::Failed;
            self.exit = true;
            return;
        }
        self.error = format!(
            "Authentication failed; try again ({} of {MAX_ATTEMPTS})",
            self.attempts + 1
        );
        self.helper = Helper::start(&self.prompt.identity.username, &self.prompt.cookie).ok();
        self.dirty = true;
    }

    fn send_password(&mut self, password: &str) {
        match self.helper.as_mut() {
            Some(helper) => {
                if let Err(err) = helper.send_password(password) {
                    self.error = err;
                }
            }
            None => self.error = "The authentication helper is not running".to_string(),
        }
    }

    fn submit(&mut self) {
        if self.preview || self.exit {
            return;
        }
        let password = self.password.text().to_string();
        if password.is_empty() {
            return;
        }
        self.password.clear();
        self.error.clear();
        if self.prompt_text.is_empty() {
            // The helper has not asked yet; send it when the prompt arrives.
            self.password_pending = Some(password);
        } else {
            self.prompt_text.clear();
            self.send_password(&password);
        }
        self.dirty = true;
    }

    fn cancel(&mut self) {
        self.helper = None;
        self.outcome = Outcome::Cancelled;
        self.exit = true;
    }

    fn draw(&mut self, _qh: &QueueHandle<Self>) -> Result<()> {
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        self.regions.clear();

        let background = TextColor::rgb(0x0F, 0x11, 0x16);
        let text = TextColor::rgb(0xF0, 0xF2, 0xF8);
        let secondary = TextColor::rgb(0x9A, 0xA1, 0xB2);
        let accent = TextColor::rgb(0x40, 0x6E, 0xFF);
        let danger = TextColor::rgb(0xF0, 0x7A, 0x7A);

        let mut canvas = Canvas::new_transparent(width, height);
        canvas.fill_rect(0, 0, width, height, background);

        // Keep a dialog-like content width even when the compositor gives the
        // window more room, and center the block vertically and horizontally.
        let card_width = (width - 48).min(520);
        let left = (width - card_width) / 2;
        let top = ((height - 268) / 2).max(10);
        self.text.draw(
            &mut canvas,
            "Authentication Required",
            left,
            top,
            card_width as f32,
            20.0,
            26.0,
            "Inter",
            TextWeight::BOLD,
            text,
        );
        self.text.draw(
            &mut canvas,
            &self.prompt.message,
            left,
            top + 36,
            card_width as f32,
            12.0,
            18.0,
            "Inter",
            TextWeight::NORMAL,
            text,
        );

        let label = if self.prompt_text.is_empty() {
            format!("Password for {}", self.prompt.identity.username)
        } else {
            self.prompt_text.clone()
        };
        self.text.draw(
            &mut canvas,
            &label,
            left,
            top + 96,
            card_width as f32,
            11.0,
            16.0,
            "Inter",
            TextWeight::MEDIUM,
            secondary,
        );
        let field = InputRect::new(left, top + 116, card_width, 36);
        let style = InputStyle {
            font_size: 13.0,
            line_height: 18.0,
            family: "Inter",
            text,
            placeholder: secondary,
            background: TextColor::rgba(255, 255, 255, 12),
            border: TextColor::rgba(255, 255, 255, 24),
            accent,
            radius: 10.0,
            padding: 12.0,
        };
        draw_text_input(
            &mut canvas,
            &mut self.text,
            &mut self.password,
            field,
            &style,
            true,
            "Password",
        );

        let status = if !self.error.is_empty() {
            (self.error.as_str(), danger)
        } else {
            (self.info.as_str(), secondary)
        };
        if !status.0.is_empty() {
            self.text.draw(
                &mut canvas,
                status.0,
                left,
                top + 162,
                card_width as f32,
                11.0,
                16.0,
                "Inter",
                TextWeight::NORMAL,
                status.1,
            );
        }
        self.text.draw(
            &mut canvas,
            &self.prompt.action_id,
            left,
            top + 192,
            card_width as f32,
            10.0,
            14.0,
            "Inter",
            TextWeight::NORMAL,
            secondary,
        );

        let button_y = top + 220;
        let cancel_width = 110;
        let authenticate_width = 180;
        for (x, button_width, label, color, action) in [
            (left, cancel_width, "Cancel", secondary, Action::Cancel),
            (
                left + card_width - authenticate_width,
                authenticate_width,
                "Authenticate",
                text,
                Action::Authenticate,
            ),
        ] {
            canvas.fill_rounded_rect(
                x as f32,
                button_y as f32,
                button_width as f32,
                40.0,
                12.0,
                if matches!(action, Action::Authenticate) {
                    TextColor::rgba(0x40, 0x6E, 0xFF, 96)
                } else {
                    TextColor::rgba(255, 255, 255, 12)
                },
            );
            self.text.draw(
                &mut canvas,
                label,
                x + 18,
                button_y + 11,
                (button_width - 28) as f32,
                13.0,
                18.0,
                "Inter",
                TextWeight::MEDIUM,
                color,
            );
            self.regions
                .push((Region::new(x, button_y, button_width, 40), action));
        }

        let stride = width * 4;
        self.feedback.paint(
            &mut canvas,
            &self.theme,
            self.regions.iter().map(|(r, _)| r.rounded(8.)),
        );
        let pixels = canvas.into_pixels();
        let (buffer, shm_canvas) = self
            .pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .context("creating the dialog buffer")?;
        let dst = shm_canvas.as_chunks_mut::<4>().0;
        let src = pixels.as_chunks::<4>().0;
        for (dst, src) in dst.iter_mut().zip(src.iter()) {
            let alpha = src[3] as u32;
            dst[0] = (src[2] as u32 * alpha / 255) as u8;
            dst[1] = (src[1] as u32 * alpha / 255) as u8;
            dst[2] = (src[0] as u32 * alpha / 255) as u8;
            dst[3] = src[3];
        }
        self.window.wl_surface().damage_buffer(0, 0, width, height);
        buffer
            .attach_to(self.window.wl_surface())
            .context("attaching the dialog buffer")?;
        self.window.commit();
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
        if let (Some(width), Some(height)) = (configure.new_size.0, configure.new_size.1) {
            self.width = width.get();
            self.height = height.get();
        }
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
        _: i32,
    ) {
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
            let PointerEventKind::Press { button: 0x110, .. } = event.kind else {
                continue;
            };
            let (x, y) = event.position;
            let action = self
                .regions
                .iter()
                .find(|(region, _)| region.contains(x, y))
                .map(|(_, action)| action.clone());
            match action {
                Some(Action::Cancel) => self.cancel(),
                Some(Action::Authenticate) => self.submit(),
                None => {}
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
            Keysym::Return | Keysym::KP_Enter => self.submit(),
            Keysym::BackSpace => {
                if self.password.backspace() {
                    self.dirty = true;
                }
            }
            _ => {
                if let Some(character) = event.utf8.as_deref().and_then(|text| text.chars().next())
                    && !character.is_control()
                    && self.password.insert(character)
                {
                    self.dirty = true;
                }
            }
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

delegate_compositor!(Dialog);
delegate_registry!(Dialog);
delegate_output!(Dialog);
delegate_seat!(Dialog);
delegate_keyboard!(Dialog);
delegate_pointer!(Dialog);
delegate_shm!(Dialog);
delegate_xdg_shell!(Dialog);
delegate_xdg_window!(Dialog);
