use super::*;

#[test]
fn cards_keep_the_delivered_size_on_an_offset_narrow_output() {
    let switcher = Switcher::new((1..=6).collect(), 5, 1, 0, true);
    let output = Rectangle::new(Point::from((1440, 0)), Size::from((800, 600)));
    let layout = switcher.layout(output);
    assert_eq!(layout.count, 3);
    assert_eq!(layout.first, 3);
    assert_eq!(layout.panel.size, Size::from((642, 239)));
    assert_eq!(layout.panel.loc, Point::from((1519, 180)));
    assert_eq!(layout.card(2).size, Size::from((196, 144)));
    assert_eq!(layout.card(2).loc, Point::from((1946, 229)));
    assert!(!switcher.animating());
}

#[test]
fn switcher_springs_enter_and_reverse_selection_mid_flight() {
    let mut switcher = Switcher::new(vec![1, 2, 3, 4], 1, 0, 0, false);
    assert!(switcher.animating());
    switcher.set_selected(3, false);
    for _ in 0..4 {
        switcher.step(1. / 60., false);
    }
    let mid = switcher.selection.position();
    assert!(mid > 1.1 && mid < 2.9);
    // Reverse selection mid-flight without jumping.
    switcher.set_selected(0, false);
    assert_eq!(switcher.selection.position(), mid);
    for _ in 0..180 {
        switcher.step(1. / 60., false);
    }
    assert!(!switcher.animating());
    assert_eq!(switcher.selection.position().round() as i32, 0);
    assert!((switcher.progress.position() - 1.0).abs() < 0.01);
}
