//! Recovery writes only firmware variables or delegates an explicitly confirmed
//! reinstall to the normal live installer.

use std::{
    fs,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};

use crate::{disks, planning::PartitionLayout, recovery};

const EFI_LOADER: &str = r"\EFI\fedora\shimx64.efi";
const BIOS: &str = "21686148-6449-6e6f-744e-656564454649";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub disk: disks::Disk,
    esp: String,
    esp_uuid: String,
    esp_number: u32,
    root_uuid: String,
    root_partuuid: String,
    pub reserved: bool,
    pub reset_supported: bool,
    pub loader_ready: bool,
}

impl Target {
    pub fn layout(&self) -> PartitionLayout {
        if self.reserved {
            PartitionLayout::Reserved
        } else {
            PartitionLayout::Full
        }
    }
}

pub fn live_media() -> bool {
    // A root process in an installed or development session must not expose
    // the recovery actions simply because the binary is present.
    (unsafe { libc::geteuid() == 0 })
        && fs::read_to_string("/proc/cmdline").is_ok_and(|line| {
            line.split_whitespace().any(|arg| arg == "rd.live.image")
                && line
                    .split_whitespace()
                    .any(|arg| arg.starts_with("root=live:"))
        })
        && Path::new("/var/lib/aurora-oci/oci-layout").is_file()
        && Path::new("/etc/systemd/system/aurora-installer.service.d/live.conf").is_file()
}

fn partition_uuid(value: Option<&str>) -> Result<String> {
    let value = value.context("missing partition UUID")?;
    ensure!(
        value.len() == 36
            && value.bytes().enumerate().all(|(index, byte)| {
                if [8, 13, 18, 23].contains(&index) {
                    byte == b'-'
                } else {
                    byte.is_ascii_hexdigit()
                }
            }),
        "invalid partition UUID"
    );
    Ok(value.to_ascii_lowercase())
}

fn kind_is(partition: &recovery::Block, kind: &str) -> bool {
    partition.kind == "part"
        && partition
            .parttype
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case(kind))
}

fn unique_partition(
    block: &recovery::Block,
    predicate: impl Fn(&recovery::Block) -> bool,
) -> Result<&recovery::Block> {
    let mut matches = block.children.iter().filter(|part| predicate(part));
    let chosen = matches.next().context("required partition is missing")?;
    ensure!(matches.next().is_none(), "partition layout is ambiguous");
    ensure!(chosen.children.is_empty(), "partition is in use");
    Ok(chosen)
}

fn identified(disk: disks::Disk, block: &recovery::Block, number: u32) -> Result<Target> {
    ensure!(
        block.kind == "disk" && block.pttype.as_deref() == Some("gpt"),
        "Aurora recovery requires a GPT disk"
    );
    let esp = unique_partition(block, |part| kind_is(part, recovery::ESP))?;
    let root = unique_partition(block, |part| {
        recovery::ROOT_TYPES.iter().any(|kind| kind_is(part, kind))
    })?;
    ensure!(
        esp.fstype.as_deref() == Some("vfat") && root.fstype.as_deref() == Some("xfs"),
        "unsupported EFI or system filesystem"
    );
    let reserved = root.size == Some(32 << 30) && PartitionLayout::Reserved.available(&disk);
    // This is the layout made by the live installer. Refuse to erase disks
    // that also have a separate data partition or another installed OS.
    let reset_supported =
        block.children.len() == 3 && unique_partition(block, |part| kind_is(part, BIOS)).is_ok();
    Ok(Target {
        disk,
        esp: esp.path.clone(),
        esp_uuid: partition_uuid(esp.partuuid.as_deref())?,
        esp_number: number,
        root_uuid: partition_uuid(root.uuid.as_deref())?,
        root_partuuid: partition_uuid(root.partuuid.as_deref())?,
        reserved,
        reset_supported,
        loader_ready: false,
    })
}

pub fn probe(path: &Path, expected_sequence: u64) -> Result<Target> {
    ensure!(live_media(), "boot the Aurora installation medium first");
    let path = disks::check_target(path, Some(expected_sequence), 0)?;
    let disk = disks::system_disks()?
        .into_iter()
        .find(|disk| disk.path == path && disk.sequence == Some(expected_sequence))
        .context("the selected disk changed")?;
    let inventory = recovery::inventory()?;
    let block = inventory
        .blockdevices
        .iter()
        .find(|block| block.path == path)
        .context("the selected disk is missing")?;
    let esp = unique_partition(block, |part| kind_is(part, recovery::ESP))?;
    let root = unique_partition(block, |part| {
        recovery::ROOT_TYPES.iter().any(|kind| kind_is(part, kind))
    })?;
    let sysfs_partition = |part: &recovery::Block| -> Result<PathBuf> {
        let name = Path::new(&part.path)
            .file_name()
            .context("invalid partition")?;
        let path = Path::new("/sys/block").join(&disk.name).join(name);
        ensure!(
            path.join("partition").is_file(),
            "selected partition changed"
        );
        Ok(path)
    };
    let number = fs::read_to_string(sysfs_partition(esp)?.join("partition"))?
        .trim()
        .parse::<u32>()?;
    sysfs_partition(root)?;
    let mut target = identified(disk, block, number)?;

    // Restrict read-only mounts to this worker. The XFS options explicitly
    // prevent journal replay or a metadata update during diagnosis.
    ensure!(
        unsafe { libc::unshare(libc::CLONE_NEWNS | libc::CLONE_FS) } == 0,
        "could not isolate recovery mounts: {}",
        std::io::Error::last_os_error()
    );
    recovery::read("mount", &["--make-rprivate", "/"])?;
    mounted(
        &root.path,
        "xfs",
        "ro,norecovery,nodev,nosuid,noexec",
        |path| check_deployment(path, &target.root_uuid),
    )?;
    target.loader_ready = mounted(&esp.path, "vfat", "ro,nodev,nosuid,noexec", |path| {
        check_loader(path, &target.root_uuid)
    })
    .is_ok();
    disks::check_target(Path::new(&path), Some(expected_sequence), 0)?;
    Ok(target)
}

fn mounted(
    source: &str,
    filesystem: &str,
    options: &str,
    inspect: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let directory = tempfile::Builder::new()
        .prefix("aurora-recovery.")
        .tempdir()?;
    let path = directory
        .path()
        .to_str()
        .context("invalid mount directory")?;
    recovery::read(
        "mount",
        &["-t", filesystem, "-o", options, "--", source, path],
    )?;
    let result = inspect(directory.path());
    // A tempdir performs recursive cleanup. Never allow it to traverse a
    // mount point, even when the read-only inspection failed.
    if let Err(error) = recovery::read("umount", &["--", path]) {
        let _ = directory.keep();
        return Err(error).context("unmounting the disk after inspection");
    }
    result
}

fn bounded_file(base: &Path, relative: &str, limit: u64) -> Result<fs::File> {
    let path = base.join(relative);
    let resolved = path.canonicalize()?;
    ensure!(
        resolved.starts_with(base),
        "path leaves the inspected filesystem"
    );
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(resolved)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= limit,
        "invalid file: {relative}"
    );
    Ok(file)
}

fn check_deployment(root: &Path, root_uuid: &str) -> Result<()> {
    let stateroots = root.join("ostree/deploy").canonicalize()?;
    ensure!(
        stateroots.starts_with(root),
        "invalid OSTree deployment path"
    );
    let boot_entries = root.join("boot/loader/entries").canonicalize()?;
    ensure!(boot_entries.starts_with(root), "invalid boot entry path");
    for entry in fs::read_dir(boot_entries)?.take(128) {
        let entry = entry?;
        let path = entry.path();
        let Some(relative) = path.strip_prefix(root)?.to_str() else {
            continue;
        };
        let mut contents = String::new();
        if path.extension().is_none_or(|ext| ext != "conf")
            || bounded_file(root, relative, 16 * 1024)
                .and_then(|mut file| Ok(file.read_to_string(&mut contents)?))
                .is_err()
        {
            continue;
        }
        let Some(options) = contents
            .lines()
            .find_map(|line| line.strip_prefix("options "))
        else {
            continue;
        };
        let root_option = format!("root=UUID={root_uuid}");
        let options = options.split_whitespace();
        if !options
            .clone()
            .any(|arg| arg.eq_ignore_ascii_case(&root_option))
        {
            continue;
        }
        let Some(deployment) = options
            .filter_map(|arg| arg.strip_prefix("ostree=/ostree/"))
            .next()
        else {
            continue;
        };
        let deployment = root.join("ostree").join(deployment);
        if let Ok(deployment) = deployment.canonicalize()
            && deployment.starts_with(&stateroots)
            && deployment.is_dir()
            && bounded_file(&deployment, "usr/bin/aurora-session", 256 * 1024).is_ok()
            && bounded_file(
                &deployment,
                "usr/lib/systemd/system/aurora-login@.service",
                16 * 1024,
            )
            .is_ok()
        {
            return Ok(());
        }
    }
    bail!("no boot entry links this disk to an Aurora deployment")
}

fn check_loader(root: &Path, root_uuid: &str) -> Result<()> {
    for loader in ["EFI/fedora/shimx64.efi", "EFI/fedora/grubx64.efi"] {
        let mut magic = [0; 2];
        bounded_file(root, loader, 64 * 1024 * 1024)?.read_exact(&mut magic)?;
        ensure!(magic == *b"MZ", "invalid EFI executable: {loader}");
    }
    bounded_file(root, "EFI/fedora/grub.cfg", 64 * 1024)?;
    let mut boot_uuid = String::new();
    bounded_file(root, "EFI/fedora/bootuuid.cfg", 4096)?.read_to_string(&mut boot_uuid)?;
    let matches = boot_uuid.lines().any(|line| {
        line.strip_prefix("set BOOT_UUID=").is_some_and(|value| {
            value
                .trim_matches(['"', '\''])
                .eq_ignore_ascii_case(root_uuid)
        })
    });
    ensure!(matches, "the EFI loader points to a different filesystem");
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
struct FirmwareState {
    order: Vec<u16>,
    next: Option<u16>,
    matches: Vec<u16>,
}

fn read_entry(line: &str, uuid: &str, number: u32) -> Option<u16> {
    let (label, device_path) = line.split_once("HD(")?;
    let prefix = label.strip_prefix("Boot")?;
    let id = u16::from_str_radix(prefix.get(..4)?, 16).ok()?;
    // Inactive or other-loader entries on the same ESP must never be used
    // for BootNext. A shim entry can have optional data following File(...).
    if prefix.as_bytes().get(4) != Some(&b'*') {
        return None;
    }
    let (disk, path) = device_path.split_once(')')?;
    let mut fields = disk.split(',');
    if fields.next()?.parse::<u32>().ok()? != number
        || !fields.next()?.eq_ignore_ascii_case("GPT")
        || !fields.next()?.eq_ignore_ascii_case(uuid)
    {
        return None;
    }
    // efibootmgr versions print the file node either as File(...) or as
    // the bare path. The optional data follows the device path.
    let path = path.strip_prefix('/')?;
    let loader = if let Some(wrapped) = path.strip_prefix("File(") {
        wrapped.split_once(')')?.0
    } else {
        path.split_whitespace().next()?
    };
    loader.eq_ignore_ascii_case(EFI_LOADER).then_some(id)
}

fn firmware_state(text: &str, target: &Target) -> Result<FirmwareState> {
    let read_number = |value: &str| -> Result<u16> {
        let value = value.trim();
        ensure!(value.len() == 4, "invalid firmware entry number");
        Ok(u16::from_str_radix(value, 16)?)
    };
    let order = text
        .lines()
        .find_map(|line| line.strip_prefix("BootOrder:"));
    let order = order
        .filter(|order| !order.trim().is_empty())
        .map(|order| order.split(',').map(read_number).collect())
        .transpose()?
        .unwrap_or_default();
    let next = text
        .lines()
        .find_map(|line| line.strip_prefix("BootNext:"))
        .map(read_number)
        .transpose()?;
    let matches = text
        .lines()
        .filter_map(|line| read_entry(line, &target.esp_uuid, target.esp_number))
        .collect();
    Ok(FirmwareState {
        order,
        next,
        matches,
    })
}

fn schedule_boot(target: &Target, run: impl Fn(&[&str]) -> Result<String>) -> Result<()> {
    let before = firmware_state(&run(&["--verbose"])?, target)?;
    if let Some(next) = before.next {
        ensure!(
            before.matches.contains(&next),
            "another one-time boot is already scheduled"
        );
        return Ok(());
    }
    let id = if let Some(id) = before.matches.first() {
        *id
    } else {
        run(&[
            "--create-only",
            "--disk",
            &target.disk.path,
            "--part",
            &target.esp_number.to_string(),
            "--label",
            "Aurora",
            "--loader",
            EFI_LOADER,
        ])?;
        let after = firmware_state(&run(&["--verbose"])?, target)?;
        ensure!(
            after.order == before.order && after.next.is_none(),
            "firmware state changed while creating the entry"
        );
        let [id] = after.matches.as_slice() else {
            bail!("firmware did not report one active Aurora boot entry");
        };
        *id
    };
    run(&["--bootnext", &format!("{id:04X}")])?;
    let after = firmware_state(&run(&["--verbose"])?, target)?;
    ensure!(
        after.order == before.order && after.next == Some(id) && after.matches.contains(&id),
        "firmware did not confirm the one-time boot"
    );
    Ok(())
}

pub fn recheck(target: &Target) -> Result<()> {
    let sequence = target.disk.sequence.context("missing disk sequence")?;
    ensure!(
        probe(Path::new(&target.disk.path), sequence)? == *target,
        "the selected disk changed"
    );
    Ok(())
}

pub fn repair(target: &Target) -> Result<()> {
    ensure!(uefi(), "boot the installation medium in UEFI mode first");
    ensure!(target.loader_ready, "no usable Aurora loader was found");
    recheck(target)?;
    schedule_boot(target, |args| recovery::read("efibootmgr", args))
}

pub fn uefi() -> bool {
    Path::new("/sys/firmware/efi/efivars").is_dir()
}

pub fn current_disk(path: &str) -> Result<disks::Disk> {
    disks::system_disks()?
        .into_iter()
        .find(|disk| disk.path == path && disk.sequence.is_some())
        .context("the selected disk is unavailable")
}

pub type Worker<T> = std::sync::mpsc::Receiver<Result<T>>;

pub fn worker<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T> + Send + 'static,
) -> Worker<T> {
    let (writer, reader) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = writer.send(operation());
    });
    reader
}

pub enum Page {
    Scan,
    Probing(Worker<Target>),
    Options(Option<Target>),
    ConfirmRepair(Target),
    ConfirmReset(Target),
    Repairing(Worker<()>),
    Repaired,
    RepairFailed,
}

impl Page {
    pub fn update(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        *self = match self {
            Self::Probing(task) => match task.try_recv() {
                Ok(Ok(target)) => Self::Options(Some(target)),
                Ok(Err(error)) => {
                    eprintln!("recovery target: {error:#}");
                    Self::Options(None)
                }
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => Self::Options(None),
            },
            Self::Repairing(task) => match task.try_recv() {
                Ok(Ok(())) => Self::Repaired,
                Ok(Err(error)) => {
                    eprintln!("boot repair: {error:#}");
                    Self::RepairFailed
                }
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => Self::RepairFailed,
            },
            _ => return false,
        };
        true
    }

    pub fn back(&mut self) -> bool {
        *self = match self {
            Self::Scan => return false,
            Self::Repairing(_) => return true,
            Self::ConfirmRepair(target) | Self::ConfirmReset(target) => {
                Self::Options(Some(target.clone()))
            }
            _ => Self::Scan,
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const ESP_UUID: &str = "f02afbc9-cb0b-41fd-9e21-c7cf6abcb2b6";
    const ROOT_UUID: &str = "05901766-d15a-4140-a7f9-cc05d5c051b8";
    const ABSENT: &str = "BootOrder: 0002,0001\n";
    const PRESENT: &str = concat!(
        "BootOrder: 0002,0001\n",
        "Boot0003* Aurora\tHD(2,GPT,f02afbc9-cb0b-41fd-9e21-c7cf6abcb2b6,0x1000,0x100000)/File(\\EFI\\fedora\\shimx64.efi)\n"
    );

    fn disk() -> disks::Disk {
        disks::Disk {
            path: "/dev/vda".into(),
            name: "vda".into(),
            model: "Test disk".into(),
            size: 48 << 30,
            removable: false,
            sequence: Some(7),
        }
    }

    fn block() -> recovery::Block {
        serde_json::from_str(
            r#"{"path":"/dev/vda","type":"disk","pttype":"gpt","children":[
              {"path":"/dev/vda1","type":"part","parttype":"21686148-6449-6e6f-744e-656564454649"},
              {"path":"/dev/vda2","type":"part","fstype":"vfat","parttype":"c12a7328-f81f-11d2-ba4b-00a0c93ec93b","partuuid":"f02afbc9-cb0b-41fd-9e21-c7cf6abcb2b6"},
              {"path":"/dev/vda3","type":"part","fstype":"xfs","size":34359738368,"parttype":"4f68bce3-e8cd-4db1-96e7-fbcaf984b709","partuuid":"bc0be70c-c53c-45eb-a1a4-ed3439e43ed8","uuid":"05901766-d15a-4140-a7f9-cc05d5c051b8"}
            ]}"#,
        )
        .unwrap()
    }

    #[test]
    fn reset_preserves_reserved_space_and_excludes_disks_with_other_partitions() {
        let mut block = block();
        let target = identified(disk(), &block, 2).unwrap();
        assert!(target.reserved && target.reset_supported);
        block.children.push(
            serde_json::from_str(r#"{"path":"/dev/vda4","type":"part","fstype":"ext4"}"#).unwrap(),
        );
        assert!(!identified(disk(), &block, 2).unwrap().reset_supported);
        let second_esp = serde_json::from_str(
            r#"{"path":"/dev/vda5","type":"part","parttype":"C12A7328-F81F-11D2-BA4B-00A0C93EC93B"}"#,
        ).unwrap();
        block.children.push(second_esp);
        assert!(identified(disk(), &block, 2).is_err());
    }

    #[test]
    fn deployment_must_match_the_selected_disk_and_provide_aurora_components() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let deployment = root.join("ostree/deploy/default/deploy/hash.0");
        let entry = root.join("boot/loader/entries/ostree.conf");
        fs::create_dir_all(deployment.join("usr/bin")).unwrap();
        fs::create_dir_all(deployment.join("usr/lib/systemd/system")).unwrap();
        fs::create_dir_all(entry.parent().unwrap()).unwrap();
        fs::write(
            &entry,
            format!("options root=UUID={ROOT_UUID} ostree=/ostree/deploy/default/deploy/hash.0\n"),
        )
        .unwrap();
        assert!(check_deployment(root, ROOT_UUID).is_err());
        fs::write(deployment.join("usr/bin/aurora-session"), "example").unwrap();
        fs::write(
            deployment.join("usr/lib/systemd/system/aurora-login@.service"),
            "example",
        )
        .unwrap();
        assert!(check_deployment(root, ROOT_UUID).is_ok());
        assert!(check_deployment(root, ESP_UUID).is_err());
    }

    #[test]
    fn loader_must_point_to_the_same_root() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("EFI/fedora");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("shimx64.efi"), b"MZ").unwrap();
        fs::write(path.join("grubx64.efi"), b"MZ").unwrap();
        fs::write(path.join("grub.cfg"), b"example").unwrap();
        fs::write(
            path.join("bootuuid.cfg"),
            format!("set BOOT_UUID=\"{ROOT_UUID}\"\n"),
        )
        .unwrap();
        assert!(check_loader(directory.path(), ROOT_UUID).is_ok());
        assert!(check_loader(directory.path(), ESP_UUID).is_err());
    }

    #[test]
    fn repair_creates_only_the_expected_entry_without_rewriting_order() {
        let target = identified(disk(), &block(), 2).unwrap();
        let events = RefCell::new(Vec::new());
        schedule_boot(&target, |args| {
            let mut events = events.borrow_mut();
            events.push(args[0].to_string());
            Ok(match events.len() {
                1 => ABSENT.into(),
                2 => {
                    assert_eq!(
                        args,
                        [
                            "--create-only",
                            "--disk",
                            "/dev/vda",
                            "--part",
                            "2",
                            "--label",
                            "Aurora",
                            "--loader",
                            EFI_LOADER
                        ]
                    );
                    String::new()
                }
                3 => PRESENT.into(),
                4 => {
                    assert_eq!(args, ["--bootnext", "0003"]);
                    String::new()
                }
                5 => format!("BootNext: 0003\n{PRESENT}"),
                _ => panic!("unexpected firmware command"),
            })
        })
        .unwrap();
        assert_eq!(events.borrow().len(), 5);
    }

    #[test]
    fn repair_refuses_to_replace_another_bootnext_or_reuse_another_loader() {
        let target = identified(disk(), &block(), 2).unwrap();
        assert!(
            schedule_boot(&target, |args| {
                assert_eq!(args, ["--verbose"]);
                Ok(format!("BootNext: 0002\n{PRESENT}"))
            })
            .is_err()
        );
        let unrelated = PRESENT.replace("shimx64.efi", "other.efi");
        assert!(
            firmware_state(&unrelated, &target)
                .unwrap()
                .matches
                .is_empty()
        );
        let inactive = PRESENT.replace("Boot0003*", "Boot0003 ");
        assert!(
            firmware_state(&inactive, &target)
                .unwrap()
                .matches
                .is_empty()
        );
        let bare_loader = PRESENT.replace(&format!("File({EFI_LOADER})"), EFI_LOADER);
        assert_eq!(firmware_state(&bare_loader, &target).unwrap().matches, [3]);
    }

    #[test]
    fn repair_retry_reuses_a_created_entry_if_scheduling_failed() {
        let target = identified(disk(), &block(), 2).unwrap();
        let scheduled = RefCell::new(false);
        schedule_boot(&target, |args| match args {
            ["--verbose"] if *scheduled.borrow() => Ok(format!("BootNext: 0003\n{PRESENT}")),
            ["--verbose"] => Ok(PRESENT.into()),
            ["--bootnext", "0003"] => {
                *scheduled.borrow_mut() = true;
                Ok(String::new())
            }
            _ => panic!("unexpected firmware command"),
        })
        .unwrap();
    }
}
