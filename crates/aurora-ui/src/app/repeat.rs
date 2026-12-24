use super::{Duration, Instant, KeyEvent, Keysym, Modifiers};
use smithay_client_toolkit::seat::keyboard::RepeatInfo;

/// Schedule in the Wayland dispatch loop so release and leave always win over
/// a due tick. Reconfigure an already-held key when repeat_info changes.
#[derive(Default)]
pub struct KeyRepeat {
    timing: Option<(Duration, Duration)>,
    held: Option<(u32, KeyEvent, Instant)>,
}

impl KeyRepeat {
    pub fn update(&mut self, info: RepeatInfo) {
        self.timing = match info {
            RepeatInfo::Disable => {
                self.cancel();
                None
            }
            RepeatInfo::Repeat { delay, rate } => {
                let gap = Duration::from_secs_f64(1.0 / f64::from(rate.get()));
                if let Some((_, _, next)) = self.held.as_mut() {
                    *next = Instant::now() + gap;
                }
                Some((Duration::from_millis(delay.into()), gap))
            }
        };
    }

    pub fn press(&mut self, serial: u32, event: &KeyEvent, mods: Modifiers, space: bool) {
        self.cancel();
        let Some((delay, _)) = self.timing else {
            return;
        };
        if mods.ctrl || mods.alt || mods.logo {
            return;
        }
        if matches!(
            event.keysym,
            Keysym::BackSpace
                | Keysym::Delete
                | Keysym::Up
                | Keysym::Down
                | Keysym::Left
                | Keysym::Right
                | Keysym::Page_Up
                | Keysym::Page_Down
        ) || (space || event.keysym != Keysym::space)
            && event
                .utf8
                .as_deref()
                .is_some_and(|s| !s.is_empty() && !s.chars().any(char::is_control))
        {
            self.held = Some((serial, event.clone(), Instant::now() + delay));
        }
    }

    pub fn release(&mut self, code: u32) {
        if self
            .held
            .as_ref()
            .is_some_and(|(_, event, _)| event.raw_code == code)
        {
            self.cancel();
        }
    }
    pub fn cancel(&mut self) {
        self.held = None;
    }

    pub fn timeout(&self, idle: Duration) -> Duration {
        self.held.as_ref().map_or(idle, |(_, _, next)| {
            idle.min(next.saturating_duration_since(Instant::now()))
        })
    }

    pub fn due(&mut self) -> Option<(u32, KeyEvent)> {
        let (_, gap) = self.timing?;
        let (serial, event, next) = self.held.as_mut()?;
        let now = Instant::now();
        if now < *next {
            return None;
        }
        // Avoid bursts after a stalled frame, but retain cadence across short frames.
        *next += gap;
        if *next <= now {
            *next = now + gap;
        }
        Some((*serial, event.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(keysym: Keysym, text: &str) -> KeyEvent {
        KeyEvent {
            time: 0,
            raw_code: 14,
            keysym,
            utf8: Some(text.to_owned()),
        }
    }

    #[test]
    fn release_disable_and_focus_loss_cancel_held_keys() {
        let mut repeat = KeyRepeat::default();
        let key = event(Keysym::BackSpace, "\x08");
        repeat.update(RepeatInfo::Repeat {
            delay: 0,
            rate: 30.try_into().unwrap(),
        });
        repeat.press(42, &key, Modifiers::default(), false);
        repeat.release(15);
        assert_eq!(repeat.due().unwrap().0, 42);
        repeat.release(14);
        assert!(repeat.held.is_none());
        repeat.press(42, &key, Modifiers::default(), false);
        repeat.cancel();
        assert!(repeat.due().is_none());
        repeat.press(42, &key, Modifiers::default(), false);
        repeat.update(RepeatInfo::Disable);
        repeat.press(42, &key, Modifiers::default(), false);
        assert!(repeat.due().is_none());
    }

    #[test]
    fn editing_repeats_but_shortcuts_and_activation_do_not() {
        let mut repeat = KeyRepeat::default();
        repeat.update(RepeatInfo::Repeat {
            delay: 500,
            rate: 30.try_into().unwrap(),
        });
        for key in [
            event(Keysym::a, "a"),
            event(Keysym::Left, ""),
            event(Keysym::Delete, "\x7f"),
            event(Keysym::space, " "),
        ] {
            repeat.press(1, &key, Modifiers::default(), true);
            assert!(repeat.held.is_some());
            repeat.press(
                1,
                &key,
                Modifiers {
                    ctrl: true,
                    shift: true,
                    ..Default::default()
                },
                true,
            );
            assert!(repeat.held.is_none());
        }
        for key in [
            event(Keysym::Return, "\r"),
            event(Keysym::space, " "),
            event(Keysym::Tab, "\t"),
        ] {
            repeat.press(1, &key, Modifiers::default(), false);
            assert!(repeat.held.is_none());
        }
    }
}
