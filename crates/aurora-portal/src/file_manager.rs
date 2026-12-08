//! The OpenDirectory portal uses FileManager1 to reveal a downloaded file.
use std::{collections::BTreeMap, path::PathBuf, process::Command, thread};

use aurora_apps::launcher::file_uri_to_path;
use zbus::fdo;

pub const NAME: &str = "org.freedesktop.FileManager1";
pub const PATH: &str = "/org/freedesktop/FileManager1";

pub struct FileManager;

#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl FileManager {
    fn show_items(&self, uris: Vec<String>, _startup_id: &str) -> fdo::Result<()> {
        open(uris, true)
    }

    fn show_folders(&self, uris: Vec<String>, _startup_id: &str) -> fdo::Result<()> {
        open(uris, false)
    }
}

fn open(uris: Vec<String>, reveal: bool) -> fdo::Result<()> {
    if uris.is_empty() || uris.len() > 32 {
        return Err(fdo::Error::InvalidArgs(
            "expected 1–32 local file URLs".into(),
        ));
    }
    let mut folders = BTreeMap::<PathBuf, Vec<PathBuf>>::new();
    for uri in uris {
        let path = file_uri_to_path(&uri)
            .ok_or_else(|| fdo::Error::InvalidArgs("expected a local file URL".into()))?;
        let directory = if reveal {
            path.parent().unwrap_or(&path)
        } else {
            &path
        };
        let names = folders.entry(directory.to_path_buf()).or_default();
        if reveal && let Some(name) = path.file_name() {
            names.push(PathBuf::from(name));
        }
    }
    let files = std::env::current_exe()
        .map_err(|error| fdo::Error::Failed(error.to_string()))?
        .with_file_name("aurora-files");
    for (directory, names) in folders {
        let mut child = Command::new(&files)
            .arg(directory)
            .args(names)
            .spawn()
            .map_err(|error| fdo::Error::Failed(error.to_string()))?;
        thread::spawn(move || {
            let _ = child.wait();
        });
    }
    Ok(())
}
