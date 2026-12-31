use super::*;
#[test]
fn only_full_screen_png() {
    assert_eq!(
        destination(&["-t", "png", "-"].map(Into::into)).unwrap(),
        "-"
    );
    assert!(destination(&["-g", "100x100", "out"].map(Into::into)).is_err());
    assert!(destination(&["--help".into()]).is_err());
}
