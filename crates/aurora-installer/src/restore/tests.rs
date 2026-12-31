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
    )
    .unwrap();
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
