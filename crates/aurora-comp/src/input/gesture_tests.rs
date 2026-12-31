use super::*;

#[test]
fn the_wallpaper_trails_the_workspace_slide_by_thirty_pixels() {
    // The design's motion table: the content moves a whole output width,
    // the wallpaper 30 px. At rest it is exactly at zero, so a settled
    // workspace has no offset to leave behind.
    assert_eq!(workspace_parallax(1, 0.0), 0);
    assert_eq!(workspace_parallax(-1, 0.0), 0);
    // Halfway through, the wallpaper has moved half its 30 px.
    assert_eq!(workspace_parallax(1, 0.5), -15);
    assert_eq!(workspace_parallax(-1, 0.5), 15);
    // Fully across, it has moved its whole allowance.
    assert_eq!(workspace_parallax(1, 1.0), -30);
    assert_eq!(workspace_parallax(-1, 1.0), 30);
}

#[test]
fn the_wallpaper_parallax_never_exceeds_its_allowance() {
    // A spring overshoot must not push the wallpaper further than the
    // design's 30 px, and a negative progress (a caught gesture) must not
    // move it the wrong way.
    assert_eq!(workspace_parallax(1, 1.4), -30);
    assert_eq!(workspace_parallax(1, -0.5), 0);
    assert_eq!(workspace_parallax(-1, 2.0), 30);
    assert_eq!(workspace_parallax(0, 0.7), 0, "no direction, no movement");
}

#[test]
fn a_reversing_flick_does_not_commit() {
    // Moving back toward the current workspace has negative directed
    // velocity even when the raw speed is high.
    assert!(!workspace_gesture_commits(true, 0.2, -900.0));
    // Past the distance threshold a fast reversal still cancels.
    assert!(!workspace_gesture_commits(true, 0.6, -900.0));
    assert!(workspace_gesture_commits(true, 0.6, 100.0));
}

#[test]
fn progress_or_a_forward_flick_commits() {
    assert!(workspace_gesture_commits(true, 0.05, 800.0));
    assert!(workspace_gesture_commits(true, 0.3, 0.0));
    assert!(!workspace_gesture_commits(true, 0.1, 100.0));
    // A cancelled gesture never commits, however far it travelled.
    assert!(!workspace_gesture_commits(false, 0.9, 2000.0));
}

#[test]
fn seed_delta_is_opposite_to_the_gesture_direction() {
    assert_eq!(gesture_seed_delta(1, 0.5, 1000.0), -500.0);
    assert_eq!(gesture_seed_delta(-1, 0.5, 1000.0), 500.0);
    assert_eq!(gesture_seed_delta(1, 0.0, 1000.0), 0.0);
}

#[test]
fn directed_velocity_flips_with_the_direction() {
    // Finger moving left: negative delta velocity, direction 1.
    assert_eq!(directed_gesture_velocity(-800.0, 1), 800.0);
    assert_eq!(directed_gesture_velocity(800.0, -1), 800.0);
    assert_eq!(directed_gesture_velocity(800.0, 1), -800.0);
}
