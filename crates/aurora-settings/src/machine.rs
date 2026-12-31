//! What the About page says about the machine.
//!
//! The design's 关于 page lists kernel, processor, memory, disk and graphics.
//! Those cannot be literals: the page ships on every Aurora machine, and a
//! hardcoded "AMD Ryzen 7" in a settings window is worse than a blank — it is
//! indistinguishable from a reading that failed. So this module reads what the
//! kernel already exposes under `/proc` and `/sys` and lets a missing file produce
//! `None`, which the page renders with the localized "unavailable" string.
//!
use std::{collections::BTreeSet, fs, path::Path};

use crate::tr;

/// The fields the About page shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Machine {
    pub fedora_version: Option<String>,
    pub kernel: Option<String>,
    pub processor: Option<String>,
    pub memory_kib: Option<u64>,
    pub graphics: Option<String>,
}

impl Machine {
    /// Read the current machine. Every field is optional: a container, a
    /// missing `/proc` entry or an unusual CPU all degrade to "unknown".
    pub fn read() -> Self {
        Self {
            fedora_version: fs::read_to_string("/etc/os-release")
                .or_else(|_| fs::read_to_string("/usr/lib/os-release"))
                .ok()
                .and_then(|text| fedora_version(&text)),
            kernel: std::fs::read_to_string("/proc/sys/kernel/osrelease")
                .ok()
                .and_then(|text| parse_kernel(&text)),
            processor: std::fs::read_to_string("/proc/cpuinfo")
                .ok()
                .and_then(|text| parse_processor(&text)),
            memory_kib: std::fs::read_to_string("/proc/meminfo")
                .ok()
                .and_then(|text| parse_memory_kib(&text)),
            graphics: Self::read_graphics(),
        }
    }

    pub fn read_graphics() -> Option<String> {
        graphics_drivers(Path::new("/sys/class/drm"))
    }

    /// The rows the page draws, in the design's order, with placeholders for
    /// anything unreadable.
    pub fn rows(&self) -> [(String, String); 4] {
        let unknown = || tr::t(tr::Key::Unavailable);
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
                self.memory_kib
                    .map(format_memory_kib)
                    .unwrap_or_else(unknown),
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

pub fn parse_memory_kib(text: &str) -> Option<u64> {
    let kib = text.lines().find_map(|line| {
        let rest = line.strip_prefix("MemTotal:")?;
        rest.split_whitespace().next()?.parse::<u64>().ok()
    })?;
    (kib > 0).then_some(kib)
}

pub fn format_memory_kib(kib: u64) -> String {
    let gib = kib as f64 / 1024.0 / 1024.0;
    if gib < 10.0 {
        format!("{} GiB", aurora_i18n::format_fixed_current(gib, 1))
    } else {
        format!(
            "{} GiB",
            aurora_i18n::format_int_current(gib.round() as i64)
        )
    }
}

/// `MemTotal` from `/proc/meminfo`, in kB, formatted in the active locale.
#[cfg(test)]
pub fn parse_memory(text: &str) -> Option<String> {
    parse_memory_kib(text).map(format_memory_kib)
}

/// A card's bound driver covers built-in drivers and newly attached hardware,
/// while the list of loaded modules can contain unused drivers.
fn graphics_drivers(drm: &Path) -> Option<String> {
    let drivers: BTreeSet<_> = fs::read_dir(drm)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let index = name.to_str()?.strip_prefix("card")?;
            // Exclude connector nodes (e.g. card0-HDMI-A-1) and render nodes.
            if index.is_empty() || !index.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let target = fs::read_link(entry.path().join("device/driver")).ok()?;
            Some(target.file_name()?.to_str()?.to_owned())
        })
        .collect();
    (!drivers.is_empty()).then(|| drivers.into_iter().collect::<Vec<_>>().join(", "))
}

// Fedora bootc ships its base release in os-release. A development host's
// VERSION_ID alone (e.g. Ubuntu's) must never be labelled as Fedora.
fn fedora_version(text: &str) -> Option<String> {
    let field = |name: &str| {
        text.lines()
            .filter_map(|line| line.trim().split_once('='))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.trim().trim_matches(['"', '\'']))
    };
    if field("ID")? != "fedora" {
        return None;
    }
    let version = field("VERSION_ID")?;
    (!version.is_empty() && version.bytes().all(|b| b.is_ascii_digit())).then(|| version.to_owned())
}

#[cfg(test)]
mod tests;
