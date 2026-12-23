use std::process::Child;

use aurora_common::{power::SessionPowerAction, theme::Theme};
use aurora_text::{RasterSurface, TextColor, TextRenderer, TextStyle, WEIGHT_LABEL, WEIGHT_TITLE};

use super::{
    layout::{Rect, scaled},
    media,
};

// prototype.html .lock-power and .lock-power-confirm.
pub const ACTIONS: [(SessionPowerAction, &str); 3] = [
    (SessionPowerAction::Sleep, "moon"),
    (SessionPowerAction::Restart, "refresh"),
    (SessionPowerAction::PowerOff, "power"),
];

pub struct Power {
    can_suspend: bool,
    confirmation: Option<SessionPowerAction>,
    confirm_focused: bool,
    child: Option<Child>,
    failed: bool,
}

impl Default for Power {
    fn default() -> Self {
        Self::new(true)
    }
}

pub fn buttons(width: i32, scale: f32) -> [Rect; 3] {
    let size = scaled(34, scale);
    std::array::from_fn(|index| {
        Rect::new(
            width - 24 - 3 * size - 8 + index as i32 * (size + 4),
            22,
            size,
            size,
        )
    })
}

fn buttons_for(width: i32, scale: f32, count: usize) -> Vec<Rect> {
    let size = scaled(34, scale);
    let total = count as i32 * size + (count.saturating_sub(1) as i32) * 4;
    (0..count)
        .map(|index| {
            Rect::new(
                width - 24 - total + index as i32 * (size + 4),
                22,
                size,
                size,
            )
        })
        .collect()
}

pub(super) fn confirmation(width: i32, scale: f32) -> (Rect, [Rect; 2]) {
    let px = |value| scaled(value, scale);
    let top = 30 + px(34);
    let right = width - 24 - px(12);
    let button_width = px(64);
    let button_left = right - button_width;
    let button_top = top + px(41);
    (
        Rect::new(width - 24 - px(224), top, px(224), px(88)),
        [
            Rect::new(
                button_left - px(8) - button_width,
                button_top,
                button_width,
                px(28),
            ),
            Rect::new(button_left, button_top, button_width, px(28)),
        ],
    )
}

fn label(action: SessionPowerAction) -> String {
    use aurora_i18n::common::{self, Key};
    common::t(match action {
        SessionPowerAction::Sleep => Key::PowerSleep,
        SessionPowerAction::Restart => Key::PowerRestart,
        SessionPowerAction::PowerOff => Key::PowerOff,
    })
}

impl Power {
    pub fn new(can_suspend: bool) -> Self {
        Self {
            can_suspend,
            confirmation: None,
            confirm_focused: false,
            child: None,
            failed: false,
        }
    }

    pub fn actions(&self) -> &'static [(SessionPowerAction, &'static str)] {
        if self.can_suspend {
            &ACTIONS
        } else {
            &ACTIONS[1..]
        }
    }

    pub fn button_rects(&self, width: i32, scale: f32) -> Vec<Rect> {
        buttons_for(width, scale, self.actions().len())
    }

    pub fn confirming(&self) -> bool {
        self.confirmation.is_some()
    }

    pub fn click_confirmation(&mut self, width: i32, scale: f32, x: f64, y: f64) {
        let (panel, buttons) = confirmation(width, scale);
        if let Some(index) = buttons.iter().position(|rect| rect.contains(x, y)) {
            self.confirm_focused = index == 1;
            self.confirm();
        } else if !panel.contains(x, y) {
            self.cancel();
        }
    }

    pub fn toggle_focus(&mut self) {
        self.confirm_focused = !self.confirm_focused;
    }

    pub fn focus_target(&mut self, confirm: bool) {
        self.confirm_focused = confirm;
    }

    pub fn confirm(&mut self) {
        let action = self.confirmation.take();
        if self.confirm_focused
            && let Some(action) = action
        {
            self.run(action);
        }
    }

    pub fn cancel(&mut self) -> bool {
        let changed = self.confirmation.is_some() || self.failed;
        self.confirmation = None;
        self.confirm_focused = false;
        self.failed = false;
        changed
    }

    pub fn activate(&mut self, index: usize) -> Option<SessionPowerAction> {
        if self.child.is_some() {
            return None;
        }
        let &(action, _) = self.actions().get(index)?;
        self.failed = false;
        if action == SessionPowerAction::Sleep {
            self.run(action);
        } else {
            self.confirmation = Some(action);
            self.confirm_focused = false;
        }
        Some(action)
    }

    fn run(&mut self, action: SessionPowerAction) {
        match action.command() {
            Ok(child) => self.child = Some(child),
            Err(error) => {
                eprintln!("could not run the lock power helper: {error}");
                self.failed = true;
            }
        }
    }

    pub fn poll(&mut self) -> bool {
        match self.child.as_mut().map(Child::try_wait) {
            Some(Ok(Some(status))) => self.failed = !status.success(),
            Some(Err(error)) => {
                eprintln!("waiting for the lock power helper failed: {error}");
                self.failed = true;
            }
            _ => return false,
        }
        self.child = None;
        self.failed
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        canvas: &mut RasterSurface,
        text: &mut TextRenderer,
        theme: Theme,
        icons: &mut media::MediaIcons,
        width: i32,
        scale: f32,
        focused: Option<usize>,
    ) {
        let glass = color(theme.glass_strong);
        let ink = color(theme.text);
        let accent = color(theme.accent);
        let ring = color(if theme.high_contrast {
            theme.text
        } else {
            theme.focus
        });
        for (index, (rect, &(_, glyph))) in self
            .button_rects(width, scale)
            .into_iter()
            .zip(self.actions())
            .enumerate()
        {
            paint_box(canvas, rect, 9.0, glass);
            outline(canvas, rect, 9.0, color(theme.glass_border));
            if focused == Some(index) && self.confirmation.is_none() {
                super::paint_focus(canvas, rect, 9.0, ring);
            }
            if let Some(glyph) = icons.glyph(glyph, 15) {
                media::paint_glyph(
                    canvas,
                    &glyph,
                    rect.x + rect.width / 2.0,
                    rect.y + rect.height / 2.0,
                    ink,
                );
            }
        }
        let (panel, buttons) = confirmation(width, scale);
        use aurora_i18n::common::{self, Key};
        let title = match (self.confirmation, self.failed) {
            (Some(SessionPowerAction::Restart), _) => common::t(Key::PowerConfirmRestart),
            (Some(_), _) => common::t(Key::PowerConfirmOff),
            (None, true) => common::t(Key::PowerActionFailed),
            _ => return,
        };
        super::dump_rect("lock.power.confirmation", panel);
        paint_box(canvas, panel, 12.0, glass);
        outline(canvas, panel, 12.0, color(theme.glass_border));
        let pad = scaled(12, scale);
        text.draw_styled(
            canvas,
            &title,
            panel.x as i32 + pad,
            panel.y as i32 + pad,
            panel.width as f32 - 2.0 * pad as f32,
            TextStyle::new(13.0 * scale, 18.0 * scale, "Inter").weight(WEIGHT_TITLE),
            ink,
        );
        if let Some(action) = self.confirmation {
            for (index, (rect, label)) in buttons
                .into_iter()
                .zip([common::t(Key::CommonCancel), label(action)])
                .enumerate()
            {
                paint_box(
                    canvas,
                    rect,
                    8.0,
                    if index == 0 {
                        color(theme.surface)
                    } else {
                        accent
                    },
                );
                if self.confirm_focused == (index == 1) {
                    super::paint_focus(
                        canvas,
                        rect,
                        8.0,
                        if index == 0 {
                            ring
                        } else {
                            color(theme.on_accent)
                        },
                    );
                    super::dump_rect(
                        if index == 0 {
                            "lock.focus.cancel"
                        } else {
                            "lock.focus.confirm"
                        },
                        rect,
                    );
                }
                super::draw_centered(
                    text,
                    canvas,
                    &label,
                    (rect.x + rect.width / 2.0) as i32,
                    (rect.y + (rect.height - f64::from(scaled(16, scale))) / 2.0) as i32,
                    TextStyle::new(11.0 * scale, 16.0 * scale, "Inter").weight(WEIGHT_LABEL),
                    if index == 0 {
                        ink
                    } else {
                        color(theme.on_accent)
                    },
                    rect.width as f32,
                );
            }
        }
    }
}

fn color([r, g, b, a]: [u8; 4]) -> TextColor {
    TextColor::rgba(r, g, b, a)
}

fn paint_box(canvas: &mut RasterSurface, rect: Rect, radius: f32, color: TextColor) {
    canvas.fill_rounded_rect(
        rect.x as f32,
        rect.y as f32,
        rect.width as f32,
        rect.height as f32,
        radius,
        color,
    );
}

fn outline(canvas: &mut RasterSurface, rect: Rect, radius: f32, color: TextColor) {
    canvas.stroke_rounded_rect(
        rect.x as f32,
        rect.y as f32,
        rect.width as f32,
        rect.height as f32,
        radius,
        color,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_power_matches_the_reference_and_cancels_without_executing() {
        assert_eq!(
            buttons(1440, 1.0),
            [
                Rect::new(1306, 22, 34, 34),
                Rect::new(1344, 22, 34, 34),
                Rect::new(1382, 22, 34, 34)
            ]
        );
        assert_eq!(confirmation(1440, 1.0).0, Rect::new(1192, 64, 224, 88));
        let mut power = Power::default();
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
}
