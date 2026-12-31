use super::*;

#[test]
fn format_elapsed_renders_tabular_mm_ss() {
    assert_eq!(format_elapsed(0), "00:00");
    assert_eq!(format_elapsed(14), "00:14");
    assert_eq!(format_elapsed(75), "01:15");
    assert_eq!(format_elapsed(3661), "61:01");
}

#[test]
fn handle_resize_respects_min_size_and_output_bounds() {
    let sel = Region::new(200, 150, 400, 300);
    let shrunk = resize_with_handle(sel, Handle::TopLeft, 700.0, 600.0, 1440.0, 900.0);
    assert!(shrunk.width >= MIN_SEL);
    assert!(shrunk.height >= MIN_SEL);
    let expanded = resize_with_handle(sel, Handle::BottomRight, 2000.0, 1200.0, 1440.0, 900.0);
    assert!(expanded.x + expanded.width <= 1440.0);
    assert!(expanded.y + expanded.height <= 900.0);
}

#[test]
fn delay_cycles_through_off_three_five() {
    assert_eq!(CaptureDelay::Off.cycle(), CaptureDelay::Three);
    assert_eq!(CaptureDelay::Three.cycle(), CaptureDelay::Five);
    assert_eq!(CaptureDelay::Five.cycle(), CaptureDelay::Off);
}
