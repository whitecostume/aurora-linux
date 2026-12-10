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

    pub fn bounds(trigger: Rect, count: usize, scale: f32) -> Rect {
        let px = |base: i32| (base as f32 * scale).round() as i32;
        Rect {
            x: trigger.x + trigger.width - px(MENU_WIDTH),
            y: trigger.y + trigger.height + px(MENU_GAP),
            width: px(MENU_WIDTH),
            height: px(2 * MENU_INSET + OPTION_HEIGHT * count.min(VISIBLE_OPTIONS) as i32),
        }
    }

    pub fn draw(
        &self,
        canvas: &mut Canvas,
        text: &mut TextRenderer,
        paint: MenuPaint<'_>,
        regions: &mut Vec<(Region, Action)>,
    ) {
        let scale = paint.scale;
        let px = |base: i32| (base as f32 * scale).round() as i32;
        let inset = px(MENU_INSET);
        let bounds = Self::bounds(paint.trigger, paint.modes.len(), scale);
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
            let top = (index - self.first) as i32 * OPTION_HEIGHT;
            let rect = Rect {
                x: x + inset,
                y: y + inset + px(top),
                width: width - 2 * inset,
                height: px(top + OPTION_HEIGHT) - px(top),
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
                for edge in 0..if scale > 1.0 { 2 } else { 1 } {
                    canvas.stroke_rounded_rect(
                        (rect.x + edge) as f32,
                        (rect.y + edge) as f32,
                        (rect.width - 2 * edge) as f32,
                        (rect.height - 2 * edge) as f32,
                        (5 - edge) as f32,
                        paint.focus,
                    );
                }
            }
            let label = mode_label(mode.width, mode.height, mode.refresh_mhz);
            let style = TextStyle::new(9.0 * scale, 13.0 * scale, "Inter").weight(if selected {
                WEIGHT_LABEL
            } else {
                WEIGHT_BODY
            });
            text.draw_styled(
                canvas,
                &label,
                rect.x + px(OPTION_PADDING),
                rect.y + (rect.height - px(13)) / 2,
                (rect.width - 2 * px(OPTION_PADDING) - 10) as f32,
                style,
                if selected { paint.accent } else { paint.text },
            );
            if selected {
                draw_check(
                    canvas,
                    rect.x + rect.width - px(OPTION_PADDING) - 10,
                    rect.y + (rect.height - 10) / 2,
                    10,
                    paint.accent,
                );
            }
            targets.push((Region::from_layout(rect), Action::SetResolution(mode)));
        }
        if paint.modes.len() > VISIBLE_OPTIONS {
            let track = height - 2 * inset;
            let thumb = (track * VISIBLE_OPTIONS as i32 / paint.modes.len() as i32).max(8);
            let offset =
                (track - thumb) * self.first as i32 / (paint.modes.len() - VISIBLE_OPTIONS) as i32;
            canvas.fill_rect(x + width - 3, y + inset + offset, 2, thumb, paint.border);
        }
        targets.push((Region::from_layout(bounds), Action::CloseResolution));
        // The overlay gets the pointer before the rows it covers.
        regions.splice(..0, targets);
    }
}

pub struct MenuPaint<'a> {
    pub trigger: Rect,
    pub scale: f32,
    pub focus: TextColor,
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
