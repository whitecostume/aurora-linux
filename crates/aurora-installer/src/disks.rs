//! Install-target checks shared by the kiosk and the privileged script.

use std::{
    collections::HashSet,
    fs,
    os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub model: String,
    pub removable: bool,
    /// Changes if the kernel reuses this name after the disk is unplugged.
    pub sequence: Option<u64>,
}

pub fn ignored_block_name(name: &str) -> bool {
    ["loop", "ram", "zram", "dm-", "sr", "md", "fd"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || (name.starts_with("mmcblk") && (name.contains("boot") || name.ends_with("rpmb")))
}

fn attribute(path: &Path, name: &str) -> Option<u64> {
    fs::read_to_string(path.join(name))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn block_entry(sysfs: &Path, device: &str) -> Option<PathBuf> {
    fs::canonicalize(sysfs.join("dev/block").join(device)).ok()
}

fn device_number(metadata: &fs::Metadata) -> String {
    let dev = metadata.rdev();
    format!("{}:{}", libc::major(dev), libc::minor(dev))
}

fn add_active_device(sysfs: &Path, active: &mut HashSet<String>, path: &str) {
    if !path.starts_with("/dev/") {
        return;
    }
    // The kernel escapes spaces and backslashes in the proc files.
    let path = path
        .replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\");
    if let Ok(metadata) = fs::metadata(&path)
        && metadata.file_type().is_block_device()
        && let Some(block) = block_entry(sysfs, &device_number(&metadata))
        && let Some(name) = block.file_name().and_then(|name| name.to_str())
    {
        active.insert(name.to_string());
    } else if let Some(name) = path.strip_prefix("/dev/")
        && !name.contains('/')
    {
        // Plain kernel paths are also useful in enumeration fixtures without
        // actual device nodes.
        active.insert(name.to_string());
    }
}

fn active_devices(
    sysfs: &Path,
    mounts: &Path,
    mountinfo: Option<&Path>,
    swaps: &Path,
) -> Result<HashSet<String>> {
    let mut active = HashSet::new();
    let mounts = fs::read_to_string(mounts).context("reading mounted filesystems")?;
    for source in mounts
        .lines()
        .filter_map(|line| line.split_whitespace().next())
    {
        add_active_device(sysfs, &mut active, source);
    }
    if let Some(path) = mountinfo {
        // The device number catches mounts whose source alias was removed.
        // File systems with synthetic device numbers still need the source.
        let mountinfo = fs::read_to_string(path).context("reading mount device numbers")?;
        for line in mountinfo.lines() {
            if let Some(number) = line.split_whitespace().nth(2)
                && let Some(block) = block_entry(sysfs, number)
                && let Some(name) = block.file_name().and_then(|name| name.to_str())
            {
                active.insert(name.to_string());
            }
        }
    }
    let swaps = fs::read_to_string(swaps).context("reading active swap devices")?;
    for source in swaps
        .lines()
        .skip(1)
        .filter_map(|line| line.split_whitespace().next())
    {
        add_active_device(sysfs, &mut active, source);
    }
    // A mounted multi-device Btrfs lists only one source in /proc/mounts.
    let btrfs = match fs::read_dir(sysfs.join("fs/btrfs")) {
        Ok(entries) => Some(entries),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).context("reading Btrfs devices"),
    };
    for filesystem in btrfs.into_iter().flatten() {
        let devices = filesystem?.path().join("devices");
        if devices.is_dir() {
            for entry in fs::read_dir(devices)? {
                if let Some(name) = entry?.file_name().to_str() {
                    active.insert(name.to_string());
                }
            }
        }
    }
    Ok(active)
}

fn in_use(path: &Path, active: &HashSet<String>) -> Result<bool> {
    if path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| active.contains(name))
    {
        return Ok(true);
    }
    // Device mapper and RAID may bind a disk even if no filesystem on
    // the mapped device is currently mounted.
    match fs::read_dir(path.join("holders")) {
        Ok(mut holders) => Ok(holders.next().transpose()?.is_some()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("checking holders of {}", path.display())),
    }
}

fn has_active_partition(path: &Path, active: &HashSet<String>) -> Result<bool> {
    for entry in fs::read_dir(path)? {
        let part = entry?.path();
        if part.join("partition").is_file() && in_use(&part, active)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn disks(
    sysfs: &Path,
    mounts: &Path,
    mountinfo: Option<&Path>,
    swaps: &Path,
) -> Result<Vec<Disk>> {
    let block = sysfs.join("block");
    let entries = fs::read_dir(&block).with_context(|| format!("reading {}", block.display()))?;
    let active = active_devices(sysfs, mounts, mountinfo, swaps)?;
    let mut disks = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if ignored_block_name(&name)
            || attribute(&path, "ro") != Some(0)
            || in_use(&path, &active)?
            || has_active_partition(&path, &active)?
        {
            continue;
        }
        // The sysfs value is in 512-byte sectors regardless of block size.
        let size = attribute(&path, "size")
            .and_then(|sectors| sectors.checked_mul(512))
            .unwrap_or(0);
        if size == 0 {
            continue;
        }
        disks.push(Disk {
            path: format!("/dev/{name}"),
            name,
            size,
            model: fs::read_to_string(path.join("device/model"))
                .map(|value| value.trim().to_string())
                .unwrap_or_default(),
            removable: attribute(&path, "removable") == Some(1),
            sequence: attribute(&path, "diskseq"),
        });
    }
    disks.sort_by(|a, b| {
        a.removable
            .cmp(&b.removable)
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(disks)
}

pub fn system_disks() -> Result<Vec<Disk>> {
    disks(
        Path::new("/sys"),
        Path::new("/proc/mounts"),
        Some(Path::new("/proc/self/mountinfo")),
        Path::new("/proc/swaps"),
    )
}

fn check_sequence(disk: &Disk, expected: Option<u64>) -> Result<()> {
    if let Some(expected) = expected {
        ensure!(
            disk.sequence == Some(expected),
            "The selected disk changed. Boot the installer again and confirm the new device."
        );
    }
    Ok(())
}

pub fn check_target(
    target: &Path,
    expected_sequence: Option<u64>,
    minimum_size: u64,
) -> Result<String> {
    let metadata = fs::metadata(target).with_context(|| format!("reading {}", target.display()))?;
    ensure!(metadata.file_type().is_block_device(), "not a block device");
    let disk = system_disks()?
        .into_iter()
        .find(|disk| {
            fs::metadata(&disk.path).is_ok_and(|candidate| {
                candidate.file_type().is_block_device() && candidate.rdev() == metadata.rdev()
            })
        })
        .with_context(|| {
            format!(
                "{} is not an available writable whole disk",
                target.display()
            )
        })?;
    check_sequence(&disk, expected_sequence)?;
    ensure!(
        disk.size >= minimum_size,
        "The selected layout requires a disk of at least {} GiB.",
        minimum_size >> 30
    );
    // The kernel also knows about claims outside this mount namespace.
    // Probe without requesting write access and release it before bootc.
    let probe = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_EXCL)
        .open(&disk.path)
        .with_context(|| format!("checking exclusive access to {}", disk.path))?;
    ensure!(
        probe.metadata()?.rdev() == metadata.rdev(),
        "the selected disk changed"
    );
    if let Some(sequence) = disk.sequence {
        let current = attribute(&Path::new("/sys/block").join(&disk.name), "diskseq");
        ensure!(current == Some(sequence), "the selected disk changed");
    }
    Ok(disk.path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reconnected_disk_requires_a_new_confirmation() {
        let disk = Disk {
            name: "sdb".into(),
            path: "/dev/sdb".into(),
            size: 512,
            model: String::new(),
            removable: true,
            sequence: Some(2),
        };
        assert!(check_sequence(&disk, Some(1)).is_err());
        assert!(check_sequence(&disk, Some(2)).is_ok());
    }
}
