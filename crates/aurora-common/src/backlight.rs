//! Reading the panel backlight level.
//!
//! Reading is the half of brightness control that needs no privilege:
//! `/sys/class/backlight/<device>/{brightness,max_brightness}` is world
//! readable, so the shell can show the real level without a daemon round trip.
//! *Writing* is root-only, which is why it goes through logind
//! (`aurora-power brightness`); this module deliberately has no write path.
//!
//! The directory is a parameter rather than a constant so the discovery rules
//! can be tested against a fixture tree on a host with no backlight at all —
//! which includes CI and every headless test in this repository.

use std::path::{Path, PathBuf};

/// Where the kernel exposes backlight devices.
pub const BACKLIGHT_ROOT: &str = "/sys/class/backlight";

/// One backlight device and its current level, in the device's own units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backlight {
    /// The device directory name, e.g. `intel_backlight`. logind's
    /// `SetBrightness` takes exactly this string.
    pub device: String,
    /// `brightness`: the raw level logind would write.
    pub current: u32,
    /// `max_brightness`: what 100 % means for this panel.
    pub max: u32,
}

impl Backlight {
    /// The level as a percentage, 0..=100.
    pub fn percent(&self) -> u8 {
        if self.max == 0 {
            return 0;
        }
        // Round to nearest so 1 of 2 reads as 50 %, not 50 % by luck and 2 of 3
        // as 67 % rather than 66 %.
        let scaled =
            (u64::from(self.current) * 100 + u64::from(self.max) / 2) / u64::from(self.max);
        scaled.min(100) as u8
    }

    /// Whether this device looks like a real panel rather than a legacy
    /// fallback.
    ///
    /// `acpi_video*` devices are the firmware's generic interface; on most
    /// laptops they duplicate a `*_backlight` device and often expose a fake
    /// 0..10 range. Preferring the vendor device is what makes 100 % actually
    /// mean full brightness instead of "the top of a coarse scale".
    fn is_preferred(&self) -> bool {
        !self.device.starts_with("acpi_video")
    }
}

/// Find the backlight device to show, under `root`.
///
/// Returns `None` when there is no usable device — a desktop, a VM, or a
/// panel whose driver exposes no backlight class at all. That is not an error:
/// the caller hides the slider rather than showing a level nobody can change.
pub fn discover(root: &Path) -> Option<Backlight> {
    let entries = std::fs::read_dir(root).ok()?;
    let mut devices: Vec<Backlight> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let device = entry.file_name().to_string_lossy().to_string();
            let current = read_number(&path.join("brightness"))?;
            let max = read_number(&path.join("max_brightness"))?;
            // A device reporting a zero maximum cannot represent a level, and
            // dividing by it would be a panic. Some drivers expose one while
            // the panel is off; skipping it lets another device answer.
            if max == 0 {
                return None;
            }
            Some(Backlight {
                device,
                current: current.min(max),
                max,
            })
        })
        .collect();
    // Deterministic choice: a vendor device beats `acpi_video*`, and within
    // each group the name order is stable, so the same panel is picked on
    // every login.
    devices.sort_by(|a, b| {
        b.is_preferred()
            .cmp(&a.is_preferred())
            .then_with(|| a.device.cmp(&b.device))
    });
    devices.into_iter().next()
}

fn read_number(path: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(path).ok()?;
    text.trim().parse().ok()
}

/// The live device, or `None` when the machine has none.
pub fn current() -> Option<Backlight> {
    // `AURORA_BACKLIGHT_ROOT` exists for the test suite, which needs a fixture
    // tree: a container has no panel. It is not a user-facing setting.
    let root = std::env::var_os("AURORA_BACKLIGHT_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(BACKLIGHT_ROOT));
    discover(&root)
}

#[cfg(test)]
mod tests;
