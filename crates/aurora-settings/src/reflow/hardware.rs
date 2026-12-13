use std::borrow::Cow;

use aurora_text::{InputRect, InputStyle, WEIGHT_LABEL, draw_text_input};

use super::{Card, Column, Paint, Rect, Row, color, fill, rect, stroke};
use crate::{
    Action, Tab,
    hardware::{Control, Data, Field, Page},
    layout,
};
use aurora_common::i18n::hardware_copy as t;

// settings-hardware.css .hw-row, .hw-tools, .hw-button, .hw-field, .hw-meter.
const ROW_GAP: i32 = 12;
const TOOL_GAP: i32 = 6;
const BUTTON_HEIGHT: i32 = 26;
const MIN_TARGET: i32 = 34;
const BUTTON_PAD: i32 = 10;
const FIELD_GAP: i32 = 4;
const METER_HEIGHT: i32 = 4;
const RADIUS: f32 = 6.0;

#[derive(Clone, Copy)]
enum Tone {
    Default,
    Primary,
    Danger,
}
type Tool = (&'static str, Option<Action>, Tone);

struct Entry {
    name: String,
    detail: String,
    tools: Vec<Tool>,
    meter: Option<f64>,
}

fn entry(name: impl Into<String>, detail: impl Into<String>) -> Entry {
    Entry {
        name: name.into(),
        detail: detail.into(),
        tools: Vec::new(),
        meter: None,
    }
}

impl Entry {
    fn tools(mut self, tools: Vec<Tool>) -> Self {
        self.tools = tools;
        self
    }
}

fn tool(caption: &'static str, action: Control) -> Tool {
    (caption, Some(Action::Hardware(action)), Tone::Default)
}

fn primary(caption: &'static str, action: Control) -> Tool {
    (caption, Some(Action::Hardware(action)), Tone::Primary)
}

fn remove(action: Control) -> Tool {
    (
        t("移除", "Remove"),
        Some(Action::Hardware(action)),
        Tone::Danger,
    )
}

fn refresh() -> Tool {
    tool(t("刷新", "Refresh"), Control::Refresh)
}
fn back() -> Tool {
    tool(t("返回", "Back"), Control::Back)
}

impl Paint<'_> {
    pub(super) fn hardware_page(
        &mut self,
        col: &mut Column,
        bounds: Rect,
        page: &mut Page,
        tab: Tab,
        compact: bool,
        focus: Option<&Action>,
    ) {
        let mut card = Card::new(self, bounds);
        let mut title = t("暂时不可用", "Unavailable");
        let mut note = "";
        let mut entries = Vec::new();
        let mut tools = Vec::new();
        let mut y = card.inner.y;
        if page.busy() {
            title = t("正在处理", "Working");
            entries.push(entry(
                t("请稍候", "Please wait"),
                t("正在读取状态。", "Reading current status."),
            ));
            tools.push((t("刷新", "Refresh"), None, Tone::Default));
        } else if page.add_printer {
            title = t("添加 IPP 打印机", "Add IPP Printer");
            tools.extend([back(), primary(t("添加", "Add"), Control::Submit)]);
            let field_h = self.px(14 + FIELD_GAP + ROW_GAP) + self.hardware_button_height();
            y += 2 * field_h;
        } else if let Some(name) = &page.remove_printer {
            title = t("移除打印机", "Remove Printer");
            entries.push(entry(
                name,
                t(
                    "此操作将移除该打印队列，并取消队列中未完成的作业。",
                    "This removes the print queue and cancels its unfinished jobs.",
                ),
            ));
            tools.extend([back(), remove(Control::RemovePrinter(name.clone()))]);
        } else {
            match &page.data {
                Some(Data::Drivers(devices)) => {
                    title = t("图形设备", "Graphics Devices");
                    entries.extend(devices.iter().map(|(name, driver)| {
                        let driver = if driver.is_empty() {
                            t("未绑定驱动", "No driver bound").into()
                        } else {
                            format!("{} · {driver}", t("内核驱动", "Kernel driver"))
                        };
                        entry(name, driver)
                    }));
                    if entries.is_empty() {
                        entries.push(entry(
                            t("未检测到图形设备", "No graphics devices detected"),
                            t("系统未报告 DRM 显卡。", "The system reported no DRM cards."),
                        ));
                    }
                }
                Some(Data::Printers(queues)) => {
                    title = t("已安装的打印机", "Installed Printers");
                    note = "CUPS";
                    entries.extend(queues.iter().map(|queue| {
                        let mut tools = Vec::new();
                        if !queue.default {
                            tools.push(tool(
                                t("设为默认", "Set Default"),
                                Control::DefaultPrinter(queue.name.clone()),
                            ));
                        }
                        tools.push(tool(
                            t("打印测试页", "Print Test Page"),
                            Control::TestPrinter(queue.name.clone()),
                        ));
                        tools.push(remove(Control::ConfirmRemove(queue.name.clone())));
                        let detail = if queue.default {
                            format!("{} · {}", queue.description, t("默认", "Default"))
                        } else {
                            queue.description.clone()
                        };
                        entry(&queue.name, detail).tools(tools)
                    }));
                    if entries.is_empty() {
                        entries.push(entry(
                            t("没有已安装的队列", "No installed queues"),
                            t(
                                "添加支持 IPP Everywhere 的打印机。",
                                "Add a printer that supports IPP Everywhere.",
                            ),
                        ));
                    }
                    tools.extend([
                        refresh(),
                        primary(t("添加 IPP 打印机", "Add IPP Printer"), Control::Add),
                    ]);
                }
                Some(Data::Startup(items)) => {
                    title = t("登录时启动", "Start at Sign-In");
                    entries.extend(items.iter().map(|item| {
                        let status = if item.enabled {
                            t("已启用", "Enabled")
                        } else {
                            t("已停用", "Disabled")
                        };
                        let caption = if item.enabled {
                            t("停用", "Disable")
                        } else {
                            t("启用", "Enable")
                        };
                        let mut tools = vec![tool(
                            caption,
                            Control::StartupToggle(item.id.clone(), !item.enabled),
                        )];
                        if item.removable {
                            tools.push(remove(Control::StartupRemove(item.id.clone())));
                        }
                        entry(&item.name, format!("{status} · {}", item.detail)).tools(tools)
                    }));
                    if entries.is_empty() {
                        entries.push(entry(
                            t("没有启动项", "No startup apps"),
                            t("从已安装的应用中添加。", "Add an installed application."),
                        ));
                    }
                    tools.extend([
                        refresh(),
                        primary(t("添加应用", "Add Application"), Control::Add),
                    ]);
                }
                Some(Data::Candidates(items)) => {
                    title = t("选择已安装的应用", "Choose an Installed Application");
                    entries.extend(items.iter().map(|item| {
                        entry(&item.name, &item.id).tools(vec![tool(
                            t("添加", "Add"),
                            Control::StartupAdd(item.id.clone()),
                        )])
                    }));
                    if entries.is_empty() {
                        entries.push(entry(t("没有可添加的应用", "No applications to add"), ""));
                    }
                    tools.push(back());
                }
                Some(Data::Storage(volumes)) => {
                    title = t("已挂载存储", "Mounted Storage");
                    entries.extend(volumes.iter().map(|volume| {
                        let name = if volume.mountpoint == "/" {
                            t("系统卷", "System Volume")
                        } else {
                            t("用户存储", "User Storage")
                        };
                        let gib = |bytes| {
                            crate::localize_number(&format!("{:.1}", bytes as f64 / 1073741824.))
                        };
                        let detail = format!(
                            "{} · {} · {} · {} GiB {} / {} GiB",
                            volume.mountpoint,
                            volume.name,
                            volume.filesystem,
                            gib(volume.available),
                            t("可用", "available"),
                            gib(volume.total)
                        );
                        let mut row = entry(name, detail);
                        row.meter = Some(1. - volume.available as f64 / volume.total.max(1) as f64);
                        row
                    }));
                    tools.push(refresh());
                }
                None => {
                    entries.push(entry(
                        t("无法读取当前状态", "Could not read current status"),
                        t(
                            "请检查服务或设备，然后重试。",
                            "Check the service or device and try again.",
                        ),
                    ));
                    tools.push(tool(t("重试", "Retry"), Control::Refresh));
                }
            }
        }
        y = self.hardware_card(col, card, title, note, entries, &tools, compact, y);
        if page.add_printer && !page.busy() {
            card = Card::new(self, bounds);
            let origin = card.inner;
            for (index, (field, label, hint)) in [
                (Field::Name, t("队列名称", "Queue Name"), "Office"),
                (
                    Field::Address,
                    t("IPP 地址", "IPP Address"),
                    "ipp://printer.local/ipp/print",
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let h = self.hardware_button_height();
                let y = origin.y + index as i32 * (self.px(14 + FIELD_GAP + ROW_GAP) + h);
                self.text(
                    col,
                    label,
                    rect(origin.x, y, origin.width, 0),
                    self.style(10.5, 14.).weight(WEIGHT_LABEL),
                    self.theme.text,
                );
                let field_bounds = rect(origin.x, y + self.px(14 + FIELD_GAP), origin.width, h);
                let action = Action::Hardware(Control::Field(field));
                let style = InputStyle {
                    font_size: 10. * self.scale,
                    line_height: 14. * self.scale,
                    family: "Inter",
                    text: color(self.theme.text),
                    placeholder: color(self.theme.text_3),
                    background: color(self.theme.card()),
                    border: color(self.theme.hairline),
                    accent: color(self.theme.focus),
                    radius: RADIUS,
                    padding: self.px(BUTTON_PAD) as f32,
                };
                draw_text_input(
                    &mut col.canvas,
                    self.text,
                    page.field(field),
                    InputRect::new(field_bounds.x, field_bounds.y, field_bounds.width, h),
                    &style,
                    focus == Some(&action),
                    hint,
                );
                col.control(field_bounds, action);
            }
            // Browser order is form fields, then actions, even though the
            // background card must be painted before the input widgets.
            col.controls.sort_by_key(|(bounds, _)| bounds.y);
        }
        if tab == Tab::Drivers && !page.busy() && page.data.is_some() {
            let card = Card::new(
                self,
                rect(bounds.x, y + self.px(layout::CARD_GAP), bounds.width, 0),
            );
            let origin = card.inner.y;
            y = self.hardware_card(
                col,
                card,
                t("系统镜像", "System Images"),
                "",
                vec![
                    entry(
                        t("通用", "Generic"),
                        t(
                            "Intel、AMD、虚拟显卡与 Nouveau。",
                            "Intel, AMD, virtual GPUs and Nouveau.",
                        ),
                    ),
                    entry(
                        "NVIDIA R580",
                        t("Pascal GTX 10 系列。", "Pascal GTX 10 series."),
                    ),
                    entry(
                        "NVIDIA Open",
                        t(
                            "Turing 及更新的 NVIDIA 显卡。",
                            "Turing and newer NVIDIA GPUs.",
                        ),
                    ),
                    entry(
                        t("系统更新", "System Updates"),
                        t("更新当前 Aurora 镜像。", "Update the current Aurora image."),
                    )
                    .tools(vec![(
                        t("打开更新", "Open Updates"),
                        Some(Action::Tab(Tab::Updates)),
                        Tone::Default,
                    )]),
                ],
                &[],
                compact,
                origin,
            );
        }
        if tab == Tab::Startup && matches!(&page.data, Some(Data::Startup(_))) && !page.busy() {
            y += self.hardware_message(
                col,
                bounds,
                y,
                t(
                    "更改在下次登录时生效。",
                    "Changes take effect the next time you sign in.",
                ),
                false,
            );
        }
        if let Some((error, message)) = &page.message {
            y += self.hardware_message(col, bounds, y, message, *error);
        }
        col.extent = y + self.px(layout::CONTENT_PAD_Y);
    }

    fn hardware_message(
        &mut self,
        col: &mut Column,
        bounds: Rect,
        y: i32,
        message: &str,
        error: bool,
    ) -> i32 {
        let gap = self.px(8);
        gap + self.text(
            col,
            message,
            rect(bounds.x, y + gap, bounds.width, 0),
            self.style(8.5, 12.),
            if error {
                self.theme.danger
            } else {
                self.theme.text_2
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn hardware_card(
        &mut self,
        col: &mut Column,
        mut card: Card,
        title: &str,
        note: &str,
        entries: Vec<Entry>,
        tools: &[Tool],
        compact: bool,
        mut y: i32,
    ) -> i32 {
        let h = self.hardware_button_height();
        let gap = self.px(TOOL_GAP);
        let width = |this: &mut Self, tools: &[Tool]| -> i32 {
            tools
                .iter()
                .map(|(caption, ..)| this.hardware_button_width(caption))
                .sum::<i32>()
                + gap * tools.len().saturating_sub(1) as i32
        };
        let mut rows = Vec::with_capacity(entries.len());
        for entry in entries {
            let tools_width = width(self, &entry.tools);
            let stacked = !entry.tools.is_empty()
                && (compact || tools_width + self.px(110) > card.inner.width);
            let row = Row::with_text(
                self,
                if stacked {
                    card.inner.width
                } else {
                    (card.inner.width - tools_width - self.px(ROW_GAP)).max(1)
                },
                Cow::Owned(entry.name),
                Cow::Owned(entry.detail),
            );
            let tool_y = if stacked {
                y + row.height
            } else {
                y + (row.height - h) / 2
            };
            rows.push((row, entry.tools, y, tool_y, stacked, entry.meter));
            y += rows.last().expect("row").0.height + if stacked { h + gap } else { 0 };
            if entry.meter.is_some() {
                y += self.px(METER_HEIGHT + 8);
            }
        }
        let footer_y = y;
        if !tools.is_empty() {
            y += h;
        }
        card.finish(y - card.inner.y);
        self.card(col, card.outer, layout::CARD_RADIUS);
        self.card_header(col, card.header(), title, note);
        for (index, (row, tools, y, tool_y, stacked, meter)) in rows.into_iter().enumerate() {
            let at = rect(card.inner.x, y, row.width, row.height);
            row.draw(self, col, at, index != 0);
            let x = if stacked {
                card.inner.x
            } else {
                card.inner.x + card.inner.width - width(self, &tools)
            };
            self.hardware_tools(col, x, tool_y, &tools);
            if let Some(ratio) = meter {
                let meter = rect(
                    card.inner.x,
                    y + row.height,
                    card.inner.width,
                    self.px(METER_HEIGHT),
                );
                fill(&mut col.canvas, meter, RADIUS, color(self.theme.hairline));
                fill(
                    &mut col.canvas,
                    rect(
                        meter.x,
                        meter.y,
                        (f64::from(meter.width) * ratio.clamp(0., 1.)) as i32,
                        meter.height,
                    ),
                    RADIUS,
                    color(self.theme.focus),
                );
            }
        }
        let footer_x = if compact {
            card.inner.x
        } else {
            card.inner.x + card.inner.width - width(self, tools)
        };
        self.hardware_tools(col, footer_x, footer_y, tools);
        card.outer.y + card.outer.height
    }

    fn hardware_button_height(&self) -> i32 {
        self.px(BUTTON_HEIGHT).max(MIN_TARGET)
    }

    fn hardware_button_width(&mut self, caption: &str) -> i32 {
        self.text
            .measure_styled(caption, self.style(10., 14.).weight(WEIGHT_LABEL))
            .ceil() as i32
            + 2 * self.px(BUTTON_PAD)
            + 2
    }

    fn hardware_tools(&mut self, col: &mut Column, mut x: i32, y: i32, tools: &[Tool]) {
        for (caption, action, tone) in tools {
            let bounds = rect(
                x,
                y,
                self.hardware_button_width(caption),
                self.hardware_button_height(),
            );
            let primary = matches!(tone, Tone::Primary);
            let background = if primary {
                self.theme.accent
            } else {
                self.theme.card()
            };
            let ink = match tone {
                _ if action.is_none() => self.theme.text_3,
                Tone::Default => self.theme.text,
                Tone::Primary => self.theme.on_accent,
                Tone::Danger => self.theme.danger,
            };
            fill(&mut col.canvas, bounds, RADIUS, color(background));
            if !primary {
                stroke(&mut col.canvas, bounds, RADIUS, color(self.theme.hairline));
            }
            self.center(
                col,
                caption,
                bounds,
                self.style(10., 14.).weight(WEIGHT_LABEL),
                ink,
            );
            if let Some(action) = action {
                col.control(bounds, action.clone());
            }
            x += bounds.width + self.px(TOOL_GAP);
        }
    }
}
