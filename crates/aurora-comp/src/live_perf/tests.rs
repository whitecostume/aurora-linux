use super::*;
use crate::output::OutputState;
use smithay::{
    output::{Output, PhysicalProperties, Subpixel},
    utils::Size,
};

#[test]
fn cache_samples_exclude_warmup_and_distinguish_damage() {
    let mut stats = CacheStats::default();
    stats.updated(800, 520, false);
    let start = stats;
    stats.hits += 2;
    stats.updated(64, 64, true);
    stats.updated(800, 520, false);
    let delta = stats.since(start);
    assert_eq!((delta.hits, delta.partial, delta.full), (2, 1, 1));
    assert_eq!(delta.painted_pixels, 800 * 520 + 64 * 64);
}

#[test]
fn cadence_uses_the_actual_output_period() {
    assert_eq!(missed_refreshes(&[], 60_000), None);
    assert_eq!(missed_refreshes(&[16.6, 33.3, 16.7], 60_000), Some(25.));
    assert_eq!(missed_refreshes(&[8.3, 16.7], 120_000), Some(33.333));
    assert_eq!(missed_refreshes(&[6.94, 6.95, 6.94], 144_000), Some(0.));
}

#[test]
fn hardware_cadence_does_not_bridge_missing_timestamps() {
    let mut stats = Presentation::default();
    for t in [Some(10), Some(20), None, Some(60)] {
        stats.record(t.map(Duration::from_millis), false);
    }
    assert_eq!(stats.flips, 4);
    assert_eq!(stats.intervals, [10.0]);
}

#[test]
fn motion_after_submission_belongs_to_the_next_flip() {
    let mut stats = Presentation {
        motion: Some(Duration::from_millis(10)),
        ..Default::default()
    };
    stats.submit(true);
    stats.motion = Some(Duration::from_millis(15));
    stats.record(Some(Duration::from_millis(17)), false);
    stats.submit(true);
    stats.record(Some(Duration::from_millis(25)), false);
    stats.motion = Some(Duration::from_millis(26));
    stats.submit(false);
    stats.record(Some(Duration::from_millis(40)), false);
    assert_eq!(stats.motion_to_flip, [7., 10.]);
}

#[test]
fn fdinfo_parses_amdgpu_xe_generic_and_deduplicates_clients() {
    let amdgpu = "\
pos:\t0
flags:\t02100002
drm-driver:\tamdgpu
drm-client-id:\t42
drm-memory-vram:\t128 MiB
drm-memory-gtt:\t32768 KiB
drm-resident-vram:\t96 MiB
drm-total-vram:\t128 MiB
drm-total-gtt:\t32 MiB
";
    let dup = amdgpu;
    let parsed_a = parse_drm_fdinfo(amdgpu).expect("amdgpu parsed");
    let parsed_dup = parse_drm_fdinfo(dup).expect("amdgpu dup parsed");
    let agg = aggregate_drm_fdinfo([parsed_a, parsed_dup]).expect("aggregated");
    assert_eq!(agg.driver, "amdgpu");
    assert_eq!(agg.clients, 1, "same drm-client-id must not double-count");
    assert_eq!(agg.vram_kb, 96 * 1024);
    assert_eq!(agg.gtt_kb, 32 * 1024);
    assert_eq!(agg.total_kb, 160 * 1024);

    let intel_xe = "\
drm-driver:\txe
drm-client-id:\t7
drm-resident-local0:\t64 MiB
drm-resident-system0:\t12288 KiB
drm-total-local0:\t80 MiB
drm-total-system0:\t16 MiB
";
    let xe = parse_drm_fdinfo(intel_xe).expect("xe parsed");
    assert_eq!(xe.driver, "xe");
    assert_eq!(xe.vram_kb, 64 * 1024);
    assert_eq!(xe.gtt_kb, 12288);
    assert_eq!(xe.resident_kb, 64 * 1024 + 12288);
    assert_eq!(xe.total_kb, 96 * 1024);

    let generic = "\
drm-driver:\tvirtio_gpu
drm-client-id:\t3
drm-resident-memory:\t4096 KiB
drm-total-memory:\t8192 KiB
";
    let virtio = parse_drm_fdinfo(generic).expect("virtio_gpu parsed");
    assert_eq!(virtio.resident_kb, 4096);
    assert_eq!(virtio.total_kb, 8192);

    // Non-DRM fdinfo (such as pipes or sockets) is ignored cleanly.
    assert!(parse_drm_fdinfo("pos:\t0\nflags:\t02000002\n").is_none());
}

#[test]
fn gpu_stage_aggregation_sums_multi_output_calls_per_frame() {
    let mut gpu = GpuSample::default();
    // Frame 1: dual-output frame runs Blur twice + Windows + Composite.
    gpu.record_gpu_frame(&[
        (GpuStage::Windows, 0.8),
        (GpuStage::Blur, 0.5),
        (GpuStage::Blur, 0.7),
        (GpuStage::Composite, 2.0),
    ]);
    // Frame 2: cached windows, only Composite runs.
    gpu.record_gpu_frame(&[(GpuStage::Composite, 1.5)]);

    assert_eq!(gpu.ms.len(), 2);
    assert!((gpu.ms[0] - 4.0).abs() < 1e-6);
    assert!((gpu.ms[1] - 1.5).abs() < 1e-6);
    assert_eq!(gpu.stage_ms[GpuStage::Windows as usize], vec![0.8]);
    assert_eq!(gpu.stage_ms[GpuStage::Blur as usize], vec![1.2]);
    assert_eq!(gpu.stage_ms[GpuStage::Composite as usize], vec![2.0, 1.5]);
    assert!(gpu.stage_ms[GpuStage::Shell as usize].is_empty());
}

#[test]
fn mixed_refresh_presentation_tracks_each_output_independently() {
    let make_output = |name: &str, refresh_mhz: i32| {
        let output = Output::new(
            name.to_string(),
            PhysicalProperties {
                size: Size::from((344, 194)),
                subpixel: Subpixel::Unknown,
                make: "Aurora".into(),
                model: "Test".into(),
            },
        );
        OutputState::new(output, None, Size::from((1920, 1080)), 1.0, refresh_mhz)
    };
    let mut layout = OutputLayout::new(make_output("DP-1", 60_000));
    layout.push(make_output("DP-2", 144_000), None);
    layout.push(make_output("HDMI-A-1", 120_000), None);

    let mut pres: HashMap<usize, Presentation> = HashMap::new();
    // DP-1 (60 Hz): drops one refresh (33.3 ms gap among 16.67 ms flips).
    let p0 = pres.entry(0).or_default();
    for us in [0u64, 16_667, 50_000, 66_667] {
        p0.record(Some(Duration::from_micros(us)), false);
    }
    // DP-2 (144 Hz): clean independent 6.944 ms cadence (0% missed).
    let p1 = pres.entry(1).or_default();
    for step in 0u64..10 {
        p1.record(Some(Duration::from_micros(step * 6_944)), false);
    }
    // HDMI-A-1 (120 Hz VRR): variable refresh omits missed percentage.
    let p2 = pres.entry(2).or_default();
    for us in [0u64, 9_500, 21_000] {
        p2.record(Some(Duration::from_micros(us)), true);
    }

    let report = presentation_report(&layout, &pres);
    let rows = report.as_array().expect("presentation array");
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["output"], "DP-1");
    assert_eq!(rows[0]["refresh_hz"], 60);
    assert_eq!(rows[0]["flips"], 4);
    assert_eq!(rows[0]["missed_refresh_percent"], 25.0);

    assert_eq!(rows[1]["output"], "DP-2");
    assert_eq!(rows[1]["refresh_hz"], 144);
    assert_eq!(rows[1]["flips"], 10);
    assert_eq!(rows[1]["missed_refresh_percent"], 0.0);

    assert_eq!(rows[2]["output"], "HDMI-A-1");
    assert_eq!(rows[2]["refresh_hz"], 120);
    assert_eq!(rows[2]["variable_refresh"], true);
    assert!(rows[2]["missed_refresh_percent"].is_null());
}
