use super::*;

#[test]
fn lock_power_matches_the_reference_and_cancels_without_executing() {
    let mut power = Power::default();
    assert_eq!(
        power.button_rects(1440, 1.0),
        vec![
            Rect::new(1306, 22, 34, 34),
            Rect::new(1344, 22, 34, 34),
            Rect::new(1382, 22, 34, 34)
        ]
    );
    assert_eq!(confirmation(1440, 1.0).0, Rect::new(1192, 64, 224, 88));
    power.activate(1);
    assert_eq!(power.confirmation, Some(SessionPowerAction::Restart));
    power.confirm(); // Cancel has initial focus.
    assert!(power.confirmation.is_none() && power.child.is_none());
}

#[test]
fn lock_power_hides_sleep_when_suspend_is_unavailable() {
    let mut power = Power::new(false);
    assert_eq!(power.actions().len(), 2);
    assert_eq!(
        power.button_rects(1440, 1.0),
        vec![Rect::new(1344, 22, 34, 34), Rect::new(1382, 22, 34, 34)]
    );
    assert_eq!(power.activate(0), Some(SessionPowerAction::Restart));
    assert_eq!(power.confirmation, Some(SessionPowerAction::Restart));
    assert!(power.child.is_none());
}
