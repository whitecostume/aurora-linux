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
