use super::*;

#[test]
fn fedora_base_uses_the_distribution_id_and_release() {
    assert_eq!(
        fedora_version("ID=fedora\nVERSION_ID=44").as_deref(),
        Some("44")
    );
    assert_eq!(
        fedora_version("VERSION_ID=\"45\"\nID='fedora'").as_deref(),
        Some("45")
    );
    assert_eq!(fedora_version("ID=ubuntu\nVERSION_ID=24.04"), None);
    assert_eq!(fedora_version("ID=fedora\nVERSION_ID=rawhide"), None);
    assert_eq!(fedora_version("ID=fedora"), None);
}

#[test]
fn the_kernel_release_is_the_first_line() {
    assert_eq!(
        parse_kernel("6.14.2-aurora\n"),
        Some("6.14.2-aurora".into())
    );
    assert_eq!(parse_kernel("\n"), None);
    assert_eq!(parse_kernel(""), None);
}

#[test]
fn the_processor_drops_the_clock_and_counts_threads() {
    // The real x86 format: one block per logical CPU.
    let cpuinfo = "\
processor\t: 0
vendor_id\t: GenuineIntel
model name\t: Intel(R) Core(TM) i7-1165G7 @ 2.80GHz
cpu MHz\t\t: 2800.000

processor\t: 1
vendor_id\t: GenuineIntel
model name\t: Intel(R) Core(TM) i7-1165G7 @ 2.80GHz
cpu MHz\t\t: 2800.000
";
    let processor = parse_processor(cpuinfo).unwrap_or_default();
    assert!(processor.contains("Intel(R) Core(TM) i7-1165G7"));
    // The thread suffix is localized; both the number and the separator
    // survive every language.
    assert!(processor.contains("2"), "{processor}");
    assert!(processor.contains('·'), "{processor}");
    // A single-processor machine says nothing about threads.
    let single = "processor\t: 0\nmodel name\t: ARMv8 Processor rev 1 (v8l)\n";
    assert_eq!(
        parse_processor(single).as_deref(),
        Some("ARMv8 Processor rev 1 (v8l)")
    );
    assert_eq!(parse_processor("vendor_id\t: GenuineIntel\n"), None);
}

#[test]
fn memory_is_reported_in_gib_and_rounded_by_scale() {
    // The process locale is shared with the language-switching tests.
    let _language = crate::tests::LANGUAGE_LOCK.lock().unwrap();
    // 16 GiB minus the usual reserved hole.
    assert_eq!(
        parse_memory("MemTotal:       16264916 kB\n").as_deref(),
        Some("16 GiB")
    );
    // An 8 GB machine must not read as "8.0 GiB" — and a 7.7 GiB usable
    // figure keeps its decimal instead of rounding up to 8.
    assert_eq!(
        parse_memory("MemTotal:        8064220 kB\n").as_deref(),
        Some("7.7 GiB")
    );
    assert_eq!(parse_memory("MemFree:          812 kB\n"), None);
}

#[test]
fn graphics_lists_bound_card_drivers_and_ignores_other_nodes() {
    let drm = tempfile::tempdir().unwrap();
    let root = drm.path();
    assert_eq!(graphics_drivers(root), None);
    for (card, driver) in [
        ("card0", "vboxvideo"),
        ("card1", "amdgpu"),
        ("card2", "amdgpu"),
        ("renderD128", "nouveau"),
        ("card0-HDMI-A-1", "i915"),
    ] {
        let device = root.join(card).join("device");
        fs::create_dir_all(&device).unwrap();
        std::os::unix::fs::symlink(format!("../../../drivers/{driver}"), device.join("driver"))
            .unwrap();
    }
    fs::create_dir_all(root.join("card3")).unwrap();
    assert_eq!(graphics_drivers(root).as_deref(), Some("amdgpu, vboxvideo"));
    fs::remove_file(root.join("card0/device/driver")).unwrap();
    assert_eq!(graphics_drivers(root).as_deref(), Some("amdgpu"));
}

#[test]
fn an_unreadable_machine_still_produces_rows() {
    // The page must draw the same number of rows whether or not /proc
    // answered, or the card's height would depend on the host.
    let machine = Machine::default();
    let rows = machine.rows();
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|(_, value)| !value.trim().is_empty()));
}
