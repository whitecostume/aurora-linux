#[test]
fn deadline_allows_render_time_and_limits_immediate_virtual_flips() {
    let mut clock = FrameClock::default();
    let now = Instant::now();
    let interval = Duration::from_millis(10);
    assert!(clock.deadline(interval).is_none());
    clock.start(now);
    clock.rendered(Duration::from_micros(1300));
    clock.flipped(now);
    assert_eq!(
        clock.deadline(interval),
        Some(now + Duration::from_millis(9))
    );
    clock.flipped(now + interval);
    assert_eq!(
        clock.deadline(interval),
        Some(now + Duration::from_millis(18))
    );
}
