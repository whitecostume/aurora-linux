use std::{
    fs,
    thread::{self, JoinHandle},
};

use anyhow::Result;
use aurora_text::{Movement, TextInput};

use crate::{Tab, input_method, printers, startup_apps, system_storage};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Address,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Control {
    Ime(input_method::Change),
    Dictionary(bool),
    CloudConfirmOpen,
    CloudConfirmAccept,
    Refresh,
    Back,
    Add,
    Submit,
    Field(Field),
    StartupAdd(String),
    StartupRemove(String),
    StartupToggle(String, bool),
    DefaultPrinter(String),
    TestPrinter(String),
    ConfirmRemove(String),
    RemovePrinter(String),
}

pub enum Data {
    InputMethod(input_method::Snapshot),
    Drivers(Vec<(String, String)>),
    Printers(Vec<printers::Queue>),
    Startup(Vec<startup_apps::Entry>),
    Candidates(Vec<startup_apps::Candidate>),
    Storage(Vec<system_storage::Entry>),
}

#[derive(Default)]
pub struct Page {
    pub data: Option<Data>,
    pub message: Option<(bool, String)>,
    pub dictionary: Option<bool>,
    pub cloud_confirm: bool,
    pub add_printer: bool,
    pub remove_printer: Option<String>,
    pub name: TextInput,
    pub address: TextInput,
    worker: Option<(Tab, Operation, JoinHandle<Result<Data>>)>,
}

#[derive(Clone, Copy)]
enum Operation {
    Read,
    Mutate,
}

fn read(tab: Tab) -> Result<Data> {
    Ok(match tab {
        Tab::InputMethod => Data::InputMethod(input_method::read()?),
        Tab::Drivers => Data::Drivers(drivers()?),
        Tab::Printers => Data::Printers(printers::read()?),
        Tab::Startup => Data::Startup(startup_apps::read()?),
        Tab::Storage => Data::Storage(system_storage::read()?),
        _ => unreachable!("hardware tab"),
    })
}

pub fn is_tab(tab: Tab) -> bool {
    matches!(
        tab,
        Tab::InputMethod | Tab::Drivers | Tab::Printers | Tab::Startup | Tab::Storage
    )
}

impl Page {
    pub fn row_count(&self) -> i32 {
        self.data.as_ref().map_or(0, |data| match data {
            Data::InputMethod(snapshot) => snapshot.active.len(),
            Data::Drivers(rows) => rows.len(),
            Data::Printers(rows) => rows.len(),
            Data::Startup(rows) => rows.len(),
            Data::Candidates(rows) => rows.len(),
            Data::Storage(rows) => rows.len(),
        }) as i32
    }

    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }

    pub fn enter(&mut self, tab: Tab) {
        *self = Self::default();
        self.run(tab, Operation::Read, move || read(tab));
    }

    pub fn poll(&mut self, tab: Tab) -> bool {
        if !self
            .worker
            .as_ref()
            .is_some_and(|(_, _, job)| job.is_finished())
        {
            return false;
        }
        let (origin, operation, job) = self.worker.take().expect("completed worker");
        if origin != tab {
            return false;
        }
        let result = job
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("settings background request failed")));
        match result {
            Ok(data) => {
                self.data = Some(data);
                self.dictionary = None;
                self.cloud_confirm = false;
                self.add_printer = false;
                self.remove_printer = None;
                if matches!(operation, Operation::Mutate) {
                    self.message = Some((false, crate::tr::t(crate::tr::Key::HwOpCompleted)));
                }
            }
            Err(error) if tab == Tab::InputMethod => {
                eprintln!("input method: {error:#}");
                if matches!(operation, Operation::Read) {
                    self.data = None;
                } else {
                    self.message = Some((true, crate::tr::t(crate::tr::Key::ImeError)));
                }
            }
            Err(error) => self.message = Some((true, format!("{error:#}"))),
        }
        true
    }

    pub fn field(&mut self, field: Field) -> &mut TextInput {
        match field {
            Field::Name => &mut self.name,
            Field::Address => &mut self.address,
        }
    }

    pub fn edit(
        &mut self,
        field: Field,
        key: &aurora_ui::app::KeyInput,
        shift: bool,
        ctrl: bool,
    ) -> bool {
        use aurora_ui::app::AppKeysym as Keysym;
        let path = self.dictionary.is_some();
        let input = self.field(field);
        match key.keysym {
            Keysym::BackSpace => {
                input.backspace();
            }
            Keysym::Delete => {
                input.delete_forward();
            }
            Keysym::Left => input.move_caret(Movement::Left, shift),
            Keysym::Right => input.move_caret(Movement::Right, shift),
            Keysym::Home => input.move_caret(Movement::Home, shift),
            Keysym::End => input.move_caret(Movement::End, shift),
            Keysym::a if ctrl => input.select_all(),
            _ if !ctrl => {
                if let Some(text) = key.utf8.as_deref().filter(|text| {
                    if path {
                        !text.chars().any(char::is_control)
                    } else {
                        text.bytes().all(|b| b.is_ascii_graphic())
                    }
                }) {
                    input.insert_str(text);
                } else {
                    return false;
                }
            }
            _ => return false,
        }
        true
    }

    pub fn activate(&mut self, tab: Tab, control: Control) {
        if self.busy() {
            return;
        }
        self.message = None;
        let operation = match control {
            Control::Field(_) => return,
            Control::Dictionary(import) => {
                self.dictionary = Some(import);
                self.cloud_confirm = false;
                self.name = TextInput::new().with_max_chars(4096);
                return;
            }
            Control::CloudConfirmOpen => {
                self.cloud_confirm = true;
                return;
            }
            Control::Add if tab == Tab::Printers => {
                self.add_printer = true;
                self.name = TextInput::new().with_max_chars(127);
                self.address = TextInput::new().with_max_chars(1023);
                return;
            }
            Control::Add => {
                self.run(tab, Operation::Read, || {
                    startup_apps::candidates().map(Data::Candidates)
                });
                return;
            }
            Control::ConfirmRemove(name) => {
                self.remove_printer = Some(name);
                return;
            }
            Control::Back
                if self.dictionary.is_some()
                    || self.cloud_confirm
                    || self.add_printer
                    || self.remove_printer.is_some() =>
            {
                self.dictionary = None;
                self.cloud_confirm = false;
                self.add_printer = false;
                self.remove_printer = None;
                return;
            }
            Control::Back | Control::Refresh => Operation::Read,
            _ => Operation::Mutate,
        };
        let dictionary = self.dictionary;
        let name = self.name.text().to_owned();
        let address = self.address.text().to_owned();
        self.run(tab, operation, move || {
            match control {
                Control::Ime(change) => return input_method::apply(change).map(Data::InputMethod),
                Control::CloudConfirmAccept => {
                    return input_method::apply(input_method::Change::CloudPinyin(true, true))
                        .map(Data::InputMethod);
                }
                Control::Submit if tab == Tab::InputMethod => {
                    return input_method::apply(input_method::Change::Dictionary(
                        dictionary.expect("dictionary form"),
                        name,
                    ))
                    .map(Data::InputMethod);
                }
                Control::Submit => printers::add(&name, &address)?,
                Control::RemovePrinter(name) => printers::remove(&name)?,
                Control::DefaultPrinter(name) => printers::make_default(&name)?,
                Control::TestPrinter(name) => printers::test_page(&name)?,
                Control::StartupAdd(id) => startup_apps::add(&id)?,
                Control::StartupRemove(id) => startup_apps::remove(&id)?,
                Control::StartupToggle(id, enabled) => startup_apps::set_enabled(&id, enabled)?,
                Control::Back | Control::Refresh => {}
                _ => unreachable!("handled before starting worker"),
            }
            read(tab)
        });
    }

    fn run(
        &mut self,
        tab: Tab,
        operation: Operation,
        job: impl FnOnce() -> Result<Data> + Send + 'static,
    ) {
        self.worker = Some((tab, operation, thread::spawn(job)));
    }
}

fn drivers() -> Result<Vec<(String, String)>> {
    let mut cards = Vec::new();
    for entry in fs::read_dir("/sys/class/drm")? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(index) = name.strip_prefix("card") else {
            continue;
        };
        if index.is_empty() || !index.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let device = entry.path().join("device");
        let id = ["vendor", "device"].map(|field| fs::read_to_string(device.join(field)).ok());
        let name = match id {
            [Some(vendor), Some(product)] => {
                format!("{name} · {}:{}", vendor.trim(), product.trim())
            }
            _ => name,
        };
        let driver = fs::read_link(device.join("driver"))
            .ok()
            .and_then(|target| {
                target
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_default();
        cards.push((name, driver));
    }
    cards.sort();
    Ok(cards)
}
