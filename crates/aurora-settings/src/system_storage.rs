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
mod tests {
    use super::*;

    #[test]
    fn root_and_user_disk_are_selected_without_bind_mount_duplicates() {
        let mounts = parse_mounts(concat!(
            "24 1 8:2 / / rw - xfs /dev/sda2 rw\n",
            "25 24 8:2 /home /var/home rw - xfs /dev/sda2 rw\n",
            "26 25 8:6 / /var/home/Second\\040Disk rw - ext4 /dev/sda6 rw\n",
            "27 25 0:11 / /var/home/volatile rw - tmpfs tmpfs rw\n",
        ));
        assert_eq!(
            selected_mounts(&mounts, Some(Path::new("/var/home/user"))).len(),
            1
        );
        assert_eq!(
            selected_mounts(&mounts, Some(Path::new("/var/home/volatile/user"))).len(),
            1
        );
        let selected = selected_mounts(&mounts, Some(Path::new("/var/home/Second Disk/user")));
        assert_eq!(selected.len(), 2);
        assert_eq!(selected[0].mountpoint, Path::new("/"));
        assert_eq!(selected[1].mountpoint, Path::new("/var/home/Second Disk"));
        assert_eq!(selected[1].filesystem, "ext4");
    }

    #[test]
    fn composefs_counts_backing_storage_once_and_keeps_separate_home() {
        let mounts = parse_mounts(concat!(
            "24 1 0:25 / / ro - overlay composefs ro\n",
            "25 24 8:4 / /sysroot ro - xfs /dev/sda4 ro\n",
            "26 24 8:4 /var /var rw - xfs /dev/sda4 rw\n",
            "27 24 8:5 / /var/home/other rw - ext4 /dev/sda5 rw\n",
        ));
        let measure = |path: &Path| {
            Ok(if path == Path::new("/") {
                (0, 0)
            } else {
                (269, 19)
            })
        };
        let shared = volumes(&mounts, Some(Path::new("/var/home/me")), measure).unwrap();
        assert_eq!(shared.len(), 1);
        assert_eq!(shared[0].mountpoint, "/sysroot");
        assert_eq!((shared[0].total, shared[0].available), (269, 19));
        let separate = volumes(&mounts, Some(Path::new("/var/home/other")), measure).unwrap();
        assert_eq!(separate.len(), 2);
        assert_eq!(separate[1].name, "/dev/sda5");
        let fallback = volumes(&mounts, None, |path| {
            if path == Path::new("/sysroot") {
                anyhow::bail!("inaccessible")
            } else {
                measure(path)
            }
        })
        .unwrap();
        assert_eq!(fallback[0].mountpoint, "/var");
        assert!(volumes(&mounts[..1], None, measure).is_err());
    }

    #[test]
    fn live_root_has_nonzero_capacity() {
        let entries = read().unwrap();
        let root = entries.first().unwrap();
        assert_eq!(root.mountpoint, "/");
        assert!(root.total > 0);
        assert!(root.available <= root.total);
    }

    #[test]
    fn btrfs_subvolumes_share_storage() {
        let mounts = parse_mounts(concat!(
            "24 1 0:25 /root / rw - btrfs /dev/sda2 rw\n",
            "25 24 0:26 /home /home rw - btrfs /dev/sda2 rw\n",
        ));
        assert_eq!(
            selected_mounts(&mounts, Some(Path::new("/home/user"))).len(),
            1
        );
    }
}
