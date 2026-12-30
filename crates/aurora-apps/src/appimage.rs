//! Bounded data-only reads of an AppImage's SquashFS or DwarFS metadata.
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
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
use dwarfs::{
    Archive, ArchiveIndex, AsChunks, Inode, InodeKind, archive::Config as DwarfsConfig,
    positioned_io::Slice,
};

const MAX_EXTRACTED_FILES: usize = 128;
const MAX_EXTRACTED_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_EXTRACTED_TOTAL_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PATH_DEPTH: usize = 8;
const MAX_DWARFS_ENTRIES_VISITED: usize = 250_000;
const MAX_SYMLINK_HOPS: usize = 8;

/// Container format carried after the Type 2 ELF runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PayloadKind {
    SquashFs,
    DwarFs,
}

/// Verified payload format and byte offset within a Type 2 AppImage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PayloadLocation {
    pub kind: PayloadKind,
    pub offset: u64,
}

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

fn is_valid_dwarfs_header(block: &[u8], file_len: u64, offset: u64) -> bool {
    if block.len() < 64 || &block[0..6] != b"DWARFS" {
        return false;
    }
    let major = block[6];
    let minor = block[7];
    let section_number = u32::from_le_bytes(block[48..52].try_into().unwrap());
    let section_type = u16::from_le_bytes(block[52..54].try_into().unwrap());
    let compress_algo = u16::from_le_bytes(block[54..56].try_into().unwrap());
    let payload_size = u64::from_le_bytes(block[56..64].try_into().unwrap());
    dwarfs::SUPPORTED_VERSION_RANGE.contains(&(major, minor))
        && section_number == 0
        && section_type <= 10
        && compress_algo <= 6
        && 64u64
            .checked_add(payload_size)
            .is_some_and(|end| end <= file_len.saturating_sub(offset))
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

/// Locate the SquashFS or DwarFS filesystem payload appended to a Type 2
/// AppImage without executing its ELF runtime.
pub fn payload_location(file: &mut File) -> Result<PayloadLocation> {
    let len = file.metadata()?.len();
    // The runtime is normally under a few MiB. Bound inspection even for
    // a malformed multi-gigabyte download; never execute its ELF header.
    let mut header = Vec::new();
    file.take(16 * 1024 * 1024).read_to_end(&mut header)?;
    ensure!(
        header.starts_with(b"\x7fELF") && header.get(8..11) == Some(b"AI\x02"),
        "not a Type 2 AppImage"
    );
    // Per the AppImage Type 2 spec, the filesystem payload immediately follows
    // the ELF section table. Checking this offset first skips false-positive
    // magic strings embedded inside modern static runtimes (type2-runtime,
    // uruntime).
    if let Some(elf_end) = elf_end_offset(&header) {
        if elf_end.saturating_add(96) <= len {
            let mut block = [0u8; 96];
            if file.read_exact_at(&mut block, elf_end).is_ok() {
                if is_valid_squashfs_superblock(&block, len, elf_end) {
                    return Ok(PayloadLocation {
                        kind: PayloadKind::SquashFs,
                        offset: elf_end,
                    });
                }
                if is_valid_dwarfs_header(&block, len, elf_end) {
                    return Ok(PayloadLocation {
                        kind: PayloadKind::DwarFs,
                        offset: elf_end,
                    });
                }
            }
        } else if elf_end.saturating_add(64) <= len {
            let mut block = [0u8; 64];
            if file.read_exact_at(&mut block, elf_end).is_ok()
                && is_valid_dwarfs_header(&block, len, elf_end)
            {
                return Ok(PayloadLocation {
                    kind: PayloadKind::DwarFs,
                    offset: elf_end,
                });
            }
        }
    }
    if let Some(at) = header.windows(4).enumerate().find_map(|(at, magic)| {
        if magic != b"hsqs" {
            return None;
        }
        let block = header.get(at..at + 96)?;
        is_valid_squashfs_superblock(block, len, at as u64).then_some(at as u64)
    }) {
        return Ok(PayloadLocation {
            kind: PayloadKind::SquashFs,
            offset: at,
        });
    }
    if let Some(at) = header.windows(6).enumerate().find_map(|(at, magic)| {
        if magic != b"DWARFS" {
            return None;
        }
        let block = header.get(at..at + 64)?;
        is_valid_dwarfs_header(block, len, at as u64).then_some(at as u64)
    }) {
        return Ok(PayloadLocation {
            kind: PayloadKind::DwarFs,
            offset: at,
        });
    }
    bail!("no valid SquashFS or DwarFS payload in AppImage")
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

pub const SYSTEM_WRAPPER_FILES: [&str; 2] = ["wechat-payload.sha256", "install-apparmor.sh"];

pub fn has_system_wrapper(root: &Path) -> bool {
    SYSTEM_WRAPPER_FILES
        .iter()
        .all(|name| fs::symlink_metadata(root.join(name)).is_ok_and(|metadata| metadata.is_file()))
}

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
    let payload = payload_location(&mut file)?;
    let scratch = tempfile::tempdir()?;
    let root = scratch.path().join("root");
    extract(&file, payload, &root, &DESKTOP_PATTERNS, || false)?;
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

fn dir_could_match_pattern(rel_dir: &str, pattern: &str) -> bool {
    let dir_parts: Vec<&str> = rel_dir.split('/').collect();
    let pat_parts: Vec<&str> = pattern.split('/').collect();
    dir_parts.len() < pat_parts.len()
        && dir_parts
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
    payload: PayloadLocation,
    root: &Path,
    patterns: &[&str],
    cancelled: impl Fn() -> bool,
) -> Result<()> {
    match payload.kind {
        PayloadKind::SquashFs => {
            let offset = usize::try_from(payload.offset)
                .context("AppImage SquashFS offset exceeds usize")?;
            extract_squashfs(image, offset, root, patterns, cancelled)
        }
        PayloadKind::DwarFs => extract_dwarfs(image, payload.offset, root, patterns, cancelled),
    }
}

fn extract_squashfs(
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
            || rel.split('/').count() > MAX_PATH_DEPTH
        {
            continue;
        }
        if patterns.iter().any(|pat| path_matches_pattern(rel, pat)) {
            matched.push(rel.to_owned());
            if matched.len() >= MAX_EXTRACTED_FILES {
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

fn resolve_dwarfs_path<'a>(
    index: &'a ArchiveIndex,
    base_parts: &[String],
    target: &str,
    hops_remaining: usize,
) -> Option<(Inode<'a>, Vec<String>)> {
    if target.is_empty() || target.contains('\0') {
        return None;
    }
    let mut components: Vec<String> = if target.starts_with('/') {
        Vec::new()
    } else {
        base_parts.to_vec()
    };
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                components.pop()?;
            }
            name => components.push(name.to_owned()),
        }
    }
    if components.len() > 32 {
        return None;
    }
    let mut current: Inode<'a> = index.root().into();
    let mut walked: Vec<String> = Vec::new();
    for seg in &components {
        let dir = match current.classify() {
            InodeKind::Directory(dir) => dir,
            _ => return None,
        };
        let entry = dir.get(seg.as_bytes())?;
        let next = entry.inode();
        match next.classify() {
            InodeKind::Symlink(link) => {
                if hops_remaining == 0 {
                    return None;
                }
                let (resolved, resolved_parts) =
                    resolve_dwarfs_path(index, &walked, link.target(), hops_remaining - 1)?;
                current = resolved;
                walked = resolved_parts;
            }
            _ => {
                current = next;
                walked.push(seg.clone());
            }
        }
    }
    Some((current, walked))
}

fn resolve_dwarfs_inode<'a>(
    index: &'a ArchiveIndex,
    parent_parts: &[String],
    inode: Inode<'a>,
) -> Option<Inode<'a>> {
    match inode.classify() {
        InodeKind::Symlink(link) => {
            resolve_dwarfs_path(index, parent_parts, link.target(), MAX_SYMLINK_HOPS - 1)
                .map(|(resolved, _)| resolved)
        }
        _ => Some(inode),
    }
}

struct DwarfsWalkState<'a> {
    index: &'a ArchiveIndex,
    patterns: &'a [&'a str],
    cancelled: &'a dyn Fn() -> bool,
    deadline: Instant,
    visited: usize,
    matched: Vec<(String, dwarfs::File<'a>)>,
}

fn walk_dwarfs_dir<'a>(
    state: &mut DwarfsWalkState<'a>,
    dir: dwarfs::Dir<'a>,
    parts: &mut Vec<String>,
) -> Result<()> {
    if (state.cancelled)() || Instant::now() > state.deadline {
        bail!("AppImage metadata reading cancelled or timed out");
    }
    for entry in dir.entries() {
        state.visited += 1;
        if state.visited > MAX_DWARFS_ENTRIES_VISITED {
            bail!("AppImage metadata directory exceeds traversal limit");
        }
        if state.visited.is_multiple_of(1024)
            && ((state.cancelled)() || Instant::now() > state.deadline)
        {
            bail!("AppImage metadata reading cancelled or timed out");
        }
        let name = entry.name();
        if name.is_empty()
            || matches!(name, "." | "..")
            || name.contains('/')
            || name.contains('\0')
        {
            continue;
        }
        let rel = if parts.is_empty() {
            name.to_owned()
        } else {
            format!("{}/{name}", parts.join("/"))
        };
        let depth = parts.len() + 1;
        if depth > MAX_PATH_DEPTH {
            continue;
        }
        let inode = entry.inode();
        if state.matched.len() < MAX_EXTRACTED_FILES
            && state
                .patterns
                .iter()
                .any(|pat| path_matches_pattern(&rel, pat))
            && let Some(resolved) = resolve_dwarfs_inode(state.index, parts, inode)
            && let InodeKind::File(file) = resolved.classify()
        {
            state.matched.push((rel.clone(), file));
        }
        if depth < MAX_PATH_DEPTH
            && state
                .patterns
                .iter()
                .any(|pat| dir_could_match_pattern(&rel, pat))
            && let Some(resolved) = resolve_dwarfs_inode(state.index, parts, inode)
            && let InodeKind::Directory(subdir) = resolved.classify()
        {
            parts.push(name.to_owned());
            walk_dwarfs_dir(state, subdir, parts)?;
            parts.pop();
        }
    }
    Ok(())
}

fn extract_dwarfs(
    image: &File,
    offset: u64,
    root: &Path,
    patterns: &[&str],
    cancelled: impl Fn() -> bool,
) -> Result<()> {
    // Pure-Rust data-only DwarFS parser; the downloaded ELF runtime is never
    // executed. Wrap the payload in a `positioned_io::Slice` so the archive
    // starts at relative offset 0 (avoiding dwarfs 0.2.1's `new_with_offset`
    // section-index offset mismatch) and strictly bound all memory and output.
    let file_len = image.metadata()?.len();
    let slice_len = file_len
        .checked_sub(offset)
        .context("AppImage DwarFS offset exceeds file size")?;
    let slice = Slice::new(image, offset, Some(slice_len));
    let mut config = DwarfsConfig::default();
    config
        .section_index_size_limit(2 * 1024 * 1024)
        .metadata_schema_size_limit(64 * 1024)
        .metadata_size_limit(32 * 1024 * 1024)
        .block_cache_size_limit(64 * 1024 * 1024);
    let (index, mut archive) = Archive::new_with_config(slice, &config)
        .context("cannot read AppImage payload (corrupt or unsupported DwarFS)")?;

    let deadline = Instant::now() + Duration::from_secs(60);
    let mut state = DwarfsWalkState {
        index: &index,
        patterns,
        cancelled: &cancelled,
        deadline,
        visited: 0,
        matched: Vec::new(),
    };
    let mut parts = Vec::new();
    walk_dwarfs_dir(&mut state, index.root(), &mut parts)?;

    fs::create_dir_all(root)?;
    if state.matched.is_empty() {
        return Ok(());
    }

    // Group reads by first backing DwarFS block so LRU decompression cache hits
    // stay high without keeping large blocks pinned.
    state.matched.sort_by_key(|(rel, file)| {
        (
            file.as_chunks()
                .next()
                .map_or(u32::MAX, |c| c.section_idx()),
            rel.clone(),
        )
    });

    let mut total_written = 0u64;
    for (rel, file) in state.matched {
        if cancelled() || Instant::now() > deadline {
            bail!("AppImage metadata reading cancelled or timed out");
        }
        let expected_size = file.as_chunks().total_size();
        if expected_size > MAX_EXTRACTED_FILE_BYTES
            || total_written.saturating_add(expected_size) > MAX_EXTRACTED_TOTAL_BYTES
        {
            continue;
        }
        let mut reader = file.as_reader(&mut archive);
        let mut buf = Vec::with_capacity(expected_size.min(1024 * 1024) as usize);
        reader
            .by_ref()
            .take(MAX_EXTRACTED_FILE_BYTES + 1)
            .read_to_end(&mut buf)
            .context("cannot read AppImage payload file from DwarFS")?;
        if buf.len() as u64 > MAX_EXTRACTED_FILE_BYTES {
            continue;
        }
        total_written = total_written.saturating_add(buf.len() as u64);
        let destination = root.join(&rel);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(&destination)?;
        out.write_all(&buf)?;
    }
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

    fn make_valid_dwarfs_header(payload_size: u64) -> [u8; 64] {
        let mut block = [0u8; 64];
        block[0..6].copy_from_slice(b"DWARFS");
        block[6] = 2; // major
        block[7] = 5; // minor
        block[48..52].copy_from_slice(&0u32.to_le_bytes()); // section_number = 0
        block[52..54].copy_from_slice(&0u16.to_le_bytes()); // BLOCK
        block[54..56].copy_from_slice(&2u16.to_le_bytes()); // ZSTD
        block[56..64].copy_from_slice(&payload_size.to_le_bytes());
        block
    }

    fn make_type2_elf(elf_size: usize) -> Vec<u8> {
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
        data
    }

    #[test]
    fn payload_location_skips_false_positive_hsqs_inside_elf_runtime() {
        let mut file = tempfile::tempfile().unwrap();
        let elf_size: usize = 4096;
        let mut data = make_type2_elf(elf_size);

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
        assert_eq!(
            payload_location(&mut reader).unwrap(),
            PayloadLocation {
                kind: PayloadKind::SquashFs,
                offset: elf_size as u64,
            }
        );
    }

    #[test]
    fn payload_location_detects_dwarfs_and_skips_env_strings_in_uruntime() {
        let mut file = tempfile::tempfile().unwrap();
        let elf_size: usize = 4096;
        let mut data = make_type2_elf(elf_size);

        // Plant uruntime env-var strings (`DWARFS_BLOCKSIZE`) and a decoy `hsqs`
        // string inside the ELF runtime before `elf_end`.
        let env_str = b"DWARFS_BLOCKSIZE=512K";
        data[800..800 + env_str.len()].copy_from_slice(env_str);
        data[1200..1204].copy_from_slice(b"hsqs");

        // Real DwarFS v2.5 section 0 header at `elf_size`.
        let mut payload = vec![0u8; 256];
        payload[0..64].copy_from_slice(&make_valid_dwarfs_header(192));
        data.extend_from_slice(&payload);

        file.write_all(&data).unwrap();
        file.sync_all().unwrap();
        let mut reader = file.try_clone().unwrap();
        use std::io::Seek;
        reader.seek(std::io::SeekFrom::Start(0)).unwrap();
        assert_eq!(
            payload_location(&mut reader).unwrap(),
            PayloadLocation {
                kind: PayloadKind::DwarFs,
                offset: elf_size as u64,
            }
        );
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
        assert!(dir_could_match_pattern(
            "usr/share/icons",
            "usr/share/icons/*/*/apps/*.png"
        ));
        assert!(dir_could_match_pattern(
            "usr/share/icons/hicolor/256x256/apps",
            "usr/share/icons/*/*/apps/*.png"
        ));
        assert!(!dir_could_match_pattern(
            "usr/lib",
            "usr/share/icons/*/*/apps/*.png"
        ));
        assert!(!dir_could_match_pattern("usr", "*.desktop"));
    }
}
