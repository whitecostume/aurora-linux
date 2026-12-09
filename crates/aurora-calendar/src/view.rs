use aurora_common::{
    i18n::{self, Language, TextKey},
    i18n_apps::calendar::{Key, one, t},
    settings::{CalendarRepeat, Settings},
    theme::Theme,
};
use aurora_ics::Agenda;
use aurora_text::{
    Canvas, InputRect, InputStyle, TextColor, TextRenderer, TextStyle, WEIGHT_STRONG, WEIGHT_TITLE,
    draw_text_input,
};
use chrono::{Datelike, NaiveDate};

use crate::model::{Control, Field, Form, ZONES, month_days, repeat_label};

// stage-three.html .calendar-tools, .month-grid, .agenda and .event-form.
const PAD: i32 = 16;
const GAP: i32 = 8;
const CELL_GAP: i32 = 4;
const DAY_MIN: i32 = 52;
const BUTTON: i32 = 34;
const TOOLS: i32 = 2 * PAD + BUTTON + 1;
const AGENDA: i32 = 292;
const STACK_AT: i32 = 940 - 2;
const FORM_STACK_AT: i32 = 560 - 2;
const WEEKDAYS: i32 = 16;
const FORM_WIDTH: i32 = 480;
const BODY: TextStyle = TextStyle::new(13.0, 18.2, "Inter");
const SMALL: TextStyle = TextStyle::new(11.0, 15.4, "Inter");
const HEADING: TextStyle = TextStyle::new(15.0, 21.0, "Inter").weight(WEIGHT_TITLE);
const MONTH: TextStyle = TextStyle::new(23.0, 32.2, "Inter").weight(WEIGHT_TITLE);

#[derive(Clone, Copy)]
struct Palette {
    theme: Theme,
    fill: [u8; 4],
    ink: [u8; 4],
    selection: [u8; 4],
    line: [u8; 4],
    card: [u8; 4],
    hover: [u8; 4],
    muted: [u8; 4],
    error: [u8; 4],
}

impl Palette {
    fn new(settings: &Settings) -> Self {
        let theme = Theme::from(settings);
        if theme.high_contrast {
            return Self {
                theme,
                fill: theme.accent,
                ink: theme.focus,
                selection: theme.accent_soft,
                line: theme.hairline,
                card: theme.card(),
                hover: theme.card_hover(),
                muted: theme.text_3,
                error: theme.danger,
            };
        }
        // stage-three.html :root supplies calendar-specific contrast values.
        let accent = settings.accent.min(3);
        let fill = match accent {
            0 => [111, 168, 255, 255],
            1 => [167, 139, 250, 255],
            2 => theme.accent,
            _ => [245, 185, 76, 255],
        };
        let ink = if settings.dark {
            fill
        } else {
            [
                [29, 79, 147, 255],
                [98, 65, 157, 255],
                [8, 99, 68, 255],
                [121, 80, 0, 255],
            ][accent]
        };
        let mut selection = fill;
        selection[3] = if accent == 2 {
            if theme.dark { 37 } else { 25 }
        } else {
            39
        };
        let mut line = theme.glass_border;
        line[3] = if theme.dark { 25 } else { 32 };
        let mut card = if theme.dark { [255; 4] } else { theme.text };
        card[3] = if theme.dark { 13 } else { 12 };
        let mut hover = card;
        hover[3] = if theme.dark { 21 } else { 22 };
        let muted = if theme.dark {
            [141, 163, 154, 255]
        } else {
            [84, 104, 98, 255]
        };
        let error = if theme.dark {
            [255, 142, 142, 255]
        } else {
            [163, 39, 39, 255]
        };
        Self {
            theme,
            fill,
            ink,
            selection,
            line,
            card,
            hover,
            muted,
            error,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Hit {
    pub control: Control,
    pub rect: InputRect,
    pub clip: Option<InputRect>,
}

impl Hit {
    pub fn contains(self, x: f64, y: f64) -> bool {
        self.rect.contains(x, y) && self.clip.is_none_or(|clip| clip.contains(x, y))
    }
}

pub struct Frame {
    pub canvas: Canvas,
    pub hits: Vec<Hit>,
    pub scroll: i32,
    pub scroll_max: i32,
}

pub struct Scene<'a> {
    pub width: i32,
    pub height: i32,
    pub settings: &'a Settings,
    pub agenda: &'a Agenda,
    pub today: NaiveDate,
    pub selected: NaiveDate,
    pub focus: Option<Control>,
    pub input_focus: Option<Control>,
    pub hover: Option<Control>,
    pub scroll: i32,
    pub background_scroll: i32,
    pub reveal_focus: bool,
    pub form: Option<&'a mut Form>,
}

pub fn draw(text: &mut TextRenderer, scene: Scene<'_>) -> Frame {
    let mut painter = Painter {
        canvas: Canvas::new_transparent(scene.width, scene.height),
        text,
        palette: Palette::new(scene.settings),
        focus: scene.focus,
        hover: scene.hover,
        hits: Vec::new(),
    };
    let palette = painter.palette;
    painter.canvas.fill_rect(
        0,
        0,
        scene.width,
        scene.height,
        color(palette.theme.surface),
    );
    let body_top = painter.toolbar(scene.width, scene.selected);
    let viewport = InputRect::new(0, body_top, scene.width, (scene.height - body_top).max(1));
    let mut body = Painter {
        canvas: Canvas::new_transparent(viewport.width, viewport.height),
        text: painter.text,
        palette,
        focus: scene.focus,
        hover: scene.hover,
        hits: Vec::new(),
    };
    let stack = scene.width <= STACK_AT;
    let month_width = if stack {
        scene.width
    } else {
        scene.width - AGENDA
    };
    let month_height = 2 * PAD + WEEKDAYS + GAP + DAY_MIN * 6 + CELL_GAP * 5;
    let month_height = if stack {
        month_height
    } else {
        month_height.max(viewport.height)
    };
    let entries = scene.agenda.on(scene.selected);
    let agenda_height = body.agenda_height(if stack { scene.width } else { AGENDA }, &entries);
    let body_height = if stack {
        month_height + agenda_height
    } else {
        month_height.max(agenda_height)
    };
    let max_scroll = (body_height - viewport.height).max(0);
    let mut scroll = scene.background_scroll.clamp(0, max_scroll);
    if scene.reveal_focus
        && let Some(focus) = scene.focus
    {
        let target = match focus {
            Control::Day(date) => month_days(scene.selected)
                .iter()
                .position(|day| *day == date)
                .map(|index| month_cell(month_width, month_height, index)),
            Control::Edit(index) => {
                let origin = if stack { month_height } else { 0 };
                let width = if stack { scene.width } else { AGENDA };
                body.event_edit_rect(origin, width, &entries, index)
            }
            _ => None,
        };
        if let Some(rect) = target {
            scroll = reveal(scroll, viewport.height, rect).clamp(0, max_scroll);
        }
    }
    body.month(
        month_width,
        month_height,
        -scroll,
        scene.today,
        scene.selected,
        scene.agenda,
    );
    let agenda_rect = if stack {
        InputRect::new(0, month_height - scroll, scene.width, agenda_height)
    } else {
        InputRect::new(month_width, -scroll, AGENDA, body_height)
    };
    dump("calendar.agenda", agenda_rect, body_top);
    dump(
        "calendar.first_day",
        month_cell(month_width, month_height, 0),
        body_top,
    );
    dump(
        "calendar.last_day",
        month_cell(month_width, month_height, 41),
        body_top,
    );
    body.agenda(agenda_rect, stack, scene.selected, &entries);
    painter.canvas.blend_canvas(&body.canvas, 0, body_top);
    painter.hits.extend(body.hits.into_iter().map(|mut hit| {
        hit.rect.y += body_top;
        hit.clip = Some(viewport);
        hit
    }));
    if max_scroll > 0 {
        scroll_indicator(
            &mut painter.canvas,
            viewport,
            scroll,
            max_scroll,
            palette.muted,
        );
    }
    if let Some(form) = scene.form {
        painter.hits.clear();
        painter.form(
            scene.width,
            scene.height,
            form,
            scene.scroll,
            scene.reveal_focus,
            scene.input_focus,
        )
    } else {
        Frame {
            canvas: painter.canvas,
            hits: painter.hits,
            scroll,
            scroll_max: max_scroll,
        }
    }
}

struct Painter<'a> {
    canvas: Canvas,
    text: &'a mut TextRenderer,
    palette: Palette,
    focus: Option<Control>,
    hover: Option<Control>,
    hits: Vec<Hit>,
}

impl Painter<'_> {
    fn label(&mut self, value: &str, rect: InputRect, style: TextStyle, ink: [u8; 4]) -> i32 {
        self.text.draw_styled(
            &mut self.canvas,
            value,
            rect.x,
            rect.y,
            rect.width.max(1) as f32,
            style,
            color(ink),
        )
    }

    fn centered(&mut self, value: &str, rect: InputRect, style: TextStyle, ink: [u8; 4]) {
        let width = self.text.measure_styled(value, style).ceil() as i32;
        let x = rect.x + (rect.width - width).max(0) / 2;
        let y = rect.y + (rect.height as f32 - style.line_height).round() as i32 / 2;
        self.label(
            value,
            InputRect::new(x, y, rect.width - (x - rect.x), rect.height),
            style,
            ink,
        );
    }

    fn register(&mut self, control: Control, rect: InputRect) {
        self.hits.push(Hit {
            control,
            rect,
            clip: None,
        });
    }

    fn rounded(&mut self, rect: InputRect, radius: f32, fill: [u8; 4], line: [u8; 4]) {
        if fill[3] > 0 {
            self.canvas.fill_rounded_rect(
                rect.x as f32,
                rect.y as f32,
                rect.width as f32,
                rect.height as f32,
                radius,
                color(fill),
            );
        }
        self.stroke(rect, radius, line);
    }

    fn stroke(&mut self, rect: InputRect, radius: f32, line: [u8; 4]) {
        self.canvas.stroke_rounded_rect(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
            radius,
            color(line),
        );
    }

    fn focus_ring(&mut self, control: Control, rect: InputRect) {
        if self.focus == Some(control) {
            for offset in [3, 4] {
                self.stroke(inset(rect, -offset), 7.0 + offset as f32, self.palette.ink);
            }
        }
    }

    fn button_width(&mut self, value: &str, primary: bool) -> i32 {
        let style = if primary {
            BODY.weight(WEIGHT_TITLE)
        } else {
            BODY
        };
        self.text.measure_styled(value, style).ceil() as i32 + 24
    }

    fn button(
        &mut self,
        value: &str,
        rect: InputRect,
        control: Control,
        primary: bool,
        style: TextStyle,
    ) {
        let palette = self.palette;
        let (fill, line, ink) = if primary {
            let fill = if self.hover == Some(control) {
                let [r, g, b, a] = palette.fill;
                [
                    r.saturating_add(r / 12),
                    g.saturating_add(g / 12),
                    b.saturating_add(b / 12),
                    a,
                ]
            } else {
                palette.fill
            };
            (
                fill,
                [0; 4],
                if palette.theme.high_contrast {
                    palette.theme.on_accent
                } else {
                    [4, 20, 13, 255]
                },
            )
        } else {
            (
                if self.hover == Some(control) {
                    palette.hover
                } else {
                    palette.card
                },
                palette.line,
                palette.theme.text,
            )
        };
        self.rounded(rect, 7.0, fill, line);
        self.centered(
            value,
            rect,
            if primary {
                style.weight(WEIGHT_TITLE)
            } else {
                style
            },
            ink,
        );
        self.focus_ring(control, rect);
        self.register(control, rect);
    }

    fn toolbar(&mut self, width: i32, date: NaiveDate) -> i32 {
        let prev = InputRect::new(PAD, PAD, BUTTON, BUTTON);
        let next = InputRect::new(prev.x + BUTTON + GAP, PAD, BUTTON, BUTTON);
        let today = i18n::t(TextKey::Today);
        let left = InputRect::new(
            next.x + BUTTON + GAP,
            PAD,
            self.button_width(today, false),
            BUTTON,
        );
        let new = t(Key::New);
        let right_width = self.button_width(new, true).min(width - 2 * PAD);
        let title = if i18n::language() == Language::ZhCn {
            format!("{}年{}月", date.year(), date.month())
        } else {
            i18n::month_year(date.year(), date.month())
        };
        let title_width = self.text.measure_styled(&title, MONTH).ceil() as i32;
        let available = width - 2 * PAD - left.x - left.width + PAD - right_width;
        let wrap = available < title_width + 2 * GAP;
        let right_y = if wrap { PAD + BUTTON + GAP } else { PAD };
        let right = InputRect::new(width - PAD - right_width, right_y, right_width, BUTTON);
        let middle_x = if wrap { PAD } else { left.x + left.width + GAP };
        let middle = InputRect::new(middle_x, right_y, (right.x - GAP - middle_x).max(1), BUTTON);
        let arrow = TextStyle::new(18.0, 25.2, "Inter");
        self.button("‹", prev, Control::Previous, false, arrow);
        self.button("›", next, Control::Next, false, arrow);
        self.button(today, left, Control::Today, false, BODY);
        self.centered(&title, middle, MONTH, self.palette.theme.text);
        self.button(new, right, Control::New, true, BODY);
        let height = if wrap { TOOLS + BUTTON + GAP } else { TOOLS };
        self.canvas
            .fill_rect(0, height - 1, width, 1, color(self.palette.line));
        height
    }

    fn month(
        &mut self,
        width: i32,
        height: i32,
        y: i32,
        today: NaiveDate,
        selected: NaiveDate,
        agenda: &Agenda,
    ) {
        let palette = self.palette;
        for index in 0..7 {
            let cell = month_cell(width, height, index);
            self.centered(
                i18n::weekday_short(index),
                InputRect::new(cell.x, y + PAD, cell.width, WEEKDAYS),
                SMALL,
                palette.theme.text_2,
            );
        }
        let dates = month_days(selected);
        for (index, date) in dates.into_iter().enumerate() {
            let mut cell = month_cell(width, height, index);
            cell.y += y;
            let active = date == selected;
            let outside = date.month() != selected.month();
            let control = Control::Day(date);
            let (fill, line) = if active {
                (palette.selection, palette.ink)
            } else if self.hover == Some(control) {
                (palette.hover, palette.line)
            } else if outside {
                ([0; 4], palette.line)
            } else {
                (palette.card, palette.line)
            };
            self.rounded(cell, 7.0, fill, line);
            let day = date.day().to_string();
            let is_today = date == today;
            let ink = if is_today {
                palette.ink
            } else if outside {
                palette.muted
            } else {
                palette.theme.text
            };
            let number = inset(cell, 6);
            let style = if is_today {
                BODY.weight(WEIGHT_STRONG)
            } else {
                BODY
            };
            self.label(&day, number, style, ink);
            if is_today {
                let width = self.text.measure_styled(&day, style).round() as i32;
                self.canvas
                    .fill_rect(number.x, number.y + 17, width, 1, color(ink));
            }
            let count = agenda.on(date).len();
            if count > 0 {
                let caption = if width <= FORM_STACK_AT {
                    "•".to_owned()
                } else {
                    one(Key::Count, count)
                };
                self.label(
                    &caption,
                    InputRect::new(number.x, cell.y + cell.height - 20, number.width, 14),
                    TextStyle::new(10.0, 14.0, "Inter"),
                    palette.theme.text_2,
                );
            }
            self.register(control, cell);
        }
        if let Some(Control::Day(date)) = self.focus
            && let Some(index) = dates.iter().position(|candidate| *candidate == date)
        {
            let mut rect = month_cell(width, height, index);
            rect.y += y;
            self.focus_ring(Control::Day(date), rect);
        }
    }

    fn agenda_height(&mut self, width: i32, entries: &[aurora_ics::Entry<'_>]) -> i32 {
        let mut height = PAD + 49;
        for entry in entries {
            height += GAP + self.event_height(entry, width);
        }
        height + PAD + if entries.is_empty() { 16 } else { 0 }
    }

    fn event_height(&mut self, entry: &aurora_ics::Entry<'_>, width: i32) -> i32 {
        let title_width = (width - 2 * PAD - 2 * (GAP + 1) - i32::from(width == AGENDA)).max(1);
        let title_height = self.text.measure_wrapped_styled(
            &entry.event.title,
            BODY.weight(WEIGHT_TITLE),
            title_width as f32,
        );
        2 * (GAP + 1) + title_height + 18 + GAP + if entry.imported { 16 } else { BUTTON }
    }

    fn event_edit_rect(
        &mut self,
        origin: i32,
        width: i32,
        entries: &[aurora_ics::Entry<'_>],
        index: usize,
    ) -> Option<InputRect> {
        let mut y = origin + PAD + 44;
        for (number, entry) in entries.iter().enumerate() {
            let height = self.event_height(entry, width);
            y += GAP;
            if index == number && !entry.imported {
                return Some(InputRect::new(
                    0,
                    y + height - GAP - 1 - BUTTON,
                    width,
                    BUTTON,
                ));
            }
            y += height;
        }
        None
    }

    fn agenda(
        &mut self,
        rect: InputRect,
        stack: bool,
        date: NaiveDate,
        entries: &[aurora_ics::Entry<'_>],
    ) {
        let palette = self.palette;
        self.canvas.fill_rect(
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            color(palette.theme.sidebar),
        );
        if stack {
            self.canvas
                .fill_rect(rect.x, rect.y, rect.width, 1, color(palette.line));
        } else {
            self.canvas
                .fill_rect(rect.x, rect.y, 1, rect.height, color(palette.line));
        }
        let mut body = inset(rect, PAD);
        if !stack {
            body.x += 1;
            body.width -= 1;
        }
        let weekday = date.weekday().num_days_from_monday() as usize;
        let title = if i18n::language() == Language::ZhCn {
            format!(
                "{}月{}日{}",
                date.month(),
                date.day(),
                i18n::weekday_long(weekday)
            )
        } else {
            i18n::month_day(date.month(), date.day(), weekday)
        };
        let title_height = self.label(&title, body, HEADING, palette.theme.text);
        self.label(
            &one(Key::Total, entries.len()),
            InputRect::new(body.x, body.y + title_height + 2, body.width, 16),
            SMALL,
            palette.muted,
        );
        let mut y = body.y + title_height + 23;
        if entries.is_empty() {
            self.label(
                t(Key::Empty),
                InputRect::new(body.x, y + GAP, body.width, 16),
                SMALL,
                palette.muted,
            );
        }
        for (index, entry) in entries.iter().enumerate() {
            y += GAP;
            let height = self.event_height(entry, rect.width);
            let card = InputRect::new(body.x, y, body.width, height);
            self.rounded(card, 9.0, palette.card, palette.line);
            let content = inset(card, GAP + 1);
            let title_height = self.label(
                &entry.event.title,
                content,
                BODY.weight(WEIGHT_TITLE),
                palette.theme.text,
            );
            let mut when = if entry.event.start.is_empty() {
                t(Key::AllDay).to_owned()
            } else if entry.event.end.is_empty() {
                entry.event.start.clone()
            } else {
                format!("{}–{}", entry.event.start, entry.event.end)
            };
            if let Some(series) = entry.series
                && !series.zone.is_empty()
            {
                when.push_str(" · ");
                when.push_str(zone_name(&series.zone));
            }
            self.label(
                &when,
                InputRect::new(content.x, content.y + title_height + 2, content.width, 16),
                SMALL,
                palette.muted,
            );
            let actions = content.y + title_height + 18 + GAP;
            if entry.imported {
                self.label(
                    t(Key::Imported),
                    InputRect::new(content.x, actions, content.width, 16),
                    SMALL,
                    palette.muted,
                );
            } else {
                let repeat = entry
                    .series
                    .map_or(CalendarRepeat::None, |series| series.repeat);
                let edit = t(if repeat == CalendarRepeat::None {
                    Key::Edit
                } else {
                    Key::EditSeries
                });
                let width = self.button_width(edit, false).min(content.width);
                self.button(
                    edit,
                    InputRect::new(content.x, actions, width, BUTTON),
                    Control::Edit(index),
                    false,
                    BODY,
                );
                if repeat != CalendarRepeat::None && content.width - width > GAP {
                    self.label(
                        t(repeat_label(repeat)),
                        InputRect::new(
                            content.x + width + GAP,
                            actions + 9,
                            content.width - width - GAP,
                            16,
                        ),
                        SMALL,
                        palette.muted,
                    );
                }
            }
            y += height;
        }
    }

    fn form(
        mut self,
        width: i32,
        height: i32,
        form: &mut Form,
        requested_scroll: i32,
        reveal_focus: bool,
        input_focus: Option<Control>,
    ) -> Frame {
        let palette = self.palette;
        self.canvas
            .fill_rect(0, 0, width, height, color([0, 0, 0, 136]));
        let stack = width <= FORM_STACK_AT;
        let form_width = FORM_WIDTH.min(width - 2 * PAD).max(1);
        let fields = [
            (Field::Title, true),
            (Field::Date, false),
            (Field::Mode, false),
            (Field::Start, false),
            (Field::End, false),
            (Field::Zone, false),
            (Field::Repeat, false),
        ];
        let field_height = 15 + 4 + BUTTON;
        let rows = if stack { 7 } else { 4 };
        let inner_width = (form_width - 2 * (PAD + 1)).max(1);
        let error_height = form.error.map_or(0, |error| {
            self.text
                .measure_wrapped_styled(t(error), BODY, inner_width as f32)
                + GAP
        });
        let content_height = 2 * (PAD + 1)
            + 21
            + GAP
            + rows * field_height
            + (rows - 1) * GAP
            + error_height
            + 12
            + BUTTON;
        let box_height = content_height.min((height - 2 * PAD).max(1));
        let rect = InputRect::new(
            (width - form_width) / 2,
            ((height - box_height - aurora_common::theme::METRICS.titlebar_h) / 2).max(PAD),
            form_width,
            box_height,
        );
        dump("calendar.form", rect, 0);
        let viewport = inset(rect, 1);
        self.rounded(rect, 14.0, palette.theme.surface, palette.line);
        let max_scroll = content_height - box_height;
        let mut scroll = requested_scroll.clamp(0, max_scroll);
        let mut panel = Painter {
            canvas: Canvas::new_transparent(viewport.width, viewport.height),
            text: self.text,
            palette,
            focus: self.focus,
            hover: self.hover,
            hits: Vec::new(),
        };
        let left = PAD;
        let positions: Vec<_> = fields
            .iter()
            .enumerate()
            .map(|(index, (field, full))| {
                let row = if stack || index == 0 {
                    index as i32
                } else {
                    index.div_ceil(2) as i32
                };
                let col = usize::from(!stack && !full && index % 2 == 0) as i32;
                let half = (inner_width - GAP) / 2;
                let field_width = if stack || *full {
                    inner_width
                } else if col == 0 {
                    half
                } else {
                    inner_width - GAP - half
                };
                (
                    *field,
                    InputRect::new(
                        left + col * (half + GAP),
                        PAD + 21 + GAP + row * (field_height + GAP) + 19,
                        field_width,
                        BUTTON,
                    ),
                )
            })
            .collect();
        if reveal_focus {
            let target = match self.focus {
                Some(Control::Field(field)) => positions
                    .iter()
                    .find(|(key, _)| *key == field)
                    .map(|(_, rect)| *rect),
                Some(Control::Save | Control::Cancel) => Some(InputRect::new(
                    0,
                    content_height - PAD - 1 - BUTTON,
                    form_width,
                    BUTTON,
                )),
                _ => None,
            };
            if let Some(target) = target {
                scroll = reveal(scroll, viewport.height, target).clamp(0, max_scroll);
            }
        }
        panel.label(
            t(form.heading()),
            InputRect::new(left, PAD - scroll, inner_width, 21),
            HEADING,
            palette.theme.text,
        );
        let mut dropdown = None;
        for (field, mut field_rect) in positions {
            field_rect.y -= scroll;
            if field == Field::Date {
                dump("calendar.form.date", field_rect, 0);
            }
            if field == Field::Mode {
                dump("calendar.form.mode", field_rect, 0);
            }
            panel.label(
                t(field.label()),
                InputRect::new(field_rect.x, field_rect.y - 19, field_rect.width, 15),
                SMALL,
                palette.theme.text_2,
            );
            let control = Control::Field(field);
            if let Some(input) = form.input(field) {
                let enabled = input_focus == Some(control);
                panel.rounded(field_rect, 7.0, palette.card, palette.line);
                let style = InputStyle {
                    font_size: 13.0,
                    line_height: 18.2,
                    family: "Inter",
                    text: color(palette.theme.text),
                    placeholder: color(palette.muted),
                    background: color([0; 4]),
                    border: color([0; 4]),
                    accent: color(palette.ink),
                    radius: 7.0,
                    padding: 9.0,
                };
                draw_text_input(
                    &mut panel.canvas,
                    panel.text,
                    input,
                    field_rect,
                    &style,
                    enabled,
                    "",
                );
                panel.register(control, field_rect);
            } else if let Some(option) = form.option(field) {
                panel.select_field(field_rect, option_label(field, option), control, false);
                if let Some((open, highlighted)) = form.choices
                    && open == field
                {
                    dropdown = Some((field, field_rect, highlighted));
                }
            } else {
                panel.select_field(
                    field_rect,
                    if field == Field::Zone {
                        zone_choice(form.zone)
                    } else {
                        if field == Field::Start {
                            form.start.text()
                        } else {
                            form.end.text()
                        }
                    },
                    control,
                    true,
                );
            }
            panel.focus_ring(control, field_rect);
        }
        let footer_y = content_height - PAD - 1 - BUTTON - scroll;
        if let Some(error) = form.error {
            panel.label(
                t(error),
                InputRect::new(left, footer_y - error_height - 4, inner_width, error_height),
                BODY,
                palette.error,
            );
        }
        let save = t(Key::Save);
        let cancel = i18n::t(TextKey::SwitcherCancel);
        let save_width = panel.button_width(save, true).min(inner_width / 2);
        let cancel_width = panel
            .button_width(cancel, false)
            .min(inner_width - GAP - save_width);
        let save_x = left + inner_width - save_width;
        panel.button(
            cancel,
            InputRect::new(save_x - GAP - cancel_width, footer_y, cancel_width, BUTTON),
            Control::Cancel,
            false,
            BODY,
        );
        panel.button(
            save,
            InputRect::new(save_x, footer_y, save_width, BUTTON),
            Control::Save,
            true,
            BODY,
        );
        if let Some((field, anchor, index)) = dropdown {
            let rows = option_count(field) as i32;
            let menu_height = rows * BUTTON + 2;
            let y = if anchor.y + BUTTON + menu_height <= viewport.height {
                anchor.y + BUTTON
            } else {
                (anchor.y - menu_height).max(0)
            };
            panel.rounded(
                InputRect::new(anchor.x, y, anchor.width, menu_height),
                7.0,
                palette.theme.surface,
                palette.line,
            );
            for row in 0..rows {
                let item =
                    InputRect::new(anchor.x + 1, y + 1 + row * BUTTON, anchor.width - 2, BUTTON);
                if row as usize == index {
                    panel.rounded(item, 6.0, palette.selection, [0; 4]);
                }
                panel.label(
                    option_label(field, row as usize),
                    InputRect::new(item.x + 8, item.y + 8, item.width - 16, BUTTON),
                    BODY,
                    palette.theme.text,
                );
                panel.register(Control::Choice(row as usize), item);
            }
        }
        self.canvas
            .blend_canvas(&panel.canvas, viewport.x, viewport.y);
        self.hits = panel
            .hits
            .into_iter()
            .map(|mut hit| {
                hit.rect.x += viewport.x;
                hit.rect.y += viewport.y;
                hit.clip = Some(viewport);
                hit
            })
            .collect();
        if max_scroll > 0 {
            scroll_indicator(
                &mut self.canvas,
                viewport,
                scroll,
                max_scroll,
                palette.muted,
            );
        }
        Frame {
            canvas: self.canvas,
            hits: self.hits,
            scroll,
            scroll_max: max_scroll,
        }
    }

    fn select_field(&mut self, rect: InputRect, value: &str, control: Control, disabled: bool) {
        let palette = self.palette;
        self.rounded(
            rect,
            7.0,
            if self.hover == Some(control) && !disabled {
                palette.hover
            } else {
                palette.card
            },
            palette.line,
        );
        self.label(
            value,
            InputRect::new(rect.x + 9, rect.y + 8, rect.width - 28, BUTTON),
            BODY,
            if disabled {
                palette.muted
            } else {
                palette.theme.text
            },
        );
        if matches!(
            control,
            Control::Field(Field::Mode | Field::Zone | Field::Repeat)
        ) {
            self.centered(
                "⌄",
                InputRect::new(rect.x + rect.width - 20, rect.y, 17, BUTTON),
                BODY,
                palette.theme.text_2,
            );
        }
        if !disabled {
            self.register(control, rect);
        }
    }
}

fn month_cell(width: i32, height: i32, index: usize) -> InputRect {
    let grid_top = PAD + WEEKDAYS + GAP;
    let grid_width = width - 2 * PAD - 6 * CELL_GAP;
    let grid_height = height - grid_top - PAD - 5 * CELL_GAP;
    let (col, row) = ((index % 7) as i32, (index / 7) as i32);
    let edge = |index: i32, extent: i32, tracks: i32| (index * extent + tracks / 2) / tracks;
    InputRect::new(
        PAD + edge(col, grid_width, 7) + col * CELL_GAP,
        grid_top + edge(row, grid_height, 6) + row * CELL_GAP,
        edge(col + 1, grid_width, 7) - edge(col, grid_width, 7),
        edge(row + 1, grid_height, 6) - edge(row, grid_height, 6),
    )
}

fn color([r, g, b, a]: [u8; 4]) -> TextColor {
    TextColor::rgba(r, g, b, a)
}

fn dump(name: &str, rect: InputRect, top: i32) {
    aurora_text::layout::dump_rect(
        name,
        aurora_text::layout::Rect::new(
            rect.x as f32,
            (rect.y + top) as f32,
            rect.width as f32,
            rect.height as f32,
        ),
    );
}

fn inset(rect: InputRect, amount: i32) -> InputRect {
    InputRect::new(
        rect.x + amount,
        rect.y + amount,
        rect.width - 2 * amount,
        rect.height - 2 * amount,
    )
}

fn reveal(scroll: i32, height: i32, rect: InputRect) -> i32 {
    let top = rect.y - 4;
    let bottom = rect.y + rect.height + 4;
    if top < scroll {
        top
    } else if bottom > scroll + height {
        bottom - height
    } else {
        scroll
    }
}

fn scroll_indicator(canvas: &mut Canvas, rect: InputRect, value: i32, max: i32, mut ink: [u8; 4]) {
    let height = (rect.height * rect.height / (rect.height + max))
        .max(16)
        .min(rect.height);
    let y = rect.y + (rect.height - height) * value / max;
    ink[3] = 128;
    canvas.fill_rounded_rect(
        (rect.x + rect.width - 8) as f32,
        y as f32,
        5.0,
        height as f32,
        2.5,
        color(ink),
    );
}

fn zone_name(zone: &str) -> &str {
    match zone {
        "Asia/Shanghai" => t(Key::Shanghai),
        "America/New_York" => t(Key::NewYork),
        "Europe/London" => t(Key::London),
        _ => zone,
    }
}

fn zone_choice(index: usize) -> &'static str {
    if index == 0 && i18n::language() == Language::ZhCn {
        "上海（UTC+08）"
    } else {
        zone_name(ZONES[index])
    }
}

pub fn option_count(field: Field) -> usize {
    match field {
        Field::Mode => 2,
        Field::Zone => 4,
        Field::Repeat => 5,
        _ => 0,
    }
}

fn option_label(field: Field, index: usize) -> &'static str {
    match field {
        Field::Mode => t(if index == 0 { Key::Timed } else { Key::AllDay }),
        Field::Zone => zone_choice(index),
        Field::Repeat => t(repeat_label(crate::model::REPEATS[index])),
        _ => "",
    }
}
