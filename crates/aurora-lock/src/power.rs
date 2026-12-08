use std::process::Child;

use aurora_common::{i18n, power::SessionPowerAction, theme::Theme};
use aurora_text::{Canvas, TextColor, TextRenderer, TextStyle, WEIGHT_LABEL, WEIGHT_TITLE};

use super::{layout::Rect, media};

// prototype.html .lock-power and .lock-power-confirm.
const ACTIONS: [(SessionPowerAction, &str); 3] = [
    (SessionPowerAction::Sleep, "moon"),
    (SessionPowerAction::Restart, "refresh"),
    (SessionPowerAction::PowerOff, "power"),
];

#[derive(Default)]
pub struct Power {
    confirmation: Option<SessionPowerAction>,
    focused: Option<usize>,
    child: Option<Child>,
    failed: bool,
}

fn buttons(width: i32) -> [Rect; 3] {
    std::array::from_fn(|index| Rect::new(width - 24 - 110 + index as i32 * 38, 22, 34, 34))
}

fn confirmation(width: i32) -> (Rect, [Rect; 2]) {
    (
        Rect::new(width - 248, 64, 224, 88),
        [
            Rect::new(width - 172, 105, 64, 28),
            Rect::new(width - 100, 105, 64, 28),
        ],
    )
}

fn label(action: SessionPowerAction) -> &'static str {
    let chinese = i18n::language() == i18n::Language::ZhCn;
    match (action, chinese) {
        (SessionPowerAction::Sleep, true) => "睡眠",
        (SessionPowerAction::Restart, true) => "重启",
        (SessionPowerAction::PowerOff, true) => "关机",
        (SessionPowerAction::Sleep, false) => "Sleep",
        (SessionPowerAction::Restart, false) => "Restart",
        (SessionPowerAction::PowerOff, false) => "Shut down",
    }
}

impl Power {
    pub fn password_focused(&self) -> bool {
        self.focused.is_none() && self.confirmation.is_none() && self.child.is_none()
    }

    pub fn click(&mut self, width: i32, x: f64, y: f64) -> bool {
        if let Some(index) = buttons(width).iter().position(|rect| rect.contains(x, y)) {
            self.select(index);
            return true;
        }
        let (panel, buttons) = confirmation(width);
        if self.confirmation.is_some() && panel.contains(x, y) {
            if let Some(index) = buttons.iter().position(|rect| rect.contains(x, y)) {
                self.select(index + 3);
            }
            return true;
        }
        self.cancel()
    }

    pub fn tab(&mut self) {
        self.focused = match (self.confirmation, self.focused) {
            (Some(_), Some(3)) => Some(4),
            (Some(_), _) => Some(3),
            (None, Some(2)) => None,
            (None, Some(index)) => Some(index + 1),
            (None, None) => Some(0),
        };
    }

    pub fn enter(&mut self) -> bool {
        if let Some(index) = self.focused {
            self.select(index);
            return true;
        }
        false
    }

    pub fn cancel(&mut self) -> bool {
        let changed = self.confirmation.is_some() || self.focused.is_some() || self.failed;
        self.confirmation = None;
        self.focused = None;
        self.failed = false;
        changed
    }

    fn select(&mut self, index: usize) {
        if self.child.is_some() {
            return;
        }
        self.failed = false;
        let action = match index {
            0 => Some(SessionPowerAction::Sleep),
            1 | 2 => {
                self.confirmation = Some(ACTIONS[index].0);
                self.focused = Some(3);
                return;
            }
            4 => self.confirmation,
            _ => None,
        };
        self.cancel();
        if let Some(action) = action {
            match action.command() {
                Ok(child) => self.child = Some(child),
                Err(error) => {
                    eprintln!("could not run the lock power helper: {error}");
                    self.failed = true;
                }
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

    pub fn draw(
        &self,
        canvas: &mut Canvas,
        text: &mut TextRenderer,
        theme: Theme,
        icons: &mut media::MediaIcons,
        width: i32,
    ) {
        let glass = color(theme.glass_strong);
        let ink = color(theme.text);
        let accent = color(theme.accent);
        for (index, (rect, (_, glyph))) in buttons(width).into_iter().zip(ACTIONS).enumerate() {
            paint_box(canvas, rect, 9.0, glass);
            outline(
                canvas,
                rect,
                9.0,
                if self.focused == Some(index) {
                    accent
                } else {
                    color(theme.glass_border)
                },
            );
            if let Some(glyph) = icons.glyph(glyph, 15) {
                media::paint_glyph(canvas, &glyph, rect.x + 17.0, rect.y + 17.0, ink);
            }
        }
        let (panel, buttons) = confirmation(width);
        let chinese = i18n::language() == i18n::Language::ZhCn;
        let title = match (self.confirmation, self.failed, chinese) {
            (Some(SessionPowerAction::Restart), _, true) => "确认重启？",
            (Some(SessionPowerAction::Restart), _, false) => "Restart?",
            (Some(_), _, true) => "确认关机？",
            (Some(_), _, false) => "Shut down?",
            (None, true, true) => "电源操作失败",
            (None, true, false) => "Power action failed",
            _ => return,
        };
        paint_box(canvas, panel, 12.0, glass);
        outline(canvas, panel, 12.0, color(theme.glass_border));
        text.draw_styled(
            canvas,
            title,
            panel.x as i32 + 12,
            panel.y as i32 + 12,
            200.0,
            TextStyle::new(13.0, 18.0, "Inter").weight(WEIGHT_TITLE),
            ink,
        );
        if let Some(action) = self.confirmation {
            for (index, (rect, label)) in buttons
                .into_iter()
                .zip([if chinese { "取消" } else { "Cancel" }, label(action)])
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
                if self.focused == Some(index + 3) {
                    outline(canvas, rect, 8.0, accent);
                }
                super::draw_centered(
                    text,
                    canvas,
                    label,
                    (rect.x + rect.width / 2.0) as i32,
                    rect.y as i32 + 6,
                    TextStyle::new(11.0, 16.0, "Inter").weight(WEIGHT_LABEL),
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

fn paint_box(canvas: &mut Canvas, rect: Rect, radius: f32, color: TextColor) {
    canvas.fill_rounded_rect(
        rect.x as f32,
        rect.y as f32,
        rect.width as f32,
        rect.height as f32,
        radius,
        color,
    );
}

fn outline(canvas: &mut Canvas, rect: Rect, radius: f32, color: TextColor) {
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
            buttons(1440),
            [
                Rect::new(1306, 22, 34, 34),
                Rect::new(1344, 22, 34, 34),
                Rect::new(1382, 22, 34, 34)
            ]
        );
        assert_eq!(confirmation(1440).0, Rect::new(1192, 64, 224, 88));
        let mut power = Power::default();
        assert!(power.click(1440, 1360.0, 40.0));
        assert_eq!(power.confirmation, Some(SessionPowerAction::Restart));
        assert!(power.enter()); // Cancel has initial focus.
        assert!(power.confirmation.is_none() && power.child.is_none());
    }
}
