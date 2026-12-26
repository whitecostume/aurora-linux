use std::borrow::Cow;

use aurora_text::{InputRect, InputStyle, WEIGHT_LABEL, draw_text_input};

use super::{Card, Column, Paint, Rect, Row, color, fill, rect, stroke};
use crate::{
    Action, Tab,
    hardware::{Control, Data, Field, Page},
    input_method::{Change, Snapshot},
    layout,
    tr::{Key, t},
};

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
type Tool = (String, Option<Action>, Tone);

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

fn tool(caption: String, action: Control) -> Tool {
    (caption, Some(Action::Hardware(action)), Tone::Default)
}

fn primary(caption: String, action: Control) -> Tool {
    (caption, Some(Action::Hardware(action)), Tone::Primary)
}

fn remove(action: Control) -> Tool {
    (
        t(Key::HwRemove),
        Some(Action::Hardware(action)),
        Tone::Danger,
    )
}

fn refresh() -> Tool {
    tool(t(Key::HwRefresh), Control::Refresh)
}
fn back() -> Tool {
    tool(t(Key::HwBack), Control::Back)
}

fn schema_label(schema: aurora_ime::rime::RimeSchema) -> String {
    use aurora_ime::rime::RimeSchema;
    t(match schema {
        RimeSchema::RimeIce => Key::ImeSchemaRimeIce,
        RimeSchema::DoublePinyinFlypy => Key::ImeSchemaFlypy,
        RimeSchema::DoublePinyin => Key::ImeSchemaSogou,
        RimeSchema::DoublePinyinMspy => Key::ImeSchemaMspy,
        RimeSchema::DoublePinyinAbc => Key::ImeSchemaAbc,
    })
}

fn input_cards(s: &Snapshot) -> [(String, Vec<Entry>); 4] {
    let switch = |on| t(if on { Key::On } else { Key::Off });
    let option = |key, value: Option<String>, change| {
        entry(t(key), "").tools(vec![match value {
            Some(v) => tool(v, Control::Ime(change)),
            None => (t(Key::HwUnavailable), None, Tone::Default),
        }])
    };
    let next_schema = s.habits.schema.next().schema_id().to_string();
    let lm_detail = if s.rime_status.grammar_model_installed {
        let mb = aurora_i18n::format_fixed_current(
            s.rime_status.grammar_model_bytes as f64 / (1024.0 * 1024.0),
            1,
        );
        format!("{} ({mb} MiB)", t(Key::ImeLmReady))
    } else {
        t(Key::ImeLmMissing)
    };
    let (provider_label, next_provider) = match s.cloud.provider {
        aurora_ime::cloud::CloudProvider::Google => ("Google (HTTPS)", "baidu"),
        aurora_ime::cloud::CloudProvider::Baidu => ("Baidu (HTTPS)", "custom"),
        aurora_ime::cloud::CloudProvider::Custom => ("Custom (HTTPS)", "google"),
    };
    let mut cloud_rows = vec![
        entry(
            t(Key::ImeCloud),
            t(if s.cloud.enabled {
                Key::ImeCloudDetailOn
            } else {
                Key::ImeCloudDetailOff
            }),
        )
        .tools(vec![if s.cloud.enabled {
            (
                t(Key::ImeCloudDisable),
                Some(Action::Hardware(Control::Ime(Change::CloudPinyin(
                    false, true,
                )))),
                Tone::Danger,
            )
        } else {
            primary(t(Key::ImeCloudEnable), Control::CloudConfirmOpen)
        }]),
    ];
    if s.cloud.enabled {
        cloud_rows.push(entry(t(Key::ImeCloudProvider), "").tools(vec![tool(
            provider_label.to_string(),
            Control::Ime(Change::CloudProvider(next_provider.to_string())),
        )]));
    }
    [
        (
            t(Key::ImePreferences),
            vec![
                option(
                    Key::ImeSchema,
                    Some(schema_label(s.habits.schema)),
                    Change::RimeSchema(next_schema),
                ),
                option(
                    Key::ImeShiftSwitch,
                    Some(switch(s.habits.shift_single_tap_switch)),
                    Change::SogouShiftSwitch,
                ),
                option(
                    Key::ImeMixedEn,
                    Some(switch(s.habits.mixed_cn_en)),
                    Change::SogouMixedEn,
                ),
                option(
                    Key::ImeSmartDecimal,
                    Some(switch(s.habits.smart_decimal_after_digit)),
                    Change::SogouSmartDecimal,
                ),
                option(
                    Key::ImeLayout,
                    Some(t(if s.habits.vertical_candidates {
                        Key::ImeLayoutVertical
                    } else {
                        Key::ImeLayoutHorizontal
                    })),
                    Change::CandidateOrientation,
                ),
                option(
                    Key::ImeShortcut,
                    Some(if s.shortcut.is_empty() {
                        t(Key::Off)
                    } else {
                        s.shortcut.clone()
                    }),
                    Change::Shortcut,
                ),
                option(
                    Key::ImeProgram,
                    Some(switch(s.program == "Program")),
                    Change::Program,
                ),
                option(Key::ImeFuzzy, Some(switch(s.fuzzy)), Change::Fuzzy),
                option(
                    Key::ImeCount,
                    Some(aurora_i18n::format_fixed_current(f64::from(s.count), 0)),
                    Change::Count,
                ),
                option(
                    Key::ImePunctuation,
                    s.punctuation.map(switch),
                    Change::Punctuation,
                ),
                option(
                    Key::ImeConversion,
                    s.conversion.map(|v| {
                        t(if v {
                            Key::ImeTraditional
                        } else {
                            Key::ImeSimple
                        })
                    }),
                    Change::Conversion,
                ),
            ],
        ),
        (
            t(Key::ImePersonal),
            vec![
                entry(t(Key::ImeLm), lm_detail),
                entry(t(Key::ImeDictionary), t(Key::ImeLocal)).tools(vec![
                    tool(t(Key::ImeImport), Control::Dictionary(true)),
                    tool(t(Key::ImeExport), Control::Dictionary(false)),
                ]),
            ],
        ),
        (t(Key::ImeCloud), cloud_rows),
        (
            t(Key::ImeThird),
            if s.third_party.is_empty() {
                vec![entry(t(Key::ImeClosed), t(Key::ImePrivacy))]
            } else {
                let mut rows: Vec<Entry> = s
                    .third_party
                    .iter()
                    .map(|eng| {
                        let status = if eng.enabled {
                            t(Key::HwEnabled)
                        } else {
                            t(Key::HwDisabled)
                        };
                        let net = t(if eng.network_allowed {
                            Key::ImeNetworkOn
                        } else {
                            Key::ImeNetworkOff
                        });
                        let detail = match &eng.disabled_reason {
                            Some(reason) => format!("v{} · {status} · {reason}", eng.version),
                            None => format!("v{} · {status} · {net}", eng.version),
                        };
                        let mut tools = vec![
                            tool(
                                t(if eng.enabled {
                                    Key::HwDisable
                                } else {
                                    Key::HwEnable
                                }),
                                Control::Ime(Change::EngineToggle(eng.id.clone(), !eng.enabled)),
                            ),
                            tool(
                                t(if eng.network_allowed {
                                    Key::ImeNetworkOff
                                } else {
                                    Key::ImeNetworkOn
                                }),
                                Control::Ime(Change::EngineNetwork(
                                    eng.id.clone(),
                                    !eng.network_allowed,
                                )),
                            ),
                        ];
                        if eng.previous_version.is_some() {
                            tools.push(tool(
                                t(Key::ImeRollback),
                                Control::Ime(Change::EngineRollback(eng.id.clone())),
                            ));
                        }
                        entry(&eng.name, detail).tools(tools)
                    })
                    .collect();
                rows.push(
                    entry(t(Key::ImeSafeMode), t(Key::ImeSafeModeDetail)).tools(vec![tool(
                        switch(s.safe_mode),
                        Control::Ime(Change::SafeMode),
                    )]),
                );
                rows
            },
        ),
    ]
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
        let mut title = t(Key::HwUnavailable);
        let mut note = "";
        let mut entries = Vec::new();
        let mut tools = Vec::new();
        let mut y = card.inner.y;
        if page.busy() {
            title = t(Key::HwWorking);
            entries.push(entry(t(Key::HwPleaseWait), t(Key::HwReadingStatus)));
            tools.push((t(Key::HwRefresh), None, Tone::Default));
        } else if page.cloud_confirm {
            title = t(Key::ImeCloudConfirmTitle);
            entries.push(entry(t(Key::ImeCloud), t(Key::ImeCloudConfirmBody)));
            tools.extend([
                tool(t(Key::AccountCancel), Control::Back),
                primary(t(Key::ImeConfirm), Control::CloudConfirmAccept),
            ]);
        } else if let Some(import) = page.dictionary {
            title = t(if import {
                Key::ImeImportTitle
            } else {
                Key::ImeExportTitle
            });
            tools.extend([
                tool(t(Key::AccountCancel), Control::Back),
                primary(t(Key::ImeConfirm), Control::Submit),
            ]);
            y += self.px(14 + FIELD_GAP + ROW_GAP) + self.hardware_button_height();
        } else if page.add_printer {
            title = t(Key::HwAddIppPrinter);
            tools.extend([back(), primary(t(Key::HwAdd), Control::Submit)]);
            let field_h = self.px(14 + FIELD_GAP + ROW_GAP) + self.hardware_button_height();
            y += 2 * field_h;
        } else if let Some(name) = &page.remove_printer {
            title = t(Key::HwRemovePrinter);
            entries.push(entry(name, t(Key::HwRemovePrinterNote)));
            tools.extend([back(), remove(Control::RemovePrinter(name.clone()))]);
        } else {
            match &page.data {
                Some(Data::InputMethod(snapshot)) => {
                    title = t(Key::ImeOrder);
                    note = "Fcitx 5";
                    for (i, id) in snapshot.active.iter().enumerate() {
                        let name = match id.as_str() {
                            "keyboard-us" => t(Key::ImeEnglish),
                            "rime" => t(Key::ImeRime),
                            "pinyin" => t(Key::ImePinyin),
                            "shuangpin" => t(Key::ImeDouble),
                            _ => id.clone(),
                        };
                        let mut actions = Vec::new();
                        if i > 0 {
                            actions.push(tool(
                                t(Key::ImeUp),
                                Control::Ime(Change::Move(id.clone(), true)),
                            ));
                        }
                        if i + 1 < snapshot.active.len() {
                            actions.push(tool(
                                t(Key::ImeDown),
                                Control::Ime(Change::Move(id.clone(), false)),
                            ));
                        }
                        if id != "keyboard-us" && snapshot.active.len() > 1 {
                            actions.push(remove(Control::Ime(Change::Remove(id.clone()))));
                        }
                        entries.push(entry(name, id).tools(actions));
                    }
                    for (id, key) in [
                        ("rime", Key::ImeAddRime),
                        ("pinyin", Key::ImeAddPinyin),
                        ("shuangpin", Key::ImeAddDouble),
                    ] {
                        if snapshot.available.iter().any(|s| s == id)
                            && !snapshot.active.iter().any(|s| s == id)
                        {
                            tools.push(primary(t(key), Control::Ime(Change::Add(id.into()))));
                        }
                    }
                    tools.push(refresh());
                }
                None if tab == Tab::InputMethod => {
                    entries.push(
                        entry(t(Key::ImeFailed), t(Key::ImeRetry))
                            .tools(vec![tool(t(Key::HwRetry), Control::Refresh)]),
                    );
                }
                Some(Data::Drivers(devices)) => {
                    title = t(Key::HwGraphicsDevices);
                    entries.extend(devices.iter().map(|(name, driver)| {
                        let driver = if driver.is_empty() {
                            t(Key::HwNoDriverBound)
                        } else {
                            format!("{} · {driver}", t(Key::HwKernelDriver))
                        };
                        entry(name, driver)
                    }));
                    if entries.is_empty() {
                        entries.push(entry(t(Key::HwNoGraphicsDevices), t(Key::HwNoDrmCards)));
                    }
                }
                Some(Data::Printers(queues)) => {
                    title = t(Key::HwInstalledPrinters);
                    note = "CUPS";
                    entries.extend(queues.iter().map(|queue| {
                        let mut tools = Vec::new();
                        if !queue.default {
                            tools.push(tool(
                                t(Key::HwSetDefault),
                                Control::DefaultPrinter(queue.name.clone()),
                            ));
                        }
                        tools.push(tool(
                            t(Key::HwPrintTestPage),
                            Control::TestPrinter(queue.name.clone()),
                        ));
                        tools.push(remove(Control::ConfirmRemove(queue.name.clone())));
                        let detail = if queue.default {
                            format!("{} · {}", queue.description, t(Key::HwDefaultTag))
                        } else {
                            queue.description.clone()
                        };
                        entry(&queue.name, detail).tools(tools)
                    }));
                    if entries.is_empty() {
                        entries.push(entry(t(Key::HwNoQueues), t(Key::HwAddIppHint)));
                    }
                    tools.extend([refresh(), primary(t(Key::HwAddIppPrinter), Control::Add)]);
                }
                Some(Data::Startup(items)) => {
                    title = t(Key::HwStartAtSignin);
                    entries.extend(items.iter().map(|item| {
                        let status = if item.enabled {
                            t(Key::HwEnabled)
                        } else {
                            t(Key::HwDisabled)
                        };
                        let caption = if item.enabled {
                            t(Key::HwDisable)
                        } else {
                            t(Key::HwEnable)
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
                            t(Key::HwNoStartupApps),
                            t(Key::HwAddInstalledAppHint),
                        ));
                    }
                    tools.extend([refresh(), primary(t(Key::HwAddApplication), Control::Add)]);
                }
                Some(Data::Candidates(items)) => {
                    title = t(Key::HwChooseInstalledApp);
                    entries.extend(items.iter().map(|item| {
                        entry(&item.name, &item.id).tools(vec![tool(
                            t(Key::HwAdd),
                            Control::StartupAdd(item.id.clone()),
                        )])
                    }));
                    if entries.is_empty() {
                        entries.push(entry(t(Key::HwNoAppsToAdd), ""));
                    }
                    tools.push(back());
                }
                Some(Data::Storage(volumes)) => {
                    title = t(Key::HwMountedStorage);
                    entries.extend(volumes.iter().map(|volume| {
                        let name = if volume.mountpoint == "/" {
                            t(Key::HwSystemVolume)
                        } else {
                            t(Key::HwUserStorage)
                        };
                        let gib = |bytes| {
                            aurora_i18n::format_fixed_current(bytes as f64 / 1073741824.0, 1)
                        };
                        let detail = format!(
                            "{} · {} · {} · {} GiB {} / {} GiB",
                            volume.mountpoint,
                            volume.name,
                            volume.filesystem,
                            gib(volume.available),
                            t(Key::HwAvailable),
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
                        t(Key::HwReadStatusFailed),
                        t(Key::HwCheckServiceRetry),
                    ));
                    tools.push(tool(t(Key::HwRetry), Control::Refresh));
                }
            }
        }
        y = self.hardware_card(col, card, &title, note, entries, &tools, compact, y);
        if let Some(Data::InputMethod(snapshot)) = &page.data
            && !page.busy()
            && page.dictionary.is_none()
            && !page.cloud_confirm
        {
            for (title, entries) in input_cards(snapshot) {
                let card = Card::new(
                    self,
                    rect(bounds.x, y + self.px(layout::CARD_GAP), bounds.width, 0),
                );
                let origin = card.inner.y;
                y = self.hardware_card(col, card, &title, "", entries, &[], compact, origin);
            }
        }
        if (page.add_printer || page.dictionary.is_some()) && !page.busy() {
            card = Card::new(self, bounds);
            let origin = card.inner;
            for (index, (field, label, hint)) in (if page.dictionary.is_some() {
                vec![(Field::Name, t(Key::ImePath), "")]
            } else {
                vec![
                    (Field::Name, t(Key::HwQueueName), "Office"),
                    (
                        Field::Address,
                        t(Key::HwIppAddress),
                        "ipp://printer.local/ipp/print",
                    ),
                ]
            })
            .into_iter()
            .enumerate()
            {
                let h = self.hardware_button_height();
                let y = origin.y + index as i32 * (self.px(14 + FIELD_GAP + ROW_GAP) + h);
                self.text(
                    col,
                    &label,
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
                &t(Key::HwSystemImages),
                "",
                vec![
                    entry(t(Key::HwGeneric), t(Key::HwGenericDesc)),
                    entry("NVIDIA R580", t(Key::HwNvidiaR580Desc)),
                    entry("NVIDIA Open", t(Key::HwNvidiaOpenDesc)),
                    entry(t(Key::HwSystemUpdates), t(Key::HwUpdateImageDesc)).tools(vec![(
                        t(Key::HwOpenUpdates),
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
            let note = t(Key::HwStartupSigninNote);
            y += self.hardware_message(col, bounds, y, &note, false);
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
            let mut row = Row::with_text(
                self,
                if stacked {
                    card.inner.width
                } else {
                    (card.inner.width - tools_width - self.px(ROW_GAP)).max(1)
                },
                Cow::Owned(entry.name),
                Cow::Owned(entry.detail),
            );
            // .hw-row has no second line box without a detail span.
            if row.detail.is_empty() {
                row.detail_h = 0;
            }
            // .hw-row reserves 6 px above and below controls and a hairline.
            if !stacked && !entry.tools.is_empty() {
                row.height = row.height.max(h + 2 * self.px(6) + 1);
            }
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
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!(
                "settings-hardware-card x={} y={} width={} height={} rows={}",
                card.outer.x,
                card.outer.y,
                card.outer.width,
                card.outer.height,
                rows.len()
            );
        }
        self.card(col, card.outer, layout::CARD_RADIUS);
        self.card_header(col, card.header(), title, note);
        for (row, tools, y, tool_y, stacked, meter) in rows {
            let at = rect(card.inner.x, y, row.width, row.height);
            // The .card-h is the first div, so every .hw-row has a full-width border.
            col.canvas
                .fill_rect(at.x, at.y, card.inner.width, 1, color(self.theme.hairline));
            row.draw(self, col, at, false);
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
            // settings.html --card is composited again inside .hw-card.
            let background = if primary {
                self.theme.accent
            } else if self.theme.high_contrast {
                self.theme.card_hover()
            } else {
                self.theme.card_overlay()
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
