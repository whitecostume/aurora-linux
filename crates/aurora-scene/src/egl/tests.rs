use super::*;

#[test]
fn egl_damage_rects_flip_y_axis_to_bottom_left() {
    let rects = [Rect::xywh(10, 20, 40, 30), Rect::xywh(0, 0, 100, 10)];
    assert_eq!(
        to_egl_damage_rects(&rects, 200),
        vec![10, 150, 40, 30, 0, 190, 100, 10]
    );
}
