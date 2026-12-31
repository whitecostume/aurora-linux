use super::*;

fn settings(blank: u32, suspend: u32, inhibit: bool) -> PowerSettings {
    PowerSettings {
        blank_minutes: blank,
        suspend_minutes: suspend,
        inhibit,
        profile: PowerProfile::Balanced,
    }
}

#[test]
fn power_profile_round_trips_dbus_and_json() {
    for profile in PowerProfile::ALL {
        assert_eq!(
            PowerProfile::from_dbus_name(profile.dbus_name()),
            Some(profile)
        );
        let json = serde_json::to_string(&profile).unwrap();
        let parsed: PowerProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, profile);
    }
    let legacy: PowerSettings =
        serde_json::from_str(r#"{"blank_minutes":5,"suspend_minutes":15,"inhibit":true}"#).unwrap();
    assert_eq!(legacy.profile, PowerProfile::Balanced);
}

#[test]
fn idle_time_maps_to_blank_then_suspend() {
    let policy = settings(10, 30, false);
    assert_eq!(idle_action(0.0, &policy), IdleAction::Nothing);
    assert_eq!(idle_action(9.9 * 60.0, &policy), IdleAction::Nothing);
    assert_eq!(idle_action(10.0 * 60.0, &policy), IdleAction::Blank);
    assert_eq!(idle_action(29.9 * 60.0, &policy), IdleAction::Blank);
    assert_eq!(idle_action(30.0 * 60.0, &policy), IdleAction::Suspend);
    assert_eq!(idle_action(9_999.0, &policy), IdleAction::Suspend);
}

#[test]
fn zero_means_never() {
    assert_eq!(
        idle_action(1e9, &settings(0, 0, false)),
        IdleAction::Nothing
    );
    // Blanking off but suspend on still suspends.
    assert_eq!(
        idle_action(3600.0, &settings(0, 5, false)),
        IdleAction::Suspend
    );
    // Suspend off but blank on still blanks.
    assert_eq!(
        idle_action(3600.0, &settings(1, 0, false)),
        IdleAction::Blank
    );
}

#[test]
fn an_inhibitor_blocks_sleep_but_not_blanking() {
    let policy = settings(1, 5, true);
    assert_eq!(idle_action(2.0 * 60.0, &policy), IdleAction::Blank);
    assert_eq!(idle_action(60.0 * 60.0, &policy), IdleAction::Blank);
}

#[test]
fn nonsensical_idle_values_are_not_actions() {
    assert_eq!(
        idle_action(-1.0, &settings(1, 1, false)),
        IdleAction::Nothing
    );
    assert_eq!(
        idle_action(f64::NAN, &settings(1, 1, false)),
        IdleAction::Nothing
    );
    assert_eq!(
        idle_action(f64::INFINITY, &settings(1, 1, false)),
        IdleAction::Nothing
    );
}

#[test]
fn hand_edited_values_are_clamped_and_land_on_a_choice() {
    let mut policy = settings(999_999, 999_999, false);
    assert_eq!(policy.blank_minutes(), MAX_MINUTES);
    assert_eq!(policy.suspend_minutes(), MAX_MINUTES);
    // The arrows still work from a value that is not in the list.
    assert_eq!(policy.blank_choice(), BLANK_CHOICES.len() - 1);
    policy.cycle_blank(false);
    assert_eq!(policy.blank_minutes, BLANK_CHOICES[BLANK_CHOICES.len() - 2]);
}

#[test]
fn cycling_stops_at_the_ends_instead_of_wrapping() {
    let mut policy = settings(0, 0, false);
    assert_eq!(policy.blank_choice(), 0);
    policy.cycle_blank(false);
    assert_eq!(policy.blank_minutes, 0, "already at the first choice");
    for _ in 0..BLANK_CHOICES.len() + 3 {
        policy.cycle_blank(true);
    }
    assert_eq!(policy.blank_minutes, *BLANK_CHOICES.last().unwrap());
    policy.cycle_blank(false);
    assert_eq!(policy.blank_minutes, BLANK_CHOICES[BLANK_CHOICES.len() - 2]);
}

#[test]
fn a_suspend_before_the_blank_is_flagged() {
    assert!(!settings(10, 30, false).suspend_before_blank());
    assert!(settings(10, 5, false).suspend_before_blank());
    assert!(
        !settings(0, 5, false).suspend_before_blank(),
        "no blank at all"
    );
    assert!(
        !settings(10, 10, false).suspend_before_blank(),
        "equal is fine"
    );
}

#[test]
fn the_policy_round_trips_through_json() {
    let policy = settings(5, 20, true);
    let json = serde_json::to_string(&policy).unwrap();
    let back: PowerSettings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, policy);
    // And an older settings file without a `power` key gets the defaults.
    let old: PowerSettings = serde_json::from_str("{}").unwrap();
    assert_eq!(old, PowerSettings::default());
}

#[test]
fn can_suspend_accepts_only_yes_and_challenge() {
    assert!(parse_can_suspend("yes"));
    assert!(parse_can_suspend("challenge"));
    assert!(!parse_can_suspend("no"));
    assert!(!parse_can_suspend("na"));
    assert!(!parse_can_suspend(""));
}
