pub mod appimage;
mod backend;
mod copy;
pub mod flatpak;
mod flatpak_copy;
mod gui;

use std::path::PathBuf;

use anyhow::{Context, Result};
use aurora_apps::PackageInstaller;

pub fn open(path: PathBuf) -> Result<()> {
    let format = PackageInstaller::for_path(&path)
        .with_context(|| format!("unsupported application package {}", path.display()))?;
    gui::run(path, format)
}
