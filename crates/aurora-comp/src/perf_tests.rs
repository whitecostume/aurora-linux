use super::*;

#[test]
fn percentiles_use_the_sorted_values() {
    let stats = perf_stats(&[5.0, 1.0, 3.0, 2.0, 4.0]);
    assert_eq!(stats["p50"].as_f64(), Some(3.0));
    assert_eq!(stats["p95"].as_f64(), Some(5.0));
    assert_eq!(stats["p99"].as_f64(), Some(5.0));
    assert_eq!(stats["max"].as_f64(), Some(5.0));
    assert_eq!(stats["mean"].as_f64(), Some(3.0));
    let empty = perf_stats(&[]);
    assert_eq!(empty["p95"].as_f64(), Some(0.0));
}

#[test]
fn the_recorder_skips_warmup_and_writes_json() {
    let path = std::env::temp_dir().join(format!("aurora-perf-{}.json", std::process::id()));
    let mut recorder = PerfRecorder::new(true, 1);
    recorder.record(Duration::from_millis(1), Duration::from_millis(16));
    recorder.record(Duration::from_millis(2), Duration::from_millis(16));
    recorder.record(Duration::from_millis(3), Duration::from_millis(16));
    recorder.write(&path, "test", 60, 3).unwrap();
    let report: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(report["frames"].as_u64(), Some(2));
    assert_eq!(report["total_frames"].as_u64(), Some(3));
    assert_eq!(report["backend"].as_str(), Some("test"));
    assert_eq!(report["render_ms"]["max"].as_f64(), Some(3.0));
    assert!(report["peak_rss_kb"].as_u64().unwrap() > 0);
    let _ = fs::remove_file(&path);
}

#[test]
fn proc_helpers_report_real_numbers() {
    assert!(clock_ticks_per_second() > 0);
    assert!(process_status_kb("VmRSS:") > 0);
    // Call it once so a malformed /proc parser panics here, not at exit.
    let _ = process_cpu_ticks();
}
