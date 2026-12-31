//! Keep screenshot decisions independent of AppPolicy. The mere existence of
//! a user network policy suppresses appd's first-connect prompt.
use super::{AppId, AuditLog, timestamp};
use aurora_common::settings::Settings;
use std::{fs, io, os::unix::fs::MetadataExt, path::Path};

/// A package replacement (even one reusing the same name) must ask again.
/// Avoid device numbers, which can change when the machine reboots.
pub fn generation(path: &Path) -> io::Result<String> {
    let meta = fs::symlink_metadata(path)?;
    let deployment = path.ends_with("active/deploy");
    if !meta.is_file() || (!deployment && meta.mode() & 0o111 == 0) {
        return Err(io::Error::other("invalid application installation marker"));
    }
    let prefix = if deployment { "flatpak:" } else { "" };
    Ok(format!(
        "{prefix}{}:{}:{}:{}",
        meta.ino(),
        meta.ctime(),
        meta.ctime_nsec(),
        meta.len()
    ))
}

pub fn matches(settings: &Settings, id: &AppId, generation: &str) -> bool {
    settings
        .screenshot_grants
        .get(id.as_str())
        .is_some_and(|stored| stored == generation)
}

/// Older Flatpak grants identified an executable in the deployment's extra
/// data. Accept only an exact file-generation match in this active install.
/// Never follow package-provided symlinks while resolving an old grant.
pub fn matches_installation(settings: &Settings, id: &AppId, path: &Path, expected: &str) -> bool {
    if matches(settings, id, expected) {
        return true;
    }
    let Some(old) = settings.screenshot_grants.get(id.as_str()) else {
        return false;
    };
    if !expected.starts_with("flatpak:") || old.starts_with("flatpak:") {
        return false;
    }
    let Some(active) = path.parent() else {
        return false;
    };
    let files = active.join("files");
    let extra = files.join("extra");
    if ![&files, &extra]
        .iter()
        .all(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()))
    {
        return false;
    }
    fs::read_dir(extra)
        .into_iter()
        .flatten()
        .flatten()
        .take(256)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .flat_map(|e| {
            fs::read_dir(e.path())
                .into_iter()
                .flatten()
                .flatten()
                .take(512)
        })
        .any(|e| {
            e.file_type().is_ok_and(|t| t.is_file())
                && generation(&e.path()).is_ok_and(|v| v == *old)
        })
}

pub fn set(id: &AppId, path: &Path, expected: &str, allow: bool) -> io::Result<()> {
    Settings::edit(|settings| {
        if allow {
            if generation(path)? != expected {
                return Err(io::Error::other(
                    "application changed while awaiting permission",
                ));
            }
            settings
                .screenshot_grants
                .insert(id.to_string(), expected.to_owned());
        } else {
            settings.screenshot_grants.remove(id.as_str());
        }
        Ok(())
    })?;
    audit(id, if allow { "allow_always" } else { "revoke" });
    Ok(())
}

pub fn audit(id: &AppId, decision: &str) {
    let entry = serde_json::json!({"time":timestamp(),"event":"screenshot","id":id.as_str(),"decision":decision});
    if let Err(err) = AuditLog::append(entry.as_object().unwrap().clone()) {
        eprintln!("cannot audit screenshot for {id}: {err:#}");
    }
}

#[cfg(test)]
mod tests;
