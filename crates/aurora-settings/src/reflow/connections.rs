use std::borrow::Cow;

use aurora_net::DeviceKind;
use aurora_text::{InputRect, InputStyle, WEIGHT_LABEL};
use aurora_ui::scene::GpuPainter;

use super::{Card, Column, Paint, Rect, Row, color, fill, rect, ring, stroke};
use crate::{
    Action, BluetoothPage, NetworkPage, Region, bluetooth_device_action, bt_adapter_detail,
    bt_device_detail, bt_kind_label, layout, net_device_detail, security_label, tr,
};

mod system;
pub(super) use system::SystemPage;

// settings-accessibility.css .connection-row, .connection-button, .connection-prompt.
const ROW_GAP: i32 = 12;
const BUTTON_HEIGHT: i32 = 26;
const MIN_TARGET: i32 = 34;
const BUTTON_PAD: i32 = 10;
const SIGNAL_WIDTH: i32 = 23;
const DEVICE_ICON: i32 = 24;

pub(super) struct ConnectionPage {
    card: Card,
    title: String,
    indicator: Cow<'static, str>,
    rows: Vec<Entry>,
    note: String,
    footer: Rect,
    progress: Option<u8>,
    access_points: usize,
}

struct Entry {
    row: Row,
    bounds: Rect,
    controls: Vec<(Rect, Control)>,
    icon: Option<Icon>,
}

#[derive(Clone, Copy)]
enum Icon {
    Signal(u8),
    Device(&'static str),
}

impl Icon {
    fn width(self, paint: &Paint<'_>) -> i32 {
        match self {
            Self::Signal(_) => SIGNAL_WIDTH,
            Self::Device(_) => paint.px(DEVICE_ICON),
        }
    }
}

struct Control {
    label: String,
    kind: ControlKind,
    action: Option<Action>,
}

enum ControlKind {
    Button { primary: bool },
    Toggle(bool),
    Value,
}

impl Control {
    fn button(label: tr::Key, action: Option<Action>) -> Self {
        Self {
            label: tr::t(label),
            kind: ControlKind::Button { primary: false },
            action,
        }
    }

    fn toggle(on: bool, action: Action) -> Self {
        Self {
            label: String::new(),
            kind: ControlKind::Toggle(on),
            action: Some(action),
        }
    }

    fn primary(label: tr::Key, action: Option<Action>) -> Self {
        Self {
            kind: ControlKind::Button { primary: true },
            ..Self::button(label, action)
        }
    }

    fn value(label: tr::Key) -> Self {
        Self {
            label: tr::t(label),
            kind: ControlKind::Value,
            action: None,
        }
    }
}

impl ConnectionPage {
    pub(super) fn network(
        paint: &mut Paint<'_>,
        column: &mut Column,
        bounds: Rect,
        network: &NetworkPage,
    ) -> Self {
        let mut page = Self::new(paint, bounds, "Wi-Fi");
        let status = network.status.as_ref();
        let devices = status.map_or(&[][..], |status| status.devices.as_slice());
        let enabled = status.is_some_and(|status| status.wireless_enabled);
        let wifi = status.and_then(|status| status.wifi_device());
        if status.is_some() {
            page.indicator = tr::t(if enabled { tr::Key::On } else { tr::Key::Off }).into();
        }
        page.row(
            paint,
            "Wi-Fi",
            tr::t(tr::Key::WifiDetail),
            status.map(|_| Control::toggle(enabled, Action::NetworkToggleRadio)),
            None,
        );
        if status.is_none() && !network.error.is_empty() {
            page.row(
                paint,
                tr::t(tr::Key::NetworkManagerUnavailable),
                tr::t(tr::Key::NetworkServiceDetail),
                None,
                None,
            );
        } else if devices.is_empty() {
            page.row(
                paint,
                tr::t(tr::Key::NoNetworkDevices),
                tr::t(tr::Key::NoNetworkDevicesDetail),
                None,
                None,
            );
        }
        for device in devices {
            let controls = (device.kind == DeviceKind::Wifi && device.state.is_connected())
                .then(|| Control::button(tr::Key::Disconnect, Some(Action::NetworkDisconnect)));
            page.row(
                paint,
                device.name.clone(),
                net_device_detail(device),
                controls,
                None,
            );
        }
        if wifi.is_some() {
            let count = if !enabled || network.access_points.is_empty() {
                String::new()
            } else {
                tr::one(tr::Key::NetworkCountShort, network.access_points.len())
            };
            page.row(
                paint,
                tr::t(tr::Key::NearbyNetworks),
                count,
                [Control::button(
                    tr::Key::Scan,
                    enabled.then_some(Action::NetworkScan),
                )],
                None,
            );
            if !enabled || network.access_points.is_empty() {
                page.row(
                    paint,
                    tr::t(tr::Key::ScanEmptyTitle),
                    tr::t(tr::Key::ScanEmptyDetail),
                    None,
                    None,
                );
            }
            if enabled {
                for point in &network.access_points {
                    let mut detail =
                        format!("{} · {}", security_label(point.security), point.band());
                    let (label, action) = if point.active {
                        detail.push_str(" · ");
                        detail.push_str(&tr::t(tr::Key::Connected));
                        (tr::Key::Forget, Action::NetworkForget(point.ssid.clone()))
                    } else {
                        (tr::Key::Connect, Action::NetworkConnect(point.ssid.clone()))
                    };
                    page.row(
                        paint,
                        point.ssid.clone(),
                        detail,
                        [Control::button(label, Some(action))],
                        Some(Icon::Signal(point.bars())),
                    );
                    page.access_points += 1;
                }
            }
        }
        let note = if network.message.is_empty() || network.prompt_ssid.is_some() {
            tr::t(tr::Key::NetworkDeniedNote)
        } else {
            network.message.clone()
        };
        page.finish(paint, column, &note);
        page
    }

    pub(super) fn bluetooth(
        paint: &mut Paint<'_>,
        column: &mut Column,
        bounds: Rect,
        bluetooth: &BluetoothPage,
    ) -> Self {
        let mut page = Self::new(paint, bounds, tr::t(tr::Key::Adapter));
        let status = bluetooth.status.as_ref();
        let adapter = status.and_then(|status| status.adapter());
        let devices = status.map_or(&[][..], |status| status.devices.as_slice());
        if let Some(adapter) = adapter {
            let powered = adapter.powered;
            page.indicator = tr::t(if powered { tr::Key::On } else { tr::Key::Off }).into();
            page.row(
                paint,
                tr::t(tr::Key::BluetoothLabel),
                tr::one(tr::Key::DiscoverableAs, bt_adapter_detail(adapter)),
                [
                    Control::toggle(powered, Action::BluetoothTogglePower),
                    Control::button(tr::Key::Scan, powered.then_some(Action::BluetoothScan)),
                ],
                None,
            );
            if devices.is_empty() {
                let detail = if powered {
                    tr::Key::PutInPairingMode
                } else {
                    tr::Key::TurnOnBluetooth
                };
                page.row(
                    paint,
                    tr::t(tr::Key::NoDevicesNearby),
                    tr::t(detail),
                    None,
                    None,
                );
            }
            for device in devices {
                let detail = format!(
                    "{} · {}",
                    bt_kind_label(device.kind),
                    bt_device_detail(device)
                );
                let (label, action) = bluetooth_device_action(device);
                page.row(
                    paint,
                    device.name.clone(),
                    detail,
                    [Control::button(label, powered.then_some(action))],
                    Some(Icon::Device(device.kind.glyph())),
                );
            }
        } else {
            let reason = if bluetooth.error.is_empty() {
                tr::Key::NoAdapterFound
            } else {
                tr::Key::BluetoothServiceDetail
            };
            page.row(
                paint,
                tr::t(tr::Key::NoAdapterDetected),
                tr::t(reason),
                None,
                None,
            );
        }
        let note = if bluetooth.message.is_empty() {
            tr::t(tr::Key::PairedAutoConnectNote)
        } else {
            bluetooth.message.clone()
        };
        page.finish(paint, column, &note);
        page
    }

    fn new(paint: &Paint<'_>, bounds: Rect, title: impl Into<String>) -> Self {
        Self {
            card: Card::new(paint, bounds),
            title: title.into(),
            indicator: "".into(),
            rows: Vec::new(),
            note: String::new(),
            footer: bounds,
            progress: None,
            access_points: 0,
        }
    }

    fn row(
        &mut self,
        paint: &mut Paint<'_>,
        label: impl Into<Cow<'static, str>>,
        detail: impl Into<Cow<'static, str>>,
        controls: impl IntoIterator<Item = Control>,
        icon: Option<Icon>,
    ) {
        let y = self.rows.last().map_or(self.card.inner.y, |entry| {
            entry.bounds.y + entry.bounds.height
        });
        let mut x = self.card.inner.x + self.card.inner.width;
        let gap = paint.px(ROW_GAP);
        let icon_space = icon.map_or(0, |icon| icon.width(paint) + gap);
        let height = paint.px(BUTTON_HEIGHT).max(MIN_TARGET);
        let mut controls: Vec<_> = controls
            .into_iter()
            .map(|control| {
                let (width, height) = match control.kind {
                    ControlKind::Toggle(_) => paint.toggle_size(),
                    ControlKind::Button { .. } => (button_width(paint, &control.label), height),
                    ControlKind::Value => {
                        let style = paint.style(8.0, 11.0);
                        let width = paint.text.measure_styled(&control.label, style).ceil() as i32
                            + 2 * paint.px(6);
                        (width, paint.px(11) + 2 * paint.px(3))
                    }
                };
                (rect(0, 0, width, height), control)
            })
            .collect();
        for (at, _) in controls.iter_mut().rev() {
            x -= at.width;
            at.x = x;
            x -= gap;
        }
        let label_x = self.card.inner.x + icon_space;
        let row = Row::with_text(paint, (x - label_x).max(1), label.into(), detail.into());
        for (at, _) in &mut controls {
            at.y = y + (row.height - at.height) / 2;
        }
        let bounds = rect(self.card.inner.x, y, self.card.inner.width, row.height);
        self.rows.push(Entry {
            row,
            bounds,
            controls,
            icon,
        });
    }

    fn finish(&mut self, paint: &mut Paint<'_>, column: &mut Column, note: &str) {
        let meter_height = self.progress.map_or(0, |_| paint.px(34));
        let height = self
            .rows
            .iter()
            .map(|entry| entry.bounds.height)
            .sum::<i32>();
        self.card.finish(height + meter_height);
        self.note = note.to_owned();
        self.footer = self.card.next(paint.px(10));
        self.footer.height = if note.is_empty() {
            0
        } else {
            paint.text.measure_wrapped_styled(
                note,
                paint.style(8.5, 13.0),
                self.footer.width.max(1) as f32,
            )
        };
        column.extent = self.footer.y + self.footer.height + paint.px(layout::CONTENT_PAD_Y);
        for entry in &self.rows {
            for (at, control) in &entry.controls {
                if let Some(action) = &control.action {
                    column.control(*at, action.clone());
                }
            }
        }
    }

    pub(super) fn access_points(&self) -> usize {
        self.access_points
    }

    pub(super) fn draw(
        &self,
        paint: &mut Paint<'_>,
        column: &mut Column,
        offset: i32,
        height: i32,
    ) {
        column.clip_to_viewport(offset, height);
        self.draw_card(paint, column, offset, height);
    }

    fn draw_card(&self, paint: &mut Paint<'_>, column: &mut Column, offset: i32, height: i32) {
        paint.card(
            column,
            translate(self.card.outer, offset),
            layout::CARD_RADIUS,
        );
        let header = translate(self.card.header(), offset);
        if header.y + paint.px(16) > 0 {
            paint.card_header(column, header, &self.title, &self.indicator);
        }
        for (index, entry) in self.rows.iter().enumerate() {
            let at = translate(entry.bounds, offset);
            if at.y >= height || at.y + at.height <= 0 {
                continue;
            }
            let mut label = at;
            if let Some(Icon::Signal(signal)) = entry.icon {
                let bottom = at.y + (at.height + 12) / 2;
                for index in 0..5u8 {
                    let bar_h = 4 + i32::from(index) * 2;
                    let ink = if index < signal {
                        paint.theme.focus
                    } else {
                        paint.theme.hairline
                    };
                    fill(
                        &mut column.canvas,
                        rect(at.x + 5 * i32::from(index), bottom - bar_h, 3, bar_h),
                        1.0,
                        color(ink),
                    );
                }
            }
            if let Some(Icon::Device(glyph)) = entry.icon {
                let size = paint.px(DEVICE_ICON);
                let icon_at = rect(at.x, at.y + (at.height - size) / 2, size, size);
                fill(
                    &mut column.canvas,
                    icon_at,
                    8.0,
                    color(paint.theme.card_hover()),
                );
                paint.center(
                    column,
                    glyph,
                    icon_at,
                    paint.style(12.0, 16.0),
                    paint.theme.text,
                );
            }
            if let Some(icon) = entry.icon {
                label.x += icon.width(paint) + paint.px(ROW_GAP);
            }
            if index > 0 {
                column
                    .canvas
                    .fill_rect(at.x, at.y, at.width, 1, color(paint.theme.hairline));
            }
            entry.row.draw(paint, column, label, false);
            for (control_at, control) in &entry.controls {
                let control_at = translate(*control_at, offset);
                match control.kind {
                    ControlKind::Toggle(on) => paint.appearance_toggle(
                        &mut column.canvas,
                        control_at,
                        on,
                        control.action.as_ref(),
                    ),
                    ControlKind::Button { primary } => draw_button(
                        paint,
                        column,
                        control_at,
                        &control.label,
                        control.action.is_some(),
                        primary && control.action.is_some(),
                    ),
                    ControlKind::Value => {
                        fill(
                            &mut column.canvas,
                            control_at,
                            5.0,
                            color(paint.theme.accent_soft),
                        );
                        paint.center(
                            column,
                            &control.label,
                            control_at,
                            paint.style(8.0, 11.0),
                            paint.theme.focus,
                        );
                    }
                }
            }
        }
        if let Some(progress) = self.progress {
            let band = paint.px(34);
            let height = paint.px(4);
            let y = self.card.outer.y + self.card.outer.height - self.card.pad_y - band - offset;
            let at = rect(
                self.card.inner.x,
                y + (band - height) / 2,
                self.card.inner.width,
                height,
            );
            fill(&mut column.canvas, at, 6.0, color(paint.theme.hairline));
            let filled = rect(
                at.x,
                at.y,
                at.width * i32::from(progress.min(100)) / 100,
                at.height,
            );
            fill(&mut column.canvas, filled, 6.0, color(paint.theme.focus));
        }
        let footer = translate(self.footer, offset);
        if footer.height > 0 && footer.y < height && footer.y + footer.height > 0 {
            paint.text(
                column,
                &self.note,
                footer,
                paint.style(8.5, 13.0),
                paint.theme.text_2,
            );
        }
    }
}

fn translate(mut at: Rect, y: i32) -> Rect {
    at.y -= y;
    at
}

fn button_width(paint: &mut Paint<'_>, label: &str) -> i32 {
    let style = paint.style(9.0, 13.0);
    paint.text.measure_styled(label, style).ceil() as i32 + 2 * (paint.px(BUTTON_PAD) + 1)
}

fn draw_button(
    paint: &mut Paint<'_>,
    column: &mut Column,
    at: Rect,
    label: &str,
    enabled: bool,
    primary: bool,
) {
    let (background, text) = if primary {
        (paint.theme.accent, paint.theme.on_accent)
    } else {
        (
            paint.theme.card_hover(),
            if enabled {
                paint.theme.text
            } else {
                paint.theme.text_2
            },
        )
    };
    fill(&mut column.canvas, at, 6.0, color(background));
    stroke(&mut column.canvas, at, 6.0, color(paint.theme.hairline));
    paint.center(column, label, at, paint.style(9.0, 13.0), text);
}

pub(super) fn draw_prompt(
    paint: &mut Paint<'_>,
    canvas: &mut GpuPainter,
    regions: &mut Vec<(Region, Action)>,
    viewport: Rect,
    network: &mut NetworkPage,
    focus: Option<&Action>,
) {
    let Some(ssid) = &network.prompt_ssid else {
        return;
    };
    let pad_x = paint.px(16) + 1;
    let pad_y = paint.px(14) + 1;
    let gap = paint.px(8);
    let control_h = paint.px(BUTTON_HEIGHT).max(MIN_TARGET);
    let label = tr::one(tr::Key::PasswordFor, ssid);
    let label_style = paint.style(10.5, 14.0).weight(WEIGHT_LABEL);
    let width = (viewport.width - 2 * pad_x).max(1);
    let label_h = paint
        .text
        .measure_wrapped_styled(&label, label_style, width as f32);
    let note_style = paint.style(8.5, 13.0);
    let note_h = if network.message.is_empty() {
        0
    } else {
        gap + paint
            .text
            .measure_wrapped_styled(&network.message, note_style, width as f32)
    };
    let height = 2 * pad_y + label_h + gap + control_h + note_h;
    let y = (viewport.height - paint.px(12) - height).max(0);
    let mut panel = Column::new(viewport.width, height);
    let outer = rect(0, 0, viewport.width, height);
    fill(
        &mut panel.canvas,
        outer,
        layout::CARD_RADIUS,
        color(paint.theme.surface),
    );
    paint.card(&mut panel, outer, layout::CARD_RADIUS);
    paint.text(
        &mut panel,
        &label,
        rect(pad_x, pad_y, width, label_h),
        label_style,
        paint.theme.text,
    );
    let control_y = pad_y + label_h + gap;
    let caption = tr::t(tr::Key::Connect);
    let button_w = button_width(paint, &caption);
    let field = rect(pad_x, control_y, (width - gap - button_w).max(1), control_h);
    let submit = rect(pad_x + width - button_w, control_y, button_w, control_h);
    let style = InputStyle {
        font_size: 11.0 * paint.scale,
        line_height: 16.0 * paint.scale,
        family: "Inter",
        text: color(paint.theme.text),
        placeholder: color(paint.theme.text_2),
        background: color(paint.theme.card()),
        border: color(paint.theme.hairline),
        accent: color(paint.theme.focus),
        radius: 7.0,
        padding: paint.px(10) as f32,
    };
    panel.canvas.draw_text_input(
        paint.text,
        &mut network.prompt,
        InputRect::new(field.x, field.y, field.width, field.height),
        &style,
        focus != Some(&Action::NetworkPromptSubmit),
        &tr::t(tr::Key::PasswordPlaceholder),
        None,
    );
    draw_button(paint, &mut panel, submit, &caption, true, true);
    if note_h > 0 {
        paint.text(
            &mut panel,
            &network.message,
            rect(pad_x, control_y + control_h + gap, width, note_h),
            note_style,
            paint.theme.text_2,
        );
    }
    let target = if focus == Some(&Action::NetworkPromptSubmit) {
        submit
    } else {
        field
    };
    ring(&mut panel.canvas, target, paint.theme);
    canvas.draw_sub_painter(panel.canvas, viewport.x, y);
    regions.clear();
    for (at, action) in [
        (field, Action::NetworkPromptField),
        (submit, Action::NetworkPromptSubmit),
    ] {
        regions.push((
            Region::new(viewport.x + at.x, y + at.y, at.width, at.height),
            action,
        ));
    }
}
