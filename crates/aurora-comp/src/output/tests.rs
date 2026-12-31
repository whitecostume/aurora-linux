use super::*;
use smithay::output::{PhysicalProperties, Subpixel};

fn output(name: &str, width: i32, height: i32) -> OutputState {
    let output = Output::new(
        name.to_string(),
        PhysicalProperties {
            size: Size::from((344, 194)),
            subpixel: Subpixel::Unknown,
            make: "Aurora".into(),
            model: "Test".into(),
        },
    );
    // The layout maths never touches the global, and creating one needs a
    // `Display`, so the tests use the constructor without it.
    OutputState::without_global(output, Size::from((width, height)), 1.0, 60_000)
}

#[test]
fn single_output_fills_the_desktop() {
    let mut layout = OutputLayout::new(output("Aurora-0", 1280, 800));
    assert_eq!(layout.desktop_size, Size::from((1280, 800)));
    assert_eq!(layout.primary().logical_size, Size::from((1280, 800)));
    assert!(!layout.relayout());
}

#[test]
fn a_second_output_is_placed_to_the_right() {
    let mut layout = OutputLayout::new(output("Aurora-0", 1280, 800));
    let index = layout.push(output("Aurora-1", 1024, 768), None);
    assert_eq!(index, 1);
    assert_eq!(layout.desktop_size, Size::from((2304, 800)));
    assert_eq!(layout.outputs[1].position, Point::from((1280, 0)));
    assert_eq!(layout.outputs[1].rect().size, Size::from((1024, 768)));
}

#[test]
fn explicit_positions_are_kept_and_normalised() {
    let mut layout = OutputLayout::new(output("Aurora-0", 1280, 800));
    layout.push(output("Aurora-1", 1024, 768), Some(Point::from((-1024, 0))));
    assert_eq!(layout.desktop_size, Size::from((2304, 800)));
    // The whole desktop is shifted so the leftmost output starts at 0.
    assert_eq!(layout.outputs[0].position, Point::from((1024, 0)));
    assert_eq!(layout.outputs[1].position, Point::from((0, 0)));
}

#[test]
fn points_map_to_outputs() {
    let mut layout = OutputLayout::new(output("Aurora-0", 1280, 800));
    layout.push(output("Aurora-1", 1024, 768), None);
    assert_eq!(layout.output_at(Point::from((100.0, 100.0))), Some(0));
    assert_eq!(layout.output_at(Point::from((1300.0, 100.0))), Some(1));
    assert_eq!(layout.output_at(Point::from((5000.0, 100.0))), None);
}

#[test]
fn output_source_matches_position_and_size() {
    let mut layout = OutputLayout::new(output("Aurora-0", 1280, 800));
    layout.push(output("Aurora-1", 1024, 768), None);
    assert_eq!(
        layout.output_source(1, 1.0),
        Rectangle::new(Point::from((1280, 0)), Size::from((1024, 768)))
    );
    assert_eq!(
        layout.output_source(1, 2.0),
        Rectangle::new(Point::from((2560, 0)), Size::from((2048, 1536)))
    );
}

#[test]
fn output_specs_are_parsed() {
    assert_eq!(
        parse_output_spec("1024x768"),
        Some(OutputSpecParts {
            size: Size::from((1024, 768)),
            position: Point::from((0, 0)),
            scale: 1.0,
            refresh_mhz: None,
        })
    );
    assert_eq!(
        parse_output_spec("1024x768+1280+0"),
        Some(OutputSpecParts {
            size: Size::from((1024, 768)),
            position: Point::from((1280, 0)),
            scale: 1.0,
            refresh_mhz: None,
        })
    );
    assert_eq!(
        parse_output_spec("1920x1080@1.5"),
        Some(OutputSpecParts {
            size: Size::from((1920, 1080)),
            position: Point::from((0, 0)),
            scale: 1.5,
            refresh_mhz: None,
        })
    );
    assert_eq!(
        parse_output_spec("1440x900+1440+128@2~144"),
        Some(OutputSpecParts {
            size: Size::from((1440, 900)),
            position: Point::from((1440, 128)),
            scale: 2.0,
            refresh_mhz: Some(144_000),
        })
    );
    assert_eq!(
        parse_output_spec("1440x900~120"),
        Some(OutputSpecParts {
            size: Size::from((1440, 900)),
            position: Point::from((0, 0)),
            scale: 1.0,
            refresh_mhz: Some(120_000),
        })
    );
    assert!(parse_output_spec("1280").is_none());
    assert!(parse_output_spec("1440x900~0").is_none());
    assert!(parse_output_spec("1440x900~abc").is_none());
}

#[test]
fn mixed_refresh_layout_reports_fastest_virtual_clock() {
    let mut layout = OutputLayout::new(output("Aurora-0", 1440, 900));
    let mut secondary = output("Aurora-1", 1440, 900);
    secondary.refresh_mhz = 144_000;
    layout.push(secondary, None);
    assert_eq!(layout.max_refresh_mhz(), 144_000);
    assert_eq!(layout.max_refresh_hz(), 144);
}
