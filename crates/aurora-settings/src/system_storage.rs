use std::{
    env,
    ffi::{CString, OsString},
    fs,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};

pub struct Entry {
    pub name: String,
    pub mountpoint: String,
    pub filesystem: String,
    pub total: u64,
    pub available: u64,
}

struct Mount {
    device: String,
    source: String,
    filesystem: String,
    mountpoint: PathBuf,
}

pub fn read() -> Result<Vec<Entry>> {
    let data = fs::read_to_string("/proc/self/mountinfo").context("reading mounted filesystems")?;
    // Fedora's immutable image mounts the actual account directory below
    // /var. Resolve that symlink before selecting the closest mount.
    let home = env::var_os("HOME").and_then(|path| fs::canonicalize(path).ok());
    let mounts = parse_mounts(&data);
    volumes(&mounts, home.as_deref(), capacity)
}

fn volumes(
    mounts: &[Mount],
    home: Option<&Path>,
    measure: impl Fn(&Path) -> Result<(u64, u64)>,
) -> Result<Vec<Entry>> {
    let mut selected = selected_mounts(mounts, home);
    ensure!(
        selected
            .first()
            .is_some_and(|m| m.mountpoint == Path::new("/")),
        "the root filesystem is not visible"
    );
    let root = selected[0];
    let mut stats = measure(&root.mountpoint)?;
    // composefs reports zero blocks for the immutable view. /sysroot is
    // the real OSTree allocation pool, often also mounted under /var.
    if stats.0 == 0 {
        selected.remove(0);
        for path in ["/sysroot", "/var"] {
            if let Some(backing) = mounts
                .iter()
                .rev()
                .find(|m| m.mountpoint == Path::new(path) && persistent(m))
                && let Ok(size) = measure(&backing.mountpoint)
                && size.0 > 0
            {
                selected.retain(|m| !same_pool(m, backing));
                selected.insert(0, backing);
                stats = size;
                break;
            }
        }
    }
    let mut entries = Vec::new();
    for (index, mount) in selected.into_iter().enumerate() {
        let (total, available) = if index == 0 && stats.0 > 0 {
            stats
        } else {
            measure(&mount.mountpoint)?
        };
        if total == 0 {
            continue;
        }
        entries.push(Entry {
            name: mount.source.clone(),
            mountpoint: mount.mountpoint.to_string_lossy().into_owned(),
            filesystem: mount.filesystem.clone(),
            total,
            available,
        });
    }
    ensure!(!entries.is_empty(), "no measurable filesystem");
    Ok(entries)
}

fn parse_mounts(data: &str) -> Vec<Mount> {
    data.lines()
        .filter_map(|line| {
            let (fields, filesystem_fields) = line.split_once(" - ")?;
            let mut fields = fields.split_ascii_whitespace();
            let device = fields.nth(2)?.to_owned();
            let mountpoint = PathBuf::from(unescape(fields.nth(1)?));
            let mut filesystem_fields = filesystem_fields.split_ascii_whitespace();
            let filesystem = filesystem_fields.next()?.to_owned();
            let source = unescape(filesystem_fields.next()?)
                .to_string_lossy()
                .into_owned();
            Some(Mount {
                device,
                source,
                filesystem,
                mountpoint,
            })
        })
        .collect()
}

fn selected_mounts<'a>(mounts: &'a [Mount], home: Option<&Path>) -> Vec<&'a Mount> {
    let containing = |path: &Path| {
        mounts
            .iter()
            .filter(|mount| path.starts_with(&mount.mountpoint))
            .max_by_key(|mount| mount.mountpoint.components().count())
    };
    let root = containing(Path::new("/"));
    let mut selected = Vec::new();
    if let Some(root) = root {
        selected.push(root);
    }
    if let Some(user) = home.and_then(containing)
        && persistent(user)
        && !selected.iter().any(|mount| same_pool(mount, user))
    {
        selected.push(user);
    }
    selected
}

fn persistent(mount: &Mount) -> bool {
    !matches!(
        mount.filesystem.as_str(),
        "proc" | "sysfs" | "tmpfs" | "devtmpfs" | "overlay" | "squashfs" | "autofs"
    )
}

fn same_pool(a: &Mount, b: &Mount) -> bool {
    // Btrfs subvolumes can have distinct device numbers in one pool.
    a.device == b.device
        || (a.filesystem == "btrfs" && b.filesystem == a.filesystem && a.source == b.source)
}

fn unescape(value: &str) -> OsString {
    let mut output = Vec::new();
    let mut input = value.as_bytes();
    while let Some((&head, tail)) = input.split_first() {
        if let [
            b'\\',
            a @ b'0'..=b'3',
            b @ b'0'..=b'7',
            c @ b'0'..=b'7',
            rest @ ..,
        ] = input
        {
            output.push((a - b'0') * 64 + (b - b'0') * 8 + (c - b'0'));
            input = rest;
        } else {
            output.push(head);
            input = tail;
        }
    }
    OsString::from_vec(output)
}

fn capacity(path: &Path) -> Result<(u64, u64)> {
    let c_path = CString::new(path.as_os_str().as_bytes())?;
    let mut result = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: the path is a NUL-terminated string and statvfs writes only
    // into the result buffer. The result is read after a successful return.
    if unsafe { libc::statvfs(c_path.as_ptr(), result.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("reading free space for {}", path.display()));
    }
    // SAFETY: statvfs succeeded and populated the fields.
    let result = unsafe { result.assume_init() };
    let bytes = if result.f_frsize == 0 {
        result.f_bsize
    } else {
        result.f_frsize
    };
    Ok((
        result.f_blocks.saturating_mul(bytes),
        result.f_bavail.saturating_mul(bytes),
    ))
}

#[cfg(test)]
mod tests;
