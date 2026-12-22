//! Partition planning and startup recovery views.

use aurora_common::theme::{Theme, on_accent};
use aurora_text::{
    RasterSurface, TextColor, TextRenderer, TextStyle, WEIGHT_LABEL, WEIGHT_MEDIUM, WEIGHT_TITLE,
};
use aurora_ui::Region;

use super::{Action, App, Disk, Step, recovery, restore};

pub const RESERVED_MINIMUM: u64 = 40 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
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
const START_Y: i32 = 124;
const PANEL_PADDING: i32 = 20;
const TARGET_HEIGHT: i32 = 72;
const PLAN_HEIGHT: i32 = 62;
const PLAN_GAP: i32 = 8;
const PANEL_GAP: i32 = 16;
const DIAGNOSTIC_EMPTY: i32 = 106;
const DIAGNOSTIC_HEIGHT: i32 = 245;
const DIAGNOSTIC_ROW_HEIGHT: i32 = 34;
const LABEL_COLUMN: i32 = 180;
const BUTTON_HEIGHT: i32 = 40;
const FOOTER_MARGIN: i32 = 28;
// installer-planning.css .recovery-result and .recovery-actions.
const RECOVERY_PANEL_HEIGHT: i32 = 85;
const RECOVERY_ACTION_PADDING: i32 = 16;

const TITLE: TextStyle = TextStyle::new(25.0, 33.0, "Inter").weight(WEIGHT_TITLE);
const HEADING: TextStyle = TextStyle::new(14.0, 19.0, "Inter").weight(WEIGHT_TITLE);
const PLAN: TextStyle = TextStyle::new(14.0, 19.0, "Inter").weight(WEIGHT_LABEL);
const LABEL: TextStyle = TextStyle::new(13.0, 18.0, "Inter");
const VALUE: TextStyle = LABEL.weight(WEIGHT_MEDIUM);
const BUTTON: TextStyle = LABEL.weight(WEIGHT_LABEL);
const NOTE: TextStyle = TextStyle::new(12.0, 17.0, "Inter");

pub fn color([r, g, b, a]: [u8; 4]) -> TextColor {
    TextColor::rgba(r, g, b, a)
}

fn mix(from: [u8; 4], with: [u8; 4], percent: u16) -> TextColor {
    color(std::array::from_fn(|i| {
        ((u16::from(from[i]) * (100 - percent) + u16::from(with[i]) * percent + 50) / 100) as u8
    }))
}

fn accent_values(accent: TextColor) -> [u8; 4] {
    [accent.r(), accent.g(), accent.b(), 255]
}

struct Paint<'a> {
    canvas: &'a mut RasterSurface,
    text: &'a mut TextRenderer,
    regions: &'a mut Vec<(Region, Action)>,
    theme: &'a Theme,
    accent: TextColor,
    x: i32,
    w: i32,
}

impl Paint<'_> {
    fn draw(&mut self, text: &str, bounds: [i32; 3], style: TextStyle, ink: [u8; 4]) {
        let [x, y, width] = bounds;
        self.text.draw_styled(
            self.canvas,
            text,
            x,
            y,
            width.max(1) as f32,
            style,
            color(ink),
        );
    }

    fn panel(&mut self, y: i32, height: i32) {
        self.canvas.fill_rounded_rect(
            self.x as f32,
            y as f32,
            self.w as f32,
            height as f32,
            12.0,
            color(self.theme.surface),
        );
    }

    fn button(&mut self, label: &str, bounds: [i32; 4], action: Option<Action>, primary: bool) {
        let [x, y, width, height] = bounds;
        let enabled = action.is_some();
        let fill = if primary && enabled {
            self.accent
        } else if enabled {
            mix(self.theme.surface, self.theme.text, 8)
        } else {
            color(self.theme.surface)
        };
        self.canvas
            .fill_rounded_rect(x as f32, y as f32, width as f32, height as f32, 10.0, fill);
        let ink = if primary && enabled {
            on_accent([self.accent.r(), self.accent.g(), self.accent.b()])
        } else if enabled {
            self.theme.text
        } else {
            self.theme.text_2
        };
        let text_width = self.text.measure_styled(label, BUTTON).ceil() as i32;
        self.draw(
            label,
            [x + (width - text_width) / 2, y + (height - 18) / 2, width],
            BUTTON,
            ink,
        );
        if let Some(action) = action {
            self.regions
                .push((Region::new(x, y, width, height), action));
        }
    }

    fn heading(&mut self, title: &str, subtitle: &str) {
        self.draw(title, [self.x, 44, self.w], TITLE, self.theme.text);
        self.draw(subtitle, [self.x, 82, self.w], LABEL, self.theme.text_2);
    }

    fn footer(&mut self, height: i32, label: &str, action: Option<Action>) {
        let y = height - FOOTER_MARGIN - BUTTON_HEIGHT;
        self.button(
            "Back",
            [self.x, y, 96, BUTTON_HEIGHT],
            Some(Action::Back),
            false,
        );
        self.button(
            label,
            [self.x + self.w - 96, y, 96, BUTTON_HEIGHT],
            action,
            true,
        );
    }

    fn partition(&mut self, disk: Option<&Disk>, chosen: PartitionLayout, height: i32) {
        self.heading(
            "Choose a partition layout",
            "Both options erase the selected disk. Bootc creates the boot partitions and an XFS system partition.",
        );
        self.panel(START_Y, TARGET_HEIGHT);
        let x = self.x + PANEL_PADDING;
        let width = self.w - 2 * PANEL_PADDING;
        if let Some(disk) = disk {
            self.draw(
                &disk.path,
                [x, START_Y + 16, width],
                HEADING,
                self.theme.text,
            );
            self.draw(
                &format!("{} · {}", disk.model, disk.display_size()),
                [x, START_Y + 39, width],
                LABEL,
                self.theme.text_2,
            );
        }
        let full = PartitionLayout::Full;
        let reserved = PartitionLayout::Reserved;
        for (index, (layout, label, detail)) in [
            (
                full,
                "Use all available space",
                "The system partition uses the remaining disk space.",
            ),
            (
                reserved,
                "Leave unallocated space",
                "Create a 32 GiB system partition and leave the rest unallocated.",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let selected = layout == chosen;
            let enabled = disk.is_some_and(|disk| layout.available(disk));
            let y = START_Y + TARGET_HEIGHT + PANEL_GAP + index as i32 * (PLAN_HEIGHT + PLAN_GAP);
            let base = if selected {
                mix(self.theme.surface, accent_values(self.accent), 14)
            } else {
                color(self.theme.surface)
            };
            self.canvas.fill_rounded_rect(
                self.x as f32,
                y as f32,
                self.w as f32,
                PLAN_HEIGHT as f32,
                10.0,
                base,
            );
            let outline = if selected {
                self.accent
            } else {
                color(self.theme.text_2)
            };
            let icon_x = (self.x + 16) as f32;
            let icon_y = (y + 23) as f32;
            self.canvas
                .fill_rounded_rect(icon_x, icon_y, 16.0, 16.0, 8.0, outline);
            self.canvas
                .fill_rounded_rect(icon_x + 1.0, icon_y + 1.0, 14.0, 14.0, 7.0, base);
            if selected {
                self.canvas.fill_rounded_rect(
                    icon_x + 4.0,
                    icon_y + 4.0,
                    8.0,
                    8.0,
                    4.0,
                    self.accent,
                );
            }
            let text_x = self.x + 46;
            self.draw(
                label,
                [text_x, y + 10, width - 26],
                PLAN,
                if enabled {
                    self.theme.text
                } else {
                    self.theme.text_2
                },
            );
            let detail = if layout == reserved && !enabled {
                "Available on disks of 40 GiB or larger."
            } else {
                detail
            };
            self.draw(
                detail,
                [text_x, y + 32, width - 26],
                NOTE,
                self.theme.text_2,
            );
            if enabled {
                self.regions.push((
                    Region::new(self.x, y, self.w, PLAN_HEIGHT),
                    Action::Layout(layout),
                ));
            }
        }
        self.draw(
            "Remaining space is available for a separate partition after installation.",
            [
                self.x,
                START_Y + TARGET_HEIGHT + PANEL_GAP + 2 * PLAN_HEIGHT + PLAN_GAP + 12,
                self.w,
            ],
            NOTE,
            self.theme.text_2,
        );
        self.footer(height, "Next", disk.map(|_| Action::Next));
    }

    fn diagnostics(
        &mut self,
        report: &recovery::Report,
        disk: &recovery::Disk,
        x: i32,
        width: i32,
    ) {
        let switch_y = START_Y + 47;
        let multiple = report.disks.len() > 1;
        self.button(
            "Previous",
            [x, switch_y, 100, 34],
            multiple.then_some(Action::ShiftRecovery(false)),
            false,
        );
        let disk_width = self.text.measure_styled(&disk.path, BUTTON).ceil() as i32;
        self.draw(
            &disk.path,
            [x + 112 + (120 - disk_width) / 2, switch_y + 8, 120],
            BUTTON,
            self.theme.text,
        );
        self.button(
            "Next disk",
            [x + 244, switch_y, 100, 34],
            multiple.then_some(Action::ShiftRecovery(true)),
            false,
        );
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
        for (index, (label, value)) in rows.iter().enumerate() {
            let row_y = START_Y + 93 + index as i32 * DIAGNOSTIC_ROW_HEIGHT;
            self.canvas.fill_rect(
                x,
                row_y,
                width,
                1,
                mix(self.theme.surface, self.theme.text, 8),
            );
            self.draw(
                label,
                [x, row_y + 8, LABEL_COLUMN],
                LABEL,
                self.theme.text_2,
            );
            self.draw(
                value,
                [x + LABEL_COLUMN, row_y + 8, width - LABEL_COLUMN],
                VALUE,
                self.theme.text,
            );
        }
    }

    fn recovery(&mut self, scan: &recovery::Scan, index: usize, height: i32) {
        self.heading(
            "Startup recovery",
            "Inspect the installed disk and firmware entries. This check makes no changes.",
        );
        let display_disk = match scan {
            recovery::Scan::Ready(report) => report.disks.get(index).map(|disk| (report, disk)),
            _ => None,
        };
        let panel_height = if display_disk.is_some() {
            DIAGNOSTIC_HEIGHT
        } else {
            DIAGNOSTIC_EMPTY
        };
        self.panel(START_Y, panel_height);
        let x = self.x + PANEL_PADDING;
        let width = self.w - 2 * PANEL_PADDING;
        self.draw(
            "Boot diagnostics",
            [x, START_Y + 16, width],
            HEADING,
            self.theme.text,
        );
        if let Some((report, disk)) = display_disk {
            self.diagnostics(report, disk, x, width);
        } else {
            let (message, ink) = match scan {
                recovery::Scan::Idle | recovery::Scan::Reading(_) => {
                    ("Reading disks and firmware entries…", self.theme.text_2)
                }
                recovery::Scan::Failed => (
                    "Could not read disks. Check the connections and scan again.",
                    self.theme.danger,
                ),
                recovery::Scan::Ready(_) => {
                    ("No internal or removable disk detected.", self.theme.text_2)
                }
            };
            self.draw(message, [x, START_Y + 51, width], LABEL, ink);
        }
        let y = START_Y + panel_height + PANEL_GAP;
        let instructions = [
            "If GRUB opens, press Esc and try the previous system deployment.",
            "If an EFI entry is missing, choose the existing loader in firmware.",
            "If Aurora still fails to boot, back up personal files before reinstalling.",
        ];
        let instructions_h: i32 = instructions
            .iter()
            .map(|line| self.text.measure_wrapped_styled(line, NOTE, width as f32) + 6)
            .sum();
        self.panel(y, 51 + instructions_h);
        self.draw(
            "Choose your recovery step",
            [x, y + 16, width],
            HEADING,
            self.theme.text,
        );
        let mut row = y + 41;
        for instruction in instructions {
            row += self.text.draw_styled(
                self.canvas,
                instruction,
                x,
                row,
                width as f32,
                NOTE,
                color(self.theme.text_2),
            ) + 6;
        }
        if restore::live_media() && display_disk.is_some() {
            self.recovery_action(
                "Recovery options",
                self.x,
                y + 51 + instructions_h + PANEL_GAP,
                Some(Action::RecoveryOptions),
                false,
            );
        }
        self.footer(
            height,
            "Scan again",
            (!matches!(scan, recovery::Scan::Reading(_))).then_some(Action::ScanRecovery),
        );
    }

    fn recovery_action(
        &mut self,
        label: &str,
        x: i32,
        y: i32,
        action: Option<Action>,
        primary: bool,
    ) -> i32 {
        let width =
            self.text.measure_styled(label, BUTTON).ceil() as i32 + 2 * RECOVERY_ACTION_PADDING;
        self.button(label, [x, y, width, BUTTON_HEIGHT], action, primary);
        width
    }

    fn recovery_options(&mut self, page: &restore::Page, disk: &str, height: i32) {
        use restore::Page::*;
        let (title, subtitle, heading, details) = match page {
            Scan => return,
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
        self.heading(title, subtitle);
        self.panel(START_Y, TARGET_HEIGHT);
        let x = self.x + PANEL_PADDING;
        let width = self.w - 2 * PANEL_PADDING;
        self.draw(disk, [x, START_Y + 16, width], HEADING, self.theme.text);
        if let Some(target) = target {
            self.draw(
                &format!("{} · {}", target.disk.model, target.disk.display_size()),
                [x, START_Y + 39, width],
                LABEL,
                self.theme.text_2,
            );
        }
        let y = START_Y + TARGET_HEIGHT + PANEL_GAP;
        let warning = matches!(page, ConfirmReset(_) | RepairFailed);
        let panel_height = RECOVERY_PANEL_HEIGHT.max(
            57 + self
                .text
                .measure_wrapped_styled(details, LABEL, width as f32),
        );
        if warning {
            self.canvas.fill_rounded_rect(
                self.x as f32,
                y as f32,
                self.w as f32,
                panel_height as f32,
                12.0,
                mix(self.theme.ink, self.theme.danger, 10),
            );
        } else {
            self.panel(y, panel_height);
        }
        self.draw(
            heading,
            [x, y + 16, width],
            HEADING,
            if warning {
                self.theme.danger
            } else {
                self.theme.text
            },
        );
        self.draw(details, [x, y + 41, width], LABEL, self.theme.text_2);
        let action_y = y + panel_height + PANEL_GAP;
        match page {
            Options(target) => {
                let repair = target
                    .as_ref()
                    .is_some_and(|target| target.loader_ready && restore::uefi());
                let reset = target.as_ref().is_some_and(|target| target.reset_supported);
                let width = self.recovery_action(
                    "Repair boot entry",
                    self.x,
                    action_y,
                    repair.then_some(Action::ConfirmRepair),
                    false,
                );
                self.recovery_action(
                    "Factory reset",
                    self.x + width + 8,
                    action_y,
                    reset.then_some(Action::ConfirmReset),
                    false,
                );
            }
            ConfirmRepair(_) => {
                self.recovery_action(
                    "Schedule test boot",
                    self.x,
                    action_y,
                    Some(Action::ApplyRepair),
                    true,
                );
            }
            ConfirmReset(_) => {
                self.recovery_action(
                    "Continue to account setup",
                    self.x,
                    action_y,
                    Some(Action::PrepareReset),
                    true,
                );
            }
            _ => {}
        }
        if !matches!(page, Repairing(_)) {
            let y = height - FOOTER_MARGIN - BUTTON_HEIGHT;
            self.button(
                "Back",
                [self.x, y, 96, BUTTON_HEIGHT],
                Some(Action::Back),
                false,
            );
            if matches!(page, Repaired) {
                self.button(
                    "Restart",
                    [self.x + self.w - 96, y, 96, BUTTON_HEIGHT],
                    Some(Action::Reboot),
                    true,
                );
            }
        }
    }
}

pub fn draw_recovery_entry(
    app: &mut App,
    canvas: &mut RasterSurface,
    height: i32,
    theme: &Theme,
    accent: TextColor,
) {
    let y = height - FOOTER_MARGIN - BUTTON_HEIGHT;
    if app.step == Step::Recovery {
        canvas.fill_rounded_rect(
            20.0,
            y as f32,
            216.0,
            40.0,
            10.0,
            mix(theme.sidebar, accent_values(accent), 16),
        );
    } else {
        app.regions
            .push((Region::new(20, y, 216, BUTTON_HEIGHT), Action::OpenRecovery));
    }
    app.text.draw_styled(
        canvas,
        "Startup recovery",
        34,
        y + 11,
        190.0,
        LABEL,
        color(theme.text),
    );
}

pub fn draw(
    app: &mut App,
    canvas: &mut RasterSurface,
    x: i32,
    w: i32,
    height: i32,
    theme: &Theme,
    accent: TextColor,
) {
    let disk = app.disks.get(app.selected);
    let mut paint = Paint {
        canvas,
        text: &mut app.text,
        regions: &mut app.regions,
        theme,
        accent,
        x,
        w,
    };
    match app.step {
        Step::Partition => paint.partition(disk, app.layout, height),
        Step::Recovery if matches!(app.recovery_page, restore::Page::Scan) => {
            paint.recovery(&app.recovery, app.recovery_disk, height)
        }
        Step::Recovery => {
            let path = match &app.recovery {
                recovery::Scan::Ready(report) => report.disks.get(app.recovery_disk),
                _ => None,
            }
            .map_or("", |disk| disk.path.as_str());
            paint.recovery_options(&app.recovery_page, path, height);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::settings::Settings;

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
        let mut text = TextRenderer::new();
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
            for (name, page) in &recovery_variants {
                let mut canvas = RasterSurface::new_transparent(1440, 900);
                canvas.fill_rect(0, 0, 1440, 900, color(theme.ink));
                let mut regions = Vec::new();
                Paint {
                    canvas: &mut canvas,
                    text: &mut text,
                    regions: &mut regions,
                    theme: &theme,
                    accent: color(theme.accent),
                    x: 300,
                    w: 1100,
                }
                .recovery_options(page, "/dev/nvme0n1", 900);

                let expected_actions = 1 + usize::from(matches!(page, restore::Page::Repaired));
                assert_eq!(regions.len(), expected_actions);
                let (back, action) = regions[0];
                assert!(action == Action::Back);
                assert_eq!(
                    (back.x, back.y, back.width, back.height),
                    (300.0, 832.0, 96.0, 40.0)
                );
                if let Some((restart, action)) = regions.get(1) {
                    assert!(*action == Action::Reboot);
                    assert_eq!(
                        (restart.x, restart.y, restart.width, restart.height),
                        (1304.0, 832.0, 96.0, 40.0)
                    );
                }
                if let Some(output) = std::env::var_os("AURORA_RECOVERY_SCENE_DIR") {
                    canvas
                        .save(
                            &std::path::Path::new(&output).join(format!("{name}-{appearance}.png")),
                        )
                        .unwrap();
                }
                let data = canvas.into_pixels();
                let pixel = |x: usize, y: usize| &data[(y * 1440 + x) * 4..][..4];
                assert_ne!(pixel(350, 130), pixel(350, 123), "target top edge");
                assert_ne!(pixel(350, 214), pixel(350, 211), "result top edge");
                assert_eq!(pixel(350, 297), pixel(350, 211), "result lower edge");
            }
        }
    }
}
