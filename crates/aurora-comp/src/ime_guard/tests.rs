use super::*;
#[test]
fn shift_never_arms_and_focus_change_discards_pending_input() {
    let mut guard = Guard::default();
    guard.observe(50u32.into(), KeyState::Pressed, false, false);
    assert!(guard.since.is_none());
    guard.observe(38u32.into(), KeyState::Pressed, false, false);
    let start = guard.since.unwrap();
    guard.observe(38u32.into(), KeyState::Released, false, false);
    guard.observe(39u32.into(), KeyState::Pressed, false, false);
    assert_eq!(guard.since, Some(start));
    guard.focus_changed();
    assert!(guard.since.is_none() && guard.pending.is_empty());
    guard.stalled = true;
    guard.focus_changed();
    assert!(!guard.stalled);
}

#[test]
fn ctrl_space_and_candidate_navigation_do_not_arm_watchdog() {
    let mut guard = Guard::default();
    // Ctrl+Space toggles fcitx5 without emitting Wayland preedit/commit.
    guard.observe(37u32.into(), KeyState::Pressed, true, false);
    guard.observe(65u32.into(), KeyState::Pressed, true, false);
    guard.observe(37u32.into(), KeyState::Released, false, false);
    guard.observe(65u32.into(), KeyState::Released, false, false);
    assert!(guard.since.is_none());
    assert!(guard.pending.is_empty());

    // Candidate paging keys while the panel is visible do not arm either.
    for key in [20u32, 21, 111, 112, 116, 117] {
        guard.observe(key.into(), KeyState::Pressed, false, true);
        guard.observe(key.into(), KeyState::Released, false, true);
        assert!(guard.since.is_none(), "key {key} unexpectedly armed guard");
    }

    // Plain typing keys still arm the guard even when the panel is visible.
    guard.observe(57u32.into(), KeyState::Pressed, false, true);
    assert!(guard.since.is_some());
    guard.responded();
    assert!(guard.since.is_none());
}
