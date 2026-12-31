use super::*;

/// A throwaway sysfs-shaped tree, named per test and thread so parallel
/// tests cannot see each other's devices. Same helper shape as
/// `aurora-apps`, which avoids a `tempfile` dependency for four lines.
fn fixture_dir(tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "aurora-backlight-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("fixture root");
    path
}

fn fixture(tag: &str, devices: &[(&str, u32, u32)]) -> PathBuf {
    let root = fixture_dir(tag);
    for (name, current, max) in devices {
        let path = root.join(name);
        std::fs::create_dir_all(&path).expect("device dir");
        std::fs::write(path.join("brightness"), current.to_string()).expect("brightness");
        std::fs::write(path.join("max_brightness"), max.to_string()).expect("max");
    }
    root
}

#[test]
fn the_percentage_rounds_to_the_nearest_whole_number() {
    let of = |current, max| Backlight {
        device: "panel".to_string(),
        current,
        max,
    };
    assert_eq!(of(600, 1200).percent(), 50);
    assert_eq!(of(0, 1200).percent(), 0);
    assert_eq!(of(1200, 1200).percent(), 100);
    // 1 of 3 is 33.3 % and 2 of 3 is 66.7 %; rounding must not floor both.
    assert_eq!(of(2, 3).percent(), 67);
    assert_eq!(of(1, 3).percent(), 33);
    // A level above the maximum (a driver mid-change) clamps instead of
    // reporting 120 %.
    assert_eq!(of(1500, 1200).percent(), 100);
    // A zero maximum cannot be a level; it must not divide by zero.
    assert_eq!(of(5, 0).percent(), 0);
}

#[test]
fn the_vendor_device_beats_the_firmware_fallback() {
    // Real laptops expose both; `acpi_video0` sorts first by name, so only
    // the preference rule stops it from winning.
    let root = fixture(
        "prefer",
        &[("acpi_video0", 5, 10), ("intel_backlight", 600, 1200)],
    );
    let device = discover(&root).expect("a device");
    assert_eq!(device.device, "intel_backlight");
    assert_eq!(device.percent(), 50);
}

#[test]
fn a_zero_maximum_device_is_skipped_in_favour_of_a_usable_one() {
    let root = fixture("zero-max", &[("amdgpu_bl0", 0, 0), ("amdgpu_bl1", 40, 255)]);
    let device = discover(&root).expect("the usable device");
    assert_eq!(device.device, "amdgpu_bl1");
}

#[test]
fn the_choice_is_stable_when_two_vendor_devices_exist() {
    let root = fixture("stable", &[("panel_b", 10, 100), ("panel_a", 20, 100)]);
    assert_eq!(discover(&root).expect("a device").device, "panel_a");
    // Discovery twice must agree: an unstable choice would make the
    // slider jump between devices on every refresh.
    assert_eq!(discover(&root).expect("a device").device, "panel_a");
}

#[test]
fn no_devices_is_none_not_a_zero_level() {
    let root = fixture("empty", &[]);
    assert_eq!(discover(&root), None, "an empty tree has no device");
    // A missing tree (containers) is the same answer.
    assert_eq!(discover(Path::new("/nonexistent/backlight")), None);
    // A device with unreadable files is skipped rather than guessed at.
    let root = fixture("broken", &[]);
    std::fs::create_dir_all(root.join("broken")).expect("dir");
    assert_eq!(discover(&root), None);
}

#[test]
fn a_current_value_above_the_maximum_is_clamped_to_it() {
    // Some drivers briefly report the old range after a mode change.
    let root = fixture("clamp", &[("panel", 900, 255)]);
    let device = discover(&root).expect("a device");
    assert_eq!(
        device.current, 255,
        "stored as the maximum it cannot exceed"
    );
    assert_eq!(device.percent(), 100);
}
