use super::*;

#[test]
fn actions_map_to_the_logind_methods() {
    assert_eq!(Action::parse("sleep"), Some(Action::Sleep));
    assert_eq!(Action::parse("suspend"), Some(Action::Sleep));
    assert_eq!(Action::parse("restart"), Some(Action::Restart));
    assert_eq!(Action::parse("reboot"), Some(Action::Restart));
    assert_eq!(Action::parse("poweroff"), Some(Action::PowerOff));
    assert_eq!(Action::parse("shutdown"), Some(Action::PowerOff));
    assert_eq!(Action::parse("hibernate"), None);
    assert_eq!(Action::Sleep.method(), "Suspend");
    assert_eq!(Action::Restart.method(), "Reboot");
    assert_eq!(Action::PowerOff.method(), "PowerOff");
    assert_eq!(Action::Sleep.can_method(), "CanSuspend");
    assert_eq!(Action::Restart.can_method(), "CanReboot");
    assert_eq!(Action::PowerOff.can_method(), "CanPowerOff");
}

#[test]
fn dry_run_prints_the_exact_call() {
    assert_eq!(
        call_description(Action::Restart),
        "org.freedesktop.login1 /org/freedesktop/login1 \
             org.freedesktop.login1.Manager.Reboot(true)"
    );
    assert_eq!(
        call_description(Action::Sleep),
        "org.freedesktop.login1 /org/freedesktop/login1 \
             org.freedesktop.login1.Manager.Suspend(true)"
    );
    assert_eq!(
        call_description(Action::PowerOff),
        "org.freedesktop.login1 /org/freedesktop/login1 \
             org.freedesktop.login1.Manager.PowerOff(true)"
    );
}

fn brightness(percent: u8, max: u32) -> Brightness {
    Brightness {
        percent,
        subsystem: "backlight".to_string(),
        device: "intel_backlight".to_string(),
        max,
    }
}

#[test]
fn a_percentage_scales_to_the_devices_own_range() {
    // 60 % of 1200 is exactly 720; 0 and 100 are the ends of the range.
    assert_eq!(brightness(60, 1200).raw(), 720);
    assert_eq!(brightness(0, 1200).raw(), 0);
    assert_eq!(brightness(100, 1200).raw(), 1200);
    // A maximum that does not divide evenly still lands inside the range.
    assert!(brightness(33, 937).raw() <= 937);
    assert_eq!(brightness(50, 937).raw(), 468);
}

#[test]
fn the_scaled_value_never_exceeds_the_device_maximum() {
    // The percentage is clamped on the way in, but a device reporting a
    // tiny maximum must not produce a value above it either.
    assert_eq!(brightness(100, 1).raw(), 1);
    assert_eq!(brightness(100, 0).raw(), 0);
}

#[test]
fn the_brightness_call_names_the_session_subsystem_device_and_value() {
    // The session path is looked up at runtime; the dry run prints a
    // placeholder so the output is the same on every host.
    assert_eq!(
        brightness(60, 1200).call_description("/org/freedesktop/login1/session/_32"),
        "org.freedesktop.login1 /org/freedesktop/login1/session/_32 \
             org.freedesktop.login1.Session.SetBrightness(\"backlight\", \
             \"intel_backlight\", 720)"
    );
}
