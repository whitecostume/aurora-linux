use super::*;

#[test]
fn the_toast_matches_the_designs_box() {
    assert_eq!(TOAST_W, 336);
    assert_eq!(TOAST_PAD, 11);
    assert_eq!(TOAST_RADIUS, 14.0_f32);
    assert_eq!(TOAST_ICON, 30);
    assert_eq!(TOAST_GAP, 8);
    assert_eq!(TOAST_MARGIN, 16);
}

#[test]
fn the_icon_sets_the_minimum_height() {
    // A short body does not shrink the toast below icon + padding.
    assert_eq!(toast_height(1), 52);
    assert_eq!(toast_height(0), 52);
}

#[test]
fn each_extra_line_adds_exactly_one_line() {
    // The cap is two body lines, so that is as tall as a toast gets.
    assert_eq!(
        toast_height(2),
        TOAST_PAD * 2 + TOAST_TITLE_H + 2 + 2 * TOAST_BODY_H
    );
    // One to two lines adds 9 px rather than a full 12: a one-line toast
    // is already at the 30 px icon's 52 px floor, so its first body line
    // shares the space the icon reserves.
    assert_eq!(toast_height(2) - toast_height(1), 9);
    // More than the cap is clipped, not stacked forever: three cards plus
    // gaps must stay inside a 800 px output.
    assert_eq!(toast_height(9), toast_height(TOAST_MAX_BODY_LINES));
}

#[test]
fn the_newest_toast_sits_against_the_corner() {
    let offsets = toast_stack(&[52, 61, 52]);
    assert_eq!(offsets[2], TOAST_MARGIN);
    assert_eq!(offsets[1], TOAST_MARGIN + 52 + TOAST_GAP);
    assert_eq!(offsets[0], TOAST_MARGIN + 52 + TOAST_GAP + 61 + TOAST_GAP);
}

#[test]
fn an_empty_stack_has_no_margins() {
    assert!(toast_stack(&[]).is_empty());
    // A lone toast is always the one against the corner.
    assert_eq!(toast_stack(&[61]), vec![TOAST_MARGIN]);
}
