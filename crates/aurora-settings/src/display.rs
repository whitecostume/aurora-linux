use aurora_common::ipc::DisplayMode;
use aurora_text::{Canvas, TextColor, TextRenderer, TextStyle, WEIGHT_BODY, WEIGHT_LABEL};

use crate::{Action, Region, draw_check, format_refresh, layout::Rect};

// settings.html `.resolution-toggle`, `.resolution-menu`, `.resolution-option`.
pub const TRIGGER_WIDTH: i32 = 126;
const MENU_WIDTH: i32 = 174;
const MENU_GAP: i32 = 4;
const MENU_INSET: i32 = 5;
const OPTION_HEIGHT: i32 = 26;
const OPTION_PADDING: i32 = 7;
const VISIBLE_OPTIONS: usize = 6;

pub fn mode_label(width: i32, height: i32, refresh: i32) -> String {
    format!("{width} × {height} ({})", format_refresh(refresh))
}

#[derive(Default)]
pub struct ResolutionMenu {
    pub focus: Option<usize>,
    pub failed: bool,
    first: usize,
    pub hovered: Option<DisplayMode>,
}

impl ResolutionMenu {
    pub fn close(&mut self) {
        self.focus = None;
        self.hovered = None;
    }

    pub fn focus(&mut self, index: usize) {
        self.focus = Some(index);
        self.first = self
            .first
            .clamp(index.saturating_sub(VISIBLE_OPTIONS - 1), index);
    }

    pub fn scroll(&mut self, direction: isize, count: usize) -> bool {
        let next = self
            .first
            .saturating_add_signed(direction)
            .min(count.saturating_sub(VISIBLE_OPTIONS));
        let changed = self.first != next;
        self.first = next;
        self.hovered = None;
        changed
    }

    pub fn bounds(trigger: Rect, count: usize) -> Rect {
        Rect {
            x: trigger.x + trigger.width - MENU_WIDTH,
            y: trigger.y + trigger.height + MENU_GAP,
            width: MENU_WIDTH,
            height: 2 * MENU_INSET + OPTION_HEIGHT * count.min(VISIBLE_OPTIONS) as i32,
        }
    }

    pub fn draw(
        &self,
        canvas: &mut Canvas,
        text: &mut TextRenderer,
        paint: MenuPaint<'_>,
        regions: &mut Vec<(Region, Action)>,
    ) {
        let bounds = Self::bounds(paint.trigger, paint.modes.len());
        let Rect {
            x,
            y,
            width,
            height,
        } = bounds;
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            width as f32,
            height as f32,
            8.0,
            paint.background,
        );
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            width as f32,
            height as f32,
            8.0,
            paint.border,
        );
        let mut targets = Vec::new();
        for (index, mode) in paint
            .modes
            .iter()
            .copied()
            .enumerate()
            .skip(self.first)
            .take(VISIBLE_OPTIONS)
        {
            let rect = Rect {
                x: x + MENU_INSET,
                y: y + MENU_INSET + (index - self.first) as i32 * OPTION_HEIGHT,
                width: width - 2 * MENU_INSET,
                height: OPTION_HEIGHT,
            };
            let selected = Some((mode.width, mode.height, mode.refresh_mhz)) == paint.current;
            let focused = self.focus == Some(index) && paint.keyboard_focus;
            if selected || focused || self.hovered == Some(mode) {
                canvas.fill_rounded_rect(
                    rect.x as f32,
                    rect.y as f32,
                    rect.width as f32,
                    rect.height as f32,
                    5.0,
                    if selected {
                        paint.accent_soft
                    } else {
                        paint.hover
                    },
                );
            }
            if focused {
                canvas.stroke_rounded_rect(
                    rect.x as f32,
                    rect.y as f32,
                    rect.width as f32,
                    rect.height as f32,
                    5.0,
                    paint.accent,
                );
            }
            let label = mode_label(mode.width, mode.height, mode.refresh_mhz);
            let style = TextStyle::new(9.0, 13.0, "Inter").weight(if selected {
                WEIGHT_LABEL
            } else {
                WEIGHT_BODY
            });
            text.draw_styled(
                canvas,
                &label,
                rect.x + OPTION_PADDING,
                rect.y + (OPTION_HEIGHT - 13) / 2,
                (rect.width - 2 * OPTION_PADDING - 10) as f32,
                style,
                if selected { paint.accent } else { paint.text },
            );
            if selected {
                draw_check(
                    canvas,
                    rect.x + rect.width - OPTION_PADDING - 10,
                    rect.y + (OPTION_HEIGHT - 10) / 2,
                    10,
                    paint.accent,
                );
            }
            targets.push((Region::from_layout(rect), Action::SetResolution(mode)));
        }
        if paint.modes.len() > VISIBLE_OPTIONS {
            let track = height - 2 * MENU_INSET;
            let thumb = (track * VISIBLE_OPTIONS as i32 / paint.modes.len() as i32).max(8);
            let offset =
                (track - thumb) * self.first as i32 / (paint.modes.len() - VISIBLE_OPTIONS) as i32;
            canvas.fill_rect(
                x + width - 3,
                y + MENU_INSET + offset,
                2,
                thumb,
                paint.border,
            );
        }
        targets.push((Region::from_layout(bounds), Action::CloseResolution));
        // The overlay gets the pointer before the rows it covers.
        regions.splice(..0, targets);
    }
}

pub struct MenuPaint<'a> {
    pub trigger: Rect,
    pub modes: &'a [DisplayMode],
    pub current: Option<(i32, i32, i32)>,
    pub keyboard_focus: bool,
    pub background: TextColor,
    pub border: TextColor,
    pub text: TextColor,
    pub hover: TextColor,
    pub accent: TextColor,
    pub accent_soft: TextColor,
}
