use super::*;
use aurora_common::power::{IdleAction, idle_action};

#[test]
fn disabling_suspend_suppresses_auto_suspend_but_keeps_blanking() {
    let settings = PowerSettings {
        blank_minutes: 10,
        suspend_minutes: 30,
        inhibit: false,
        ..PowerSettings::default()
    };
    let effective = effective_power_policy(&settings, false);
    assert_eq!(idle_action(9.0 * 60.0, &effective), IdleAction::Nothing);
    assert_eq!(idle_action(10.0 * 60.0, &effective), IdleAction::Blank);
    assert_eq!(idle_action(45.0 * 60.0, &effective), IdleAction::Blank);
}

#[test]
fn next_deadline_omits_suspend_when_suspend_is_unavailable() {
    let start = Instant::now();
    let settings = PowerSettings {
        blank_minutes: 10,
        suspend_minutes: 30,
        inhibit: false,
        ..PowerSettings::default()
    };
    let runtime = PowerRuntime {
        can_suspend: false,
        last_suspend_at: None,
        sleep_inhibitor: None,
        inhibitor_retry_at: None,
        suspend_requested: false,
        auto_suspend_client: None,
        sleep_monitor: None,
        sleep_lock_deadline: None,
    };
    assert_eq!(
        runtime.next_deadline(start, false, &settings),
        Some(start + Duration::from_secs(10 * 60))
    );
    assert_eq!(runtime.next_deadline(start, true, &settings), None);
}
