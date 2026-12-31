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
