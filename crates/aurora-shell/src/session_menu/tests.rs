use super::*;

#[test]
fn session_menu_hides_sleep_and_shrinks_when_suspend_is_unavailable() {
    let full = visible_menu_entries(true);
    assert_eq!(full.len(), 6);
    assert_eq!(full[3].1, Action::Sleep);
    assert_eq!(SessionScale(1.0).menu(1440, 0, true).height, 253.0);

    let no_sleep = visible_menu_entries(false);
    assert_eq!(no_sleep.len(), 5);
    assert!(
        !no_sleep
            .iter()
            .any(|(_, action, _, _)| *action == Action::Sleep)
    );
    assert_eq!(no_sleep[3].1, Action::Restart);
    assert_eq!(no_sleep[4].1, Action::PowerOff);
    assert_eq!(SessionScale(1.0).menu(1440, 0, false).height, 223.0);
}
