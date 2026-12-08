//! Bounded data-only reads of an AppImage's SquashFS metadata.
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    os::{
        fd::AsRawFd,
        unix::{fs::OpenOptionsExt, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};

pub fn squashfs_offset(file: &mut File) -> Result<usize> {
    let len = file.metadata()?.len();
    // The runtime is normally a few hundred KiB. Bound inspection even for
    // a malformed multi-gigabyte download; never execute its ELF header.
    let mut header = Vec::new();
    file.take(16 * 1024 * 1024).read_to_end(&mut header)?;
    ensure!(
        header.starts_with(b"\x7fELF") && header.get(8..11) == Some(b"AI\x02"),
        "not a Type 2 AppImage"
    );
    header
        .windows(4)
        .enumerate()
        .find_map(|(at, magic)| {
            if magic != b"hsqs" {
                return None;
            }
            let block = header.get(at..at + 96)?;
            let used = u64::from_le_bytes(block[40..48].try_into().ok()?);
            let major = u16::from_le_bytes(block[28..30].try_into().ok()?);
            (major == 4 && used >= 96 && used <= len.saturating_sub(at as u64)).then_some(at)
        })
        .context("no valid SquashFS payload in AppImage")
}

pub fn inside_payload(root: &Path, path: &Path) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    let path = path.canonicalize().ok()?;
    (path.starts_with(root) && path.is_file()).then_some(path)
}

pub const DESKTOP_PATTERNS: [&str; 2] = ["*.desktop", "usr/share/applications/*.desktop"];

pub fn read_desktop(root: &Path) -> Result<String> {
    // Desktop files live in `<root>/` or `<root>/usr/share/applications/`.
    let mut candidates = Vec::new();
    for directory in [root.to_path_buf(), root.join("usr/share/applications")] {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) == Some("desktop")
                && fs::symlink_metadata(&path).is_ok_and(|stat| stat.is_file())
                && inside_payload(root, &path).is_some()
            {
                candidates.push(path);
            }
        }
    }
    candidates.sort();
    let Some(desktop) = candidates.first() else {
        bail!("the AppImage ships no .desktop file");
    };
    anyhow::ensure!(
        fs::metadata(desktop)?.len() <= 256 * 1024,
        "desktop metadata is too large"
    );
    Ok(fs::read_to_string(desktop)?)
}

pub fn app_run_no_sandbox(desktop: &str) -> bool {
    desktop
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "Exec").then(|| {
                let parts = crate::split_exec(value);
                parts
                    .first()
                    .is_some_and(|program| matches!(program.as_str(), "AppRun" | "./AppRun"))
                    && parts.iter().skip(1).any(|arg| arg == "--no-sandbox")
            })
        })
        .unwrap_or_default()
}

pub fn legacy_app_run_no_sandbox(path: &Path) -> Result<bool> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    ensure!(file.metadata()?.is_file(), "AppImage is not a regular file");
    let offset = squashfs_offset(&mut file)?;
    let scratch = tempfile::tempdir()?;
    let root = scratch.path().join("root");
    extract(&file, offset, &root, &DESKTOP_PATTERNS, || false)?;
    Ok(read_desktop(&root).is_ok_and(|desktop| app_run_no_sandbox(&desktop)))
}

pub fn extract(
    image: &File,
    offset: usize,
    root: &Path,
    patterns: &[&str],
    cancelled: impl Fn() -> bool,
) -> Result<()> {
    // unsquashfs parses data; the downloaded ELF/runtime is never executed.
    // Select metadata only, avoiding unpacking the application's binaries.
    let fd = image.as_raw_fd();
    let mut command = Command::new("unsquashfs");
    command
        .args([
            "-no-progress",
            "-no-xattrs",
            "-processors",
            "1",
            "-data-queue",
            "8",
            "-frag-queue",
            "8",
            "-max-depth",
            "8",
            "-d",
        ])
        .arg(root)
        .arg("-o")
        .arg(offset.to_string())
        .arg(format!("/proc/self/fd/{fd}"))
        .args(patterns)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Bound malformed metadata independently of the application's full size.
    // SAFETY: the child callback makes only raw system calls and returns.
    // It does not allocate, log or access shared process state.
    let parent = std::process::id();
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() as u32 != parent {
                return Err(std::io::Error::from_raw_os_error(libc::ECHILD));
            }
            if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            for (resource, limit) in [
                (libc::RLIMIT_FSIZE, 16 * 1024 * 1024),
                (libc::RLIMIT_AS, 512 * 1024 * 1024),
                (libc::RLIMIT_CPU, 30),
            ] {
                let value = libc::rlimit {
                    rlim_cur: limit,
                    rlim_max: limit,
                };
                if libc::setrlimit(resource, &value) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut child = command
        .spawn()
        .context("cannot start AppImage data reader (unsquashfs)")?;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if cancelled() || Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("AppImage metadata reading cancelled or timed out");
        }
        if let Some(status) = child.try_wait()? {
            ensure!(
                status.success(),
                "cannot read AppImage payload (corrupt or unsupported SquashFS)"
            );
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
