use super::*;

fn device(extensions: &[&str], dma_buf_memory: bool) -> DeviceCaps {
    DeviceCaps {
        name: "Test GPU".to_string(),
        api_version: (1, 3, 0),
        driver_version: 0x0102_0304,
        vendor_id: 0x10de,
        extensions: extensions.iter().map(|value| value.to_string()).collect(),
        dma_buf_memory,
    }
}

const FULL: &[&str] = &[
    "VK_KHR_external_memory_fd",
    "VK_EXT_image_drm_format_modifier",
    "VK_KHR_external_semaphore_fd",
    "VK_KHR_external_fence_fd",
    "VK_KHR_image_format_list",
    "VK_KHR_maintenance1",
];

#[test]
fn a_driver_with_the_full_set_is_scanout_capable() {
    let caps = device(FULL, true);
    assert_eq!(assess(&caps), Verdict::ScanoutCapable);
    assert!(caps.missing_required().is_empty());
    assert!(caps.missing_recommended().is_empty());
    assert!(Verdict::ScanoutCapable.worth_building());
}

#[test]
fn missing_the_format_modifier_extension_is_the_usual_render_only_case() {
    // This is the lavapipe case and the reason the spike says no on the
    // development host: GPU output cannot be described to KMS, so a
    // Vulkan renderer would have to go through linear memory.
    let without_modifier: Vec<&str> = FULL
        .iter()
        .copied()
        .filter(|extension| *extension != "VK_EXT_image_drm_format_modifier")
        .collect();
    let caps = device(&without_modifier, true);
    assert_eq!(assess(&caps), Verdict::RenderOnly);
    assert_eq!(
        caps.missing_required(),
        ["VK_EXT_image_drm_format_modifier"]
    );
    assert!(!Verdict::RenderOnly.worth_building());
}

#[test]
fn a_device_that_cannot_export_dma_bufs_is_unusable_whatever_else_it_has() {
    let caps = device(FULL, false);
    assert_eq!(assess(&caps), Verdict::Unusable);
    assert!(!Verdict::Unusable.worth_building());
}

#[test]
fn missing_sync_extensions_also_downgrade_a_device() {
    let without_fences: Vec<&str> = FULL
        .iter()
        .copied()
        .filter(|extension| !extension.contains("external_fence_fd"))
        .collect();
    assert_eq!(assess(&device(&without_fences, true)), Verdict::RenderOnly);
}

#[test]
fn the_best_device_is_preferred_over_a_render_only_one() {
    let report = Report {
        load_error: None,
        devices: vec![
            device(&["VK_KHR_external_memory_fd"], true),
            device(FULL, true),
        ],
    };
    let (device, verdict) = report.best().expect("a device");
    assert_eq!(device.name, "Test GPU");
    assert_eq!(verdict, Verdict::ScanoutCapable);
    assert!(report.supports_vulkan_renderer());
}

#[test]
fn a_render_only_machine_says_why_in_its_recommendation() {
    let report = Report {
        load_error: None,
        devices: vec![device(&["VK_KHR_external_memory_fd"], true)],
    };
    assert!(!report.supports_vulkan_renderer());
    let line = report.recommendation();
    assert!(line.contains("render-only"), "{line}");
    assert!(line.contains("VK_EXT_image_drm_format_modifier"), "{line}");
    assert!(line.contains("slower than GLES"), "{line}");
}

#[test]
fn no_vulkan_at_all_is_a_clear_answer_not_a_failure() {
    let report = Report {
        load_error: Some("libvulkan is not installed".to_string()),
        devices: Vec::new(),
    };
    assert!(!report.supports_vulkan_renderer());
    assert!(report.best().is_none());
    assert!(report.recommendation().contains("No Vulkan"));
}

#[test]
fn a_device_without_vulkan_is_reported_without_its_extensions() {
    let caps = device(&[], false);
    assert_eq!(assess(&caps), Verdict::Unusable);
    assert_eq!(caps.missing_required().len(), REQUIRED_FOR_SCANOUT.len());
    assert_eq!(caps.missing_recommended().len(), RECOMMENDED.len());
}

// The FFI path itself: on a machine with libvulkan this must find the
// device `vulkaninfo` names. A wrong struct layout would show a garbled
// name or an impossible API version, so the assertions are about
// plausibility, not a specific GPU.
#[test]
fn the_probe_either_reports_a_plausible_device_or_a_reason() {
    let report = probe();
    if let Some(error) = &report.load_error {
        assert!(!error.is_empty());
        return;
    }
    let (device, _) = report.best().expect("a device when there is no error");
    assert!(!device.name.is_empty(), "the device name came back empty");
    assert!(
        device.name.is_ascii(),
        "the device name is garbled: {:?}",
        device.name
    );
    let (major, minor, patch) = device.api_version;
    assert_eq!(major, 1, "Vulkan is at 1.x, got {major}.{minor}.{patch}");
    assert!(minor <= 5, "implausible minor version {minor}");
    assert!(device.vendor_id != 0, "no vendor id; likely a bad layout");
    assert!(
        device.extensions.iter().any(|name| name.starts_with("VK_")),
        "no extensions parsed"
    );
}
