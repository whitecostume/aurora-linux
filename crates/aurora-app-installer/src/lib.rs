pub mod appimage;
mod backend;
pub mod flatpak;
mod gui;
pub(crate) mod strings {
    include!(concat!(env!("OUT_DIR"), "/i18n_installer.rs"));
}

use std::path::PathBuf;

use anyhow::{Context, Result};
use aurora_apps::PackageInstaller;

pub fn open(path: PathBuf) -> Result<()> {
    let format = PackageInstaller::for_path(&path)
        .with_context(|| format!("unsupported application package {}", path.display()))?;
    gui::run(path, format)
}
