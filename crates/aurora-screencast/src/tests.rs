use super::*;

#[test]
fn region_parser_validates_bounds() {
    assert_eq!(
        parse_region("10,20,640,480").unwrap(),
        CaptureRegion {
            x: 10,
            y: 20,
            width: 640,
            height: 480
        }
    );
    assert!(parse_region("10,20,0,480").is_err());
    assert!(parse_region("10,20,640").is_err());
}
