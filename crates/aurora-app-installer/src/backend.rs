//! A checked package owns its input and handles only format-specific work.
use std::{
    cell::Cell,
    fs::File,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{Arc, atomic::Ordering},
};

use anyhow::{Context, Result};
use aurora_apps::{PackageInstaller, appimage_dir};
use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use libflatpak::{gio, prelude::*};

use crate::{appimage::install as appimage, flatpak};

// appimage-installer.html .appimage-icon.
pub const ICON_SIZE: u32 = 40;
pub(crate) const MAX_ICON_BYTES: usize = 8 * 1024 * 1024;

pub fn read_icon(path: &Path) -> Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_ICON_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok((bytes.len() <= MAX_ICON_BYTES).then_some(bytes))
}

#[derive(Clone)]
pub enum Package {
    AppImage(Arc<appimage::Source>),
    Flatpak(Arc<flatpak::Source>),
}

pub enum Inspection {
    Ready(Package, bool),
    Blocked(Option<Package>, Vec<aurora_apps::compatibility::Issue>),
}

impl Package {
    pub fn preview_icon(&self) -> Option<RgbaImage> {
        let bytes = match self {
            Self::AppImage(source) => source.icon_bytes().ok().flatten()?,
            Self::Flatpak(source) => source.icon_bytes()?,
        };
        if bytes.len() > MAX_ICON_BYTES {
            return None;
        }
        let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
        let mut limits = Limits::default();
        limits.max_image_width = Some(2048);
        limits.max_image_height = Some(2048);
        limits.max_alloc = Some(32 * 1024 * 1024);
        reader.limits(limits);
        Some(
            reader
                .decode()
                .ok()?
                .thumbnail(ICON_SIZE, ICON_SIZE)
                .into_rgba8(),
        )
    }

    pub fn inspect(format: PackageInstaller, path: &Path) -> Result<Inspection> {
        match format {
            PackageInstaller::AppImage => {
                let (source, mut issues) = appimage::Source::inspect(path)?;
                aurora_apps::compatibility::check_space(
                    &mut issues,
                    &appimage_dir().context("no user install directory")?,
                    source.size,
                )?;
                if !issues.is_empty() {
                    return Ok(Inspection::Blocked(
                        Some(Self::AppImage(Arc::new(source))),
                        issues,
                    ));
                }
                let installed =
                    appimage_dir().is_some_and(|directory| source.destination(&directory).exists());
                Ok(Inspection::Ready(
                    Self::AppImage(Arc::new(source)),
                    installed,
                ))
            }
            PackageInstaller::Flatpak => {
                let source = match flatpak::Source::open(path) {
                    Ok(source) => source,
                    Err(error) if error.is::<std::io::Error>() => return Err(error),
                    Err(error) => {
                        eprintln!("Flatpak inspection: {error:#}");
                        return Ok(Inspection::Blocked(
                            None,
                            vec![aurora_apps::compatibility::Issue::Damaged],
                        ));
                    }
                };
                let issues = source.issues()?;
                if !issues.is_empty() {
                    return Ok(Inspection::Blocked(
                        Some(Self::Flatpak(Arc::new(source))),
                        issues,
                    ));
                }
                let installed = source.is_installed()?;
                Ok(Inspection::Ready(
                    Self::Flatpak(Arc::new(source)),
                    installed,
                ))
            }
        }
    }

    pub fn install(
        &self,
        replace: bool,
        control: &Control,
        report: impl Fn(Progress) + 'static,
    ) -> Result<Option<Launch>> {
        match self {
            Self::AppImage(source) => {
                let directory = appimage_dir().context("no user install directory")?;
                let last = Cell::new(-1.0);
                let installed = appimage::install(
                    source,
                    &directory,
                    replace,
                    &control.appimage,
                    |progress| {
                        if matches!(progress.phase, appimage::Phase::Copy)
                            && progress.fraction - last.get() < 0.01
                        {
                            return;
                        }
                        last.set(progress.fraction);
                        report(Progress {
                            stage: Stage::AppImage(progress.phase),
                            fraction: progress.fraction,
                            target: None,
                        })
                    },
                )?;
                Ok(Some(Launch::AppImage(installed.id)))
            }
            Self::Flatpak(source) => source.install(replace, &control.flatpak, report),
        }
    }
}

#[derive(Default)]
pub struct Control {
    appimage: appimage::Control,
    flatpak: gio::Cancellable,
}

impl Control {
    pub fn set_paused(&self, paused: bool) {
        self.appimage.paused.store(paused, Ordering::Release);
    }

    pub fn cancel(&self) {
        self.appimage.cancelled.store(true, Ordering::Release);
        self.flatpak.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.appimage.cancelled.load(Ordering::Acquire)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Stage {
    AppImage(appimage::Phase),
    Resolve,
    Download,
    Deploy,
}

pub struct Progress {
    pub stage: Stage,
    pub fraction: f32,
    pub target: Option<String>,
}

pub enum Launch {
    AppImage(String),
    Flatpak {
        id: String,
        arch: String,
        branch: String,
    },
}

impl Launch {
    pub fn open(&self) -> std::io::Result<Child> {
        let appd = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|directory| directory.join("aurora-appd")))
            .filter(|path| path.is_file())
            .unwrap_or_else(|| PathBuf::from("/usr/bin/aurora-appd"));
        let mut command = Command::new(appd);
        match self {
            Self::AppImage(id) => command.args(["app-image", "--id", id]),
            Self::Flatpak { id, arch, branch } => command.args([
                "flatpak", "--id", id, "--user", "--arch", arch, "--branch", branch,
            ]),
        };
        command.spawn()
    }
}
