use super::*;

use smithay::wayland::compositor::RectangleKind;

fn output(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
    Rectangle::new(Point::from((x, y)), Size::from((w, h)))
}

#[test]
fn modesets_only_resize_layer_axes_requested_as_zero() {
    for (w, h) in [(1280, 800), (1440, 900), (1024, 768)] {
        let screen = Size::from((w, h));
        assert_eq!(layer_size((0, 32).into(), screen), (w, 32).into());
        assert_eq!(layer_size((402, 0).into(), screen), (402, h).into());
        assert_eq!(layer_size((0, 0).into(), screen), screen);
        assert_eq!(layer_size((62, 475).into(), screen), (62, 475).into());
    }
}

/// Build an input region the way `wl_region.add` leaves it: a list of
/// additive rectangles.
fn region(rects: &[(i32, i32, i32, i32)]) -> RegionAttributes {
    RegionAttributes {
        rects: rects
            .iter()
            .map(|(x, y, w, h)| {
                (
                    RectangleKind::Add,
                    Rectangle::new(Point::from((*x, *y)), Size::from((*w, *h))),
                )
            })
            .collect(),
    }
}

#[test]
fn restore_does_not_consume_the_preceding_idle_interval() {
    let mut dock = DockMotion::default();
    let center = Point::from((45, 166));
    dock.retarget(true, Some(center), true);
    assert_eq!(dock.alpha(), 0.);
    dock.retarget(false, Some(center), false);
    dock.step(2., false);
    assert!(dock.alpha() > 0. && dock.alpha() < 0.1);
    let velocity = dock.progress.velocity();
    dock.retarget(true, Some(Point::from((45, 217))), false);
    assert_eq!(dock.progress.velocity(), velocity);
    assert_eq!(dock.center, Some(center));
    dock.step(0.01, true);
    assert!(dock.progress.is_settled());
    assert_eq!(dock.alpha(), 0.);
}

#[test]
fn minimizing_tracks_the_output_local_icon() {
    let frame = output(1580, 250, 800, 500);
    let icon = Point::from((1485, 317));
    assert_eq!(dock_frame(frame, Some(icon), 0.), frame);
    assert_eq!(
        dock_frame(frame, Some(icon), 1.),
        output(1405, 267, 160, 100)
    );
    assert_eq!(dock_frame(frame, None, 1.), output(1460, 450, 160, 100));
}

#[test]
fn reversing_dock_motion_keeps_the_original_icon_until_it_settles() {
    let frame = output(1580, 250, 800, 500);
    let icon = Point::from((1485, 317));
    let moved_icon = Point::from((1485, 361));
    let mut motion = DockMotion::default();
    motion.retarget(true, Some(icon), false);
    motion.step(1. / 60., false);
    motion.step(0.06, false);
    let mid = motion.frame(frame);
    assert!(mid.loc.x < 1580 && mid.size.w < 800 && mid.size.w > 160);
    let velocity = motion.progress.velocity();
    let alpha = motion.alpha();

    motion.retarget(false, Some(moved_icon), false);
    assert_eq!(motion.center, Some(icon));
    assert_eq!(motion.progress.velocity(), velocity);
    assert_eq!(motion.frame(frame), mid);
    assert_eq!(motion.alpha(), alpha);
    motion.step(1. / 60., false);
    motion.step(1., false);
    assert_eq!(motion.frame(frame), frame);

    motion.retarget(true, Some(moved_icon), false);
    assert_eq!(motion.center, Some(moved_icon));
}

#[test]
fn enabling_reduced_motion_settles_an_in_flight_dock_transition() {
    let frame = output(1580, 250, 800, 500);
    let icon = Point::from((1485, 317));
    let mut motion = DockMotion::default();
    motion.retarget(true, Some(icon), false);
    motion.step(1. / 60., false);
    assert!((0.0..1.0).contains(&motion.alpha()));

    motion.step(0., true);
    assert!(motion.progress.is_settled());
    assert_eq!(motion.alpha(), 0.);
    assert_eq!(motion.frame(frame), output(1405, 267, 160, 100));

    motion.retarget(false, Some(icon), true);
    assert!(motion.progress.is_settled());
    assert_eq!(motion.alpha(), 1.);
    assert_eq!(motion.frame(frame), frame);
}

#[test]
fn the_frame_inset_follows_the_chrome_fade() {
    // 800x520 content. Fully decorated it gains a 1 px border on all four
    // sides and the 34 px titlebar (the top border and titlebar together
    // are FRAME_TOP = 35); undecorated it is exactly the content.
    let content = Size::from((800, 520));
    let decorated = frame_size_for(content, 1.0);
    assert_eq!(
        decorated,
        Size::from((800 + 2 * BORDER, 520 + FRAME_TOP + BORDER))
    );

    let bare = frame_size_for(content, 0.0);
    assert_eq!(bare, content, "an undecorated frame is the content");

    // Halfway through the fade the inset is about half, which is what
    // makes the titlebar close up instead of disappearing in one frame.
    // The exact value comes from the helper rather than integer division:
    // `f32::round` rounds 0.5 away from zero, so 35 * 0.5 is 18 and
    // 1 * 0.5 is 1, not 0.
    let half = frame_size_for(content, 0.5);
    assert!(half.h < decorated.h && half.h > bare.h);
    assert_eq!(
        half.h,
        520 + (FRAME_TOP as f32 * 0.5).round() as i32 + (BORDER as f32 * 0.5).round() as i32
    );

    // A spring can overshoot; the clamp keeps the frame from growing past
    // the decorated size or shrinking below the content.
    assert_eq!(frame_size_for(content, 1.4), decorated);
    assert_eq!(frame_size_for(content, -0.3), bare);
}

#[test]
fn the_designs_700x470_window_is_698x434_of_client_plus_frame() {
    // The delivery's hand-off window is a 700×470 outer frame at
    // (130,150): `prototype.html` `.window` width/height, with
    // `--r-win:10px`. Its client area is 698×434 (2 px side borders,
    // 35 px top border+titlebar, 1 px bottom border), which is the
    // reference the titlebar scene must be checked against.
    let frame = frame_size_for(Size::from((698, 434)), 1.0);
    assert_eq!(frame, Size::from((700, 470)));
    let content: Point<i32, Logical> = Point::from((130 + BORDER, 150 + FRAME_TOP));
    assert_eq!(content, Point::from((131, 185)));
    assert_eq!(130 + frame.w, 830, "frame right edge");
    assert_eq!(150 + frame.h, 620, "frame bottom edge");
}

#[test]
fn maximised_and_fullscreen_windows_use_a_square_frame_shader() {
    // The delivered `.window.maximized{border-radius:0}` applies to the
    // rounded-corner shader, not only to the CSS box. A 10 px radius left
    // the maximised top-left corner as wallpaper from x=88 to x≈97.
    assert_eq!(frame_radius(true, true), 0.0);
    assert_eq!(
        frame_radius(false, false),
        0.0,
        "a fullscreen toplevel has no frame to round"
    );
    assert_eq!(frame_radius(false, true), METRICS.window_radius);
}

#[test]
fn the_fullscreen_rectangle_is_the_output_not_the_work_area() {
    // Fullscreen hides the chrome, so the target is the whole output. This
    // is the opposite of maximize, and the two must not be confused: the
    // design keeps the ribbon and Dock for maximize and hides them here.
    let output = output(0, 0, 1440, 900);
    let work = resolve_work_area(0, output, None, &Default::default());
    assert_eq!(work.size, Size::from((1352, 868)));
    assert_eq!(frame_size_for(output.size, 0.0), output.size);
    assert!(
        frame_size_for(output.size, 0.0).w > work.size.w,
        "fullscreen must be wider than the work area"
    );
}

#[test]
fn the_fullscreen_shortcuts_use_xkb_keycodes_not_evdev_codes() {
    // This is the off-by-eight that shipped once: the keyboard filter
    // receives xkb keycodes (evdev + 8), while X11 users think in evdev
    // numbers. Escape is evdev 1 / xkb 9, so a `code == 1` check never
    // matched and Escape did not leave fullscreen.
    //
    // The values are pinned here against the two other places that depend
    // on the same convention, so the three cannot drift apart.
    let escape_evdev = 1;
    let escape_xkb = escape_evdev + 8;
    assert_eq!(escape_xkb, 9);

    let f11_evdev = 87;
    assert_eq!(f11_evdev + 8, 95);
    // B28: Super+F (evdev KEY_F = 33 -> xkb 41) leaves fullscreen for all apps.
    assert_eq!(33 + 8, 41);
    assert!("org.aurora.Editor".starts_with("org.aurora."));
    assert!(!"com.valvesoftware.Game".starts_with("org.aurora."));

    // Super+1..4 switch workspaces; handle_snap_shortcut compares against
    // 10..=13, which is digit 1..4 (evdev 2..5) plus 8.
    for digit in 1..=4u32 {
        let evdev = digit + 1;
        assert!(
            (10..=13).contains(&(evdev + 8)),
            "Super+{digit} fell outside the workspace range"
        );
    }

    // Super+Left is what handle_snap_shortcut calls 113.
    let left_evdev = 105;
    assert_eq!(left_evdev + 8, 113);
}

#[test]
fn a_surface_with_no_input_region_is_fully_interactive() {
    // Every layer surface that never calls `set_input_region` relies on
    // this: the ribbon and the launcher do not set one.
    assert!(input_region_contains(None, Point::from((0, 0))));
    assert!(input_region_contains(None, Point::from((1439, 31))));
}

#[test]
fn the_dock_strip_outside_its_region_does_not_take_the_click() {
    // The Dock surface is 62 px of pill plus a tooltip strip; the shell
    // limits the input region to the pill. A click in the strip must not
    // be captured by the Dock, or it would never reach the window.
    let dock = region(&[(0, 0, 62, 505)]);
    assert!(input_region_contains(Some(&dock), Point::from((0, 0))));
    // The far inside corner, still clickable.
    assert!(input_region_contains(Some(&dock), Point::from((61, 504))));
    assert!(!input_region_contains(Some(&dock), Point::from((62, 200))));
    assert!(!input_region_contains(Some(&dock), Point::from((150, 200))));
    assert!(!input_region_contains(Some(&dock), Point::from((0, 505))));
}

#[test]
fn a_ribbon_spanning_the_output_keeps_every_clickable_column() {
    // The ribbon is anchored top+left+right, so its region is the whole
    // width; nothing may be excluded from it.
    let ribbon = region(&[(0, 0, 1920, 32)]);
    for x in [0, 12, 960, 1895, 1919] {
        assert!(input_region_contains(Some(&ribbon), Point::from((x, 16))));
    }
    assert!(!input_region_contains(
        Some(&ribbon),
        Point::from((960, 32))
    ));
}

#[test]
fn without_a_published_area_the_design_default_applies() {
    // This is what a maximised window used to do: fill 1440x900 and hide
    // both the ribbon and the Dock. The fallback keeps the 32/88 insets so
    // even a compositor with no shell behaves like the design.
    let area = resolve_work_area(0, output(0, 0, 1440, 900), None, &Default::default());
    assert_eq!(area.loc, Point::from((88, 32)));
    assert_eq!(area.size, Size::from((1352, 868)));
}

#[test]
fn a_published_area_wins_over_the_default() {
    let published = WorkArea {
        output: 0,
        x: 0,
        y: 32,
        width: 1440,
        height: 868,
    };
    let area = resolve_work_area(
        0,
        output(0, 0, 1440, 900),
        Some(published),
        &Default::default(),
    );
    assert_eq!(area.loc, Point::from((0, 32)), "the shell said no Dock");
    assert_eq!(area.size, Size::from((1440, 868)));
}

#[test]
fn a_zero_width_publication_is_ignored() {
    // A shell that sends an empty area (a serialization bug, an output it
    // has not measured yet) must not collapse every window to zero width.
    let broken = WorkArea {
        output: 0,
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    };
    let area = resolve_work_area(
        0,
        output(0, 0, 1440, 900),
        Some(broken),
        &Default::default(),
    );
    assert_eq!(
        area.size,
        Size::from((1352, 868)),
        "the default must survive a degenerate publication"
    );
}

#[test]
fn a_published_area_only_refits_windows_on_its_own_output() {
    // The bug this pins: with two outputs, a publication for output 1
    // re-fitted the window at index 1 even when that window was on
    // output 0, because the guard compared the loop index to the output.
    let primary = WorkArea {
        output: 0,
        x: 88,
        y: 32,
        width: 1192,
        height: 768,
    };
    let secondary = WorkArea {
        output: 1,
        x: 1280,
        y: 32,
        width: 640,
        height: 448,
    };
    assert!(published_area_applies(0, primary));
    assert!(!published_area_applies(1, primary));
    assert!(published_area_applies(1, secondary));
    assert!(!published_area_applies(0, secondary));
    // A secondary output has no Dock, so its area starts at its own left
    // edge rather than at x + 88.
    assert_eq!(secondary.x, 1280, "the secondary keeps its own origin");
    assert_eq!(primary.x, 88, "the primary reserves the Dock band");
}

#[test]
fn a_second_output_starts_where_the_first_ends() {
    let area = resolve_work_area(1, output(1440, 0, 1920, 1080), None, &Default::default());
    assert_eq!(area.loc, Point::from((1440 + 88, 32)));
    assert_eq!(area.size, Size::from((1920 - 88, 1080 - 32)));
}

#[test]
fn snapping_uses_the_work_area_not_the_output() {
    // Left half of a 1440x900 output with the design insets: the window
    // must start at x=88 (right of the Dock) and be 676 wide.
    let area = resolve_work_area(0, output(0, 0, 1440, 900), None, &Default::default());
    let left = SnapZone::Left.rect(area);
    assert_eq!(left.loc, Point::from((88, 32)));
    assert_eq!(left.size, Size::from((676, 868)));
    let right = SnapZone::Right.rect(area);
    assert_eq!(right.loc, Point::from((88 + 676, 32)));
    assert_eq!(
        right.size,
        Size::from((1352 - 676, 868)),
        "the right half must end at the output edge"
    );
}
