use super::*;

const INVENTORY: &str = r#"{"blockdevices":[
        {"path":"/dev/vda","type":"disk","size":68719476736,"pttype":"gpt","children":[
          {"path":"/dev/vda1","type":"part","size":536870912,"fstype":"vfat","parttype":"c12a7328-f81f-11d2-ba4b-00a0c93ec93b","partuuid":"00000000-1111-2222-3333-444444444444"},
          {"path":"/dev/vda2","type":"part","size":65000000000,"fstype":"xfs","parttype":"4f68bce3-e8cd-4db1-96e7-fbcaf984b709"}
        ]},
        {"path":"/dev/loop0","type":"loop","size":10000},
        {"path":"/dev/vdb","type":"disk","size":0}
    ]}"#;

#[test]
fn firmware_is_matched_to_the_selected_esp_by_gpt_uuid() {
    let entries = "Boot0001* Other\tHD(1,GPT,11111111-1111-2222-3333-444444444444,0x800,0x100000)\n\
                       Boot0002* Aurora\tHD(1,GPT,00000000-1111-2222-3333-444444444444,0x800,0x100000)";
    let report = make_report(
        serde_json::from_str(INVENTORY).unwrap(),
        Firmware::Uefi,
        Some(entries),
    );
    assert_eq!(report.disks.len(), 1);
    assert_eq!(
        report.disks[0].entry,
        Entry::Found("Boot0002 · Aurora".into())
    );
    assert_eq!(report.disks[0].system.as_ref().unwrap().path, "/dev/vda2");
}

#[test]
fn a_firmware_command_failure_is_distinct_from_a_missing_entry() {
    for (firmware, entries, expected) in [
        (Firmware::Uefi, None, Entry::Unavailable),
        (Firmware::Uefi, Some("BootOrder: 0002"), Entry::Missing),
        (Firmware::Legacy, None, Entry::Legacy),
    ] {
        let report = make_report(serde_json::from_str(INVENTORY).unwrap(), firmware, entries);
        assert_eq!(report.disks[0].entry, expected);
    }
}
