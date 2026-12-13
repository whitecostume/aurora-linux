use std::{collections::BTreeSet, io};

use anyhow::{Result, ensure};
use aurora_apps::{AppEntry, Registry, autostart};
use aurora_common::settings::Settings;

pub struct Entry {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub enabled: bool,
    pub removable: bool,
}

pub struct Candidate {
    pub id: String,
    pub name: String,
}

const XDG: &str = "xdg:";
const INSTALLED: &str = "app:";

pub fn read() -> Result<Vec<Entry>> {
    let settings = Settings::load();
    let registry = Registry::load();
    let mut entries = Vec::new();
    for app in autostart::load()? {
        entries.push(Entry {
            id: format!("{XDG}{}", app.id),
            name: app.name.clone(),
            detail: detail(&app),
            enabled: !settings.disabled_autostart.contains(&app.id),
            removable: false,
        });
    }
    for (id, enabled) in settings.startup_apps {
        let app = registry
            .get(&id)
            .filter(|app| autostart::supports_launch(app));
        entries.push(Entry {
            id: format!("{INSTALLED}{id}"),
            name: app.map_or_else(|| id.clone(), |app| app.name.clone()),
            detail: app.map_or_else(String::new, detail),
            enabled: enabled && app.is_some(),
            removable: true,
        });
    }
    entries.sort_by_cached_key(|entry| entry.name.to_lowercase());
    Ok(entries)
}

pub fn candidates() -> Result<Vec<Candidate>> {
    let settings = Settings::load();
    let existing: BTreeSet<_> = autostart::load()?
        .iter()
        .map(|app| autostart::target(app).to_owned())
        .collect();
    let registry = Registry::load();
    Ok(registry
        .entries()
        .iter()
        .filter(|entry| {
            autostart::supports_launch(entry)
                && !existing.contains(autostart::target(entry))
                && !settings.startup_apps.contains_key(&entry.id)
        })
        .map(|entry| Candidate {
            id: entry.id.clone(),
            name: entry.name.clone(),
        })
        .collect())
}

pub fn add(id: &str) -> Result<()> {
    ensure!(
        candidates()?.iter().any(|entry| entry.id == id),
        "application cannot be added to startup"
    );
    Settings::edit_startup_apps(|added, _| {
        added.entry(id.to_owned()).or_insert(true);
        Ok(())
    })?;
    Ok(())
}

pub fn remove(id: &str) -> Result<()> {
    let id = id.strip_prefix(INSTALLED).ok_or_else(|| {
        io::Error::other("only applications added by this account can be removed")
    })?;
    Settings::edit_startup_apps(|added, _| {
        added.remove(id);
        Ok(())
    })?;
    Ok(())
}

pub fn set_enabled(id: &str, enabled: bool) -> Result<()> {
    if let Some(id) = id.strip_prefix(XDG) {
        ensure!(
            autostart::load()?.iter().any(|entry| entry.id == id),
            "startup application no longer exists"
        );
        Settings::edit_startup_apps(|_, disabled| {
            if enabled {
                disabled.remove(id);
            } else {
                disabled.insert(id.to_owned());
            }
            Ok(())
        })?;
    } else if let Some(id) = id.strip_prefix(INSTALLED) {
        if enabled {
            ensure!(
                Registry::load()
                    .get(id)
                    .is_some_and(autostart::supports_launch),
                "startup application is no longer installed"
            );
        }
        Settings::edit_startup_apps(|added, _| {
            let entry = added
                .get_mut(id)
                .ok_or_else(|| io::Error::other("startup application no longer exists"))?;
            *entry = enabled;
            Ok(())
        })?;
    } else {
        anyhow::bail!("invalid startup application");
    }
    Ok(())
}

fn detail(app: &AppEntry) -> String {
    if app.comment.is_empty() {
        app.program()
    } else {
        app.comment.clone()
    }
}
