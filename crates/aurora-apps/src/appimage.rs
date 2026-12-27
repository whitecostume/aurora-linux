//! Bounded data-only reads of an AppImage's SquashFS metadata.
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileExt, OpenOptionsExt},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};

fn is_valid_squashfs_superblock(block: &[u8], file_len: u64, offset: u64) -> bool {
    if block.len() < 96 || &block[0..4] != b"hsqs" {
        return false;
    }
    let inodes = u32::from_le_bytes(block[4..8].try_into().unwrap());
    let block_size = u32::from_le_bytes(block[12..16].try_into().unwrap());
    let compression = u16::from_le_bytes(block[20..22].try_into().unwrap());
    let block_log = u16::from_le_bytes(block[22..24].try_into().unwrap());
    let major = u16::from_le_bytes(block[28..30].try_into().unwrap());
    let minor = u16::from_le_bytes(block[30..32].try_into().unwrap());
    let used = u64::from_le_bytes(block[40..48].try_into().unwrap());
    major == 4
        && minor == 0
        && (1..=6).contains(&compression)
        && (12..=20).contains(&block_log)
        && block_size == (1u32 << block_log)
        && inodes > 0
        && used >= 96
        && used <= file_len.saturating_sub(offset)
}

/// Compute the byte size of an ELF binary from its section header table
/// (`e_shoff + e_shentsize * e_shnum`), matching the AppImage Type 2 spec.
fn elf_end_offset(header: &[u8]) -> Option<u64> {
    if header.len() < 64 || &header[0..4] != b"\x7fELF" {
        return None;
    }
    let le = match header[5] {
        1 => true,
        2 => false,
        _ => return None,
    };
    let read_u16 = |off: usize| -> u16 {
        let bytes: [u8; 2] = header[off..off + 2].try_into().unwrap();
        if le {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        }
    };
    let read_u32 = |off: usize| -> u32 {
        let bytes: [u8; 4] = header[off..off + 4].try_into().unwrap();
        if le {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        }
    };
    let read_u64 = |off: usize| -> u64 {
        let bytes: [u8; 8] = header[off..off + 8].try_into().unwrap();
        if le {
            u64::from_le_bytes(bytes)
        } else {
            u64::from_be_bytes(bytes)
        }
    };
    let (shoff, shentsize, shnum) = match header[4] {
        2 => (
            read_u64(40),
            u64::from(read_u16(58)),
            u64::from(read_u16(60)),
        ),
        1 => (
            u64::from(read_u32(32)),
            u64::from(read_u16(46)),
            u64::from(read_u16(48)),
        ),
        _ => return None,
    };
    if shoff == 0 || shentsize == 0 || shnum == 0 {
        return None;
    }
    shoff.checked_add(shentsize.checked_mul(shnum)?)
}

pub fn squashfs_offset(file: &mut File) -> Result<usize> {
    let len = file.metadata()?.len();
    // The runtime is normally under a few MiB. Bound inspection even for
    // a malformed multi-gigabyte download; never execute its ELF header.
    let mut header = Vec::new();
    file.take(16 * 1024 * 1024).read_to_end(&mut header)?;
    ensure!(
        header.starts_with(b"\x7fELF") && header.get(8..11) == Some(b"AI\x02"),
        "not a Type 2 AppImage"
    );
    // Per the AppImage Type 2 spec, the SquashFS payload immediately follows
    // the ELF section table. Checking this offset first skips false-positive
    // `hsqs` byte sequences embedded inside modern static runtimes.
    if let Some(elf_end) = elf_end_offset(&header)
        && elf_end.saturating_add(96) <= len
    {
        let mut block = [0u8; 96];
        if file.read_exact_at(&mut block, elf_end).is_ok()
            && is_valid_squashfs_superblock(&block, len, elf_end)
        {
            return usize::try_from(elf_end).context("AppImage SquashFS offset exceeds usize");
        }
    }
    header
        .windows(4)
        .enumerate()
        .find_map(|(at, magic)| {
            if magic != b"hsqs" {
                return None;
            }
            let block = header.get(at..at + 96)?;
            is_valid_squashfs_superblock(block, len, at as u64).then_some(at)
        })
        .context("no valid SquashFS payload in AppImage")
}

pub fn inside_payload(root: &Path, path: &Path) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    let path = path.canonicalize().ok()?;
    (path.starts_with(root) && path.is_file()).then_some(path)
}

pub const DESKTOP_PATTERNS: [&str; 3] = [
    "*.desktop",
    "usr/share/applications/*.desktop",
    "share/applications/*.desktop",
];

pub fn read_desktop(root: &Path) -> Result<String> {
    read_desktop_with_id(root).map(|(_, text)| text)
}

/// Read the primary `.desktop` file from an extracted AppImage root and return
/// both its desktop file stem (for example `org.kde.kdenlive`) and its text.
pub fn read_desktop_with_id(root: &Path) -> Result<(Option<String>, String)> {
    // Desktop files live in `<root>/`, `<root>/usr/share/applications/`, or
    // `<root>/share/applications/` (used by portable AppDirs like Audacity 4 /
    // MuseScore 4).
    let mut candidates = Vec::new();
    for directory in [
        root.to_path_buf(),
        root.join("usr/share/applications"),
        root.join("share/applications"),
    ] {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) == Some("desktop")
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
    let stem = desktop
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Ok((stem, fs::read_to_string(desktop)?))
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

fn glob_segment_matches(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_p = Some(pi);
            pi += 1;
            star_t = ti;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

fn path_matches_pattern(rel_path: &str, pattern: &str) -> bool {
    let path_parts: Vec<&str> = rel_path.split('/').collect();
    let pat_parts: Vec<&str> = pattern.split('/').collect();
    if path_parts.len() != pat_parts.len() {
        return false;
    }
    path_parts
        .iter()
        .zip(pat_parts.iter())
        .all(|(seg, pat)| glob_segment_matches(pat, seg))
}

fn configure_unsquashfs_limits(command: &mut Command, fd: i32) {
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
}

fn run_unsquashfs_bounded(
    command: &mut Command,
    cancelled: &impl Fn() -> bool,
    capture_stdout: bool,
) -> Result<Vec<u8>> {
    if capture_stdout {
        command.stdout(Stdio::piped());
    } else {
        command.stdout(Stdio::null());
    }
    command.stdin(Stdio::null()).stderr(Stdio::null());
    let mut child = command
        .spawn()
        .context("cannot start AppImage data reader (unsquashfs)")?;
    let stdout_handle = capture_stdout.then(|| {
        let mut reader = child.stdout.take().expect("piped stdout");
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = reader.by_ref().take(8 * 1024 * 1024).read_to_end(&mut buf);
            buf
        })
    });
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if cancelled() || Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("AppImage metadata reading cancelled or timed out");
        }
        if let Some(status) = child.try_wait()? {
            let out = stdout_handle
                .and_then(|h| h.join().ok())
                .unwrap_or_default();
            ensure!(
                status.success(),
                "cannot read AppImage payload (corrupt or unsupported SquashFS)"
            );
            return Ok(out);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn extract(
    image: &File,
    offset: usize,
    root: &Path,
    patterns: &[&str],
    cancelled: impl Fn() -> bool,
) -> Result<()> {
    // unsquashfs parses data; the downloaded ELF/runtime is never executed.
    // First list entries and filter in Rust rather than passing globs to
    // unsquashfs: squashfs-tools 4.6.1 hits a tcache double-free when its
    // internal wildcard matcher scans certain Type 2 archives (e.g. Audacity 4,
    // MuseScore 4). Extracting exact pre-validated paths also bounds the work.
    let fd = image.as_raw_fd();
    let mut list_cmd = Command::new("unsquashfs");
    list_cmd
        .args(["-no-progress", "-o"])
        .arg(offset.to_string())
        .arg("-l")
        .arg(format!("/proc/self/fd/{fd}"));
    configure_unsquashfs_limits(&mut list_cmd, fd);
    let listing = run_unsquashfs_bounded(&mut list_cmd, &cancelled, true)?;

    let mut matched = Vec::new();
    for line in String::from_utf8_lossy(&listing).lines() {
        let Some(rel) = line.strip_prefix("squashfs-root/") else {
            continue;
        };
        if rel.is_empty()
            || rel.starts_with('/')
            || rel.split('/').any(|seg| seg.is_empty() || seg == "..")
            || rel.split('/').count() > 8
        {
            continue;
        }
        if patterns.iter().any(|pat| path_matches_pattern(rel, pat)) {
            matched.push(rel.to_owned());
            if matched.len() >= 128 {
                break;
            }
        }
    }
    if matched.is_empty() {
        fs::create_dir_all(root)?;
        return Ok(());
    }

    let mut command = Command::new("unsquashfs");
    command
        .args([
            "-no-progress",
            "-no-xattrs",
            "-no-wildcards",
            "-processors",
            "1",
            "-data-queue",
            "8",
            "-frag-queue",
            "8",
            "-d",
        ])
        .arg(root)
        .arg("-o")
        .arg(offset.to_string())
        .arg(format!("/proc/self/fd/{fd}"))
        .args(&matched);
    configure_unsquashfs_limits(&mut command, fd);
    let _ = run_unsquashfs_bounded(&mut command, &cancelled, false)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_valid_sqfs_superblock(bytes_used: u64) -> [u8; 96] {
        let mut block = [0u8; 96];
        block[0..4].copy_from_slice(b"hsqs");
        block[4..8].copy_from_slice(&42u32.to_le_bytes()); // inodes
        block[12..16].copy_from_slice(&(131072u32).to_le_bytes()); // block_size = 1<<17
        block[20..22].copy_from_slice(&4u16.to_le_bytes()); // xz
        block[22..24].copy_from_slice(&17u16.to_le_bytes()); // block_log
        block[28..30].copy_from_slice(&4u16.to_le_bytes()); // major
        block[30..32].copy_from_slice(&0u16.to_le_bytes()); // minor
        block[40..48].copy_from_slice(&bytes_used.to_le_bytes());
        block
    }

    #[test]
    fn squashfs_offset_skips_false_positive_hsqs_inside_elf_runtime() {
        let mut file = tempfile::tempfile().unwrap();
        let elf_size: usize = 4096;
        let mut data = vec![0u8; elf_size];
        // Type 2 64-bit LE ELF header whose section table ends at `elf_size`.
        data[0..4].copy_from_slice(b"\x7fELF");
        data[4] = 2; // 64-bit
        data[5] = 1; // LE
        data[6] = 1; // version
        data[8..11].copy_from_slice(b"AI\x02");
        data[40..48].copy_from_slice(&((elf_size - 64) as u64).to_le_bytes()); // e_shoff
        data[58..60].copy_from_slice(&64u16.to_le_bytes()); // e_shentsize
        data[60..62].copy_from_slice(&1u16.to_le_bytes()); // e_shnum

        // Plant a decoy `hsqs` inside the ELF runtime that passes the old
        // weak `major == 4 && used >= 96` check (as seen in type2-runtime).
        let decoy = 512;
        data[decoy..decoy + 4].copy_from_slice(b"hsqs");
        data[decoy + 28..decoy + 30].copy_from_slice(&4u16.to_le_bytes());
        data[decoy + 40..decoy + 48].copy_from_slice(&1024u64.to_le_bytes());

        // Real SquashFS superblock at `elf_size`.
        let mut payload = vec![0u8; 512];
        payload[0..96].copy_from_slice(&make_valid_sqfs_superblock(512));
        data.extend_from_slice(&payload);

        file.write_all(&data).unwrap();
        file.sync_all().unwrap();
        let mut reader = file.try_clone().unwrap();
        use std::io::Seek;
        reader.seek(std::io::SeekFrom::Start(0)).unwrap();
        assert_eq!(squashfs_offset(&mut reader).unwrap(), elf_size);
    }

    #[test]
    fn metadata_path_matcher_filters_exact_depth_and_globs() {
        assert!(path_matches_pattern("foo.desktop", "*.desktop"));
        assert!(!path_matches_pattern("a/foo.desktop", "*.desktop"));
        assert!(path_matches_pattern(
            "usr/share/icons/hicolor/256x256/apps/app.png",
            "usr/share/icons/*/*/apps/*.png"
        ));
        assert!(path_matches_pattern(".DirIcon", ".DirIcon"));
        assert!(!path_matches_pattern(
            "usr/share/icons/hicolor/256x256/apps/app.xpm",
            "usr/share/icons/*/*/apps/*.png"
        ));
    }
}
