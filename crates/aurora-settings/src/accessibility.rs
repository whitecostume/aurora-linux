use crate::tr::{Key, t};
use aurora_common::{
    settings::{Settings, TextSize},
    theme::Theme,
};
use aurora_text::{
    InputRect, RasterSurface, TextColor, TextRenderer, TextStyle, WEIGHT_LABEL, WEIGHT_TITLE,
};

use crate::{
    Action, Region, draw_polyline,
    layout::{self, Rect},
};

// stage-three.html .a11y-row, .a11y-row select, and :focus-visible.
const CONTROL: i32 = 34;
const SELECT_WIDTH: i32 = 106;
const FOCUS_OFFSET: i32 = 2;
const FOCUS_WIDTH: i32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    TextSize,
    Contrast,
    Motion,
    Transparency,
}

const CONTROLS: [Control; 4] = [
    Control::TextSize,
    Control::Contrast,
    Control::Motion,
    Control::Transparency,
];

pub struct Layout {
    pub card: InputRect,
    pub controls: Vec<(InputRect, Control)>,
    pub extent: i32,
}

impl Layout {
    pub fn dump(&self, sidebar: i32, height: i32, x: i32, scroll: i32) {
        dump(
            "accessibility.sidebar",
            InputRect::new(0, 0, sidebar, height),
        );
        let place = |mut bounds: InputRect| {
            bounds.x += x;
            bounds.y -= scroll;
            bounds
        };
        dump("accessibility.card", place(self.card));
        for &(bounds, control) in &self.controls {
            dump(
                match control {
                    Control::TextSize => "accessibility.size",
                    Control::Contrast => "accessibility.contrast",
                    Control::Motion => "accessibility.motion",
                    Control::Transparency => "accessibility.transparency",
                },
                place(bounds),
            );
        }
    }
}

pub fn draw(
    canvas: &mut RasterSurface,
    text: &mut TextRenderer,
    settings: &Settings,
    theme: &Theme,
    bounds: Rect,
) -> Layout {
    let metrics = Metrics {
        scale: settings.text_size.factor(),
    };
    // stage-three.html stacks the labels and controls on the narrowest window.
    let stacked = bounds.width < 300;
    let pad = metrics.px(16.0);
    let content_w = bounds.width;
    let subtitle = metrics.style(15.0).weight(WEIGHT_TITLE);
    let card_y = bounds.y;
    let inner_x = bounds.x + pad + 1;
    let inner_w = (content_w - 2 * (pad + 1)).max(1);
    let mut y = card_y + pad + 1 + subtitle.line_height.round() as i32;
    let rows = [
        (Key::TextSize, Key::TextSizeDetail, false),
        (
            Key::HighContrast,
            Key::HighContrastDetail,
            settings.high_contrast,
        ),
        (
            Key::ReduceMotion,
            Key::AccessibilityMotionDetail,
            settings.reduce_motion,
        ),
        (
            Key::AccessibilityTransparency,
            Key::AccessibilityTransparencyDetail,
            settings.reduce_transparency,
        ),
    ];
    let label_style = metrics.style(13.0).weight(WEIGHT_LABEL);
    let caption_style = metrics.style(11.0);
    let button_style = metrics.style(13.0);
    let button_h = metrics.px(CONTROL as f32);
    let row_gap = metrics.px(8.0);
    let mut layout = Vec::with_capacity(rows.len());
    for (index, (label, detail, enabled)) in rows.into_iter().enumerate() {
        let value = if index == 0 {
            format!("{}%", u16::from(settings.text_size))
        } else {
            t(if enabled {
                Key::SwitchOn
            } else {
                Key::SwitchOff
            })
            .to_owned()
        };
        let button_w = if index == 0 {
            SELECT_WIDTH
                .max(metrics.px(32.0) + text.measure_styled(&value, button_style).ceil() as i32)
        } else {
            metrics
                .px(64.0)
                .max(metrics.px(22.0) + text.measure_styled(&value, button_style).ceil() as i32)
        }
        .min(inner_w);
        let label_w = if stacked {
            inner_w
        } else {
            (inner_w - button_w - row_gap).max(1)
        };
        let label_h = text.measure_wrapped_styled(&t(label), label_style, label_w as f32);
        let detail_h = text
            .measure_wrapped_styled(&t(detail), caption_style, label_w as f32)
            .max(label_style.line_height.round() as i32);
        let text_h = label_h + detail_h;
        let body_h = if stacked {
            text_h + row_gap + button_h
        } else {
            text_h.max(button_h)
        };
        let row_h = body_h + 24 + i32::from(index > 0);
        let text_y = y + (row_h - body_h) / 2 + if stacked { 0 } else { (body_h - text_h) / 2 };
        let button_y = if stacked {
            text_y + text_h + row_gap
        } else {
            y + (row_h - button_h) / 2
        };
        let button_x = if stacked {
            inner_x
        } else {
            inner_x + inner_w - button_w
        };
        let button = InputRect::new(button_x, button_y, button_w, button_h);
        layout.push((
            y, text_y, label_w, label_h, label, detail, enabled, value, button,
        ));
        y += row_h;
    }
    let card_h = y + pad + 1 - card_y;
    let card = InputRect::new(bounds.x, card_y, content_w, card_h);
    let line = if theme.high_contrast {
        theme.hairline
    } else if theme.dark {
        [255, 255, 255, 25]
    } else {
        [11, 26, 22, 32]
    };
    // stage-three.html --muted is specific to this page's caption tone.
    let muted = if theme.high_contrast {
        theme.text_3
    } else if theme.dark {
        [141, 163, 154, 255]
    } else {
        [84, 104, 98, 255]
    };
    round(canvas, card, 14.0, theme.card(), line);
    text.draw_styled(
        canvas,
        &t(Key::Vision),
        inner_x,
        card_y + pad + 1,
        inner_w as f32,
        subtitle,
        color(theme.text),
    );
    let mut controls = Vec::with_capacity(CONTROLS.len());
    for (index, (row_y, text_y, label_w, label_h, label, detail, enabled, value, button)) in
        layout.into_iter().enumerate()
    {
        if index > 0 {
            canvas.fill_rect(inner_x, row_y, inner_w, 1, color(line));
        }
        text.draw_styled(
            canvas,
            &t(label),
            inner_x,
            text_y,
            label_w as f32,
            label_style,
            color(theme.text),
        );
        text.draw_styled(
            canvas,
            &t(detail),
            inner_x,
            text_y + label_h,
            label_w as f32,
            caption_style,
            color(muted),
        );
        let control = CONTROLS[index];
        let fill = if enabled {
            theme.accent_soft
        } else if theme.high_contrast {
            theme.card()
        } else {
            theme.card_hover()
        };
        round(
            canvas,
            button,
            7.0,
            fill,
            if enabled { theme.focus } else { line },
        );
        let ink = if enabled { theme.focus } else { theme.text };
        let style = if enabled {
            button_style.weight(WEIGHT_TITLE)
        } else {
            button_style
        };
        let label_y = button.y + ((button.height as f32 - style.line_height) / 2.0).round() as i32;
        let label_x = if index == 0 {
            button.x + metrics.px(12.0)
        } else {
            button.x + (button.width - text.measure_styled(&value, style).ceil() as i32) / 2
        };
        text.draw_styled(
            canvas,
            &value,
            label_x,
            label_y,
            (button.width - (label_x - button.x)).max(1) as f32,
            style,
            color(ink),
        );
        if index == 0 {
            let x = button.x + button.width - 10;
            let y = button.y + button.height / 2;
            draw_polyline(
                canvas,
                &[(x - 3, y - 1), (x, y + 2), (x + 3, y - 1)],
                color(theme.text),
            );
        }
        controls.push((button, control));
    }
    Layout {
        card,
        controls,
        extent: y + pad + 1 + metrics.px(layout::CONTENT_PAD_Y as f32),
    }
}

pub fn draw_menu(
    canvas: &mut RasterSurface,
    text: &mut TextRenderer,
    settings: &Settings,
    theme: &Theme,
    anchor: InputRect,
    selected: usize,
) -> Vec<(Region, Action)> {
    let style = Metrics {
        scale: settings.text_size.factor(),
    }
    .style(13.0);
    let viewport_height = canvas.height;
    let x = anchor.x;
    let height = anchor.height * TextSize::ALL.len() as i32;
    let below = anchor.y + anchor.height;
    let y = if below + height <= viewport_height {
        below
    } else {
        (anchor.y - height).max(0)
    };
    let menu = InputRect::new(x, y, anchor.width, height);
    round(canvas, menu, 7.0, theme.surface, theme.hairline);
    let mut options = Vec::with_capacity(TextSize::ALL.len());
    for (index, size) in TextSize::ALL.into_iter().enumerate() {
        let rect = InputRect::new(
            x + 1,
            y + index as i32 * anchor.height + 1,
            anchor.width - 2,
            anchor.height - 2,
        );
        if index == selected {
            round(canvas, rect, 6.0, theme.accent_soft, [0; 4]);
        }
        let label_y = rect.y + ((rect.height as f32 - style.line_height) / 2.0).round() as i32;
        text.draw_styled(
            canvas,
            &format!("{}%", u16::from(size)),
            rect.x + 10,
            label_y,
            (rect.width - 16).max(1) as f32,
            style,
            color(if index == selected {
                theme.focus
            } else {
                theme.text
            }),
        );
        options.push((
            Region::new(rect.x, rect.y, rect.width, rect.height),
            Action::SetTextSize(size),
        ));
    }
    options
}

struct Metrics {
    scale: f32,
}

impl Metrics {
    fn px(&self, value: f32) -> i32 {
        (value * self.scale).round() as i32
    }

    fn style(&self, font: f32) -> TextStyle {
        // stage-three.html uses a 1.4 line-height for both body and headings.
        TextStyle::new(font * self.scale, font * 1.4 * self.scale, "Inter")
    }
}

fn color([r, g, b, a]: [u8; 4]) -> TextColor {
    TextColor::rgba(r, g, b, a)
}

fn round(canvas: &mut RasterSurface, rect: InputRect, radius: f32, fill: [u8; 4], line: [u8; 4]) {
    let (x, y, w, h) = (
        rect.x as f32,
        rect.y as f32,
        rect.width as f32,
        rect.height as f32,
    );
    canvas.fill_rounded_rect(x, y, w, h, radius, color(fill));
    canvas.stroke_rounded_rect(x, y, w, h, radius, color(line));
}

pub fn focus_ring(canvas: &mut RasterSurface, rect: InputRect, ink: [u8; 4]) {
    for offset in FOCUS_OFFSET + 1..=FOCUS_OFFSET + FOCUS_WIDTH {
        canvas.stroke_rounded_rect(
            (rect.x - offset) as f32,
            (rect.y - offset) as f32,
            (rect.width + 2 * offset) as f32,
            (rect.height + 2 * offset) as f32,
            7.0 + offset as f32,
            color(ink),
        );
    }
}

fn dump(name: &str, rect: InputRect) {
    aurora_text::layout::dump_rect(
        name,
        aurora_text::layout::Rect::new(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
        ),
    );
}
