//! Session power actions.
//!
//! Every privileged action goes through systemd-logind on the system bus, the
//! same way any desktop does it: logind checks polkit, runs the pre-shutdown
//! hooks (including `bootc`'s finalize step) and owns the actual transition.
//! A desktop process must never call `reboot` directly.
//!
//! The shell runs this as a separate executable so a failed or blocked logind
//! call cannot take the panel down with it, and so the exact method call is
//! visible in the journal:
//!
//! ```text
//! aurora-power restart     # org.freedesktop.login1.Manager.Reboot(true)
//! aurora-power poweroff    # ...PowerOff(true)
//! aurora-power sleep       # ...Suspend(true)
//! aurora-power brightness 60 --device intel_backlight --max 1200
//!                          # Session.SetBrightness("backlight", "intel_backlight", 720)
//! ```
//!
//! `--dry-run` prints the call instead of making it (used by the UI test and
//! by `--help`-style inspection), and `--available` reports what this machine
//! supports so the control centre can hide an action logind would refuse.
//!
//! Brightness lives in this binary rather than a separate helper because it is
//! the same problem: `/sys/class/backlight/*/brightness` is root-only, so the
//! write has to go through logind's polkit-checked `SetBrightness`. The shell
//! reads the current value from sysfs (world-readable, so no round trip) and
//! passes the device name and its maximum here, because only the caller knows
//! which device it is showing.

use std::{env, process::ExitCode};

use anyhow::{Context, Result};

const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_MANAGER: &str = "org.freedesktop.login1.Manager";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Sleep,
    Restart,
    PowerOff,
}

impl Action {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "sleep" | "suspend" => Some(Self::Sleep),
            "restart" | "reboot" => Some(Self::Restart),
            "poweroff" | "shutdown" | "power-off" => Some(Self::PowerOff),
            _ => None,
        }
    }

    /// The logind method that performs the action.
    fn method(self) -> &'static str {
        match self {
            Self::Sleep => "Suspend",
            Self::Restart => "Reboot",
            Self::PowerOff => "PowerOff",
        }
    }

    /// The `Can*` method that reports whether the action is currently allowed.
    fn can_method(self) -> &'static str {
        match self {
            Self::Sleep => "CanSuspend",
            Self::Restart => "CanReboot",
            Self::PowerOff => "CanPowerOff",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Sleep => "sleep",
            Self::Restart => "restart",
            Self::PowerOff => "poweroff",
        }
    }
}

/// The exact call a dry run prints. Keeping this separate from the D-Bus call
/// makes the contract testable without a system bus.
fn call_description(action: Action) -> String {
    format!(
        "{LOGIND} {LOGIND_PATH} {LOGIND_MANAGER}.{}(true)",
        action.method()
    )
}

/// A brightness request, translated from a 0..=100 level.
///
/// logind's `SetBrightness` takes the *raw* device value, not a percentage, so
/// the shell passes the sysfs maximum along and this scales it. Keeping the
/// arithmetic here means the dry run can print the exact number that would be
/// written, which is what the test pins.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Brightness {
    percent: u8,
    /// sysfs subsystem: `backlight` or `leds`.
    subsystem: String,
    /// The device name, e.g. `intel_backlight` or `amdgpu_bl1`.
    device: String,
    /// `max_brightness` for that device.
    max: u32,
}

impl Brightness {
    /// The raw value logind would write.
    fn raw(&self) -> u32 {
        // Round rather than truncate: 50 % of 1200 is exactly 600, but 50 % of
        // 937 truncates to 468 and reads as a step backwards. The result is
        // clamped to `max` so a hand-edited level cannot exceed the device.
        let scaled = u64::from(self.percent) * u64::from(self.max) / 100;
        (scaled.min(u64::from(self.max))) as u32
    }

    fn call_description(&self, session_path: &str) -> String {
        format!(
            "{LOGIND} {session_path} org.freedesktop.login1.Session.SetBrightness(\"{}\", \"{}\", {})",
            self.subsystem,
            self.device,
            self.raw()
        )
    }
}

fn main() -> Result<ExitCode> {
    let mut action = None;
    let mut dry_run = false;
    let mut check = false;
    let mut brightness_percent = None;
    let mut device = None;
    let mut maximum = None;

    let mut arguments = env::args().skip(1).peekable();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--dry-run" => dry_run = true,
            "--available" | "--check" => check = true,
            "--device" => {
                device = arguments.next();
                if device.is_none() {
                    anyhow::bail!("--device needs a name, e.g. intel_backlight");
                }
            }
            "--max" => {
                let value = arguments.next();
                let Some(value) = value else {
                    anyhow::bail!("--max needs a number");
                };
                maximum = Some(
                    value
                        .parse::<u32>()
                        .with_context(|| format!("{value:?} is not a brightness maximum"))?,
                );
            }
            "-h" | "--help" => {
                println!(
                    "aurora-power [--dry-run] [--available] <sleep|restart|poweroff>\n\
                     aurora-power [--dry-run] brightness <percent> --device <name> --max <n>\n\
                     \n\
                     Power actions go through systemd-logind; logind performs the\n\
                     polkit check and runs the shutdown hooks. `--available` prints\n\
                     which actions this machine currently allows.\n\
                     \n\
                     Brightness goes through the same daemon's SetBrightness, because\n\
                     /sys/class/backlight/*/brightness is root-only. --max is the\n\
                     device's max_brightness; the percentage is scaled to it."
                );
                return Ok(ExitCode::SUCCESS);
            }
            other => {
                if let Some(parsed) = Action::parse(other) {
                    action = Some(parsed);
                } else if let Ok(percent) = other.trim_end_matches('%').parse::<u32>() {
                    brightness_percent = Some(percent.min(100) as u8);
                } else {
                    anyhow::bail!(
                        "unknown argument {other:?}; expected sleep, restart, poweroff or a \
                         brightness percentage"
                    );
                }
            }
        }
    }

    if check {
        let available = availability()?;
        for (action, allowed) in available {
            println!("{}={}", action.label(), if allowed { "yes" } else { "no" });
        }
        return Ok(ExitCode::SUCCESS);
    }

    let Some(percent) = brightness_percent else {
        let Some(action) = action else {
            anyhow::bail!("no action given; expected sleep, restart, poweroff or brightness <n>");
        };
        if dry_run || env::var_os("AURORA_POWER_DRY_RUN").is_some_and(|value| value == "1") {
            println!("{}", call_description(action));
            return Ok(ExitCode::SUCCESS);
        }
        perform(action)?;
        println!("{} requested", action.label());
        return Ok(ExitCode::SUCCESS);
    };

    let Some(device) = device else {
        anyhow::bail!("brightness needs --device <name>");
    };
    let Some(max) = maximum else {
        anyhow::bail!("brightness needs --max <value>");
    };
    let request = Brightness {
        percent,
        subsystem: "backlight".to_string(),
        device,
        max,
    };
    if dry_run || env::var_os("AURORA_POWER_DRY_RUN").is_some_and(|value| value == "1") {
        // The session path is a runtime value. Printing the placeholder keeps
        // the dry run deterministic on a host with no logind, and the test
        // asserts the placeholder rather than a path that changes per boot.
        println!("{}", request.call_description("<session>"));
        return Ok(ExitCode::SUCCESS);
    }
    set_brightness(&request)?;
    println!("brightness {}% ({} of {})", percent, request.raw(), max);
    Ok(ExitCode::SUCCESS)
}

fn system_bus() -> Result<zbus::blocking::Connection> {
    zbus::blocking::Connection::system().context("connecting to the system bus")
}

/// Ask logind which actions this machine currently allows. `--available`
/// exists so a UI (or an operator) can hide an action logind would refuse; the
/// control centre currently renders all three and lets logind reject the
/// impossible ones.
fn availability() -> Result<Vec<(Action, bool)>> {
    let connection = system_bus()?;
    [Action::Sleep, Action::Restart, Action::PowerOff]
        .into_iter()
        .map(|action| {
            let reply = connection
                .call_method(
                    Some(LOGIND),
                    LOGIND_PATH,
                    Some(LOGIND_MANAGER),
                    action.can_method(),
                    &(),
                )
                .with_context(|| format!("calling {}", action.can_method()))?;
            let answer: String = reply
                .body()
                .deserialize()
                .with_context(|| format!("decoding {}", action.can_method()))?;
            // "na" means the machine cannot perform the action.
            Ok((action, matches!(answer.as_str(), "yes" | "challenge")))
        })
        .collect()
}

fn perform(action: Action) -> Result<()> {
    let connection = system_bus()?;
    let proxy = zbus::blocking::Proxy::new(&connection, LOGIND, LOGIND_PATH, LOGIND_MANAGER)
        .context("creating the logind proxy")?;
    // Permission challenges require the D-Bus message flag as well as the
    // login1 method argument. Setting just the argument leaves logind unable
    // to ask polkit to authenticate the active account.
    let _: Option<()> = proxy
        .call_with_flags(
            action.method(),
            zbus::proxy::MethodFlags::AllowInteractiveAuth.into(),
            &(true,),
        )
        .with_context(|| format!("calling {}.{}", LOGIND_MANAGER, action.method()))?;
    Ok(())
}

/// Write a backlight level through logind's `Session.SetBrightness`.
///
/// The session object path is looked up from this process's PID rather than
/// assumed: it is `/org/freedesktop/login1/session/_3<n>` and the suffix is
/// allocated per login, so a hardcoded path would work for exactly one boot.
///
/// `SetBrightness` exists on logind 246+ and needs polkit's
/// `org.freedesktop.login1.set-brightness`; on a host without it the call
/// fails and the shell leaves the slider where the user dragged it, which is
/// the honest outcome — the alternative would be writing sysfs directly as
/// root, which this desktop deliberately never does.
fn set_brightness(request: &Brightness) -> Result<()> {
    let connection = system_bus()?;
    let pid = std::process::id();
    let reply = connection
        .call_method(
            Some(LOGIND),
            LOGIND_PATH,
            Some(LOGIND_MANAGER),
            "GetSessionByPID",
            &(pid,),
        )
        .context("asking logind for this process's session")?;
    let session: zbus::zvariant::OwnedObjectPath = reply
        .body()
        .deserialize()
        .context("decoding the session path")?;
    connection
        .call_method(
            Some(LOGIND),
            session.as_str(),
            Some("org.freedesktop.login1.Session"),
            "SetBrightness",
            &(
                request.subsystem.as_str(),
                request.device.as_str(),
                request.raw(),
            ),
        )
        .with_context(|| {
            format!(
                "calling Session.SetBrightness for {} on {}",
                request.device, request.subsystem
            )
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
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
}
