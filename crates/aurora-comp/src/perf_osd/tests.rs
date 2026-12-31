use super::*;

#[test]
fn aggregate_cpu_excludes_iowait_and_does_not_double_count_guests() {
    let start = Cpu::parse("cpu  20 0 0 40 10 0 0 0 5 0\ncpu0 0").unwrap();
    let end = Cpu::parse("cpu  40 0 5 110 15 0 0 0 15 0").unwrap();
    assert_eq!(end.usage(start), Some(25));
    assert_eq!(start.usage(end), None);
    assert_eq!(start.usage(start), None);
    assert!(Cpu::parse("cpu0 0 1 2 3 4 5 6 7").is_none());
    assert!(Cpu::parse("cpu 1 2").is_none());
}

#[test]
fn ram_counts_reclaimable_cache_as_available() {
    let info = "MemTotal: 6291456 kB\nMemFree: 300 kB\nMemAvailable: 4194304 kB";
    assert_eq!(memory(info), Some((2097152, 6291456)));
    assert_eq!(memory("MemTotal: 1 kB"), None);
    assert_eq!(memory("MemTotal: 1 kB\nMemAvailable: 2 kB"), None);
}

#[test]
fn gpu_zero_is_reported_but_missing_or_invalid_values_are_omitted() {
    let mut reading = Reading {
        cpu: Some(12),
        fps: Some(0),
        ram: Some((2097152, 6291456)),
        gpu: gpu_percent("N/A"),
    };
    assert_eq!(reading.fields(), ["CPU 12%", "FPS 0", "RAM 2.0/6.0 GiB"]);
    assert_eq!(gpu_percent("101"), None);
    assert_eq!(gpu_percent("42\n17"), None);
    reading.gpu = gpu_percent("0\n");
    assert_eq!(reading.fields()[3], "GPU 0%");
    assert_eq!(gpu_percent(" 100 "), Some(100));
}

#[test]
fn a_fourth_counter_fits_at_fractional_and_double_scale() {
    let mut text = TextRenderer::new();
    let theme = Theme::from(&Settings::default());
    let mut reading = Reading {
        cpu: Some(100),
        fps: Some(144),
        ram: Some((16 << 20, 32 << 20)),
        gpu: None,
    };
    for scale in [1.0, 1.5, 2.0] {
        reading.gpu = None;
        let three = paint(&mut text, theme, scale, &reading.fields());
        reading.gpu = Some(100);
        let four = paint(&mut text, theme, scale, &reading.fields());
        assert_eq!(four.height, (44. * scale) as u32);
        assert!(four.width > three.width);
        let row = four.width as usize * 4;
        let start = three.width as usize * 4;
        let end = row - (PAD as f32 * scale) as usize * 4;
        let bg = theme.glass_strong[0];
        assert!(four.pixels.chunks_exact(row).any(|pixels| {
            pixels[start..end]
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[0].abs_diff(bg) > 50)
        }));
    }
}

#[test]
fn fps_uses_elapsed_time_and_returns_to_zero_when_idle() {
    let mut osd = PerfOsd::new();
    let start = osd.since;
    assert!(osd.tick(start));
    osd.frames = 90;
    assert!(!osd.tick(start + Duration::from_millis(999)));
    assert!(osd.tick(start + Duration::from_millis(1500)));
    assert_eq!(osd.fields[1], "FPS 60");
    assert!(osd.tick(start + Duration::from_millis(2500)));
    assert_eq!(osd.fields[1], "FPS 0");
}
