use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::mpsc};

use gio::{AskPasswordFlags, Cancellable, Mount, VolumeMonitor, glib::MainContext, prelude::*};

use super::*;
use crate::storage::{self, Credentials, Device, Event};

use files::Key;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Devices,
    Network,
    Close,
    Submit,
    Field(usize),
    Open(usize),
    Remove(usize),
}

enum View {
    Devices,
    Network,
    Compress(Vec<PathBuf>),
    Credentials(Credentials),
    Busy(Key, String),
    Result(Result<String, String>),
}

#[derive(Default)]
pub struct Panel {
    view: Option<View>,
    fields: Vec<(Key, TextInput)>,
    focus: usize,
    error: String,
    monitor: Option<VolumeMonitor>,
    devices: Vec<Device>,
    shares: Vec<Mount>,
    cancel: Option<Cancellable>,
    events: Rc<RefCell<Vec<Event>>>,
    archive: Option<mpsc::Receiver<Result<Option<PathBuf>, String>>>,
    navigate: bool,
}

impl Panel {
    pub fn visible(&self) -> bool {
        self.view.is_some()
    }

    pub fn active_field(&self) -> Option<(Key, &TextInput)> {
        self.visible()
            .then(|| self.fields.get(self.focus).map(|(k, f)| (*k, f)))
            .flatten()
    }

    pub fn active_field_mut(&mut self) -> Option<&mut TextInput> {
        self.visible()
            .then(|| self.fields.get_mut(self.focus).map(|(_, f)| f))
            .flatten()
    }

    fn show(&mut self, view: View) {
        self.view = Some(view);
        self.fields.clear();
        self.error.clear();
        self.focus = 0;
    }

    fn input(&mut self, key: Key, value: &str, masked: bool) {
        let mut input = TextInput::new().with_max_chars(512).with_masked(masked);
        input.set_text(value.to_string());
        self.fields.push((key, input));
    }
}

impl App {
    pub fn poll_storage(&mut self) -> bool {
        if self.storage.monitor.is_none() && self.storage.archive.is_none() {
            return false;
        }
        let glib = MainContext::default();
        for _ in 0..16 {
            if !glib.iteration(false) {
                break;
            }
        }
        let events = self.storage.events.take();
        let mut redraw = !events.is_empty();
        for event in events {
            match event {
                Event::Credentials(request) => self.storage_credentials(request),
                Event::Done(result) => {
                    let cancelled = self
                        .storage
                        .cancel
                        .take()
                        .is_some_and(|cancel| cancel.is_cancelled());
                    if cancelled {
                        self.storage.view = None;
                    } else {
                        self.finish_storage(result);
                    }
                }
            }
        }
        if let Some(receiver) = &self.storage.archive {
            match receiver.try_recv() {
                Ok(result) => {
                    self.storage.archive = None;
                    self.finish_storage(result);
                    redraw = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.storage.archive = None;
                    self.finish_storage(Err(files::t(Key::StorageFailed).to_string()));
                    redraw = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if matches!(self.storage.view, Some(View::Devices | View::Network))
            && let Some(monitor) = &self.storage.monitor
        {
            // GIO monitor notifications are dispatched by the GLib context
            // above. Rebuild visible rows on the next Wayland frame.
            let devices = storage::devices(monitor);
            let shares = storage::shares(monitor);
            let same_device = |a: &Device, b: &Device| match (a, b) {
                (Device::Available(a), Device::Available(b)) => a == b,
                (Device::Mounted(a), Device::Mounted(b)) => a == b,
                _ => false,
            };
            redraw |= devices.len() != self.storage.devices.len()
                || !devices
                    .iter()
                    .zip(&self.storage.devices)
                    .all(|(a, b)| same_device(a, b))
                || shares != self.storage.shares;
            self.storage.devices = devices;
            self.storage.shares = shares;
        }
        redraw
    }

    fn storage_credentials(&mut self, request: Credentials) {
        if self
            .storage
            .cancel
            .as_ref()
            .is_none_or(Cancellable::is_cancelled)
        {
            request.operation.reply(gio::MountOperationResult::Aborted);
            return;
        }
        let user = request.default_user.clone();
        let domain = request.default_domain.clone();
        let flags = request.flags;
        self.storage.show(View::Credentials(request));
        for (flag, key, value) in [
            (
                AskPasswordFlags::NEED_USERNAME,
                Key::ShareUser,
                user.as_str(),
            ),
            (
                AskPasswordFlags::NEED_DOMAIN,
                Key::ShareDomain,
                domain.as_str(),
            ),
            (AskPasswordFlags::NEED_PASSWORD, Key::SharePassword, ""),
        ] {
            if flags.contains(flag) {
                self.storage.input(key, value, key == Key::SharePassword);
            }
        }
    }

    fn finish_storage(&mut self, result: Result<Option<PathBuf>, String>) {
        if !self.storage.visible() {
            return;
        }
        let result = match result {
            Ok(Some(path)) if self.storage.navigate => match storage::directory_path(&path) {
                Ok(path) => {
                    self.navigate(path);
                    self.storage.view = None;
                    return;
                }
                Err(error) => Err(error),
            },
            Ok(Some(path)) => {
                self.needs_reload = true;
                Ok(path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned())
            }
            Ok(None) => {
                // The unmounted directory may have been open in this window.
                if !self.directory.is_dir() {
                    self.go_home();
                }
                Ok(String::new())
            }
            Err(error) => Err(error),
        };
        self.storage.show(View::Result(result));
    }

    pub fn compress_selection(&mut self) {
        let paths: Vec<_> = self
            .browser
            .selected_items()
            .into_iter()
            .map(|item| item.path.clone())
            .collect();
        if paths.is_empty() {
            return;
        }
        self.storage.show(View::Compress(paths));
        self.storage
            .input(Key::ArchiveName, &files::t(Key::ArchiveDefault), false);
        self.storage.fields[0].1.select_all();
    }

    pub fn extract_selection(&mut self, index: usize) {
        let Some(item) = self.browser.item(index) else {
            return;
        };
        let Some(stem) = storage::archive_stem(&item.name) else {
            return;
        };
        if item.is_dir {
            return;
        }
        let name = ops::unique_name(&self.directory, stem);
        let target = self.directory.join(name);
        self.launch_archive("extract", vec![item.path.clone()], target, Key::Extracting);
    }

    fn launch_archive(
        &mut self,
        action: &'static str,
        paths: Vec<PathBuf>,
        target: PathBuf,
        key: Key,
    ) {
        let (sender, receiver) = mpsc::channel();
        let caption = target
            .file_name()
            .unwrap_or(target.as_os_str())
            .to_string_lossy()
            .into_owned();
        self.storage.show(View::Busy(key, caption));
        self.storage.archive = Some(receiver);
        self.storage.navigate = false;
        storage::archive(action, paths, target, sender);
    }

    fn start_mount(
        &mut self,
        key: Key,
        caption: String,
        navigate: bool,
    ) -> (Cancellable, Rc<dyn Fn(Event)>) {
        let cancel = Cancellable::new();
        self.storage.show(View::Busy(key, caption));
        self.storage.cancel = Some(cancel.clone());
        self.storage.navigate = navigate;
        let events = self.storage.events.clone();
        (
            cancel,
            Rc::new(move |event| events.borrow_mut().push(event)),
        )
    }

    pub fn storage_action(&mut self, action: Action) {
        match action {
            Action::Devices | Action::Network => {
                let monitor = self.storage.monitor.get_or_insert_with(VolumeMonitor::get);
                if action == Action::Network {
                    self.storage.shares = storage::shares(monitor);
                    self.storage.show(View::Network);
                    self.storage.input(Key::ShareAddress, "", false);
                } else {
                    self.storage.devices = storage::devices(monitor);
                    self.storage.show(View::Devices);
                }
            }
            Action::Field(index) => self.storage.focus = index,
            Action::Close => {
                if self.storage.archive.is_some() {
                    return;
                }
                if let Some(cancel) = &self.storage.cancel {
                    cancel.cancel();
                }
                if let Some(View::Credentials(request)) = &self.storage.view {
                    request.operation.reply(gio::MountOperationResult::Aborted);
                }
                // Keep the busy dialog alive until its cancellation callback
                // arrives so it cannot complete a later unrelated operation.
                if self.storage.cancel.is_none() {
                    self.storage.view = None;
                } else {
                    self.storage
                        .show(View::Busy(Key::ShareConnecting, String::new()));
                }
                self.storage.fields.clear();
            }
            Action::Submit => self.submit_storage(),
            Action::Open(index) => self.open_storage_item(index),
            Action::Remove(index) => self.remove_storage_item(index),
        }
    }

    fn open_storage_item(&mut self, index: usize) {
        let mount = match self.storage.view {
            Some(View::Devices) => match self.storage.devices.get(index) {
                Some(Device::Available(volume)) => {
                    let volume = volume.clone();
                    let (cancel, emit) =
                        self.start_mount(Key::DeviceMounting, volume.name().into(), true);
                    storage::mount_device(volume, &cancel, emit);
                    return;
                }
                Some(Device::Mounted(mount)) => mount,
                None => return,
            },
            Some(View::Network) => {
                let Some(mount) = self.storage.shares.get(index) else {
                    return;
                };
                mount
            }
            _ => return,
        };
        let result = storage::mounted_path(&mount.root());
        self.storage.navigate = true;
        self.finish_storage(result.map(Some));
    }

    fn remove_storage_item(&mut self, index: usize) {
        let mount = match self.storage.view {
            Some(View::Devices) => match self.storage.devices.get(index) {
                Some(Device::Mounted(mount)) => mount,
                _ => return,
            },
            Some(View::Network) => {
                let Some(mount) = self.storage.shares.get(index) else {
                    return;
                };
                mount
            }
            _ => return,
        }
        .clone();
        let (cancel, emit) = self.start_mount(Key::DeviceUnmounting, mount.name().into(), false);
        storage::disconnect(&mount, &cancel, emit);
    }

    fn submit_storage(&mut self) {
        let value = self
            .storage
            .fields
            .first()
            .map_or("", |(_, field)| field.text())
            .trim();
        match &self.storage.view {
            Some(View::Compress(paths)) => {
                let name = if value.to_ascii_lowercase().ends_with(".zip") {
                    value.to_string()
                } else {
                    format!("{value}.zip")
                };
                if let Some(error) = validate_name(value) {
                    self.storage.error = error;
                    return;
                }
                let target = self.directory.join(name);
                let paths = paths.clone();
                self.launch_archive("zip", paths, target, Key::Compressing);
            }
            Some(View::Network) => {
                let Some(uri) = storage::address(value) else {
                    self.storage.error = files::t(Key::ShareInvalid).to_string();
                    return;
                };
                let (cancel, emit) =
                    self.start_mount(Key::ShareConnecting, uri.to_str().into(), true);
                storage::connect(&uri, &cancel, emit);
            }
            Some(View::Credentials(request)) => {
                let value = |key| {
                    self.storage
                        .fields
                        .iter()
                        .find(|(label, _)| *label == key)
                        .map(|(_, field)| field.text())
                };
                request.complete(
                    value(Key::ShareUser),
                    value(Key::ShareDomain),
                    value(Key::SharePassword),
                );
                self.storage
                    .show(View::Busy(Key::ShareConnecting, String::new()));
            }
            _ => {}
        }
    }

    pub fn storage_key(&mut self, event: &KeyEvent) {
        match event.keysym {
            Keysym::Escape => self.storage_action(Action::Close),
            Keysym::Return | Keysym::KP_Enter => self.submit_storage(),
            Keysym::Tab if !self.storage.fields.is_empty() => {
                let count = self.storage.fields.len();
                let step = if self.modifiers.shift { count - 1 } else { 1 };
                self.storage.focus = (self.storage.focus + step) % count;
            }
            _ => {
                let Some((_, field)) = self.storage.fields.get_mut(self.storage.focus) else {
                    return;
                };
                match event.keysym {
                    Keysym::BackSpace => {
                        field.backspace();
                    }
                    Keysym::Left => {
                        field.move_caret(aurora_text::Movement::Left, self.modifiers.shift)
                    }
                    Keysym::Right => {
                        field.move_caret(aurora_text::Movement::Right, self.modifiers.shift)
                    }
                    Keysym::a if self.modifiers.ctrl => field.select_all(),
                    _ if !self.modifiers.ctrl => {
                        if let Some(text) = event.utf8.as_deref()
                            && text.chars().all(|character| !character.is_control())
                        {
                            field.insert_str(text);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn draw_storage_places(&mut self, canvas: &mut Canvas, sidebar: &sidebar::Layout) {
        let row = sidebar.items[sidebar::Item::Trash.index()].rect;
        let pitch = row.height as i32 + 2;
        let text = color(self.theme.text_2);
        for (index, (label, action)) in [
            (Key::PlaceDevices, Action::Devices),
            (Key::PlaceNetwork, Action::Network),
        ]
        .into_iter()
        .enumerate()
        {
            let y = row.y as i32 + (index as i32 + 1) * pitch;
            if y < 0 || y + row.height as i32 > sidebar.foot.y as i32 {
                continue;
            }
            let region = Region::new(row.x as i32, y, row.width as i32, row.height as i32);
            self.draw_line(
                canvas,
                &files::t(label),
                row.x as i32 + 8,
                y + (row.height as i32 - self.px(16)) / 2,
                row.width - 16.,
                self.style(11., 16., "Inter"),
                text,
            );
            self.regions.push((region, super::Action::Storage(action)));
        }
    }

    pub fn draw_storage(&mut self, canvas: &mut Canvas, width: i32, height: i32) {
        let Some(view) = &self.storage.view else {
            return;
        };
        let mut rows: Vec<(String, String, Option<String>)> = Vec::new();
        let mut message = self.storage.error.clone();
        let mut is_error = !message.is_empty();
        let (title, submit, dismiss): (Key, Option<String>, Option<String>) = match view {
            View::Devices => {
                rows = self
                    .storage
                    .devices
                    .iter()
                    .take(5)
                    .map(|device| match device {
                        Device::Mounted(mount) => (
                            device.name(),
                            aurora_i18n::common::files_open(),
                            mount
                                .can_unmount()
                                .then(|| files::t(Key::DeviceUnmount)),
                        ),
                        Device::Available(_) => {
                            (device.name(), files::t(Key::DeviceMount), None)
                        }
                    })
                    .collect();
                if rows.is_empty() {
                    message = files::t(Key::DevicesEmpty);
                }
                (Key::PlaceDevices, None, Some(files::t(Key::StorageClose)))
            }
            View::Network => {
                rows = self
                    .storage
                    .shares
                    .iter()
                    .take(3)
                    .map(|mount| {
                        (
                            mount.name().into(),
                            aurora_i18n::common::files_open(),
                            mount
                                .can_unmount()
                                .then(|| files::t(Key::ShareDisconnect)),
                        )
                    })
                    .collect();
                (
                    Key::PlaceNetwork,
                    Some(files::t(Key::ShareConnect)),
                    Some(aurora_i18n::common::files_cancel()),
                )
            }
            View::Compress(_) => (
                Key::CompressZip,
                Some(files::t(Key::Compress)),
                Some(aurora_i18n::common::files_cancel()),
            ),
            View::Credentials(_) => (
                Key::ShareAuth,
                Some(files::t(Key::ShareConnect)),
                Some(aurora_i18n::common::files_cancel()),
            ),
            View::Busy(key, label) => {
                message = label.clone();
                (
                    *key,
                    None,
                    self.storage
                        .cancel
                        .is_some()
                        .then(aurora_i18n::common::files_cancel),
                )
            }
            View::Result(result) => {
                let title = match result {
                    Ok(value) => {
                        message = value.clone();
                        Key::StorageDone
                    }
                    Err(error) => {
                        message = error.clone();
                        is_error = true;
                        Key::StorageFailed
                    }
                };
                (title, None, Some(files::t(Key::StorageClose)))
            }
        };
        let theme = self.theme;
        let text = color(theme.text);
        let secondary = color(theme.text_2);
        let border = color(theme.hairline);
        let accent = color(theme.accent);
        let surface = color(theme.surface);
        let fill = color(theme.card());
        let title_height = self.px(18);
        let line = self.px(16);
        let input_height = self.px(34);
        let actions_height = self.px(32);
        let gap = 10;
        // files-storage.css .storage-panel, .device-row and .storage-actions.
        let panel_width = 420.min((width - 40).max(1));
        let row_height = self.px(42);
        let message_height = if message.is_empty() { 0 } else { gap + line };
        let button_height = if dismiss.is_some() || submit.is_some() {
            gap + actions_height
        } else {
            0
        };
        let field_height = gap + line + 4 + input_height;
        let rows_fit = ((height
            - 36
            - title_height
            - message_height
            - button_height
            - field_height * self.storage.fields.len() as i32)
            / (gap + row_height))
            .max(0);
        rows.truncate(rows_fit as usize);
        let panel_height = 36
            + title_height
            + self.storage.fields.len() as i32 * field_height
            + rows.len() as i32 * (gap + row_height)
            + message_height
            + button_height;
        let x = (width - panel_width) / 2;
        let y = (height - panel_height) / 2;
        let inner = panel_width - 40;
        let left = x + 20;
        let right = left + inner;
        let mut cursor = y + 17;
        self.regions.clear();
        canvas.fill_rect(0, 0, width, height, TextColor::rgba(0, 0, 0, 136));
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            panel_width as f32,
            panel_height as f32,
            14.,
            surface,
        );
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            panel_width as f32,
            panel_height as f32,
            14.,
            border,
        );
        self.draw_line(
            canvas,
            &files::t(title),
            left,
            cursor,
            inner as f32,
            self.style(13., 18., "Inter").weight(WEIGHT_TITLE),
            text,
        );
        LayoutDump::from_env().rect(
            "files.storage.panel",
            aurora_text::layout::Rect::new(
                x as f32,
                y as f32,
                panel_width as f32,
                panel_height as f32,
            ),
        );
        cursor += title_height;
        for index in 0..self.storage.fields.len() {
            cursor += gap;
            let label = self.storage.fields[index].0;
            self.draw_line(
                canvas,
                &files::t(label),
                left,
                cursor,
                inner as f32,
                self.style(11., 16., "Inter"),
                secondary,
            );
            cursor += line + 4;
            let style = InputStyle {
                font_size: self.px(13) as f32,
                line_height: title_height as f32,
                family: "Inter",
                text,
                placeholder: secondary,
                background: fill,
                border,
                accent,
                radius: 9.,
                padding: 12.,
            };
            let placeholder = if label == Key::ShareAddress {
                "smb://server/share"
            } else {
                ""
            };
            let focused = self.storage.focus == index;
            let field_rect = InputRect::new(left, cursor, inner, input_height);
            let (caret, _) = self.ime.draw_field(
                canvas,
                &mut self.text,
                &mut self.storage.fields[index].1,
                field_rect,
                &style,
                focused,
                focused,
                placeholder,
            );
            if focused {
                self.ime_cursor = Some([caret, field_rect.y, 1, field_rect.height.max(1)]);
            }
            self.regions.push((
                Region::new(left, cursor, inner, input_height),
                super::Action::Storage(Action::Field(index)),
            ));
            cursor += input_height;
        }
        for (index, (name, open, remove)) in rows.iter().enumerate() {
            cursor += gap;
            canvas.fill_rounded_rect(
                left as f32,
                cursor as f32,
                inner as f32,
                row_height as f32,
                8.,
                fill,
            );
            let button_height = self.px(28);
            let button_y = cursor + (row_height - button_height) / 2;
            let mut button_right = right - 8;
            if let Some(label) = remove {
                button_right -= self.storage_button(
                    canvas,
                    button_right,
                    button_y,
                    button_height,
                    58,
                    label,
                    Action::Remove(index),
                    false,
                ) + 6;
            }
            button_right -= self.storage_button(
                canvas,
                button_right,
                button_y,
                button_height,
                58,
                open,
                Action::Open(index),
                false,
            ) + 6;
            self.draw_line(
                canvas,
                name,
                left + 8,
                cursor + (row_height - line) / 2,
                (button_right - left - 8).max(1) as f32,
                self.style(11., 16., "Inter"),
                text,
            );
            cursor += row_height;
        }
        if !message.is_empty() {
            cursor += gap;
            self.draw_line(
                canvas,
                &message,
                left,
                cursor,
                inner as f32,
                self.style(11., 16., "Inter"),
                if is_error {
                    color(theme.danger)
                } else {
                    secondary
                },
            );
            cursor += line;
        }
        cursor += gap;
        let mut button_right = right;
        if let Some(label) = submit.as_deref() {
            button_right -= self.storage_button(
                canvas,
                button_right,
                cursor,
                actions_height,
                76,
                label,
                Action::Submit,
                true,
            ) + 8;
        }
        if let Some(label) = dismiss.as_deref() {
            self.storage_button(
                canvas,
                button_right,
                cursor,
                actions_height,
                76,
                label,
                Action::Close,
                false,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn storage_button(
        &mut self,
        canvas: &mut Canvas,
        right: i32,
        y: i32,
        height: i32,
        min_width: i32,
        label: &str,
        action: Action,
        primary: bool,
    ) -> i32 {
        let theme = self.theme;
        let style = self.style(11., 16., "Inter").weight(WEIGHT_TITLE);
        let width = min_width.max(self.text.measure_styled(label, style).ceil() as i32 + 20);
        let x = right - width;
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            width as f32,
            height as f32,
            8.,
            color(if primary { theme.accent } else { theme.card() }),
        );
        if !primary {
            canvas.stroke_rounded_rect(
                x as f32,
                y as f32,
                width as f32,
                height as f32,
                8.,
                color(theme.hairline),
            );
        }
        self.draw_centered_line(
            canvas,
            label,
            x + width / 2,
            y + (height - self.px(16)) / 2,
            (width - 12) as f32,
            style,
            color(if primary { theme.on_accent } else { theme.text }),
        );
        self.regions.push((
            Region::new(x, y, width, height),
            super::Action::Storage(action),
        ));
        width
    }
}

fn color(rgba: [u8; 4]) -> TextColor {
    TextColor::rgba(rgba[0], rgba[1], rgba[2], rgba[3])
}
