//! Partition planning and startup recovery views built declaratively with
//! `aurora_ui::flex` (`taffy`) + native `aurora_scene::Node` trees.

use aurora_common::theme::{Theme, on_accent};
#[cfg(test)]
use aurora_text::TextRenderer;
use aurora_text::{TextStyle, WEIGHT_LABEL, WEIGHT_MEDIUM, WEIGHT_TITLE};
use aurora_ui::{
    flex::{Element, LayoutAlignItems, LayoutJustify},
    scene::{CursorHint, SceneLabel, TextAlign},
};

use super::{Action, App, Disk, Step, recovery, restore};

pub const RESERVED_MINIMUM: u64 = 40 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartitionLayout {
    Full,
    Reserved,
}

impl PartitionLayout {
    pub fn available(self, disk: &Disk) -> bool {
        self == Self::Full || disk.size >= RESERVED_MINIMUM
    }
}

pub fn layout_summary(layout: PartitionLayout) -> &'static str {
    match layout {
        PartitionLayout::Full => "XFS · Use all available space",
        PartitionLayout::Reserved => "XFS · 32 GiB system partition · Leave unallocated space",
    }
}

// installer-planning.css .target, .plans, .plan, .diagnostic, .disk-switch,
// .instructions, footer and .rescue. All values are logical pixels.
const PANEL_PADDING: f32 = 20.0;
const TARGET_HEIGHT: f32 = 72.0;
const PLAN_HEIGHT: f32 = 62.0;
const PLAN_GAP: f32 = 8.0;
const PANEL_GAP: f32 = 16.0;
const DIAGNOSTIC_ROW_HEIGHT: f32 = 34.0;
const LABEL_COLUMN: f32 = 180.0;
const BUTTON_HEIGHT: f32 = 40.0;
const RECOVERY_PANEL_HEIGHT: f32 = 85.0;
const RECOVERY_ACTION_PADDING: f32 = 16.0;

const TITLE: TextStyle = TextStyle::new(25.0, 33.0, "Inter").weight(WEIGHT_TITLE);
const HEADING: TextStyle = TextStyle::new(14.0, 19.0, "Inter").weight(WEIGHT_TITLE);
const PLAN: TextStyle = TextStyle::new(14.0, 19.0, "Inter").weight(WEIGHT_LABEL);
const LABEL: TextStyle = TextStyle::new(13.0, 18.0, "Inter");
const VALUE: TextStyle = LABEL.weight(WEIGHT_MEDIUM);
const BUTTON: TextStyle = LABEL.weight(WEIGHT_LABEL);
const NOTE: TextStyle = TextStyle::new(12.0, 17.0, "Inter");

pub fn mix_rgba(from: [u8; 4], with: [u8; 4], percent: u16) -> [u8; 4] {
    std::array::from_fn(|i| {
        ((u16::from(from[i]) * (100 - percent) + u16::from(with[i]) * percent + 50) / 100) as u8
    })
}

fn plan_button(
    label: &str,
    width: Option<f32>,
    height: f32,
    theme: &Theme,
    accent: [u8; 4],
    action_name: Option<String>,
    primary: bool,
) -> Element {
    let enabled = action_name.is_some();
    let fill = if primary && enabled {
        accent
    } else if enabled {
        mix_rgba(theme.surface, theme.text, 8)
    } else {
        theme.surface
    };
    let ink = if primary && enabled {
        on_accent([accent[0], accent[1], accent[2]])
    } else if enabled {
        theme.text
    } else {
        theme.text_2
    };
    let mut btn = Element::row()
        .h(height)
        .px(RECOVERY_ACTION_PADDING)
        .radius(10.0)
        .bg(fill)
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::CENTER)
        .cursor(if enabled {
            CursorHint::Pointer
        } else {
            CursorHint::Default
        })
        .child(
            Element::label(
                SceneLabel::new(label, BUTTON)
                    .color(ink)
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            )
            .h_full(),
        );
    if let Some(w) = width {
        btn = btn.w(w).px(0.0);
    }
    if let Some(name) = action_name {
        btn = btn.name(name).interactive();
    }
    btn
}

fn heading_block(title: &str, subtitle: &str, theme: &Theme) -> Element {
    // 44..77 (h=33) + 5 gap + 82..100 (h=18) + 24 margin-bottom -> content starts at y=124.
    Element::column()
        .w_full()
        .margin(0.0, 0.0, 24.0, 0.0)
        .child(
            Element::text(title, TITLE)
                .h(33.0)
                .text_color(theme.text)
                .single_line(),
        )
        .child(
            Element::text(subtitle, LABEL)
                .h(18.0)
                .margin(5.0, 0.0, 0.0, 0.0)
                .text_color(theme.text_2)
                .single_line(),
        )
}

fn footer_bar(
    theme: &Theme,
    accent: [u8; 4],
    right_label: Option<&str>,
    right_action: Option<Action>,
    actions: &mut Vec<(String, Action)>,
) -> Element {
    actions.push(("plan.back".into(), Action::Back));
    let right_el = right_label.map(|label| {
        let right_name = right_action.map(|a| {
            let n = "plan.next".to_string();
            actions.push((n.clone(), a));
            n
        });
        plan_button(
            label,
            Some(96.0),
            BUTTON_HEIGHT,
            theme,
            accent,
            right_name,
            true,
        )
    });
    Element::row()
        .w_full()
        .h(BUTTON_HEIGHT)
        .align_items(LayoutAlignItems::CENTER)
        .child(plan_button(
            "Back",
            Some(96.0),
            BUTTON_HEIGHT,
            theme,
            accent,
            Some("plan.back".into()),
            false,
        ))
        .child(Element::spacer())
        .maybe_child(right_el)
}

pub fn recovery_entry(
    active: bool,
    theme: &Theme,
    accent: [u8; 4],
    actions: &mut Vec<(String, Action)>,
) -> Element {
    let mut row = Element::row()
        .w_full()
        .h(BUTTON_HEIGHT)
        .px(14.0)
        .radius(10.0)
        .align_items(LayoutAlignItems::CENTER)
        .bg(if active {
            mix_rgba(theme.sidebar, accent, 16)
        } else {
            [0, 0, 0, 0]
        })
        .child(
            Element::text("Startup recovery", LABEL)
                .text_color(theme.text)
                .single_line(),
        );
    if !active {
        actions.push(("plan.open_recovery".into(), Action::OpenRecovery));
        row = row
            .name("plan.open_recovery")
            .interactive()
            .cursor(CursorHint::Pointer);
    }
    row
}

fn build_partition(
    disk: Option<&Disk>,
    chosen: PartitionLayout,
    theme: &Theme,
    accent: [u8; 4],
    actions: &mut Vec<(String, Action)>,
) -> Element {
    let target = Element::column()
        .w_full()
        .h(TARGET_HEIGHT)
        .padding(16.0, PANEL_PADDING, 14.0, PANEL_PADDING)
        .gap(4.0)
        .radius(12.0)
        .bg(theme.surface)
        .maybe_child(disk.map(|d| {
            Element::text(d.path.clone(), HEADING)
                .text_color(theme.text)
                .single_line()
        }))
        .maybe_child(disk.map(|d| {
            Element::text(format!("{} · {}", d.model, d.display_size()), LABEL)
                .text_color(theme.text_2)
                .single_line()
        }));

    let mut plans = Element::column().w_full().gap(PLAN_GAP);
    for (index, (layout, label, detail)) in [
        (
            PartitionLayout::Full,
            "Use all available space",
            "The system partition uses the remaining disk space.",
        ),
        (
            PartitionLayout::Reserved,
            "Leave unallocated space",
            "Create a 32 GiB system partition and leave the rest unallocated.",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let selected = layout == chosen;
        let enabled = disk.is_some_and(|d| layout.available(d));
        let base = if selected {
            mix_rgba(theme.surface, accent, 14)
        } else {
            theme.surface
        };
        let radio = Element::row()
            .size(16.0, 16.0)
            .radius(8.0)
            .border(if selected { accent } else { theme.text_2 }, 1.0)
            .bg(base)
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .flex_shrink(0.0)
            .maybe_child(selected.then(|| Element::box_().size(8.0, 8.0).radius(4.0).bg(accent)));
        let detail = if layout == PartitionLayout::Reserved && !enabled {
            "Available on disks of 40 GiB or larger."
        } else {
            detail
        };
        let mut row = Element::row()
            .w_full()
            .h(PLAN_HEIGHT)
            .px(16.0)
            .gap(14.0)
            .radius(10.0)
            .bg(base)
            .align_items(LayoutAlignItems::CENTER)
            .child(radio)
            .child(
                Element::column()
                    .flex_1()
                    .min_w(0.0)
                    .gap(3.0)
                    .child(
                        Element::text(label, PLAN)
                            .text_color(if enabled { theme.text } else { theme.text_2 })
                            .single_line(),
                    )
                    .child(
                        Element::text(detail, NOTE)
                            .text_color(theme.text_2)
                            .single_line(),
                    ),
            );
        if enabled {
            let name = format!("plan.layout.{index}");
            actions.push((name.clone(), Action::Layout(layout)));
            row = row.name(name).interactive().cursor(CursorHint::Pointer);
        }
        plans = plans.child(row);
    }

    Element::column()
        .w_full()
        .h_full()
        .child(heading_block(
            "Choose a partition layout",
            "Both options erase the selected disk. Bootc creates the boot partitions and an XFS system partition.",
            theme,
        ))
        .child(target)
        .child(plans.margin(PANEL_GAP, 0.0, 12.0, 0.0))
        .child(
            Element::text(
                "Remaining space is available for a separate partition after installation.",
                NOTE,
            )
            .text_color(theme.text_2)
            .single_line(),
        )
        .child(Element::spacer())
        .child(footer_bar(
            theme,
            accent,
            Some("Next"),
            disk.map(|_| Action::Next),
            actions,
        ))
}

fn build_recovery_scan(
    scan: &recovery::Scan,
    index: usize,
    theme: &Theme,
    accent: [u8; 4],
    actions: &mut Vec<(String, Action)>,
) -> Element {
    let display_disk = match scan {
        recovery::Scan::Ready(report) => report.disks.get(index).map(|disk| (report, disk)),
        _ => None,
    };

    let mut diag_panel = Element::column()
        .w_full()
        .padding(16.0, PANEL_PADDING, 16.0, PANEL_PADDING)
        .gap(12.0)
        .radius(12.0)
        .bg(theme.surface)
        .child(
            Element::text("Boot diagnostics", HEADING)
                .text_color(theme.text)
                .single_line(),
        );

    if let Some((report, disk)) = display_disk {
        let multiple = report.disks.len() > 1;
        let prev_name = multiple.then(|| {
            actions.push(("plan.prev_disk".into(), Action::ShiftRecovery(false)));
            "plan.prev_disk".into()
        });
        let next_name = multiple.then(|| {
            actions.push(("plan.next_disk".into(), Action::ShiftRecovery(true)));
            "plan.next_disk".into()
        });
        let switcher = Element::row()
            .gap(12.0)
            .align_items(LayoutAlignItems::CENTER)
            .child(plan_button(
                "Previous",
                Some(100.0),
                34.0,
                theme,
                accent,
                prev_name,
                false,
            ))
            .child(
                Element::label(
                    SceneLabel::new(disk.path.clone(), BUTTON)
                        .color(theme.text)
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                )
                .w(120.0)
                .h(34.0),
            )
            .child(plan_button(
                "Next disk",
                Some(100.0),
                34.0,
                theme,
                accent,
                next_name,
                false,
            ));
        diag_panel = diag_panel.child(switcher);

        let mode = match report.firmware {
            recovery::Firmware::Uefi => "UEFI",
            recovery::Firmware::Legacy => "Legacy",
        };
        let rows = [
            ("Partition table", format!("{} · {mode} mode", disk.table)),
            (
                "EFI System Partition",
                disk.esp.as_ref().map_or_else(
                    || "No EFI System Partition found".into(),
                    recovery::Partition::label,
                ),
            ),
            (
                "System partition",
                disk.system.as_ref().map_or_else(
                    || "No recognized system partition".into(),
                    recovery::Partition::label,
                ),
            ),
            ("Firmware boot entry", disk.entry.label().to_string()),
        ];
        let mut table = Element::column().w_full();
        let line_color = mix_rgba(theme.surface, theme.text, 8);
        for (label, value) in rows {
            table = table
                .child(Element::box_().w_full().h(1.0).bg(line_color))
                .child(
                    Element::row()
                        .w_full()
                        .h(DIAGNOSTIC_ROW_HEIGHT - 1.0)
                        .align_items(LayoutAlignItems::CENTER)
                        .child(
                            Element::text(label, LABEL)
                                .text_color(theme.text_2)
                                .single_line()
                                .w(LABEL_COLUMN)
                                .flex_shrink(0.0),
                        )
                        .child(
                            Element::text(value, VALUE)
                                .text_color(theme.text)
                                .single_line()
                                .flex_1()
                                .min_w(0.0),
                        ),
                );
        }
        diag_panel = diag_panel.child(table);
    } else {
        let (message, ink) = match scan {
            recovery::Scan::Idle | recovery::Scan::Reading(_) => {
                ("Reading disks and firmware entries…", theme.text_2)
            }
            recovery::Scan::Failed => (
                "Could not read disks. Check the connections and scan again.",
                theme.danger,
            ),
            recovery::Scan::Ready(_) => ("No internal or removable disk detected.", theme.text_2),
        };
        diag_panel = diag_panel.child(Element::text(message, LABEL).text_color(ink).max_lines(2));
    }

    let instructions = [
        "If GRUB opens, press Esc and try the previous system deployment.",
        "If an EFI entry is missing, choose the existing loader in firmware.",
        "If Aurora still fails to boot, back up personal files before reinstalling.",
    ];
    let mut inst_panel = Element::column()
        .w_full()
        .padding(16.0, PANEL_PADDING, 16.0, PANEL_PADDING)
        .gap(6.0)
        .radius(12.0)
        .bg(theme.surface)
        .child(
            Element::text("Choose your recovery step", HEADING)
                .text_color(theme.text)
                .single_line()
                .margin(0.0, 0.0, 4.0, 0.0),
        );
    for line in instructions {
        inst_panel = inst_panel.child(Element::text(line, NOTE).text_color(theme.text_2));
    }

    let options_btn = (restore::live_media() && display_disk.is_some()).then(|| {
        actions.push(("plan.recovery_options".into(), Action::RecoveryOptions));
        plan_button(
            "Recovery options",
            None,
            BUTTON_HEIGHT,
            theme,
            accent,
            Some("plan.recovery_options".into()),
            false,
        )
    });

    Element::column()
        .w_full()
        .h_full()
        .child(heading_block(
            "Startup recovery",
            "Inspect the installed disk and firmware entries. This check makes no changes.",
            theme,
        ))
        .child(diag_panel)
        .child(inst_panel.margin(PANEL_GAP, 0.0, 0.0, 0.0))
        .maybe_child(options_btn.map(|b| {
            Element::row()
                .w_full()
                .margin(PANEL_GAP, 0.0, 0.0, 0.0)
                .child(b)
        }))
        .child(Element::spacer())
        .child(footer_bar(
            theme,
            accent,
            Some("Scan again"),
            (!matches!(scan, recovery::Scan::Reading(_))).then_some(Action::ScanRecovery),
            actions,
        ))
}

fn build_recovery_options(
    page: &restore::Page,
    disk: &str,
    theme: &Theme,
    accent: [u8; 4],
    actions: &mut Vec<(String, Action)>,
) -> Element {
    use restore::Page::*;
    let (title, subtitle, heading, details) = match page {
        Scan => return Element::box_(),
        Probing(_) => (
            "Recovery options",
            "Choose what to recover on the selected Aurora disk.",
            "Checking the selected disk",
            "Aurora is checking the installation and boot files.",
        ),
        Options(None) => (
            "Recovery options",
            "Choose what to recover on the selected Aurora disk.",
            "Recovery unavailable",
            "No supported Aurora installation was found on this disk.",
        ),
        Options(Some(_)) => (
            "Recovery options",
            "Choose what to recover on the selected Aurora disk.",
            "Aurora installation found",
            "Boot repair schedules one test boot. Factory reset reinstalls from this medium.",
        ),
        ConfirmRepair(_) => (
            "Confirm boot repair",
            "Use the existing Aurora loader for the next boot.",
            "Test the existing Aurora loader",
            "Aurora keeps the current boot order and existing firmware entries. Personal files remain on disk.",
        ),
        ConfirmReset(_) => (
            "Confirm factory reset",
            "Back up personal files and settings before erasing the disk.",
            "Every partition on this disk will be erased",
            "Accounts, files and settings on this disk will be lost. The next step sets up a new account and asks you to type the disk name.",
        ),
        Repairing(_) => (
            "Repairing the boot entry",
            "Keep the recovery medium connected.",
            "Checking disk and firmware",
            "Aurora is checking the loader and updating the firmware entry.",
        ),
        Repaired => (
            "Boot repair scheduled",
            "Remove the recovery medium and restart to test Aurora.",
            "One-time boot is ready",
            "The existing boot order remains in place.",
        ),
        RepairFailed => (
            "Boot repair could not finish",
            "Check the firmware or select the Aurora loader manually.",
            "Repair was interrupted",
            "Scan the disk again before retrying. An entry may have been created without scheduling a test boot.",
        ),
    };
    let target = match page {
        Options(target) => target.as_ref(),
        ConfirmRepair(target) | ConfirmReset(target) => Some(target),
        _ => None,
    };

    let target_panel = Element::column()
        .name("recovery.target")
        .w_full()
        .h(TARGET_HEIGHT)
        .padding(16.0, PANEL_PADDING, 14.0, PANEL_PADDING)
        .gap(4.0)
        .radius(12.0)
        .bg(theme.surface)
        .child(
            Element::text(disk, HEADING)
                .text_color(theme.text)
                .single_line(),
        )
        .maybe_child(target.map(|t| {
            Element::text(
                format!("{} · {}", t.disk.model, t.disk.display_size()),
                LABEL,
            )
            .text_color(theme.text_2)
            .single_line()
        }));

    let warning = matches!(page, ConfirmReset(_) | RepairFailed);
    let result_bg = if warning {
        mix_rgba(theme.ink, theme.danger, 10)
    } else {
        theme.surface
    };
    let result_panel = Element::column()
        .name("recovery.result")
        .w_full()
        .min_h(RECOVERY_PANEL_HEIGHT)
        .padding(16.0, PANEL_PADDING, 16.0, PANEL_PADDING)
        .gap(6.0)
        .radius(12.0)
        .bg(result_bg)
        .child(
            Element::text(heading, HEADING)
                .text_color(if warning { theme.danger } else { theme.text })
                .single_line(),
        )
        .child(Element::text(details, LABEL).text_color(theme.text_2));

    let action_row = match page {
        Options(target) => {
            let repair = target
                .as_ref()
                .is_some_and(|t| t.loader_ready && restore::uefi());
            let reset = target.as_ref().is_some_and(|t| t.reset_supported);
            let repair_name = repair.then(|| {
                actions.push(("plan.confirm_repair".into(), Action::ConfirmRepair));
                "plan.confirm_repair".into()
            });
            let reset_name = reset.then(|| {
                actions.push(("plan.confirm_reset".into(), Action::ConfirmReset));
                "plan.confirm_reset".into()
            });
            Some(
                Element::row()
                    .w_full()
                    .gap(8.0)
                    .margin(PANEL_GAP, 0.0, 0.0, 0.0)
                    .child(plan_button(
                        "Repair boot entry",
                        None,
                        BUTTON_HEIGHT,
                        theme,
                        accent,
                        repair_name,
                        false,
                    ))
                    .child(plan_button(
                        "Factory reset",
                        None,
                        BUTTON_HEIGHT,
                        theme,
                        accent,
                        reset_name,
                        false,
                    )),
            )
        }
        ConfirmRepair(_) => {
            actions.push(("plan.apply_repair".into(), Action::ApplyRepair));
            Some(
                Element::row()
                    .w_full()
                    .margin(PANEL_GAP, 0.0, 0.0, 0.0)
                    .child(plan_button(
                        "Schedule test boot",
                        None,
                        BUTTON_HEIGHT,
                        theme,
                        accent,
                        Some("plan.apply_repair".into()),
                        true,
                    )),
            )
        }
        ConfirmReset(_) => {
            actions.push(("plan.prepare_reset".into(), Action::PrepareReset));
            Some(
                Element::row()
                    .w_full()
                    .margin(PANEL_GAP, 0.0, 0.0, 0.0)
                    .child(plan_button(
                        "Continue to account setup",
                        None,
                        BUTTON_HEIGHT,
                        theme,
                        accent,
                        Some("plan.prepare_reset".into()),
                        true,
                    )),
            )
        }
        _ => None,
    };

    let footer = (!matches!(page, Repairing(_))).then(|| {
        footer_bar(
            theme,
            accent,
            matches!(page, Repaired).then_some("Restart"),
            matches!(page, Repaired).then_some(Action::Reboot),
            actions,
        )
    });

    Element::column()
        .w_full()
        .h_full()
        .child(heading_block(title, subtitle, theme))
        .child(target_panel)
        .child(result_panel.margin(PANEL_GAP, 0.0, 0.0, 0.0))
        .maybe_child(action_row)
        .child(Element::spacer())
        .maybe_child(footer)
}

pub fn build(
    app: &App,
    theme: &Theme,
    accent: [u8; 4],
    actions: &mut Vec<(String, Action)>,
) -> Element {
    let disk = app.disks.get(app.selected);
    match app.step {
        Step::Partition => build_partition(disk, app.layout, theme, accent, actions),
        Step::Recovery if matches!(app.recovery_page, restore::Page::Scan) => {
            build_recovery_scan(&app.recovery, app.recovery_disk, theme, accent, actions)
        }
        Step::Recovery => {
            let path = match &app.recovery {
                recovery::Scan::Ready(report) => report.disks.get(app.recovery_disk),
                _ => None,
            }
            .map_or("", |disk| disk.path.as_str());
            build_recovery_options(&app.recovery_page, path, theme, accent, actions)
        }
        _ => Element::box_(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::settings::Settings;
    use aurora_ui::flex::layout_to_scene;

    #[test]
    fn a_small_disk_only_allows_the_full_layout() {
        let disk = |size| Disk {
            name: "vda".into(),
            path: "/dev/vda".into(),
            size,
            model: String::new(),
            removable: false,
            sequence: Some(1),
        };
        assert!(PartitionLayout::Full.available(&disk(1)));
        assert!(!PartitionLayout::Reserved.available(&disk(RESERVED_MINIMUM - 1)));
        assert!(PartitionLayout::Reserved.available(&disk(RESERVED_MINIMUM)));
    }

    #[test]
    fn recovery_layout_at_reference_size_keeps_write_actions_out_of_the_failed_state() {
        let text = TextRenderer::new();
        let recovery_variants = [
            ("options-unavailable", restore::Page::Options(None)),
            ("repair-failed", restore::Page::RepairFailed),
            ("repair-done", restore::Page::Repaired),
        ];
        for appearance in 0..6 {
            let settings = Settings {
                dark: appearance != 4,
                accent: appearance % 4,
                reduce_motion: appearance == 5,
                reduce_transparency: appearance == 5,
                ..Settings::default()
            };
            let theme = Theme::from(&settings);
            for (_name, page) in &recovery_variants {
                let mut actions = Vec::new();
                let content = build_recovery_options(
                    page,
                    "/dev/nvme0n1",
                    &theme,
                    theme.accent,
                    &mut actions,
                );
                let root = Element::row()
                    .size(1440.0, 900.0)
                    .bg(theme.ink)
                    .child(Element::box_().w(260.0).h_full().bg(theme.sidebar))
                    .child(
                        Element::column()
                            .flex_1()
                            .h_full()
                            .padding(44.0, 40.0, 28.0, 40.0)
                            .child(content),
                    );
                let out = layout_to_scene(root, 1440, 900, Some(&text));

                let expected_actions = 1 + usize::from(matches!(page, restore::Page::Repaired));
                assert_eq!(actions.len(), expected_actions);
                assert_eq!(actions[0].1, Action::Back);
                let back = out.rect(&actions[0].0).expect("back rect");
                assert_eq!(
                    (back.left, back.top, back.width(), back.height()),
                    (300, 832, 96, 40)
                );
                if let Some((next_name, next_action)) = actions.get(1) {
                    assert_eq!(*next_action, Action::Reboot);
                    let restart = out.rect(next_name).expect("restart rect");
                    assert_eq!(
                        (restart.left, restart.top, restart.width(), restart.height()),
                        (1304, 832, 96, 40)
                    );
                }
                let target = out.rect("recovery.target").expect("target rect");
                assert_eq!(target.top, 124);
                assert_eq!(target.height(), 72);
                let result = out.rect("recovery.result").expect("result rect");
                assert_eq!(result.top, 212);
                assert!(result.height() >= 85);
            }
        }
    }
}
