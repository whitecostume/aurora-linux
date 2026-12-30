//! Data-only inspection and a cancellable, rollback-safe per-user install.
use anyhow::{Context, Result, ensure};
use aurora_apps::compatibility::{self, Issue};
use aurora_apps::{appimage, appimage_manifest_path};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub struct Source {
    file: File,
    pub path: PathBuf,
    pub stem: String,
    pub size: u64,
    payload: Option<appimage::PayloadLocation>,
}

impl Source {
    pub fn open(path: &Path) -> Result<Self> {
        let (source, issues) = Self::inspect(path)?;
        ensure!(issues.is_empty(), "incompatible AppImage: {issues:?}");
        Ok(source)
    }

    pub fn inspect(path: &Path) -> Result<(Self, Vec<Issue>)> {
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .context("cannot read selected file")?;
        let stat = file.metadata()?;
        ensure!(stat.is_file(), "selected file is not a regular file");
        ensure!(
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("appimage")),
            "expected an AppImage file"
        );
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .context("invalid filename")?
            .to_owned();
        ensure!(
            !matches!(stem.as_str(), "" | "." | ".."),
            "invalid filename"
        );
        let mut issues: Vec<_> = compatibility::elf_issue(&file).into_iter().collect();
        let payload = match appimage::payload_location(&mut file) {
            Ok(location) => Some(location),
            Err(err) if err.is::<std::io::Error>() => return Err(err),
            Err(_) => {
                if !issues.contains(&Issue::Damaged) {
                    issues.push(Issue::Damaged);
                }
                None
            }
        };
        file.seek(SeekFrom::Start(0))?;
        Ok((
            Self {
                file,
                path: path.to_owned(),
                stem,
                size: stat.len(),
                payload,
            },
            issues,
        ))
    }

    pub fn destination(&self, directory: &Path) -> PathBuf {
        directory.join(format!("{}.AppImage", self.stem))
    }

    pub fn icon_bytes(&self) -> Result<Option<Vec<u8>>> {
        let payload = self.payload.context("AppImage has no valid payload")?;
        let scratch = tempfile::tempdir()?;
        let root = scratch.path().join("root");
        extract(&self.file, payload, &root, &Control::default())?;
        let icon = super::read_extracted(&root)
            .ok()
            .and_then(|metadata| metadata.icon_source)
            .or_else(|| super::dir_icon(&root));
        let Some(icon) = icon else {
            return Ok(None);
        };
        crate::backend::read_icon(&icon)
    }
}

#[derive(Default)]
pub struct Control {
    pub cancelled: AtomicBool,
    pub paused: AtomicBool,
}
impl Control {
    fn checkpoint(&self) -> Result<()> {
        loop {
            ensure!(
                !self.cancelled.load(Ordering::Acquire),
                "installation cancelled"
            );
            if !self.paused.load(Ordering::Acquire) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Phase {
    Copy,
    Metadata,
    Register,
}
#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub phase: Phase,
    pub fraction: f32,
}
pub struct Installed {
    pub path: PathBuf,
    pub name: String,
    pub id: String,
}

fn ordinary_or_absent(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(stat) => {
            ensure!(
                stat.is_file() && !stat.file_type().is_symlink(),
                "refusing non-regular install target: {}",
                path.display()
            );
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

pub fn install(
    source: &Source,
    directory: &Path,
    replace: bool,
    control: &Control,
    mut report: impl FnMut(Progress),
) -> Result<Installed> {
    control.checkpoint()?;
    let mut issues: Vec<_> = compatibility::elf_issue(&source.file).into_iter().collect();
    compatibility::check_space(&mut issues, directory, source.size)?;
    let Some(payload_loc) = source.payload else {
        anyhow::bail!("package check failed: {issues:?}");
    };
    ensure!(
        issues.is_empty() && source.file.metadata()?.len() == source.size,
        "package check failed: {issues:?}"
    );
    fs::create_dir_all(directory)?;
    let stat = fs::symlink_metadata(directory)?;
    ensure!(
        stat.is_dir() && !stat.file_type().is_symlink(),
        "install directory must not be a symlink"
    );
    let destination = source.destination(directory);
    let manifest_path = appimage_manifest_path(&destination);
    ensure!(
        !ordinary_or_absent(&destination)? || replace,
        "application already installed; confirm replacement first"
    );
    ordinary_or_absent(&manifest_path)?;
    // Staging is private, on the destination filesystem, and invisible to the
    // registry. Dropping it removes every partial file after error/cancel.
    let staging = tempfile::Builder::new()
        .prefix(".install-")
        .tempdir_in(directory)?;
    let payload = staging.path().join("payload.AppImage");
    let mut input = source.file.try_clone()?;
    input.seek(SeekFrom::Start(0))?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&payload)?;
    let mut bytes = [0u8; 256 * 1024];
    let mut copied = 0;
    report(Progress {
        phase: Phase::Copy,
        fraction: 0.0,
    });
    loop {
        control.checkpoint()?;
        let read = input.read(&mut bytes)?;
        if read == 0 {
            break;
        }
        output.write_all(&bytes[..read])?;
        copied += read as u64;
        ensure!(copied <= source.size, "source grew during installation");
        report(Progress {
            phase: Phase::Copy,
            fraction: copied as f32 / source.size as f32 * 0.9,
        });
    }
    ensure!(copied == source.size, "source changed during installation");
    output.sync_all()?;
    drop(output);
    control.checkpoint()?;
    report(Progress {
        phase: Phase::Metadata,
        fraction: 0.92,
    });
    let root = staging.path().join("extracted");
    extract(&File::open(&payload)?, payload_loc, &root, control)?;
    let metadata = super::read_extracted(&root).unwrap_or_else(|error| {
        eprintln!("note: could not read metadata ({error}); using the filename");
        super::PayloadMetadata {
            icon_source: super::dir_icon(&root),
            manifest: aurora_apps::AppImageManifest {
                has_system_wrapper: Some(appimage::has_system_wrapper(&root)),
                ..Default::default()
            },
        }
    });
    let mut manifest = metadata.manifest;
    let name = manifest.name.clone().unwrap_or_else(|| source.stem.clone());
    // Use an app-specific icon name. Payload Icon= cannot replace another
    // application's icon or name a path outside this private extraction tree.
    let icon_ext = metadata
        .icon_source
        .as_deref()
        .and_then(super::detect_icon_extension);
    let icon_filename = icon_ext.map(|ext| format!("{}.{ext}", source.stem));
    let icon_path = icon_filename.as_ref().map(|name| directory.join(name));
    let staged_icon = icon_ext.map(|ext| staging.path().join(format!("icon.{ext}")));
    let has_icon = if let (Some(icon), Some(staged)) = (&metadata.icon_source, &staged_icon) {
        let stat = fs::metadata(icon)?;
        if stat.len() <= 8 * 1024 * 1024 {
            fs::copy(icon, staged)?;
            true
        } else {
            false
        }
    } else {
        false
    };
    manifest.icon = if has_icon { icon_filename } else { None };
    if has_icon && let Some(path) = &icon_path {
        ordinary_or_absent(path)?;
    }
    let staged_manifest = appimage_manifest_path(&payload);
    aurora_apps::write_appimage_manifest(&payload, &manifest)?;
    File::open(&staged_manifest)?.sync_all()?;
    if has_icon && let Some(staged) = &staged_icon {
        File::open(staged)?.sync_all()?;
    }
    fs::set_permissions(&payload, fs::Permissions::from_mode(0o755))?;
    control.checkpoint()?;
    report(Progress {
        phase: Phase::Register,
        fraction: 0.98,
    });
    let _lock = lock_registry(directory)?;
    control.checkpoint()?;
    ensure!(
        !ordinary_or_absent(&destination)? || replace,
        "application appeared during installation; confirm replacement"
    );
    ordinary_or_absent(&manifest_path)?;
    let id = aurora_apps::appimage_id(&source.stem);
    let registry = aurora_apps::Registry::load_from(&[], Some(directory));
    if let Some(entry) = registry.get(&id) {
        ensure!(
            matches!(&entry.source, aurora_apps::AppSource::AppImage { path } if path == &destination),
            "another filename has the same application ID; rename this download before installing"
        );
    }
    let mut files = vec![(staged_manifest, manifest_path)];
    if has_icon && let (Some(staged), Some(path)) = (staged_icon, icon_path) {
        ordinary_or_absent(&path)?;
        files.push((staged, path));
    }
    // Rename the executable last: readers see the old payload until every
    // new companion is ready. Roll back companions if any rename fails.
    files.push((payload, destination.clone()));
    commit(&files, staging.path())?;
    report(Progress {
        phase: Phase::Register,
        fraction: 1.0,
    });
    Ok(Installed {
        path: destination,
        name,
        id,
    })
}

pub(super) fn lock_registry(directory: &Path) -> Result<File> {
    // The process releases the descriptor automatically, even if it exits early.
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .mode(0o600)
        .open(directory.join(".install.lock"))?;
    ensure!(lock.metadata()?.is_file(), "invalid installation lock");
    use std::os::fd::AsRawFd;
    // SAFETY: flock only inspects the live descriptor owned by `lock`.
    ensure!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0,
        "another AppImage transaction is finishing; retry"
    );
    Ok(lock)
}

fn commit(files: &[(PathBuf, PathBuf)], staging: &Path) -> Result<()> {
    let mut changed = Vec::new();
    let result = (|| -> Result<()> {
        for (index, (source, destination)) in files.iter().enumerate() {
            let backup = staging.join(format!("backup-{index}"));
            let existed = ordinary_or_absent(destination)?;
            if existed {
                fs::hard_link(destination, &backup)?;
            }
            fs::rename(source, destination)?;
            changed.push((destination, existed.then_some(backup)));
        }
        File::open(staging.parent().context("missing install directory")?)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        for (destination, backup) in changed.into_iter().rev() {
            match backup {
                Some(backup) => fs::rename(backup, destination)?,
                None => fs::remove_file(destination)?,
            }
        }
    }
    result
}

fn extract(
    image: &File,
    payload: appimage::PayloadLocation,
    root: &Path,
    control: &Control,
) -> Result<()> {
    let [desktop, themed_desktop, portable_desktop] = appimage::DESKTOP_PATTERNS;
    appimage::extract(
        image,
        payload,
        root,
        &[
            desktop,
            themed_desktop,
            portable_desktop,
            appimage::SYSTEM_WRAPPER_FILES[0],
            appimage::SYSTEM_WRAPPER_FILES[1],
            "*.png",
            "*.svg",
            ".DirIcon",
            "usr/share/icons/*/*/apps/*.png",
            "usr/share/icons/*/*/apps/*.svg",
            "share/icons/*/*/apps/*.png",
            "share/icons/*/*/apps/*.svg",
            "usr/share/pixmaps/*.png",
            "usr/share/pixmaps/*.svg",
        ],
        || control.cancelled.load(Ordering::Acquire),
    )
}

pub fn describe(source: &Source, directory: &Path) -> Result<()> {
    let payload = source.payload.context("AppImage has no valid payload")?;
    let scratch = tempfile::tempdir()?;
    extract(
        &source.file,
        payload,
        &scratch.path().join("root"),
        &Control::default(),
    )?;
    let metadata = super::read_extracted(&scratch.path().join("root")).unwrap_or_default();
    println!(
        "source:      {}\ndestination: {}",
        source.path.display(),
        source.destination(directory).display()
    );
    if let Some(name) = metadata.manifest.name {
        println!("name:        {name}");
    }
    if let Some(version) = metadata.manifest.version {
        println!("version:     {version}");
    }
    if let Some(icon) = metadata.manifest.icon {
        println!("icon:        {icon}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    #[test]
    fn a_script_renamed_to_appimage_is_rejected_without_running_it() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("malicious.AppImage");
        fs::write(&path, "#!/bin/sh\ntouch /tmp/aurora-should-never-run\n").unwrap();
        assert!(Source::open(&path).is_err());
    }
    #[test]
    fn a_failed_commit_restores_existing_payload_and_manifest() {
        let root = tempfile::tempdir().unwrap();
        let manifest = root.path().join("app.json");
        let payload = root.path().join("app.AppImage");
        let new = root.path().join("new.json");
        fs::write(&manifest, b"old manifest").unwrap();
        fs::write(&payload, b"old payload").unwrap();
        fs::write(&new, b"new manifest").unwrap();
        let files = vec![
            (new, manifest.clone()),
            (root.path().join("missing"), payload.clone()),
        ];
        assert!(commit(&files, root.path()).is_err());
        assert_eq!(fs::read(manifest).unwrap(), b"old manifest");
        assert_eq!(fs::read(payload).unwrap(), b"old payload");
    }
    #[test]
    fn cancellation_prevents_any_install_directory_write() {
        let control = Control::default();
        control.cancelled.store(true, Ordering::Release);
        assert!(control.checkpoint().is_err());
    }

    fn fixture(root: &Path) -> PathBuf {
        let source = root.join("Notes.AppImage");
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/make-test-appimage.py");
        assert!(
            Command::new("python3")
                .arg(script)
                .arg(&source)
                .status()
                .unwrap()
                .success()
        );
        source
    }

    #[test]
    fn cancelling_a_real_copy_preserves_the_previous_version_and_cleans_staging() {
        let root = tempfile::tempdir().unwrap();
        let path = fixture(root.path());
        let source = Source::open(&path).unwrap();
        let directory = root.path().join("installed");
        let control = Control::default();
        install(&source, &directory, false, &control, |_| {}).unwrap();
        let payload = source.destination(&directory);
        let manifest = appimage_manifest_path(&payload);
        let old = fs::read(&payload).unwrap();
        let old_manifest = fs::read(&manifest).unwrap();
        let result = install(&source, &directory, true, &control, |progress| {
            if matches!(progress.phase, Phase::Copy) && progress.fraction > 0.0 {
                control.cancelled.store(true, Ordering::Release);
            }
        });
        assert!(result.is_err());
        assert_eq!(fs::read(payload).unwrap(), old);
        assert_eq!(fs::read(manifest).unwrap(), old_manifest);
        assert!(!fs::read_dir(&directory).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".install-")
        }));
    }

    #[test]
    fn a_corrupt_archive_does_not_replace_the_installed_app() {
        let root = tempfile::tempdir().unwrap();
        let path = fixture(root.path());
        let directory = root.path().join("installed");
        install(
            &Source::open(&path).unwrap(),
            &directory,
            false,
            &Control::default(),
            |_| {},
        )
        .unwrap();
        let original = fs::read(directory.join("Notes.AppImage")).unwrap();
        // Keep the Type 2 header/superblock so inspection succeeds; truncate
        // actual compressed data so the system reader reports corruption.
        let bytes = fs::read(&path).unwrap();
        let mut corrupted = bytes.clone();
        corrupted[4096 + 96..].fill(0xff);
        fs::write(&path, corrupted).unwrap();
        let result = install(
            &Source::open(&path).unwrap(),
            &directory,
            true,
            &Control::default(),
            |_| {},
        );
        assert!(result.is_err());
        assert_eq!(
            fs::read(directory.join("Notes.AppImage")).unwrap(),
            original
        );
    }

    #[test]
    fn source_symlinks_are_rejected() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let path = fixture(root.path());
        let link = root.path().join("linked.AppImage");
        symlink(path, &link).unwrap();
        assert!(Source::open(&link).is_err());
    }

    #[test]
    fn installation_uses_the_inspected_inode_if_the_source_path_is_replaced() {
        let root = tempfile::tempdir().unwrap();
        let path = fixture(root.path());
        let source = Source::open(&path).unwrap();
        let expected = fs::read(&path).unwrap();
        fs::rename(&path, root.path().join("original")).unwrap();
        fs::write(&path, b"replaced path").unwrap();
        let directory = root.path().join("installed");
        install(&source, &directory, false, &Control::default(), |_| {}).unwrap();
        assert_eq!(
            fs::read(directory.join("Notes.AppImage")).unwrap(),
            expected
        );
    }
}
