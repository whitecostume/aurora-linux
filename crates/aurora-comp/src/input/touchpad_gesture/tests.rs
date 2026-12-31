use super::*;

#[test]
fn workspace_decay_projection_commits_fast_flick_and_cancels_reversal() {
    let width = 1440.0;
    // Short travel (18%) + brisk forward flick (1200 px/s) projects past 50%.
    assert!(workspace_commits_with_decay(true, 0.18, 1200.0, width));
    // Slow drag past 28% with near-zero velocity commits.
    assert!(workspace_commits_with_decay(true, 0.35, 0.0, width));
    // Last-moment reversal cancels even from 35% progress.
    assert!(!workspace_commits_with_decay(true, 0.35, -600.0, width));
    // Cancelled gesture never commits.
    assert!(!workspace_commits_with_decay(false, 0.9, 1500.0, width));
}

#[test]
fn overview_swipe_tracks_one_to_one_and_reverses_cleanly() {
    let span = OVERVIEW_SWIPE_SPAN;
    assert_eq!(overview_progress_for_swipe(false, 0.0, span), 0.0);
    let half = overview_progress_for_swipe(false, -span * 0.5, span);
    assert!((half - 0.5).abs() < 0.01, "half={half}");
    // Reversing halfway back toward 0 yields smooth 0.25 without snap.
    let back = overview_progress_for_swipe(false, -span * 0.25, span);
    assert!((back - 0.25).abs() < 0.01, "back={back}");
    // Fast upward flick commits from 20% progress.
    assert!(overview_commits_with_decay(false, 0.20, -600.0, span));
    // Pulling back down cancels cleanly.
    assert!(!overview_commits_with_decay(false, 0.45, 500.0, span));
    // From open, downward flick closes.
    assert!(!overview_commits_with_decay(true, 0.80, 600.0, span));
}

#[test]
fn four_finger_pinch_and_right_edge_classification() {
    assert_eq!(pinch_triggers_launcher(0.75, -0.4), Some(true));
    assert_eq!(pinch_triggers_launcher(1.25, 0.4), Some(false));
    assert_eq!(pinch_triggers_launcher(0.95, 0.0), None);
    assert!(is_right_edge(1420.0, 0.0, 1440.0));
    assert!(!is_right_edge(500.0, 0.0, 1440.0));
}
