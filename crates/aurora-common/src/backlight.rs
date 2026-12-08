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
mod tests {
    use super::*;

    /// A throwaway sysfs-shaped tree, named per test and thread so parallel
    /// tests cannot see each other's devices. Same helper shape as
    /// `aurora-apps`, which avoids a `tempfile` dependency for four lines.
    fn fixture_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "aurora-backlight-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("fixture root");
        path
    }

    fn fixture(tag: &str, devices: &[(&str, u32, u32)]) -> PathBuf {
        let root = fixture_dir(tag);
        for (name, current, max) in devices {
            let path = root.join(name);
            std::fs::create_dir_all(&path).expect("device dir");
            std::fs::write(path.join("brightness"), current.to_string()).expect("brightness");
            std::fs::write(path.join("max_brightness"), max.to_string()).expect("max");
        }
        root
    }

    #[test]
    fn the_percentage_rounds_to_the_nearest_whole_number() {
        let of = |current, max| Backlight {
            device: "panel".to_string(),
            current,
            max,
        };
        assert_eq!(of(600, 1200).percent(), 50);
        assert_eq!(of(0, 1200).percent(), 0);
        assert_eq!(of(1200, 1200).percent(), 100);
        // 1 of 3 is 33.3 % and 2 of 3 is 66.7 %; rounding must not floor both.
        assert_eq!(of(2, 3).percent(), 67);
        assert_eq!(of(1, 3).percent(), 33);
        // A level above the maximum (a driver mid-change) clamps instead of
        // reporting 120 %.
        assert_eq!(of(1500, 1200).percent(), 100);
        // A zero maximum cannot be a level; it must not divide by zero.
        assert_eq!(of(5, 0).percent(), 0);
    }

    #[test]
    fn the_vendor_device_beats_the_firmware_fallback() {
        // Real laptops expose both; `acpi_video0` sorts first by name, so only
        // the preference rule stops it from winning.
        let root = fixture(
            "prefer",
            &[("acpi_video0", 5, 10), ("intel_backlight", 600, 1200)],
        );
        let device = discover(&root).expect("a device");
        assert_eq!(device.device, "intel_backlight");
        assert_eq!(device.percent(), 50);
    }

    #[test]
    fn a_zero_maximum_device_is_skipped_in_favour_of_a_usable_one() {
        let root = fixture("zero-max", &[("amdgpu_bl0", 0, 0), ("amdgpu_bl1", 40, 255)]);
        let device = discover(&root).expect("the usable device");
        assert_eq!(device.device, "amdgpu_bl1");
    }

    #[test]
    fn the_choice_is_stable_when_two_vendor_devices_exist() {
        let root = fixture("stable", &[("panel_b", 10, 100), ("panel_a", 20, 100)]);
        assert_eq!(discover(&root).expect("a device").device, "panel_a");
        // Discovery twice must agree: an unstable choice would make the
        // slider jump between devices on every refresh.
        assert_eq!(discover(&root).expect("a device").device, "panel_a");
    }

    #[test]
    fn no_devices_is_none_not_a_zero_level() {
        let root = fixture("empty", &[]);
        assert_eq!(discover(&root), None, "an empty tree has no device");
        // A missing tree (containers) is the same answer.
        assert_eq!(discover(Path::new("/nonexistent/backlight")), None);
        // A device with unreadable files is skipped rather than guessed at.
        let root = fixture("broken", &[]);
        std::fs::create_dir_all(root.join("broken")).expect("dir");
        assert_eq!(discover(&root), None);
    }

    #[test]
    fn a_current_value_above_the_maximum_is_clamped_to_it() {
        // Some drivers briefly report the old range after a mode change.
        let root = fixture("clamp", &[("panel", 900, 255)]);
        let device = discover(&root).expect("a device");
        assert_eq!(
            device.current, 255,
            "stored as the maximum it cannot exceed"
        );
        assert_eq!(device.percent(), 100);
    }
}
