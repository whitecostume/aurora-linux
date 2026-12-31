use super::*;
use aurora_common::settings::Settings;

fn button(down: bool) -> PointerEventKind {
    if down {
        PointerEventKind::Press {
            time: 0,
            button: 0x110,
            serial: 1,
        }
    } else {
        PointerEventKind::Release {
            time: 1,
            button: 0x110,
            serial: 2,
        }
    }
}

fn surface() -> Feedback {
    let mut result = Feedback::default();
    result.paint(
        &mut RasterSurface::new_transparent(160, 80),
        &Theme::from(&Settings::default()),
        [Region::new(10, 10, 100, 32).rounded(8.)],
    );
    result
}

#[test]
fn a_batched_tap_returns_to_rest_and_stops_scheduling_frames() {
    let mut ui = surface();
    ui.pointer(&button(true), (11., 12.));
    ui.pointer(&button(false), (11., 12.));
    let idle = Duration::from_millis(100);
    assert_eq!(ui.timeout(idle), FRAME);
    ui.advance(0.04, false);
    assert!(ui.active[0].down.position() > 0.5);
    ui.advance(1., false);
    assert_eq!(ui.active[0].down.position(), 0.);
    assert_eq!(ui.timeout(idle), idle);
}

#[test]
fn press_uses_original_edges_and_is_cancelled_on_leave_or_removal() {
    let mut ui = surface();
    ui.pointer(&button(true), (10., 10.));
    ui.advance(1., false);
    assert_eq!(ui.active[0].down.position(), 1.);
    ui.pointer(&PointerEventKind::Motion { time: 2 }, (110., 10.));
    ui.advance(1., false);
    assert!(ui.active.is_empty());
    ui.pointer(&PointerEventKind::Motion { time: 3 }, (10., 10.));
    assert_eq!(ui.active[0].down.target(), 1.);
    ui.pointer(&PointerEventKind::Leave { serial: 4 }, (0., 0.));
    assert_eq!(ui.pressed, None);
    ui.pointer(&button(true), (11., 12.));
    ui.paint(
        &mut RasterSurface::new_transparent(160, 80),
        &Theme::from(&Settings::default()),
        [],
    );
    assert!(ui.active.is_empty() && ui.pressed.is_none() && !ui.animating());
}

#[test]
fn reduced_motion_during_press_keeps_hover_and_clears_lift() {
    let mut ui = Feedback::default();
    let region = Region::new(0, 0, 44, 44);
    ui.controls.push(region.dock_icon());
    ui.pointer(&button(true), (4., 7.));
    ui.advance(0.04, false);
    assert!(ui.lift(region) > 0.);
    ui.advance(0., true);
    assert_eq!(ui.lift(region), 0.);
    assert_eq!(ui.opacity(region), 1.);
    assert_eq!(ui.active[0].down.position(), 0.);
    assert!(!ui.animating());
}

#[test]
fn sampled_reduced_motion_paint_stays_idle_under_a_held_pointer() {
    let region = Region::new(0, 0, 44, 44);
    let control = region.dock_icon();
    let mut ui = Feedback::default();
    let mut canvas = RasterSurface::new_transparent(60, 60);
    let theme = Theme::from(&Settings {
        reduce_motion: true,
        ..Settings::default()
    });
    ui.paint(&mut canvas, &theme, [control]);
    ui.pointer(&button(true), (4., 7.));

    ui.sample(true);
    ui.paint(&mut canvas, &theme, [control]);
    assert_eq!(ui.opacity(region), 1.);
    assert_eq!(ui.lift(region), 0.);
    assert!(!ui.animating());

    ui.advance(0.04, false);
    assert!(ui.lift(region) > 0.);
    assert!(ui.active[0].down.position() > 0.);
}

#[test]
fn clipping_and_overlap_follow_the_frontmost_enabled_control() {
    let mut ui = Feedback::default();
    let viewport = Region::new(0, 4, 40, 18);
    let first = Region::new(3, 0, 10, 10).clipped(viewport).custom();
    assert_eq!(first.bounds, Region::new(3, 4, 10, 6));
    ui.controls.extend([first, viewport.rounded(5.)]);
    ui.pointer(&button(true), (3., 4.));
    assert_eq!(ui.pressed, Some(first));
}

#[test]
fn switch_geometry_and_reversal_survive_reflow() {
    let track = Region::new(100, 20, 28, 16);
    assert_eq!(switch_thumb(track, 12, 2, 0.), Region::new(102, 22, 12, 12));
    assert_eq!(switch_thumb(track, 12, 2, 1.), Region::new(114, 22, 12, 12));
    let mut switches = Switches::default();
    switches.begin_frame(false);
    assert_eq!(switches.position(1, false), 0.);
    switches.begin_frame(false);
    assert_eq!(switches.position(1, true), 0.);
    switches.begin_frame(false);
    switches.dt = 0.05;
    let halfway = switches.position(1, true);
    assert!(halfway > 0. && halfway < 1.);
    switches.begin_frame(false);
    assert_eq!(switches.position(1, false), halfway);
    switches.begin_frame(true);
    assert_eq!(switches.position(1, false), 0.);
    assert!(!switches.animating());
}

#[test]
fn shrink_stays_inside_the_control_and_preserves_the_centre() {
    let mut canvas = RasterSurface::new_transparent(120, 60);
    canvas.fill_rect(10, 10, 100, 38, TextColor::rgb(20, 25, 35));
    canvas.fill_rect(11, 11, 98, 36, TextColor::rgb(210, 210, 210));
    canvas.shrink_region(Region::new(10, 10, 100, 38).rect(), PRESS_SCALE);
    let pixels = canvas.into_pixels();
    let red = |x: usize| pixels[(29 * 120 + x) * 4];
    assert_eq!(red(9), 0);
    assert!(red(11) < 40);
    assert_eq!(red(60), 210);
    assert_eq!(red(110), 0);
}

#[test]
fn action_row_retains_the_delivered_gap_and_fits_long_labels() {
    let bounds = PixelRect::new(24, 350, 512, 32);
    let [cancel, install] = action_row(bounds, [128, 128], 8);
    assert_eq!(cancel, PixelRect::new(272, 350, 128, 32));
    assert_eq!(install, PixelRect::new(408, 350, 128, 32));
    let [cancel, install] = action_row(bounds, [300, 490], 8);
    assert_eq!(cancel.x, 24);
    assert_eq!(install.x - cancel.x - cancel.width, 8);
    assert_eq!(install.x + install.width, 536);
    assert_eq!(install.height, 32);
}
