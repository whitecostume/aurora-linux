//! Minimal GPU device and sysfs discovery mounts for app sandboxes.
//!
//! `libdrm`, Mesa (EGL/OpenGL/Vulkan/VA-API) and the NVIDIA userspace driver
//! cannot initialize hardware acceleration from `/dev/dri` alone: `libdrm`
//! resolves `/sys/dev/char/<major>:<minor>/device` via `realpath()` and reads
//! the GPU's `uevent`, PCI IDs and `subsystem` symlink under `/sys/devices/`.
//! Exposing the entire host `/sys` would leak DMI serials, MAC addresses, USB
//! topology and unrelated hardware; this module binds only the GPU device
//! nodes and the minimal read-only `/sys` subtrees belonging to present DRM
//! devices.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
    process::Command,
};

/// Companion GPU device paths under `/dev` exposed alongside `/dev/dri` when
/// present (matching Flatpak's `--device=dri` set).
const EXTRA_GPU_DEVICES: &[&str] = &[
    "udmabuf",
    "kfd",
    "nvidiactl",
    "nvidia-modeset",
    "nvidia-uvm",
    "nvidia-uvm-tools",
    "nvidia-caps",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GpuSandboxMounts {
    /// Device nodes or directories to expose with `--dev-bind`.
    pub(crate) dev_binds: BTreeSet<PathBuf>,
    /// Read-only GPU sysfs device directories to expose with `--ro-bind`.
    pub(crate) ro_binds: BTreeSet<PathBuf>,
    /// Empty sysfs directories to create with `--dir` so `realpath()` on
    /// `subsystem`/`driver` symlinks succeeds without exposing sibling devices.
    pub(crate) dirs: BTreeSet<PathBuf>,
    /// Symlinks to recreate inside the sandbox: `guest_link -> target`.
    pub(crate) symlinks: BTreeMap<PathBuf, PathBuf>,
}

impl GpuSandboxMounts {
    /// Append bubblewrap mount arguments for these GPU resources.
    pub(crate) fn apply_bwrap_args(&self, command: &mut Command) {
        for path in &self.dev_binds {
            command.arg("--dev-bind").arg(path).arg(path);
        }
        for path in &self.ro_binds {
            command.arg("--ro-bind").arg(path).arg(path);
        }
        for path in &self.dirs {
            command.arg("--dir").arg(path);
        }
        for (link, target) in &self.symlinks {
            command.arg("--symlink").arg(target).arg(link);
        }
    }
}

/// Expose host GPU device nodes and minimal per-GPU read-only sysfs entries to
/// a bubblewrap sandbox.
pub(crate) fn apply_sandbox_gpu_mounts(command: &mut Command) {
    collect_gpu_sandbox_mounts(Path::new("/dev"), Path::new("/sys")).apply_bwrap_args(command);
}

/// Discover GPU device nodes and their minimal read-only `/sys` entries from
/// `dev_root` and `sys_root`.
pub(crate) fn collect_gpu_sandbox_mounts(dev_root: &Path, sys_root: &Path) -> GpuSandboxMounts {
    let mut mounts = GpuSandboxMounts::default();
    let dri_dir = dev_root.join("dri");
    if !dri_dir.exists() {
        return mounts;
    }

    mounts.dev_binds.insert(PathBuf::from("/dev/dri"));
    for name in EXTRA_GPU_DEVICES {
        if dev_root.join(name).exists() {
            mounts.dev_binds.insert(Path::new("/dev").join(name));
        }
    }
    if let Ok(entries) = fs::read_dir(dev_root) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if let Some(suffix) = name.strip_prefix("nvidia")
                && !suffix.is_empty()
                && suffix.bytes().all(|byte| byte.is_ascii_digit())
            {
                mounts.dev_binds.insert(Path::new("/dev").join(name));
            }
        }
    }

    let Ok(canonical_sys) = fs::canonicalize(sys_root) else {
        return mounts;
    };
    let Ok(dri_entries) = fs::read_dir(&dri_dir) else {
        return mounts;
    };

    for entry in dri_entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !is_drm_node_name(name) {
            continue;
        }
        let class_link = sys_root.join("class/drm").join(name);
        if let Ok(target) = fs::read_link(&class_link) {
            mounts
                .symlinks
                .insert(Path::new("/sys/class/drm").join(name), target);
        }

        let dev_num = drm_device_number(&entry.path(), &class_link);
        let char_link = dev_num
            .as_deref()
            .map(|num| sys_root.join("dev/char").join(num));
        if let (Some(num), Some(link)) = (dev_num.as_deref(), char_link.as_deref())
            && let Ok(target) = fs::read_link(link)
        {
            mounts
                .symlinks
                .insert(Path::new("/sys/dev/char").join(num), target);
        }

        // Resolve the underlying GPU device directory under `/sys/devices/`.
        // On QEMU virtio-gpu, libdrm walks `device/..` from `.../virtio0` to
        // read PCI IDs from the parent PCI function, so bind the parent when
        // the immediate device node is `virtio*`.
        let device_probe = char_link
            .as_deref()
            .map(|link| link.join("device"))
            .filter(|path| path.exists())
            .unwrap_or_else(|| class_link.join("device"));
        let Ok(canonical_device) = fs::canonicalize(&device_probe) else {
            continue;
        };
        let Ok(rel_device) = canonical_device.strip_prefix(&canonical_sys) else {
            continue;
        };
        if !is_under_devices(rel_device) {
            continue;
        }
        let bind_rel = if rel_device
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|leaf| leaf.starts_with("virtio"))
            && let Some(parent) = rel_device.parent()
            && is_under_devices(parent)
        {
            parent.to_path_buf()
        } else {
            rel_device.to_path_buf()
        };

        insert_minimal_bind(&mut mounts.ro_binds, Path::new("/sys").join(&bind_rel));

        let host_bind_dir = canonical_sys.join(&bind_rel);
        record_bus_metadata(
            &host_bind_dir,
            &bind_rel,
            sys_root,
            &canonical_sys,
            &mut mounts,
        );
        if bind_rel != rel_device {
            record_bus_metadata(
                &canonical_device,
                rel_device,
                sys_root,
                &canonical_sys,
                &mut mounts,
            );
        }
    }

    mounts
}

fn record_bus_metadata(
    host_device: &Path,
    rel_device: &Path,
    sys_root: &Path,
    canonical_sys: &Path,
    mounts: &mut GpuSandboxMounts,
) {
    if let Ok(subsys_canon) = fs::canonicalize(host_device.join("subsystem"))
        && let Ok(subsys_rel) = subsys_canon.strip_prefix(canonical_sys)
        && subsys_rel.starts_with("bus")
    {
        mounts.dirs.insert(Path::new("/sys").join(subsys_rel));
        if subsys_rel == Path::new("bus/pci")
            && let Some(bdf) = rel_device.file_name()
        {
            let pci_link = sys_root.join("bus/pci/devices").join(bdf);
            if let Ok(target) = fs::read_link(&pci_link) {
                mounts
                    .symlinks
                    .insert(Path::new("/sys/bus/pci/devices").join(bdf), target);
            }
        }
    }
    if let Ok(driver_canon) = fs::canonicalize(host_device.join("driver"))
        && let Ok(driver_rel) = driver_canon.strip_prefix(canonical_sys)
        && driver_rel.starts_with("bus")
    {
        mounts.dirs.insert(Path::new("/sys").join(driver_rel));
    }
}

fn is_under_devices(rel: &Path) -> bool {
    rel.starts_with("devices") && rel != Path::new("devices")
}

fn insert_minimal_bind(binds: &mut BTreeSet<PathBuf>, candidate: PathBuf) {
    if binds.iter().any(|existing| candidate.starts_with(existing)) {
        return;
    }
    binds.retain(|existing| !existing.starts_with(&candidate));
    binds.insert(candidate);
}

fn is_drm_node_name(name: &str) -> bool {
    let suffix = name
        .strip_prefix("card")
        .or_else(|| name.strip_prefix("renderD"));
    suffix.is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

fn drm_device_number(dev_node: &Path, class_link: &Path) -> Option<String> {
    if let Ok(metadata) = fs::metadata(dev_node)
        && metadata.file_type().is_char_device()
    {
        let rdev = metadata.rdev();
        let major = libc::major(rdev);
        let minor = libc::minor(rdev);
        return Some(format!("{major}:{minor}"));
    }
    let text = fs::read_to_string(class_link.join("dev")).ok()?;
    let trimmed = text.trim();
    let (major, minor) = trimmed.split_once(':')?;
    if !major.is_empty()
        && !minor.is_empty()
        && major.bytes().all(|b| b.is_ascii_digit())
        && minor.bytes().all(|b| b.is_ascii_digit())
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}

/// Whether Wayland sandboxes should steer `wgpu` apps to Vulkan (`llvmpipe`)
/// instead of Mesa's `SVGA3D` (`vmwgfx`) OpenGL backend.
pub(crate) fn prefer_wgpu_vulkan(
    wayland: bool,
    wgpu_backend: Option<&OsStr>,
    drm_sysfs: &Path,
) -> bool {
    wayland && wgpu_backend.is_none_or(|value| value.is_empty()) && drm_uses_only_vmwgfx(drm_sysfs)
}

/// Whether every DRM card exposing a kernel driver under `drm_sysfs` is bound
/// to `vmwgfx` (VirtualBox VMSVGA / VMware SVGA3D).
pub(crate) fn drm_uses_only_vmwgfx(drm_sysfs: &Path) -> bool {
    let Ok(entries) = fs::read_dir(drm_sysfs) else {
        return false;
    };
    let mut saw_driver = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(suffix) = name.strip_prefix("card") else {
            continue;
        };
        if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let Ok(target) = fs::read_link(entry.path().join("device/driver")) else {
            continue;
        };
        let Some(driver) = target.file_name() else {
            continue;
        };
        if driver != OsStr::new("vmwgfx") {
            return false;
        }
        saw_driver = true;
    }
    saw_driver
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn test_root(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("aurora-appd-gpu-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_dri_produces_no_gpu_mounts() {
        let root = test_root("no-dri");
        let mounts = collect_gpu_sandbox_mounts(&root.join("dev"), &root.join("sys"));
        assert_eq!(mounts, GpuSandboxMounts::default());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn pci_gpu_mounts_only_gpu_sysfs_and_companion_devices() {
        let root = test_root("pci");
        let dev = root.join("dev");
        let sys = root.join("sys");

        fs::create_dir_all(dev.join("dri/by-path")).unwrap();
        fs::write(dev.join("dri/card0"), b"").unwrap();
        fs::write(dev.join("dri/renderD128"), b"").unwrap();
        fs::write(dev.join("nvidiactl"), b"").unwrap();
        fs::write(dev.join("nvidia0"), b"").unwrap();
        fs::write(dev.join("nvidia-modeset"), b"").unwrap();
        fs::write(dev.join("nvidia-not-a-card"), b"").unwrap();
        fs::write(dev.join("sda"), b"").unwrap();

        let gpu_dev = sys.join("devices/pci0000:00/0000:00:02.0");
        fs::create_dir_all(gpu_dev.join("drm/card0")).unwrap();
        fs::create_dir_all(gpu_dev.join("drm/renderD128")).unwrap();
        fs::write(gpu_dev.join("drm/card0/dev"), "226:0\n").unwrap();
        fs::write(gpu_dev.join("drm/renderD128/dev"), "226:128\n").unwrap();
        symlink("../../../0000:00:02.0", gpu_dev.join("drm/card0/device")).unwrap();
        symlink(
            "../../../0000:00:02.0",
            gpu_dev.join("drm/renderD128/device"),
        )
        .unwrap();

        // Unrelated PCI device and DMI info that must never be bound.
        fs::create_dir_all(sys.join("devices/pci0000:00/0000:00:1f.3")).unwrap();
        fs::create_dir_all(sys.join("class/dmi/id")).unwrap();
        fs::create_dir_all(sys.join("bus/pci/devices")).unwrap();
        fs::create_dir_all(sys.join("bus/pci/drivers/vmwgfx")).unwrap();
        fs::create_dir_all(sys.join("class/drm")).unwrap();
        fs::create_dir_all(sys.join("dev/char")).unwrap();

        symlink("../../../bus/pci", gpu_dev.join("subsystem")).unwrap();
        symlink("../../../bus/pci/drivers/vmwgfx", gpu_dev.join("driver")).unwrap();
        symlink(
            "../../../devices/pci0000:00/0000:00:02.0",
            sys.join("bus/pci/devices/0000:00:02.0"),
        )
        .unwrap();
        symlink(
            "../../devices/pci0000:00/0000:00:02.0/drm/card0",
            sys.join("class/drm/card0"),
        )
        .unwrap();
        symlink(
            "../../devices/pci0000:00/0000:00:02.0/drm/renderD128",
            sys.join("class/drm/renderD128"),
        )
        .unwrap();
        symlink(
            "../../devices/pci0000:00/0000:00:02.0/drm/card0",
            sys.join("dev/char/226:0"),
        )
        .unwrap();
        symlink(
            "../../devices/pci0000:00/0000:00:02.0/drm/renderD128",
            sys.join("dev/char/226:128"),
        )
        .unwrap();

        let mounts = collect_gpu_sandbox_mounts(&dev, &sys);
        assert!(mounts.dev_binds.contains(Path::new("/dev/dri")));
        assert!(mounts.dev_binds.contains(Path::new("/dev/nvidiactl")));
        assert!(mounts.dev_binds.contains(Path::new("/dev/nvidia0")));
        assert!(mounts.dev_binds.contains(Path::new("/dev/nvidia-modeset")));
        assert!(
            !mounts
                .dev_binds
                .contains(Path::new("/dev/nvidia-not-a-card"))
        );
        assert!(!mounts.dev_binds.contains(Path::new("/dev/sda")));

        assert_eq!(
            mounts.ro_binds,
            BTreeSet::from([PathBuf::from("/sys/devices/pci0000:00/0000:00:02.0")])
        );
        assert!(mounts.dirs.contains(Path::new("/sys/bus/pci")));
        assert!(
            mounts
                .dirs
                .contains(Path::new("/sys/bus/pci/drivers/vmwgfx"))
        );
        assert_eq!(
            mounts.symlinks.get(Path::new("/sys/dev/char/226:0")),
            Some(&PathBuf::from(
                "../../devices/pci0000:00/0000:00:02.0/drm/card0"
            ))
        );
        assert_eq!(
            mounts.symlinks.get(Path::new("/sys/dev/char/226:128")),
            Some(&PathBuf::from(
                "../../devices/pci0000:00/0000:00:02.0/drm/renderD128"
            ))
        );
        assert_eq!(
            mounts
                .symlinks
                .get(Path::new("/sys/bus/pci/devices/0000:00:02.0")),
            Some(&PathBuf::from("../../../devices/pci0000:00/0000:00:02.0"))
        );
        assert!(
            !mounts.ro_binds.iter().any(
                |p| p.to_string_lossy().contains("1f.3") || p.to_string_lossy().contains("dmi")
            )
        );

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn virtio_gpu_binds_parent_pci_device_for_libdrm() {
        let root = test_root("virtio");
        let dev = root.join("dev");
        let sys = root.join("sys");

        fs::create_dir_all(dev.join("dri")).unwrap();
        fs::write(dev.join("dri/renderD128"), b"").unwrap();

        let pci_dev = sys.join("devices/pci0000:00/0000:00:02.0");
        let virtio_dev = pci_dev.join("virtio0");
        fs::create_dir_all(virtio_dev.join("drm/renderD128")).unwrap();
        fs::write(virtio_dev.join("drm/renderD128/dev"), "226:128\n").unwrap();
        symlink("../../../virtio0", virtio_dev.join("drm/renderD128/device")).unwrap();

        fs::create_dir_all(sys.join("bus/pci/devices")).unwrap();
        fs::create_dir_all(sys.join("bus/pci/drivers/virtio-pci")).unwrap();
        fs::create_dir_all(sys.join("bus/virtio/drivers/virtio_gpu")).unwrap();
        fs::create_dir_all(sys.join("class/drm")).unwrap();
        fs::create_dir_all(sys.join("dev/char")).unwrap();

        symlink("../../../bus/pci", pci_dev.join("subsystem")).unwrap();
        symlink(
            "../../../bus/pci/drivers/virtio-pci",
            pci_dev.join("driver"),
        )
        .unwrap();
        symlink("../../../../bus/virtio", virtio_dev.join("subsystem")).unwrap();
        symlink(
            "../../../../bus/virtio/drivers/virtio_gpu",
            virtio_dev.join("driver"),
        )
        .unwrap();
        symlink(
            "../../../devices/pci0000:00/0000:00:02.0",
            sys.join("bus/pci/devices/0000:00:02.0"),
        )
        .unwrap();
        symlink(
            "../../devices/pci0000:00/0000:00:02.0/virtio0/drm/renderD128",
            sys.join("class/drm/renderD128"),
        )
        .unwrap();
        symlink(
            "../../devices/pci0000:00/0000:00:02.0/virtio0/drm/renderD128",
            sys.join("dev/char/226:128"),
        )
        .unwrap();

        let mounts = collect_gpu_sandbox_mounts(&dev, &sys);
        assert_eq!(
            mounts.ro_binds,
            BTreeSet::from([PathBuf::from("/sys/devices/pci0000:00/0000:00:02.0")])
        );
        assert!(mounts.dirs.contains(Path::new("/sys/bus/pci")));
        assert!(mounts.dirs.contains(Path::new("/sys/bus/virtio")));
        assert!(
            mounts
                .dirs
                .contains(Path::new("/sys/bus/virtio/drivers/virtio_gpu"))
        );

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn vmwgfx_drm_detection_requires_only_vmwgfx_cards() {
        let dir = test_root("vmwgfx-drm");
        assert!(!drm_uses_only_vmwgfx(&dir));

        let card0 = dir.join("card0/device");
        fs::create_dir_all(&card0).unwrap();
        // Connector and render-node entries must be ignored.
        fs::create_dir_all(dir.join("card0-Virtual-1")).unwrap();
        fs::create_dir_all(dir.join("renderD128")).unwrap();
        assert!(!drm_uses_only_vmwgfx(&dir));

        symlink("../../../bus/pci/drivers/vmwgfx", card0.join("driver")).unwrap();
        assert!(drm_uses_only_vmwgfx(&dir));

        // A second non-vmwgfx card (e.g. GPU passthrough) disables the quirk.
        let card1 = dir.join("card1/device");
        fs::create_dir_all(&card1).unwrap();
        symlink("../../../bus/pci/drivers/amdgpu", card1.join("driver")).unwrap();
        assert!(!drm_uses_only_vmwgfx(&dir));

        fs::remove_dir_all(&dir).unwrap();
    }
}
