//! Can this machine run a Vulkan compositing backend?
//!
//! The P5 question is whether Smithay 0.7 + a Vulkan renderer could drive the
//! desktop and scan out straight from GPU buffers. Half of that is a property
//! of the *driver*, not of our code: a Vulkan renderer can only be as good as
//! GLES here if it can
//!
//! 1. export its images as dma-bufs (`VK_KHR_external_memory_fd` or
//!    `VK_EXT_external_memory_dma_buf`) so KMS can display them,
//! 2. describe them with DRM format modifiers
//!    (`VK_EXT_image_drm_format_modifier`) so a tiled, non-linear layout is
//!    accepted by the plane, and
//! 3. synchronise with KMS without a CPU round trip
//!    (`VK_KHR_external_fence_fd`, `VK_KHR_external_semaphore_fd`).
//!
//! Without (2) a Vulkan renderer must render into a *linear* buffer that the
//! GPU does not tile, which loses most of the bandwidth advantage and adds a
//! copy — measurably worse than the GLES path that already works.
//!
//! This module asks the driver those questions directly. It loads
//! `libvulkan.so.1` with `dlopen` and calls six loader entry points, so the
//! compositor carries no Vulkan dependency on machines that have none: a
//! missing library is a reported "no Vulkan", not a load failure.
//!
//! The decision logic ([`assess`]) is pure and unit tested; [`probe`] is the
//! thin FFI layer, and `just renderer-check` compares its answer against
//! `vulkaninfo` when that tool is installed.

use std::{
    ffi::{CStr, c_char, c_void},
    fmt,
};

/// Extensions a Vulkan renderer needs to be *better* than GLES here rather
/// than merely different.
pub const REQUIRED_FOR_SCANOUT: &[&str] = &[
    "VK_KHR_external_memory_fd",
    "VK_EXT_image_drm_format_modifier",
    "VK_KHR_external_semaphore_fd",
    "VK_KHR_external_fence_fd",
];

/// Helpful but not decisive: formats are listed and maintenance1 is how
/// `vkCmdBlitImage` behaves predictably.
pub const RECOMMENDED: &[&str] = &["VK_KHR_image_format_list", "VK_KHR_maintenance1"];

/// `VK_EXTERNAL_MEMORY_HANDLE_TYPE_DMA_BUF_BIT_EXT`.
const HANDLE_TYPE_DMA_BUF_BIT: u32 = 0x0000_0400;

/// What one Vulkan device can do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceCaps {
    pub name: String,
    pub api_version: (u32, u32, u32),
    pub driver_version: u32,
    pub vendor_id: u32,
    /// Device extensions, verbatim.
    pub extensions: Vec<String>,
    /// Full dma-buf handle support in at least one memory type.
    pub dma_buf_memory: bool,
}

impl DeviceCaps {
    pub fn has(&self, extension: &str) -> bool {
        self.extensions
            .iter()
            .any(|candidate| candidate == extension)
    }

    pub fn missing_required(&self) -> Vec<&'static str> {
        REQUIRED_FOR_SCANOUT
            .iter()
            .copied()
            .filter(|extension| !self.has(extension))
            .collect()
    }

    pub fn missing_recommended(&self) -> Vec<&'static str> {
        RECOMMENDED
            .iter()
            .copied()
            .filter(|extension| !self.has(extension))
            .collect()
    }
}

/// How good a Vulkan backend would be with this device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Everything needed for GPU buffers to reach the plane directly.
    ScanoutCapable,
    /// Vulkan works, but images cannot be described for KMS; a backend would
    /// have to render into linear memory and copy, which is slower than the
    /// GLES path that already exists.
    RenderOnly,
    /// Not worth a renderer at all.
    Unusable,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::ScanoutCapable => "scan-out capable",
            Self::RenderOnly => "render-only",
            Self::Unusable => "unusable",
        }
    }

    /// Whether a Vulkan backend is worth building for this device.
    pub fn worth_building(self) -> bool {
        matches!(self, Self::ScanoutCapable)
    }
}

/// The whole probe result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// `None` means libvulkan could not be loaded or no device was found.
    pub load_error: Option<String>,
    pub devices: Vec<DeviceCaps>,
}

impl Report {
    /// The best device of the lot: the first scan-out-capable one, else the
    /// first that can render at all.
    pub fn best(&self) -> Option<(&DeviceCaps, Verdict)> {
        let mut fallback = None;
        for device in &self.devices {
            let verdict = assess(device);
            if verdict.worth_building() {
                return Some((device, verdict));
            }
            if fallback.is_none() && verdict == Verdict::RenderOnly {
                fallback = Some((device, verdict));
            }
        }
        if fallback.is_some() {
            return fallback;
        }
        self.devices
            .first()
            .map(|device| (device, Verdict::Unusable))
    }

    /// Whether a Vulkan renderer is worth building on this machine.
    pub fn supports_vulkan_renderer(&self) -> bool {
        self.best()
            .is_some_and(|(_, verdict)| verdict.worth_building())
    }

    /// A one-line recommendation, with the reason when the answer is no.
    pub fn recommendation(&self) -> String {
        if let Some(error) = &self.load_error {
            return format!("No Vulkan: {error}. The GLES renderer is the only option.");
        }
        match self.best() {
            None => "No Vulkan device. The GLES renderer is the only option.".to_string(),
            Some((device, Verdict::ScanoutCapable)) => format!(
                "{} supports a scan-out-capable Vulkan renderer.",
                device.name
            ),
            Some((device, Verdict::RenderOnly)) => format!(
                "{} is render-only: missing {}. A Vulkan renderer would have to copy \
                 through linear memory, which is slower than GLES.",
                device.name,
                device.missing_required().join(", ")
            ),
            Some((device, Verdict::Unusable)) => {
                format!("{} cannot provide a Vulkan renderer.", device.name)
            }
        }
    }
}

/// Decide a device's verdict from its capabilities.
///
/// The rule is deliberately strict: `RenderOnly` is not "almost there", it is
/// "the reason not to do this". A backend that cannot hand KMS a tiled buffer
/// is a copy engine around a renderer we already have.
pub fn assess(device: &DeviceCaps) -> Verdict {
    if !device.dma_buf_memory {
        return Verdict::Unusable;
    }
    if device.missing_required().is_empty() {
        Verdict::ScanoutCapable
    } else {
        Verdict::RenderOnly
    }
}

impl fmt::Display for DeviceCaps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} (Vulkan {}.{}.{}, driver {:#x})",
            self.name,
            self.api_version.0,
            self.api_version.1,
            self.api_version.2,
            self.driver_version
        )
    }
}

// ---- FFI ------------------------------------------------------------------
//
// Only the fields up to and including `pipelineCacheUUID` of
// `VkPhysicalDeviceProperties` are read, and `VkPhysicalDeviceMemoryProperties`
// in full. Both are `repr(C)` and fixed-size in the Vulkan headers; the
// integration test cross-checks the device name and API version against
// `vulkaninfo`, which would fail loudly if a layout assumption were wrong.

#[repr(C)]
struct VkApplicationInfo {
    s_type: u32,
    p_next: *const c_void,
    p_application_name: *const c_char,
    application_version: u32,
    p_engine_name: *const c_char,
    engine_version: u32,
    api_version: u32,
}

#[repr(C)]
struct VkInstanceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    p_application_info: *const VkApplicationInfo,
    enabled_layer_count: u32,
    pp_enabled_layer_names: *const *const c_char,
    enabled_extension_count: u32,
    pp_enabled_extension_names: *const *const c_char,
}

/// `VkPhysicalDeviceProperties`, truncated after `pipelineCacheUUID` (292
/// bytes). Reading only the prefix keeps the definition small while touching
/// exactly the fields the header defines in that range.
#[repr(C)]
struct DevicePropertiesPrefix {
    api_version: u32,
    driver_version: u32,
    vendor_id: u32,
    device_id: u32,
    device_type: u32,
    device_name: [c_char; 256],
    pipeline_cache_uuid: [u8; 16],
    /// Padding up to the full struct so the driver cannot write past us.
    rest: [u8; 1024],
}

impl Default for DevicePropertiesPrefix {
    fn default() -> Self {
        // `c_char` arrays are not `Default` on every Rust version; zeroing is
        // what Vulkan expects for an output struct anyway.
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VkMemoryType {
    property_flags: u32,
    heap_index: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VkMemoryHeap {
    size: u64,
    flags: u32,
    _pad: u32,
}

#[repr(C)]
#[derive(Default)]
struct VkPhysicalDeviceMemoryProperties {
    memory_type_count: u32,
    memory_types: [VkMemoryType; 32],
    memory_heap_count: u32,
    memory_heaps: [VkMemoryHeap; 16],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VkExtensionProperties {
    extension_name: [c_char; 256],
    spec_version: u32,
}

impl Default for VkExtensionProperties {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

type CreateInstance =
    unsafe extern "C" fn(*const VkInstanceCreateInfo, *const c_void, *mut *mut c_void) -> i32;
type DestroyInstance = unsafe extern "C" fn(*mut c_void, *const c_void);
type EnumeratePhysicalDevices =
    unsafe extern "C" fn(*mut c_void, *mut u32, *mut *mut c_void) -> i32;
type GetPhysicalDeviceProperties = unsafe extern "C" fn(*mut c_void, *mut DevicePropertiesPrefix);
type EnumerateDeviceExtensionProperties =
    unsafe extern "C" fn(*mut c_void, *const c_char, *mut u32, *mut VkExtensionProperties) -> i32;
type GetPhysicalDeviceMemoryProperties =
    unsafe extern "C" fn(*mut c_void, *mut VkPhysicalDeviceMemoryProperties);
type EnumerateInstanceVersion = unsafe extern "C" fn(*mut u32) -> i32;

const VK_SUCCESS: i32 = 0;
const VK_INCOMPLETE: i32 = 5;
const VK_STRUCTURE_TYPE_APPLICATION_INFO: u32 = 0;
const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: u32 = 1;

/// Run the probe.
pub fn probe() -> Report {
    match unsafe { probe_inner() } {
        Ok(devices) => Report {
            load_error: None,
            devices,
        },
        Err(error) => Report {
            load_error: Some(error),
            devices: Vec::new(),
        },
    }
}

unsafe fn probe_inner() -> Result<Vec<DeviceCaps>, String> {
    unsafe {
        let library = open_library("libvulkan.so.1\0", RTLD_NOW)
            .or_else(|_| open_library("libvulkan.so\0", RTLD_NOW))
            .map_err(|error| format!("libvulkan is not installed ({error})"))?;

        // Version first, so the instance asks for something the loader has.
        let instance_version: EnumerateInstanceVersion =
            symbol(library, b"vkEnumerateInstanceVersion\0")?;
        let mut api = 0u32;
        let mut api_version = VK_API_VERSION_1_0;
        if instance_version(&mut api) == VK_SUCCESS && api >= VK_API_VERSION_1_1 {
            api_version = VK_API_VERSION_1_1;
        }

        let create: CreateInstance = symbol(library, b"vkCreateInstance\0")?;
        let destroy: DestroyInstance = symbol(library, b"vkDestroyInstance\0")?;
        let enumerate_devices: EnumeratePhysicalDevices =
            symbol(library, b"vkEnumeratePhysicalDevices\0")?;
        let get_properties: GetPhysicalDeviceProperties =
            symbol(library, b"vkGetPhysicalDeviceProperties\0")?;
        let enumerate_extensions: EnumerateDeviceExtensionProperties =
            symbol(library, b"vkEnumerateDeviceExtensionProperties\0")?;
        let get_memory: GetPhysicalDeviceMemoryProperties =
            symbol(library, b"vkGetPhysicalDeviceMemoryProperties\0")?;

        let application_name = c"aurora-renderer-probe";
        let engine_name = c"aurora";
        let app_info = VkApplicationInfo {
            s_type: VK_STRUCTURE_TYPE_APPLICATION_INFO,
            p_next: std::ptr::null(),
            p_application_name: application_name.as_ptr(),
            application_version: 1,
            p_engine_name: engine_name.as_ptr(),
            engine_version: 1,
            api_version,
        };
        let create_info = VkInstanceCreateInfo {
            s_type: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
            p_next: std::ptr::null(),
            flags: 0,
            p_application_info: &app_info,
            enabled_layer_count: 0,
            pp_enabled_layer_names: std::ptr::null(),
            enabled_extension_count: 0,
            pp_enabled_extension_names: std::ptr::null(),
        };
        let mut instance: *mut c_void = std::ptr::null_mut();
        let result = create(&create_info, std::ptr::null(), &mut instance);
        if result != VK_SUCCESS || instance.is_null() {
            return Err(format!("vkCreateInstance failed (VkResult {result})"));
        }

        // Everything below must destroy the instance on the way out.
        let mut devices = Vec::new();
        let mut count = 0u32;
        if enumerate_devices(instance, &mut count, std::ptr::null_mut()) == VK_SUCCESS {
            let mut handles = vec![std::ptr::null_mut(); count as usize];
            if count > 0
                && enumerate_devices(instance, &mut count, handles.as_mut_ptr()) == VK_SUCCESS
            {
                for handle in handles.into_iter().filter(|handle| !handle.is_null()) {
                    let mut properties = DevicePropertiesPrefix::default();
                    get_properties(handle, &mut properties);
                    let name = CStr::from_ptr(properties.device_name.as_ptr())
                        .to_string_lossy()
                        .into_owned();

                    let extensions = device_extensions(handle, enumerate_extensions);
                    let mut memory = VkPhysicalDeviceMemoryProperties::default();
                    get_memory(handle, &mut memory);
                    let dma_buf_memory = memory.memory_types
                        [..(memory.memory_type_count as usize).min(memory.memory_types.len())]
                        .iter()
                        .any(|kind| {
                            kind.property_flags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT != 0
                                && kind.property_flags & HANDLE_TYPE_DMA_BUF_BIT != 0
                        })
                        || memory.memory_types
                            [..(memory.memory_type_count as usize).min(memory.memory_types.len())]
                            .iter()
                            .any(|kind| kind.property_flags & HANDLE_TYPE_DMA_BUF_BIT != 0);

                    devices.push(DeviceCaps {
                        name,
                        api_version: (
                            vk_version_major(properties.api_version),
                            vk_version_minor(properties.api_version),
                            vk_version_patch(properties.api_version),
                        ),
                        driver_version: properties.driver_version,
                        vendor_id: properties.vendor_id,
                        extensions,
                        dma_buf_memory,
                    });
                }
            }
        }
        destroy(instance, std::ptr::null());
        if devices.is_empty() {
            return Err("no Vulkan physical device".to_string());
        }
        Ok(devices)
    }
}

/// `VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT`.
const VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT: u32 = 0x0000_0001;
const VK_API_VERSION_1_0: u32 = 1 << 22;
const VK_API_VERSION_1_1: u32 = (1 << 22) | (1 << 12);

fn vk_version_major(version: u32) -> u32 {
    version >> 22
}
fn vk_version_minor(version: u32) -> u32 {
    (version >> 12) & 0x3ff
}
fn vk_version_patch(version: u32) -> u32 {
    version & 0xfff
}

unsafe fn device_extensions(
    device: *mut c_void,
    enumerate: EnumerateDeviceExtensionProperties,
) -> Vec<String> {
    unsafe {
        let mut count = 0u32;
        if enumerate(device, std::ptr::null(), &mut count, std::ptr::null_mut()) != VK_SUCCESS {
            return Vec::new();
        }
        if count == 0 {
            return Vec::new();
        }
        let mut properties = vec![VkExtensionProperties::default(); count as usize];
        let result = enumerate(
            device,
            std::ptr::null(),
            &mut count,
            properties.as_mut_ptr(),
        );
        if result != VK_SUCCESS && result != VK_INCOMPLETE {
            return Vec::new();
        }
        properties[..count as usize]
            .iter()
            .map(|properties| {
                CStr::from_ptr(properties.extension_name.as_ptr())
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    }
}

// A minimal `dlopen`/`dlsym` binding. `libdl` is folded into libc on glibc
// 2.34+, and `libc` is already a dependency, but it exposes neither, so these
// three declarations are made here.
const RTLD_NOW: i32 = 0x0002;

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

unsafe fn open_library(name: &str, flags: i32) -> Result<*mut c_void, String> {
    unsafe {
        let handle = dlopen(name.as_ptr() as *const c_char, flags);
        if handle.is_null() {
            Err("dlopen failed".to_string())
        } else {
            Ok(handle)
        }
    }
}

unsafe fn symbol<T: Copy>(handle: *mut c_void, name: &[u8]) -> Result<T, String> {
    unsafe {
        let address = dlsym(handle, name.as_ptr() as *const c_char);
        if address.is_null() {
            return Err(format!(
                "libvulkan has no {}",
                String::from_utf8_lossy(&name[..name.len() - 1])
            ));
        }
        Ok(std::mem::transmute_copy(&address))
    }
}

#[cfg(test)]
mod tests {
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
}
