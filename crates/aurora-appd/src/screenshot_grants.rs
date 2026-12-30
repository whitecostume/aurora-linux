//! Keep screenshot decisions independent of AppPolicy. The mere existence of
//! a user network policy suppresses appd's first-connect prompt.
use super::{AppId, AuditLog, timestamp};
use aurora_common::settings::Settings;
use std::{fs, io, os::unix::fs::MetadataExt, path::Path};

/// A package replacement (even one reusing the same name) must ask again.
/// Avoid device numbers, which can change when the machine reboots.
pub fn generation(path: &Path) -> io::Result<String> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.mode() & 0o111 == 0 {
        return Err(io::Error::other("not an executable AppImage"));
    }
    Ok(format!(
        "{}:{}:{}:{}",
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

pub fn set(id: &AppId, path: &Path, expected: &str, allow: bool) -> io::Result<()> {
    Settings::edit(|settings| {
        if allow {
            if generation(path)? != expected {
                return Err(io::Error::other(
                    "AppImage changed while awaiting permission",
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
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn replacement_and_other_ids_do_not_inherit_grants() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("test.AppImage");
        let id = AppId::parse("test").unwrap();
        let mut settings = Settings::default();
        let install = || {
            let file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
            file.as_file()
                .set_permissions(fs::Permissions::from_mode(0o700))
                .unwrap();
            file.persist(&image).unwrap();
            generation(&image).unwrap()
        };
        let initial = install();
        settings
            .screenshot_grants
            .insert(id.to_string(), initial.clone());
        assert!(matches(&settings, &id, &initial));
        assert!(!matches(
            &settings,
            &AppId::parse("other").unwrap(),
            &initial
        ));
        assert!(!matches(&settings, &id, &install()));
        let link = dir.path().join("link");
        symlink(image, &link).unwrap();
        assert!(generation(&link).is_err());
    }
}
