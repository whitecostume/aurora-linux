//! Account operations can wait for polkit while the Wayland loop stays active.
use std::thread::{self, JoinHandle};

use aurora_common::account_management::{self as service, Change, Snapshot, User};
use aurora_text::{CharFilter, TextInput};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Create,
    Profile,
    Password,
    Role,
    Disable,
    Delete,
    Terminate,
    Migrate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Name,
    Display,
    Password,
    Confirm,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Control {
    User(u32),
    Form(Form),
    Sessions,
    End(String),
    Field(Field),
    ChooseRole,
    Admin(bool),
    Avatar(u8),
    Back,
    Cancel,
    Submit,
    Retry,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Screen {
    #[default]
    List,
    Detail,
    Sessions,
    Form(Form),
}

pub(crate) struct Accounts {
    pub snapshot: Option<Snapshot>,
    pub screen: Screen,
    pub target: Option<(u32, String)>,
    pub error: Option<String>,
    pub complete: Option<Form>,
    pub admin: bool,
    pub role_open: bool,
    pub avatar: u8,
    pub hover: Option<Control>,
    session: Option<String>,
    name: TextInput,
    display: TextInput,
    password: TextInput,
    confirm: TextInput,
    request: Option<JoinHandle<Reply>>,
}

enum Reply {
    Loaded(Result<Snapshot, String>),
    Applied(Result<(), String>, Option<Result<Snapshot, String>>),
}

impl Default for Accounts {
    fn default() -> Self {
        Self {
            snapshot: None,
            screen: Screen::List,
            target: None,
            error: None,
            complete: None,
            admin: false,
            role_open: false,
            avatar: 0,
            hover: None,
            session: None,
            name: TextInput::new()
                .with_filter(CharFilter::Account)
                .with_max_chars(32),
            display: TextInput::new().with_max_chars(64),
            password: TextInput::new().with_masked(true).with_max_chars(512),
            confirm: TextInput::new().with_masked(true).with_max_chars(512),
            request: None,
        }
    }
}

impl Accounts {
    pub fn enter(&mut self) {
        self.leave();
        self.reload();
    }

    pub fn leave(&mut self) {
        self.change_screen(Screen::List);
        self.target = None;
    }

    pub fn reload(&mut self) {
        if !self.busy() {
            self.error = None;
            self.request = Some(thread::spawn(|| Reply::Loaded(service::fetch())));
        }
    }

    pub fn busy(&self) -> bool {
        self.request.is_some()
    }

    pub fn target(&self) -> Option<&User> {
        let (uid, name) = self.target.as_ref()?;
        self.snapshot
            .as_ref()?
            .users
            .iter()
            .find(|user| user.uid == *uid && user.name == *name)
    }

    pub fn myself(&self) -> bool {
        self.target().is_some_and(|user| {
            self.snapshot
                .as_ref()
                .is_some_and(|data| data.caller == user.uid)
        })
    }

    pub fn field(&mut self, field: Field) -> &mut TextInput {
        match field {
            Field::Name => &mut self.name,
            Field::Display => &mut self.display,
            Field::Password => &mut self.password,
            Field::Confirm => &mut self.confirm,
        }
    }

    fn reset_fields(&mut self) {
        self.name.clear();
        self.display.clear();
        self.clear_secrets();
        self.session = None;
        self.admin = false;
        self.role_open = false;
        self.avatar = 0;
    }

    pub fn display_text(&self) -> &str {
        self.display.text()
    }

    fn clear_secrets(&mut self) {
        self.password = TextInput::new().with_masked(true).with_max_chars(512);
        self.confirm = TextInput::new().with_masked(true).with_max_chars(512);
    }

    fn change_screen(&mut self, screen: Screen) {
        self.screen = screen;
        self.error = None;
        self.complete = None;
        self.hover = None;
        self.reset_fields();
    }

    pub fn back(&mut self) {
        if self.busy() {
            return;
        }
        let parent = match self.screen {
            Screen::Form(Form::Create | Form::Migrate) | Screen::Detail | Screen::List => {
                Screen::List
            }
            Screen::Form(Form::Terminate) => Screen::Sessions,
            Screen::Form(_) | Screen::Sessions => Screen::Detail,
        };
        self.change_screen(parent);
        if parent == Screen::List {
            self.target = None;
        }
    }

    pub fn activate(&mut self, control: Control) {
        if self.busy() {
            return;
        }
        match control {
            Control::User(uid) => {
                if let Some(user) = self
                    .snapshot
                    .as_ref()
                    .and_then(|data| data.users.iter().find(|user| user.uid == uid))
                {
                    self.target = Some((uid, user.name.clone()));
                    self.change_screen(Screen::Detail);
                }
            }
            Control::Form(form) => {
                let target = self.target().cloned();
                self.change_screen(Screen::Form(form));
                if let Some(user) = target {
                    if form == Form::Profile {
                        self.display.set_text(user.display);
                        self.avatar = user.avatar;
                    } else if form == Form::Role {
                        self.admin = user.admin;
                    }
                }
            }
            Control::Sessions => self.change_screen(Screen::Sessions),
            Control::End(session) => {
                self.change_screen(Screen::Form(Form::Terminate));
                self.session = Some(session);
            }
            Control::Field(_) => {}
            Control::ChooseRole => self.role_open = !self.role_open,
            Control::Admin(admin) => {
                self.admin = admin;
                self.role_open = false;
            }
            Control::Avatar(avatar) => self.avatar = avatar,
            Control::Back | Control::Cancel => self.back(),
            Control::Submit => self.submit(),
            Control::Retry => self.reload(),
        }
    }

    pub fn focus_after_request(&self) -> Option<Control> {
        if let Some(code) = self.error.as_deref() {
            return match (self.screen, code) {
                (Screen::List, _) => Some(Control::Retry),
                (_, "mismatch") => Some(Control::Field(Field::Confirm)),
                (_, "invalid" | "exists") if self.screen == Screen::Form(Form::Create) => {
                    Some(Control::Field(Field::Name))
                }
                (_, "password") => Some(Control::Field(Field::Password)),
                (Screen::Form(_), _) => Some(Control::Submit),
                _ => Some(Control::Back),
            };
        }
        match self.screen {
            Screen::List => self
                .snapshot
                .as_ref()?
                .users
                .first()
                .map(|user| Control::User(user.uid)),
            _ => Some(Control::Back),
        }
    }

    pub fn session(&self) -> &str {
        self.session.as_deref().unwrap_or_default()
    }

    pub fn session_label<'a>(&'a self, session: &'a str) -> &'a str {
        self.snapshot
            .as_ref()
            .map_or(session, |snapshot| snapshot.session_label(session))
    }

    fn request_body(&self) -> Result<Change, &'static str> {
        let Screen::Form(form) = self.screen else {
            return Err("invalid");
        };
        if matches!(form, Form::Create | Form::Password) {
            if self.password.text() != self.confirm.text() {
                return Err("mismatch");
            }
            if self.password.len() < 8 || self.password.text().len() > 512 {
                return Err("password");
            }
        }
        let display = self.display.text().trim().to_owned();
        if form == Form::Migrate {
            return Ok(Change::Migrate);
        }
        if form == Form::Create {
            let name = self.name.text();
            if !name.starts_with(|ch: char| ch.is_ascii_lowercase() || ch == '_') {
                return Err("invalid");
            }
            return Ok(Change::Create {
                name: name.to_owned(),
                display,
                admin: self.admin,
            });
        }
        let Some(user) = self.target() else {
            return Err("stale");
        };
        let (uid, name) = (user.uid, user.name.clone());
        Ok(match form {
            Form::Profile => Change::Profile {
                uid,
                name,
                display,
                avatar: self.avatar,
            },
            Form::Password => Change::Password { uid, name },
            Form::Role => Change::Admin {
                uid,
                name,
                admin: self.admin,
            },
            Form::Disable => Change::Disable {
                uid,
                name,
                disabled: !user.disabled,
            },
            Form::Delete => Change::Delete { uid, name },
            Form::Terminate => Change::EndSession {
                uid,
                name,
                session: self.session().to_owned(),
            },
            Form::Create | Form::Migrate => unreachable!(),
        })
    }

    fn submit(&mut self) {
        let change = match self.request_body() {
            Ok(change) => change,
            Err(error) => {
                self.error = Some(error.into());
                if error == "mismatch" {
                    self.clear_secrets();
                }
                return;
            }
        };
        let password = Zeroizing::new(self.password.text().to_owned());
        self.clear_secrets();
        self.error = None;
        self.request = Some(thread::spawn(move || {
            let result = service::apply(change, &password);
            drop(password);
            let refresh = (result.is_ok()
                || matches!(result.as_ref(), Err(error) if matches!(error.as_str(), "stale" | "busy" | "last_admin")))
            .then(service::fetch);
            Reply::Applied(result, refresh)
        }));
    }

    pub fn poll(&mut self) -> bool {
        let Some(request) = self.request.take() else {
            return false;
        };
        if !request.is_finished() {
            self.request = Some(request);
            return false;
        }
        match request.join() {
            Ok(Reply::Loaded(result)) => self.replace_snapshot(result),
            Ok(Reply::Applied(result, refresh)) => {
                if result.is_ok() {
                    let complete = match self.screen {
                        Screen::Form(form) => Some(form),
                        _ => None,
                    };
                    self.back();
                    if complete == Some(Form::Delete) {
                        self.leave();
                    }
                    self.complete = complete;
                }
                if let Some(snapshot) = refresh {
                    self.replace_snapshot(snapshot);
                    if self.target.is_some() && self.target().is_none() {
                        self.leave();
                    }
                }
                if let Err(error) = result {
                    self.error = Some(error);
                }
            }
            Err(_) => self.error = Some("failed".into()),
        }
        true
    }

    fn replace_snapshot(&mut self, result: Result<Snapshot, String>) {
        match result {
            Ok(snapshot) => self.snapshot = Some(snapshot),
            Err(error) => {
                self.leave();
                self.snapshot = None;
                self.error = Some(error);
            }
        }
    }
}
