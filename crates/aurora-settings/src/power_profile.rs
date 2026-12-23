//! Power profile backend (`power-profiles-daemon` / `tuned-ppd`) and cached
//! raster icon decoder for settings tables (`settings.html:356-365`).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use aurora_common::power::PowerProfile;
use aurora_text::TextBitmap;
use zbus::blocking::{Connection, Proxy};

const BUS_ENDPOINTS: [(&str, &str, &str); 2] = [
    (
        "org.freedesktop.UPower.PowerProfiles",
        "/org/freedesktop/UPower/PowerProfiles",
        "org.freedesktop.UPower.PowerProfiles",
    ),
    (
        "net.hadess.PowerProfiles",
        "/net/hadess/PowerProfiles",
        "net.hadess.PowerProfiles",
    ),
];

fn with_proxy<T>(f: impl Fn(&Proxy<'_>) -> Result<T>) -> Result<T> {
    let bus = Connection::system().context("system bus unavailable")?;
    let mut last_err = None;
    for (dest, path, iface) in BUS_ENDPOINTS {
        match Proxy::new(&bus, dest, path, iface) {
            Ok(proxy) => match f(&proxy) {
                Ok(val) => return Ok(val),
                Err(err) => last_err = Some(err),
            },
            Err(err) => last_err = Some(err.into()),
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("power-profiles-daemon unavailable")))
}

/// Read the active power profile from `power-profiles-daemon` or `tuned-ppd`.
pub fn read_active() -> Result<PowerProfile> {
    with_proxy(|proxy| {
        let name: String = proxy
            .get_property("ActiveProfile")
            .context("reading ActiveProfile")?;
        PowerProfile::from_dbus_name(&name)
            .ok_or_else(|| anyhow::anyhow!("unknown power profile {name:?}"))
    })
}

/// Apply `profile` via `power-profiles-daemon` or `tuned-ppd`.
pub fn set_active(profile: PowerProfile) -> Result<()> {
    with_proxy(|proxy| {
        proxy
            .set_property("ActiveProfile", profile.dbus_name())
            .context("setting ActiveProfile")?;
        Ok(())
    })
}

/// Open-source components shown in Settings -> About -> Licences.
pub const OPEN_SOURCE_LICENSES: [(&str, &str, &str); 9] = [
    (
        "Aurora Desktop",
        "GPL-3.0-or-later",
        "Compositor, shell, portal, sandbox and first-party apps",
    ),
    ("Smithay", "MIT", "Wayland compositor building blocks"),
    (
        "Skia",
        "BSD-3-Clause",
        "2D graphics, SkParagraph text shaping and rasterisation",
    ),
    ("Inter", "OFL-1.1", "Primary Latin UI variable typeface"),
    ("Noto Sans CJK", "OFL-1.1", "CJK fallback typeface"),
    (
        "JetBrains Mono",
        "OFL-1.1",
        "Monospace terminal and code typeface",
    ),
    (
        "Fluent",
        "Apache-2.0 / MIT",
        "Localisation message catalogue runtime",
    ),
    (
        "ICU4X",
        "Unicode-3.0",
        "Locale-aware number and calendar formatting",
    ),
    (
        "bubblewrap",
        "LGPL-2.0-or-later",
        "Unprivileged user-namespace application sandbox",
    ),
];

/// Small cache of decoded PNG icons sized for settings list rows.
#[derive(Default)]
pub struct IconCache {
    decoded: HashMap<(PathBuf, u32), Option<TextBitmap>>,
}

impl IconCache {
    pub fn get(&mut self, path: &Path, size: u32) -> Option<&TextBitmap> {
        let key = (path.to_path_buf(), size);
        let entry = self
            .decoded
            .entry(key)
            .or_insert_with(|| decode_icon(path, size));
        entry.as_ref()
    }
}

fn decode_icon(path: &Path, size: u32) -> Option<TextBitmap> {
    if path.extension().and_then(|e| e.to_str()) != Some("png") {
        return None;
    }
    let decoded = image::open(path).ok()?;
    let resized = decoded.resize_exact(size, size, image::imageops::FilterType::Triangle);
    let rgba = resized.to_rgba8();
    Some(TextBitmap {
        width: size,
        height: size,
        pixels: rgba.into_raw(),
    })
}
