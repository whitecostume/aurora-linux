use super::*;

#[test]
fn the_capsule_matches_the_designs_box() {
    let layout = fullscreen_chip_layout();
    assert_eq!(layout.height, 32, "the design's 32 px chip");
    assert_eq!(FS_CHIP_TOP, 10);
    assert_eq!(FS_CHIP_RIGHT, 12);
    assert_eq!(FS_CHIP_RADIUS, 9.0_f32);
    // The width is the sum of its parts, so a wider button cannot silently
    // overlap the title: 8 pad + 18 icon + 7 + 96 title + 7 + 26 sub +
    // 7 + 78 exit + 7 + 1 rule + 7 + 30 AI + 7 pad.
    assert_eq!(layout.width, 299);
}

#[test]
fn the_controls_do_not_overlap_and_stay_inside_the_capsule() {
    let layout = fullscreen_chip_layout();
    let ordered = [
        layout.icon,
        layout.title,
        layout.subtitle,
        layout.exit,
        layout.separator,
        layout.ai,
    ];
    for pair in ordered.windows(2) {
        assert!(
            pair[0].x + pair[0].width <= pair[1].x,
            "{} overlaps {}",
            pair[0].x + pair[0].width,
            pair[1].x
        );
    }
    let last = &layout.ai;
    assert_eq!(
        last.x + last.width,
        f64::from(layout.width - FS_PAD_RIGHT),
        "the AI button ends at the right padding"
    );
}

#[test]
fn the_buttons_are_vertically_centred() {
    let layout = fullscreen_chip_layout();
    for button in [layout.exit, layout.ai] {
        let centre = button.y + button.height / 2.0;
        assert!((centre - f64::from(FS_CHIP_H) / 2.0).abs() < 0.001);
    }
}

#[test]
fn the_capsule_sits_just_inside_the_screen_edge() {
    // The summon band itself is `aurora_common::theme::pointer_at_top_edge`
    // and is tested there, because the compositor is what evaluates it.
    // What belongs here is the design's placement: 10 px from the top and
    // 12 from the right, so the capsule appears exactly where the pointer
    // was summoned from.
    assert_eq!(FS_CHIP_TOP, 10);
    assert_eq!(FS_CHIP_RIGHT, 12);
}
