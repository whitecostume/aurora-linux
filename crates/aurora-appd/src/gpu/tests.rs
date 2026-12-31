use super::*;
use std::os::unix::fs::symlink;

fn test_root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aurora-appd-gpu-{name}-{}", std::process::id()));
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
        !mounts
            .ro_binds
            .iter()
            .any(|p| p.to_string_lossy().contains("1f.3") || p.to_string_lossy().contains("dmi"))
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
