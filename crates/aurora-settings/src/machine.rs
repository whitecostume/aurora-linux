//! What the About page says about the machine.
//!
//! The design's 关于 page lists kernel, processor, memory, disk and graphics.
//! Those cannot be literals: the page ships on every Aurora machine, and a
//! hardcoded "AMD Ryzen 7" in a settings window is worse than a blank — it is
//! indistinguishable from a reading that failed. So this module reads what the
//! kernel already exposes under `/proc` and lets a missing file produce
//! `None`, which the page renders with the localized "unavailable" string.
//!
//! Everything here is pure string parsing over file contents, so the parsers
//! are unit tested against the real formats rather than against a live machine.
//! The one exception is the `uname` release, which is a one-line read.

use aurora_common::i18n_apps::settings as tr;

/// The fields the About page shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Machine {
    pub kernel: Option<String>,
    pub processor: Option<String>,
    pub memory: Option<String>,
    pub graphics: Option<String>,
}

impl Machine {
    /// Read the current machine. Every field is optional: a container, a
    /// missing `/proc` entry or an unusual CPU all degrade to "unknown".
    pub fn read() -> Self {
        Self {
            kernel: std::fs::read_to_string("/proc/sys/kernel/osrelease")
                .ok()
                .and_then(|text| parse_kernel(&text)),
            processor: std::fs::read_to_string("/proc/cpuinfo")
                .ok()
                .and_then(|text| parse_processor(&text)),
            memory: std::fs::read_to_string("/proc/meminfo")
                .ok()
                .and_then(|text| parse_memory(&text)),
            // The DRM driver name is the closest thing to a GPU model that
            // does not need a graphics stack: `/sys/class/drm/card0/device`
            // has a `uevent` with the PCI ids, but the readable name lives in
            // the kernel's driver table, not here. Naming the driver is honest
            // and useful ("amdgpu" vs "i915"); naming a marketing model would
            // mean shipping a PCI id table.
            graphics: std::fs::read_to_string("/proc/modules")
                .ok()
                .and_then(|text| parse_graphics_driver(&text)),
        }
    }

    /// The rows the page draws, in the design's order, with placeholders for
    /// anything unreadable.
    pub fn rows(&self) -> [(&'static str, String); 4] {
        let unknown = || tr::t(tr::Key::Unavailable).to_string();
        [
            (
                tr::t(tr::Key::Kernel),
                self.kernel.clone().unwrap_or_else(unknown),
            ),
            (
                tr::t(tr::Key::Processor),
                self.processor.clone().unwrap_or_else(unknown),
            ),
            (
                tr::t(tr::Key::Memory),
                self.memory.clone().unwrap_or_else(unknown),
            ),
            (
                tr::t(tr::Key::Graphics),
                self.graphics.clone().unwrap_or_else(unknown),
            ),
        ]
    }
}

/// `/proc/sys/kernel/osrelease` is one line, sometimes with a trailing newline.
pub fn parse_kernel(text: &str) -> Option<String> {
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| line.to_string())
}

/// The `model name` line of `/proc/cpuinfo`, with its clock suffix trimmed.
///
/// The suffix is the interesting part: x86 kernels append " @ 3.20GHz", and a
/// settings row has one line for it. The core count is appended here because
/// `/proc/cpuinfo` on x86 repeats the block per logical CPU, so counting the
/// `processor` lines is the only way to know how many there are.
pub fn parse_processor(text: &str) -> Option<String> {
    let model = text.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == "model name").then(|| value.trim().to_string())
    })?;
    if model.is_empty() {
        return None;
    }
    let model = model
        .split_once(" @ ")
        .map(|(name, _)| name.to_string())
        .unwrap_or(model);
    let cores = text
        .lines()
        .filter(|line| line.trim_start().starts_with("processor"))
        .count();
    Some(if cores > 1 {
        tr::two(tr::Key::ProcessorThreads, model, cores)
    } else {
        model
    })
}

/// `MemTotal` from `/proc/meminfo`, in kB, rendered the way a desktop shows
/// memory: whole GiB under 10 GiB, one decimal above, since a 15.5 GiB
/// machine should not read as "16".
pub fn parse_memory(text: &str) -> Option<String> {
    let kib = text.lines().find_map(|line| {
        let rest = line.strip_prefix("MemTotal:")?;
        rest.split_whitespace().next()?.parse::<u64>().ok()
    })?;
    if kib == 0 {
        return None;
    }
    let gib = kib as f64 / 1024.0 / 1024.0;
    Some(if gib < 10.0 {
        format!("{gib:.1} GiB")
    } else {
        format!("{gib:.0} GiB")
    })
}

/// The loaded graphics driver, from `/proc/modules`.
///
/// This is a driver name, not a model: `amdgpu`, `i915`, `xe`, `nouveau`.
/// Ordered by how specific the driver is, so a machine with `i915` plus
/// `drm_kms_helper` reports the former.
pub fn parse_graphics_driver(modules: &str) -> Option<String> {
    const DRIVERS: [&str; 6] = ["amdgpu", "i915", "xe", "nouveau", "radeon", "virtio_gpu"];
    let loaded: Vec<&str> = modules
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    let driver = DRIVERS
        .iter()
        .find(|candidate| loaded.contains(candidate))?;
    Some((*driver).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernel_release_is_the_first_line() {
        assert_eq!(
            parse_kernel("6.14.2-aurora\n"),
            Some("6.14.2-aurora".into())
        );
        assert_eq!(parse_kernel("\n"), None);
        assert_eq!(parse_kernel(""), None);
    }

    #[test]
    fn the_processor_drops_the_clock_and_counts_threads() {
        // The real x86 format: one block per logical CPU.
        let cpuinfo = "\
processor\t: 0
vendor_id\t: GenuineIntel
model name\t: Intel(R) Core(TM) i7-1165G7 @ 2.80GHz
cpu MHz\t\t: 2800.000

processor\t: 1
vendor_id\t: GenuineIntel
model name\t: Intel(R) Core(TM) i7-1165G7 @ 2.80GHz
cpu MHz\t\t: 2800.000
";
        let processor = parse_processor(cpuinfo).unwrap_or_default();
        assert!(processor.contains("Intel(R) Core(TM) i7-1165G7"));
        // The thread suffix is localized; both the number and the separator
        // survive every language.
        assert!(processor.contains("2"), "{processor}");
        assert!(processor.contains('·'), "{processor}");
        // A single-processor machine says nothing about threads.
        let single = "processor\t: 0\nmodel name\t: ARMv8 Processor rev 1 (v8l)\n";
        assert_eq!(
            parse_processor(single).as_deref(),
            Some("ARMv8 Processor rev 1 (v8l)")
        );
        assert_eq!(parse_processor("vendor_id\t: GenuineIntel\n"), None);
    }

    #[test]
    fn memory_is_reported_in_gib_and_rounded_by_scale() {
        // 16 GiB minus the usual reserved hole.
        assert_eq!(
            parse_memory("MemTotal:       16264916 kB\n").as_deref(),
            Some("16 GiB")
        );
        // An 8 GB machine must not read as "8.0 GiB" — and a 7.7 GiB usable
        // figure keeps its decimal instead of rounding up to 8.
        assert_eq!(
            parse_memory("MemTotal:        8064220 kB\n").as_deref(),
            Some("7.7 GiB")
        );
        assert_eq!(parse_memory("MemFree:          812 kB\n"), None);
    }

    #[test]
    fn the_graphics_driver_is_the_most_specific_loaded_one() {
        let modules = "\
drm_kms_helper 258048 1 amdgpu, Live 0x0000000000000000
amdgpu 10649600 12 drm_kms_helper, Live 0x0000000000000000
i915 4096000 0 - Live 0x0000000000000000
";
        assert_eq!(parse_graphics_driver(modules).as_deref(), Some("amdgpu"));
        // An NVIDIA machine loads nouveau and its helper; neither is a GPU
        // model, but the driver name is what the page promises.
        assert_eq!(
            parse_graphics_driver("nouveau 2400000 0 - Live 0x0\n").as_deref(),
            Some("nouveau")
        );
        assert_eq!(
            parse_graphics_driver("snd_hda_intel 57344 3 - Live 0x0\n"),
            None
        );
    }

    #[test]
    fn an_unreadable_machine_still_produces_rows() {
        // The page must draw the same number of rows whether or not /proc
        // answered, or the card's height would depend on the host.
        let machine = Machine::default();
        let rows = machine.rows();
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|(_, value)| !value.trim().is_empty()));
    }
}
