//! The settings page's drawing vocabulary: cards, rows, switches, badges,
//! buttons, segmented controls.
//!
//! `settings.html` defines these once in CSS and every page composes them; the
//! first version of this window instead gave each page its own coordinates and
//! its own idea of a switch, which is why the pages drifted apart. These
//! helpers take [`layout::Card`] and [`layout::Row`] rectangles so a page body
//! is a list of rows rather than a list of numbers.
//!
//! Sizes come from the design's CSS at the 1120×720 reference: `.row` is 9 px
//! padding around a 10.5 px label and an 8.5 px description, `.sw` is 28×16,
//! `.button` is 27 px tall, `.select` 26, `.badge` 8 px bold.
//!
//! [`Painter`] is a copy of the frame's palette, not a bundle of borrows: the
//! page bodies interleave these helpers with `regions.push`, the network
//! passphrase field and each other's state, so a painter holding `&mut text`
//! for the length of a page would borrow-check the pages apart. The canvas and
//! font stack are passed per call instead — the same shape as
//! `aurora_text::draw_text_input`.

use aurora_text::{
    RasterSurface, TextColor, TextRenderer, TextStyle, TextWeight, WEIGHT_BODY, WEIGHT_LABEL,
    WEIGHT_TITLE,
};

use crate::layout;

/// The colours one frame paints with, resolved from `aurora_common::theme`.
#[derive(Clone, Copy)]
pub struct Palette {
    pub card: TextColor,
    pub text: TextColor,
    pub secondary: TextColor,
    pub tertiary: TextColor,
    pub accent: TextColor,
    pub on_accent: TextColor,
    pub hairline: TextColor,
    pub danger: TextColor,
    pub warning: TextColor,
    pub info: TextColor,
}

/// Row label and description type.
const LABEL_SIZE: f32 = 10.5;
const LABEL_LINE: f32 = 14.0;
const DETAIL_SIZE: f32 = 8.5;
const DETAIL_LINE: f32 = 11.5;
/// Card headings are 11.5 px/650 in the design.
const TITLE_SIZE: f32 = 11.5;
const TITLE_LINE: f32 = 16.0;
/// Badges and buttons are one step smaller than row descriptions.
const BADGE_SIZE: f32 = 8.0;
const BUTTON_SIZE: f32 = 9.0;
const BUTTON_LINE: f32 = 11.0;

pub const SWITCH_W: i32 = 28;
pub const SWITCH_H: i32 = 16;
pub const BUTTON_H: i32 = 27;
pub const SELECT_H: i32 = 26;
pub const BADGE_H: i32 = 18;
/// `localization.md` §4.1 / `component-spec.md` §5: a button is at least 72 px
/// wide, may grow to 120 px for a longer label, and wraps to two lines beyond
/// that instead of shrinking its type or ellipsizing.
pub const BUTTON_MIN_W: i32 = 72;
pub const BUTTON_MAX_W: i32 = 120;

/// The width a labelled button needs: the measured label plus 8 px of padding
/// per side, clamped to the design's 72..120 range. Long labels wrap to two
/// lines inside 120 px (see [`Painter::button`]).
pub fn button_width(text: &mut TextRenderer, label: &str) -> i32 {
    let measured = text.measure(label, BUTTON_SIZE, "Inter").ceil() as i32;
    (measured + 16).clamp(BUTTON_MIN_W, BUTTON_MAX_W)
}

/// A badge's meaning, which selects its colour.
///
/// Only `Neutral` and `Ok` are painted in this build: the warning, error and
/// info badges belong to states (a weak signal, a failed check, an installed
/// handler) whose data the pages do not read yet.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Ok,
    Warn,
    Err,
    Info,
}

/// One frame's palette.
#[derive(Clone, Copy)]
pub struct Painter {
    pub palette: Palette,
}

impl Painter {
    pub fn new(palette: Palette) -> Self {
        Self { palette }
    }

    /// Paint a card's background. The caller draws its heading with
    /// [`Self::title`] so a card can also show a right-aligned note there.
    pub fn card(&self, canvas: &mut RasterSurface, card: layout::Card) {
        let rect = card.rect;
        canvas.fill_rounded_rect(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
            layout::CARD_RADIUS,
            self.palette.card,
        );
    }

    /// A card's heading, at the top-left of its title row.
    pub fn title(
        &self,
        canvas: &mut RasterSurface,
        text: &mut TextRenderer,
        card: layout::Card,
        label: &str,
    ) {
        text.draw_styled(
            canvas,
            label,
            card.title.x,
            card.title.y,
            card.title.width as f32,
            TextStyle::new(TITLE_SIZE, TITLE_LINE, "Inter").weight(WEIGHT_TITLE),
            self.palette.text,
        );
    }

    /// The design's card-header note, right-aligned in the title row.
    ///
    /// The width comes from `measure`, not from the rasterized bitmap: a
    /// bitmap is exactly as wide as its drawing surface, so right-aligning by
    /// it put every note one full column-width to the left of the card's edge.
    pub fn title_note(
        &self,
        canvas: &mut RasterSurface,
        text: &mut TextRenderer,
        card: layout::Card,
        label: &str,
    ) {
        if label.is_empty() {
            return;
        }
        let width = text.measure(label, BADGE_SIZE, "Inter").ceil() as i32;
        let bitmap = text.rasterize(
            label,
            BADGE_SIZE,
            12.0,
            "Inter",
            self.palette.tertiary.as_rgba(),
            width as f32 + 2.0,
        );
        canvas.blend_bitmap(
            &bitmap,
            card.title.x + card.title.width - width,
            card.title.y + 3,
        );
    }

    /// A row's label, at its measured place inside the row.
    pub fn label(
        &self,
        canvas: &mut RasterSurface,
        text: &mut TextRenderer,
        row: layout::Row,
        label: &str,
    ) {
        text.draw_styled(
            canvas,
            label,
            row.text.x,
            row.text.y + 7,
            row.text.width as f32,
            TextStyle::new(LABEL_SIZE, LABEL_LINE, "Inter").weight(WEIGHT_LABEL),
            self.palette.text,
        );
    }

    /// A row's description, directly under its label.
    pub fn detail(
        &self,
        canvas: &mut RasterSurface,
        text: &mut TextRenderer,
        row: layout::Row,
        detail: &str,
    ) {
        text.draw_styled(
            canvas,
            detail,
            row.text.x,
            row.text.y + 23,
            row.text.width as f32,
            TextStyle::new(DETAIL_SIZE, DETAIL_LINE, "Inter").weight(WEIGHT_BODY),
            self.palette.tertiary,
        );
    }

    /// Both lines of a row.
    pub fn row(
        &self,
        canvas: &mut RasterSurface,
        text: &mut TextRenderer,
        row: layout::Row,
        label: &str,
        detail: &str,
    ) {
        self.label(canvas, text, row, label);
        self.detail(canvas, text, row, detail);
    }

    /// The 1 px separator the design draws between rows, but not above the
    /// first one.
    pub fn row_rule(&self, canvas: &mut RasterSurface, row: layout::Row) {
        canvas.fill_rect(
            row.rect.x,
            row.rect.y,
            row.rect.width,
            1,
            self.palette.hairline,
        );
    }

    /// The design's 28×16 switch, right-aligned against `right`.
    pub fn switch(
        &self,
        canvas: &mut RasterSurface,
        right: i32,
        center_y: i32,
        on: bool,
        progress: f32,
    ) {
        let x = right - SWITCH_W;
        let y = center_y - SWITCH_H / 2;
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            SWITCH_W as f32,
            SWITCH_H as f32,
            SWITCH_H as f32 / 2.0,
            if on {
                self.palette.accent
            } else {
                TextColor::rgba(140, 150, 165, 82)
            },
        );
        let knob = 12;
        let thumb = aurora_ui::switch_thumb(
            aurora_ui::Region::new(x, y, SWITCH_W, SWITCH_H),
            knob,
            2,
            progress,
        );
        canvas.fill_rounded_rect(
            thumb.x as f32,
            thumb.y as f32,
            knob as f32,
            knob as f32,
            knob as f32 / 2.0,
            TextColor::rgb(0xFF, 0xFF, 0xFF),
        );
    }

    /// The hit region around a switch: the design's 28×16 is a small target,
    /// so the row's whole trailing area is clickable instead.
    pub fn switch_region(right: i32, center_y: i32) -> layout::Rect {
        layout::Rect {
            x: right - SWITCH_W - 8,
            y: center_y - 12,
            width: SWITCH_W + 16,
            height: 24,
        }
    }

    /// A badge with its right edge at `right`. Returns its width so a chain of
    /// badges can be laid out right to left.
    pub fn badge(
        &self,
        canvas: &mut RasterSurface,
        text: &mut TextRenderer,
        right: i32,
        center_y: i32,
        label: &str,
        tone: Tone,
    ) -> i32 {
        let text_width = text.measure(label, BADGE_SIZE, "Inter").ceil() as i32;
        let bitmap = text.rasterize(
            label,
            BADGE_SIZE,
            11.0,
            "Inter",
            self.badge_ink(tone).as_rgba(),
            text_width as f32 + 2.0,
        );
        let width = text_width + 12;
        let x = right - width;
        let y = center_y - BADGE_H / 2;
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            width as f32,
            BADGE_H as f32,
            5.0,
            self.badge_background(tone),
        );
        canvas.blend_bitmap(&bitmap, x + 6, y + 4);
        width
    }

    fn badge_ink(&self, tone: Tone) -> TextColor {
        match tone {
            Tone::Neutral => self.palette.secondary,
            Tone::Ok => self.palette.accent,
            Tone::Warn => self.palette.warning,
            Tone::Err => self.palette.danger,
            Tone::Info => self.palette.info,
        }
    }

    fn badge_background(&self, tone: Tone) -> TextColor {
        let [r, g, b, _] = self.badge_ink(tone).as_rgba();
        let alpha = match tone {
            Tone::Neutral => 0.06,
            _ => 0.12,
        };
        // Composited over the card, because the page canvas is opaque and a
        // translucent badge over a rounded card edge would show the window
        // through it.
        let [cr, cg, cb, _] = self.palette.card.as_rgba();
        let blend = |base: u8, ink: u8| {
            (f32::from(base) * (1.0 - alpha) + f32::from(ink) * alpha).round() as u8
        };
        TextColor::rgb(blend(cr, r), blend(cg, g), blend(cb, b))
    }

    /// The design's `.button`: a 27 px bordered chip. `enabled == false`
    /// paints it at 42 % like `.button.disabled`.
    pub fn button(
        &self,
        canvas: &mut RasterSurface,
        text: &mut TextRenderer,
        rect: layout::Rect,
        label: &str,
        enabled: bool,
    ) {
        let ink = if enabled {
            self.palette.secondary
        } else {
            TextColor::rgba(140, 150, 165, 120)
        };
        canvas.fill_rounded_rect(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
            6.0,
            self.palette.card,
        );
        canvas.stroke_rounded_rect(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
            6.0,
            self.palette.hairline,
        );
        // No ellipsis on a button: a label that does not fit 120 px wraps to
        // two lines at the same 9 px (localization.md §4.1). `rasterize_wrapped`
        // clamps at two lines, so even a pathological translation stays inside
        // the 27 px chip.
        let inner = (rect.width - 8).max(8);
        let lines = text
            .wrap_lines(label, BUTTON_SIZE, BUTTON_LINE, "Inter", inner as f32, 2)
            .max(1);
        let bitmap = text.rasterize_wrapped(
            label,
            BUTTON_SIZE,
            BUTTON_LINE,
            "Inter",
            ink.as_rgba(),
            inner as f32,
            lines,
        );
        canvas.blend_bitmap(
            &bitmap,
            rect.x + 4,
            rect.y + (rect.height - bitmap.height as i32) / 2,
        );
    }

    /// A primary button: accent fill, on-accent label.
    pub fn primary_button(
        &self,
        canvas: &mut RasterSurface,
        text: &mut TextRenderer,
        rect: layout::Rect,
        label: &str,
        enabled: bool,
    ) {
        let fill = if enabled {
            self.palette.accent
        } else {
            TextColor::rgba(140, 150, 165, 60)
        };
        canvas.fill_rounded_rect(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
            6.0,
            fill,
        );
        let ink = if enabled {
            self.palette.on_accent
        } else {
            self.palette.secondary
        };
        let inner = (rect.width - 8).max(8);
        let lines = text
            .wrap_lines(label, BUTTON_SIZE, BUTTON_LINE, "Inter", inner as f32, 2)
            .max(1);
        let bitmap = text.rasterize_wrapped(
            label,
            BUTTON_SIZE,
            BUTTON_LINE,
            "Inter",
            ink.as_rgba(),
            inner as f32,
            lines,
        );
        canvas.blend_bitmap(
            &bitmap,
            rect.x + 4,
            rect.y + (rect.height - bitmap.height as i32) / 2,
        );
    }

    /// A select box: the design's bordered 26 px chip with its value.
    pub fn select(
        &self,
        canvas: &mut RasterSurface,
        text: &mut TextRenderer,
        rect: layout::Rect,
        value: &str,
    ) {
        canvas.fill_rounded_rect(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
            6.0,
            self.palette.card,
        );
        canvas.stroke_rounded_rect(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
            6.0,
            self.palette.hairline,
        );
        let bitmap = text.rasterize(
            value,
            BUTTON_SIZE,
            14.0,
            "Inter",
            self.palette.secondary.as_rgba(),
            rect.width as f32 - 20.0,
        );
        canvas.blend_bitmap(&bitmap, rect.x + 8, rect.y + 6);
        // The design's chevron, drawn as three strokes so no font glyph is
        // needed (Inter's "v" sits on the baseline and reads as a letter).
        let cx = rect.x + rect.width - 12;
        let cy = rect.y + rect.height / 2 - 1;
        canvas.fill_rect(cx, cy, 5, 1, self.palette.tertiary);
        canvas.fill_rect(cx + 1, cy + 1, 3, 1, self.palette.tertiary);
        canvas.fill_rect(cx + 2, cy + 2, 1, 1, self.palette.tertiary);
    }

    /// A two- or three-way segmented control. Returns the hit rectangle of
    /// each option so the caller can register actions.
    pub fn segmented(
        &self,
        canvas: &mut RasterSurface,
        text: &mut TextRenderer,
        rect: layout::Rect,
        options: &[&str],
        selected: usize,
    ) -> Vec<layout::Rect> {
        let count = options.len().max(1) as i32;
        let gap = 1;
        let item_w = (rect.width - gap * (count - 1)) / count;
        canvas.fill_rounded_rect(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
            7.0,
            self.palette.card,
        );
        let mut rects = Vec::with_capacity(count as usize);
        for (index, option) in options.iter().enumerate() {
            let x = rect.x + index as i32 * (item_w + gap);
            let item = layout::Rect {
                x,
                y: rect.y + 2,
                width: item_w,
                height: rect.height - 4,
            };
            if index == selected {
                canvas.fill_rounded_rect(
                    item.x as f32,
                    item.y as f32,
                    item.width as f32,
                    item.height as f32,
                    5.0,
                    self.palette.hairline,
                );
            }
            let ink = if index == selected {
                self.palette.text
            } else {
                self.palette.tertiary
            };
            let text_width = text
                .measure(option, BUTTON_SIZE, "Inter")
                .ceil()
                .min(item.width as f32 - 4.0);
            let bitmap = text.rasterize(
                option,
                BUTTON_SIZE,
                13.0,
                "Inter",
                ink.as_rgba(),
                text_width + 2.0,
            );
            canvas.blend_bitmap(
                &bitmap,
                item.x + (item.width - text_width as i32) / 2,
                item.y + (item.height - bitmap.height as i32) / 2,
            );
            rects.push(item);
        }
        rects
    }

    /// A slider: 4 px track, accent fill, 12 px white thumb, value on the
    /// right. `percent` is 0..=100.
    pub fn slider(
        &self,
        canvas: &mut RasterSurface,
        text: &mut TextRenderer,
        rect: layout::Rect,
        percent: f32,
    ) {
        let percent = percent.clamp(0.0, 100.0);
        let value_w = 34;
        let track_w = rect.width - value_w - 8;
        let center = rect.y + rect.height / 2;
        canvas.fill_rounded_rect(
            rect.x as f32,
            (center - 2) as f32,
            track_w as f32,
            4.0,
            2.0,
            TextColor::rgba(140, 150, 165, 64),
        );
        let filled = (track_w as f32 * percent / 100.0) as i32;
        if filled > 0 {
            canvas.fill_rounded_rect(
                rect.x as f32,
                (center - 2) as f32,
                filled as f32,
                4.0,
                2.0,
                self.palette.accent,
            );
        }
        let thumb_x = rect.x + filled - 6;
        canvas.fill_rounded_rect(
            thumb_x as f32,
            (center - 6) as f32,
            12.0,
            12.0,
            6.0,
            TextColor::rgb(0xFF, 0xFF, 0xFF),
        );
        text.draw(
            canvas,
            &format!("{percent:.0}%"),
            rect.x + track_w + 8,
            center - 6,
            value_w as f32,
            DETAIL_SIZE,
            DETAIL_LINE,
            "Inter",
            TextWeight::NORMAL,
            self.palette.tertiary,
        );
    }

    /// The design's dashed empty state.
    pub fn empty(
        &self,
        canvas: &mut RasterSurface,
        text: &mut TextRenderer,
        rect: layout::Rect,
        heading: &str,
        body: &str,
    ) {
        canvas.fill_rounded_rect(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
            9.0,
            TextColor::rgba(255, 255, 255, 4),
        );
        canvas.stroke_rounded_rect(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
            9.0,
            self.palette.hairline,
        );
        let head_width = text
            .measure(heading, 10.0, "Inter")
            .ceil()
            .min(rect.width as f32 - 16.0);
        let body_width = text
            .measure(body, DETAIL_SIZE, "Inter")
            .ceil()
            .min(rect.width as f32 - 16.0);
        let head = text.rasterize(
            heading,
            10.0,
            14.0,
            "Inter",
            self.palette.secondary.as_rgba(),
            head_width + 2.0,
        );
        let body = text.rasterize(
            body,
            DETAIL_SIZE,
            DETAIL_LINE,
            "Inter",
            self.palette.tertiary.as_rgba(),
            body_width + 2.0,
        );
        let top = rect.y + (rect.height - head.height as i32 - body.height as i32 - 4) / 2;
        canvas.blend_bitmap(&head, rect.x + (rect.width - head_width as i32) / 2, top);
        canvas.blend_bitmap(
            &body,
            rect.x + (rect.width - body_width as i32) / 2,
            top + head.height as i32 + 4,
        );
    }

    /// The design's `.note`: a small accent dot, then one line of text.
    pub fn note(
        &self,
        canvas: &mut RasterSurface,
        text: &mut TextRenderer,
        x: i32,
        y: i32,
        width: i32,
        label: &str,
    ) {
        canvas.fill_rounded_rect(x as f32, (y + 5) as f32, 3.0, 3.0, 1.5, self.palette.accent);
        text.draw(
            canvas,
            label,
            x + 10,
            y,
            (width - 10) as f32,
            DETAIL_SIZE,
            DETAIL_LINE,
            "Inter",
            TextWeight::NORMAL,
            self.palette.tertiary,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::theme::Theme;

    fn dark() -> Theme {
        Theme::from(&aurora_common::settings::Settings::default())
    }

    #[test]
    fn the_card_is_five_percent_lighter_than_the_window() {
        let theme = dark();
        let [r, g, b, a] = theme.card();
        assert_eq!(a, 255, "a card is opaque on the page canvas");
        for (card, window) in [
            (r, theme.surface[0]),
            (g, theme.surface[1]),
            (b, theme.surface[2]),
        ] {
            assert!(card > window, "the card is lighter than the window");
            assert!(
                card < window.saturating_add(20),
                "5 % of the text colour is a subtle step, not a new surface"
            );
        }
    }

    #[test]
    fn a_switch_hit_region_is_wider_than_the_switch() {
        // The design's switch is 28×16; a 16 px target is not aimable with a
        // mouse, so the clickable row area adds 8 px on each side.
        let region = Painter::switch_region(400, 100);
        assert_eq!(region.width, SWITCH_W + 16);
        assert!(region.height >= 24);
        assert_eq!(region.x + region.width, 400 + 8);
    }

    #[test]
    fn a_button_is_at_least_72px_and_caps_at_120px() {
        let mut text = TextRenderer::new();
        let short = button_width(&mut text, "OK");
        assert!(short >= BUTTON_MIN_W, "short button is {short}px");
        let long = button_width(&mut text, "Nach Updates suchen und installieren");
        assert!(long <= BUTTON_MAX_W, "long button is {long}px");
        assert_eq!(long, BUTTON_MAX_W, "a long label uses the 120px maximum");
        // A label between the two bounds grows rather than ellipsizing.
        let medium = button_width(&mut text, "Herunterladen");
        assert!((BUTTON_MIN_W..=BUTTON_MAX_W).contains(&medium));
    }
}
