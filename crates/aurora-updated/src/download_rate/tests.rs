use super::*;

#[test]
fn download_rate_reports_increment_and_stall() {
    let start = Instant::now();
    let later = start + SAMPLE_INTERVAL;
    assert_eq!(
        bytes_per_second(Some((start, 30_000)), Some((later, 130_000))),
        Some(200_000)
    );
    assert_eq!(
        bytes_per_second(Some((start, 30_000)), Some((later, 30_000))),
        Some(0)
    );
}

#[test]
fn download_rate_requires_two_monotonic_samples() {
    let start = Instant::now();
    let baseline = Some((start, 30_000));
    assert_eq!(bytes_per_second(None, baseline), None);
    assert_eq!(bytes_per_second(baseline, None), None);
    assert_eq!(bytes_per_second(baseline, baseline), None);
    assert_eq!(
        bytes_per_second(baseline, Some((start + SAMPLE_INTERVAL, 50))),
        None
    );
}
