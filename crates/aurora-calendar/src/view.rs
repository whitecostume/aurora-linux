use crate::l10n::{Key, one, t};
use aurora_common::{
    settings::{CalendarRepeat, Settings},
    theme::Theme,
};
use aurora_ics::Agenda;
use aurora_scene::{
    CursorHint, Fill, Label, Node, NodeState, Rect as SceneRect, Semantics, Stroke, TextAlign,
};
use aurora_text::{
    InputRect, InputStyle, TextColor, TextRenderer, TextStyle, WEIGHT_STRONG, WEIGHT_TITLE,
};
use aurora_ui::{
    ime::ImePreview,
    scene::{IdGen, scrollbar_nodes, text_input_node},
    widgets::ScrollState,
};
use chrono::{Datelike, NaiveDate};

use crate::model::{Control, Field, Form, ZONES, month_days, repeat_label};

// stage-three.html .calendar-tools, .month-grid, .agenda and .event-form.
const PAD: i32 = 16;
const GAP: i32 = 8;
const CELL_GAP: i32 = 4;
const DAY_MIN: i32 = 52;
const BUTTON: i32 = 34;
const AGENDA_HEAD_MARGIN: i32 = 12;
const AGENDA: i32 = 292;
const STACK_AT: i32 = 940 - 2;
const FORM_STACK_AT: i32 = 560 - 2;
const WEEKDAYS: i32 = 16;
const FORM_WIDTH: i32 = 480;
const FORM_LABEL_GAP: i32 = 4;
const BODY: TextStyle = TextStyle::new(13.0, 18.2, "Inter");
const SMALL: TextStyle = TextStyle::new(11.0, 15.4, "Inter");
const HEADING: TextStyle = TextStyle::new(15.0, 21.0, "Inter").weight(WEIGHT_TITLE);
const MONTH: TextStyle = TextStyle::new(23.0, 32.2, "Inter").weight(WEIGHT_TITLE);

#[derive(Clone, Copy)]
struct Metrics(f32);

impl Metrics {
    fn px(self, value: i32) -> i32 {
        (value as f32 * self.0).round() as i32
    }

    fn style(self, mut style: TextStyle) -> TextStyle {
        style.font_size *= self.0;
        style.line_height *= self.0;
        style
    }

    fn form_input(self) -> (TextStyle, f32) {
        (self.style(BODY), (self.px(8) + 1) as f32)
    }
}

pub fn form_input_metrics(settings: &Settings) -> (TextStyle, f32) {
    Metrics(settings.text_size.factor()).form_input()
}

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
    pub root: Node,
    pub hits: Vec<Hit>,
    pub scroll: i32,
    pub scroll_max: i32,
    pub dumps: Vec<(String, InputRect, i32)>,
}

pub fn flush_dumps(dumps: &[(String, InputRect, i32)]) {
    for (name, rect, top) in dumps {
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
    pub title_preedit: Option<ImePreview>,
}

pub fn build(text: &TextRenderer, scene: Scene<'_>) -> Frame {
    let metrics = Metrics(scene.settings.text_size.factor());
    let palette = Palette::new(scene.settings);
    let mut ids = IdGen::new(1);

    let mut root = Node::new(
        ids.next_id(),
        SceneRect::xywh(0, 0, scene.width, scene.height),
    );
    root.fill = Some(Fill::Solid(palette.theme.surface));

    let mut painter = SceneBuilder {
        ids: &mut ids,
        metrics,
        text,
        palette,
        focus: scene.focus,
        hover: scene.hover,
        hits: Vec::new(),
        dumps: Vec::new(),
    };

    let (body_top, toolbar_nodes) = painter.toolbar(scene.width, scene.selected);
    root.children.extend(toolbar_nodes);

    let viewport = InputRect::new(0, body_top, scene.width, (scene.height - body_top).max(1));
    painter.dump("calendar.body", viewport, 0);

    let stack = scene.width <= STACK_AT;
    let month_width = if stack {
        scene.width
    } else {
        scene.width - AGENDA
    };
    let month_height =
        2 * metrics.px(PAD) + metrics.px(WEEKDAYS) + GAP + metrics.px(DAY_MIN) * 6 + CELL_GAP * 5;
    let month_height = if stack {
        month_height
    } else {
        month_height.max(viewport.height)
    };
    let entries = scene.agenda.on(scene.selected);
    let agenda_width = if stack { scene.width } else { AGENDA };
    let agenda_layout = painter.agenda_layout(agenda_width, stack, scene.selected, &entries);
    let agenda_height = agenda_layout.height;
    let body_height = if stack {
        month_height + agenda_height
    } else {
        month_height.max(agenda_height)
    };
    let max_scroll = (body_height - viewport.height).max(0);
    let mut scroll = scene.background_scroll.clamp(0, max_scroll);
    if scene.reveal_focus
        && scene.form.is_none()
        && let Some(focus) = scene.input_focus
    {
        let target = match focus {
            Control::Day(date) => month_days(scene.selected)
                .iter()
                .position(|day| *day == date)
                .map(|index| month_cell(metrics, month_width, month_height, index)),
            Control::Edit(index) => {
                let origin = if stack { month_height } else { 0 };
                agenda_layout.events.get(index).and_then(|item| {
                    let button = item.button?;
                    Some(InputRect::new(
                        0,
                        origin + button.y,
                        agenda_width,
                        button.height,
                    ))
                })
            }
            _ => None,
        };
        if let Some(rect) = target {
            let next = reveal(scroll, viewport.height, rect);
            scroll = if stack && matches!(focus, Control::Edit(_)) && next != scroll {
                // Match browser focus scrolling so adjacent agenda items stay in view.
                rect.y + (rect.height - viewport.height) / 2
            } else {
                next
            }
            .clamp(0, max_scroll);
        }
    }

    let mut body_node = Node::new(painter.ids.next_id(), to_rect(viewport));
    body_node.clip_children = true;

    let body_hits_start = painter.hits.len();
    let month_nodes = painter.month(
        month_width,
        month_height,
        -scroll,
        scene.today,
        scene.selected,
        scene.agenda,
    );
    body_node.children.extend(month_nodes);

    let agenda_rect = if stack {
        InputRect::new(0, month_height - scroll, scene.width, agenda_height)
    } else {
        InputRect::new(month_width, -scroll, AGENDA, body_height)
    };
    painter.dump("calendar.agenda", agenda_rect, body_top);
    painter.dump(
        "calendar.first_day",
        month_cell(metrics, month_width, month_height, 0),
        body_top,
    );
    painter.dump(
        "calendar.last_day",
        month_cell(metrics, month_width, month_height, 41),
        body_top,
    );
    let agenda_nodes = painter.agenda(agenda_rect, stack, &entries, &agenda_layout);
    body_node.children.extend(agenda_nodes);
    root.children.push(body_node);

    for hit in &mut painter.hits[body_hits_start..] {
        hit.rect.y += body_top;
        hit.clip = Some(viewport);
    }

    if max_scroll > 0 {
        root.children
            .push(painter.scroll_bar(viewport, scroll, body_height, palette.muted));
    }

    let (final_scroll, final_max) = if let Some(form) = scene.form {
        painter.hits.clear();
        let (modal_nodes, form_scroll, form_max) = painter.form(
            scene.width,
            scene.height,
            form,
            scene.scroll,
            scene.reveal_focus,
            scene.input_focus,
            scene.title_preedit,
        );
        root.children.extend(modal_nodes);
        (form_scroll, form_max)
    } else {
        (scroll, max_scroll)
    };

    if let Some(focus) = scene.focus
        && std::env::var_os("AURORA_LAYOUT_DUMP").is_some()
        && let Some(hit) = painter
            .hits
            .iter()
            .copied()
            .find(|hit| hit.control == focus)
    {
        painter.dump(&format!("calendar.focus.{focus:?}"), hit.rect, 0);
        if let Some(clip) = hit.clip {
            painter.dump("calendar.focus_clip", clip, 0);
        }
    }

    Frame {
        root,
        hits: painter.hits,
        scroll: final_scroll,
        scroll_max: final_max,
        dumps: painter.dumps,
    }
}

struct SceneBuilder<'a> {
    ids: &'a mut IdGen,
    metrics: Metrics,
    text: &'a TextRenderer,
    palette: Palette,
    focus: Option<Control>,
    hover: Option<Control>,
    hits: Vec<Hit>,
    dumps: Vec<(String, InputRect, i32)>,
}

struct AgendaLayout {
    heading: String,
    heading_height: i32,
    list_top: i32,
    events: Vec<EventLayout>,
    height: i32,
}

struct EventLayout {
    card: InputRect,
    title_height: i32,
    when: String,
    actions_y: i32,
    button: Option<InputRect>,
    repeat_y: i32,
}

impl SceneBuilder<'_> {
    fn register(&mut self, control: Control, rect: InputRect) {
        self.hits.push(Hit {
            control,
            rect,
            clip: None,
        });
    }

    fn dump(&mut self, name: &str, rect: InputRect, top: i32) {
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            self.dumps.push((name.to_string(), rect, top));
        }
    }

    fn rect_node(&mut self, rect: InputRect, radius: f32, fill: [u8; 4], line: [u8; 4]) -> Node {
        let mut node = Node::new(self.ids.next_id(), to_rect(rect));
        if fill[3] > 0 {
            node.fill = Some(Fill::Solid(fill));
        }
        node.radius = radius;
        if line[3] > 0 {
            node.stroke = Some(Stroke::new(line, 1.0));
        }
        node
    }

    #[allow(clippy::too_many_arguments)]
    fn label_node(
        &mut self,
        value: &str,
        rect: InputRect,
        style: TextStyle,
        ink: [u8; 4],
        align: TextAlign,
        vertical_center: bool,
        single_line: bool,
    ) -> Node {
        let mut node = Node::new(self.ids.next_id(), to_rect(rect));
        let mut label = Label::new(value, self.metrics.style(style))
            .color(ink)
            .align(align);
        if vertical_center {
            label = label.vertical_center();
        }
        if single_line {
            label = label.single_line();
        }
        node.label = Some(label);
        node
    }

    fn focus_ring_node(&mut self, control: Control, rect: InputRect) -> Option<Node> {
        if self.focus != Some(control) {
            return None;
        }
        let ring = inset(rect, -4);
        let mut node = Node::new(self.ids.next_id(), to_rect(ring));
        node.radius = 11.0;
        node.stroke = Some(Stroke::new(self.palette.ink, 2.0));
        Some(node)
    }

    fn button_width(&self, value: &str, primary: bool) -> i32 {
        let style = if primary {
            BODY.weight(WEIGHT_TITLE)
        } else {
            BODY
        };
        self.text
            .measure_styled(value, self.metrics.style(style))
            .ceil() as i32
            + 2 * self.metrics.px(11)
            + 2
    }

    fn button_nodes(
        &mut self,
        value: &str,
        rect: InputRect,
        control: Control,
        primary: bool,
        style: TextStyle,
    ) -> Vec<Node> {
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
        let mut btn = self.rect_node(rect, 7.0, fill, line);
        btn.interactive = true;
        btn.cursor = CursorHint::Pointer;
        btn.semantics = Some(Semantics::new("button", value));
        btn.state = NodeState {
            focused: self.focus == Some(control),
            ..NodeState::default()
        };
        let text_style = if primary {
            style.weight(WEIGHT_TITLE)
        } else {
            style
        };
        let text_child = self.label_node(
            value,
            InputRect::new(0, 0, rect.width, rect.height),
            text_style,
            ink,
            TextAlign::Center,
            true,
            true,
        );
        btn.children.push(text_child);
        self.register(control, rect);
        let mut out = vec![btn];
        if let Some(ring) = self.focus_ring_node(control, rect) {
            out.push(ring);
        }
        out
    }

    fn toolbar(&mut self, width: i32, date: NaiveDate) -> (i32, Vec<Node>) {
        let (pad, gap, button) = (
            self.metrics.px(PAD),
            self.metrics.px(GAP),
            self.metrics.px(BUTTON),
        );
        let prev = InputRect::new(pad, pad, button, button);
        let next = InputRect::new(prev.x + button + gap, pad, button, button);
        let today = aurora_i18n::common::today();
        let left = InputRect::new(
            next.x + button + gap,
            pad,
            self.button_width(&today, false),
            button,
        );
        let new = t(Key::New);
        let right_width = self.button_width(&new, true).min(width - 2 * pad);
        let title = aurora_i18n::month_year(date.year(), date.month());
        let title_width = self
            .text
            .measure_styled(&title, self.metrics.style(MONTH))
            .ceil() as i32;
        let available = width - pad - left.x - left.width - right_width;
        let wrap = available < title_width + 2 * gap;
        let split = wrap && width - 2 * pad < title_width + right_width + gap;
        let second = pad + button + gap;
        let right_y = if split {
            second + button + gap
        } else if wrap {
            second
        } else {
            pad
        };
        let right = InputRect::new(width - pad - right_width, right_y, right_width, button);
        let middle_x = if wrap { pad } else { left.x + left.width + gap };
        let middle_y = if wrap { second } else { pad };
        let middle_end = if split { width - pad } else { right.x - gap };
        let middle = InputRect::new(middle_x, middle_y, (middle_end - middle_x).max(1), button);
        let arrow = TextStyle::new(18.0, 25.2, "Inter");

        let mut nodes = Vec::new();
        nodes.extend(self.button_nodes("‹", prev, Control::Previous, false, arrow));
        nodes.extend(self.button_nodes("›", next, Control::Next, false, arrow));
        nodes.extend(self.button_nodes(&today, left, Control::Today, false, BODY));
        nodes.push(self.label_node(
            &title,
            middle,
            MONTH,
            self.palette.theme.text,
            TextAlign::Center,
            true,
            true,
        ));
        nodes.extend(self.button_nodes(&new, right, Control::New, true, BODY));

        let height = right_y + button + pad + 1;
        self.dump("calendar.tools.new", right, 0);
        nodes.push(self.rect_node(
            InputRect::new(0, height - 1, width, 1),
            0.0,
            self.palette.line,
            [0; 4],
        ));
        (height, nodes)
    }

    fn month(
        &mut self,
        width: i32,
        height: i32,
        y: i32,
        today: NaiveDate,
        selected: NaiveDate,
        agenda: &Agenda,
    ) -> Vec<Node> {
        let palette = self.palette;
        let metrics = self.metrics;
        let mut nodes = Vec::with_capacity(64);

        for index in 0..7 {
            let cell = month_cell(metrics, width, height, index);
            nodes.push(self.label_node(
                &aurora_i18n::weekday_short(index),
                InputRect::new(
                    cell.x,
                    y + metrics.px(PAD),
                    cell.width,
                    metrics.px(WEEKDAYS),
                ),
                SMALL,
                palette.theme.text_2,
                TextAlign::Center,
                true,
                true,
            ));
        }

        let dates = month_days(selected);
        for (index, date) in dates.iter().copied().enumerate() {
            let mut cell = month_cell(metrics, width, height, index);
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
            let mut card = self.rect_node(cell, 7.0, fill, line);
            card.interactive = true;
            card.cursor = CursorHint::Pointer;
            card.semantics = Some(Semantics::new("gridcell", date.to_string()));
            card.state = NodeState {
                selected: active,
                focused: self.focus == Some(control),
                ..NodeState::default()
            };

            let day = date.day().to_string();
            let is_today = date == today;
            let ink = if is_today {
                palette.ink
            } else if outside {
                palette.muted
            } else {
                palette.theme.text
            };
            let pad_in = metrics.px(5) + 1;
            let num_w = (cell.width - 2 * pad_in).max(1);
            let style = if is_today {
                BODY.weight(WEIGHT_STRONG)
            } else {
                BODY
            };
            card.children.push(self.label_node(
                &day,
                InputRect::new(pad_in, pad_in, num_w, metrics.px(19)),
                style,
                ink,
                TextAlign::Left,
                false,
                true,
            ));
            if is_today {
                let underline_w =
                    self.text.measure_styled(&day, metrics.style(style)).round() as i32;
                card.children.push(self.rect_node(
                    InputRect::new(pad_in, pad_in + metrics.px(17), underline_w, 1),
                    0.0,
                    ink,
                    [0; 4],
                ));
            }
            let count = agenda.on(date).len();
            if count > 0 {
                let count_style = TextStyle::new(10.0, 14.0, "Inter");
                let caption = one(Key::Count, count);
                let caption = if width <= FORM_STACK_AT
                    || self
                        .text
                        .measure_styled(&caption, metrics.style(count_style))
                        > num_w as f32
                {
                    "•".to_owned()
                } else {
                    caption
                };
                card.children.push(self.label_node(
                    &caption,
                    InputRect::new(pad_in, cell.height - metrics.px(20), num_w, metrics.px(14)),
                    count_style,
                    palette.theme.text_2,
                    TextAlign::Left,
                    false,
                    true,
                ));
            }
            nodes.push(card);
            self.register(control, cell);
        }

        if let Some(Control::Day(date)) = self.focus
            && let Some(index) = dates.iter().position(|candidate| *candidate == date)
        {
            let mut rect = month_cell(metrics, width, height, index);
            rect.y += y;
            if let Some(ring) = self.focus_ring_node(Control::Day(date), rect) {
                nodes.push(ring);
            }
        }
        nodes
    }

    fn agenda_layout(
        &self,
        width: i32,
        stack: bool,
        date: NaiveDate,
        entries: &[aurora_ics::Entry<'_>],
    ) -> AgendaLayout {
        let metrics = self.metrics;
        let pad = metrics.px(PAD);
        let gap = metrics.px(GAP);
        let button_height = metrics.px(BUTTON);
        let inset_px = gap + 1;
        let x = pad + i32::from(!stack);
        let width = (width - x - pad).max(1);
        let weekday = date.weekday().num_days_from_monday() as usize;
        let heading = aurora_i18n::month_day(date.month(), date.day(), weekday);
        let heading_height =
            self.text
                .measure_wrapped_styled(&heading, metrics.style(HEADING), width as f32);
        let body_line = metrics.style(BODY).line_height.round() as i32;
        let list_top = pad + heading_height + body_line + AGENDA_HEAD_MARGIN;
        let mut y = list_top;
        let mut events = Vec::with_capacity(entries.len());
        for entry in entries {
            let content_width = (width - 2 * inset_px).max(1);
            let title_height = self.text.measure_wrapped_styled(
                &entry.event.title,
                metrics.style(BODY.weight(WEIGHT_TITLE)),
                content_width as f32,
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
                when.push_str(&zone_name(&series.zone));
            }
            let detail_height =
                self.text
                    .measure_wrapped_styled(&when, metrics.style(SMALL), content_width as f32);
            let actions_y = y + inset_px + title_height + detail_height.max(body_line) + GAP;
            let mut bottom = actions_y;
            let mut repeat_y = actions_y;
            let button = if entry.imported {
                bottom += self.text.measure_wrapped_styled(
                    &t(Key::Imported),
                    metrics.style(SMALL),
                    content_width as f32,
                );
                None
            } else {
                let repeat = entry
                    .series
                    .map_or(CalendarRepeat::None, |series| series.repeat);
                let edit = t(if repeat == CalendarRepeat::None {
                    Key::Edit
                } else {
                    Key::EditSeries
                });
                let button_width = self.button_width(&edit, false).min(content_width);
                bottom += button_height;
                if repeat != CalendarRepeat::None {
                    let label_width = self
                        .text
                        .measure_styled(&t(repeat_label(repeat)), metrics.style(SMALL))
                        .ceil() as i32;
                    if button_width + gap + label_width > content_width {
                        repeat_y = bottom + gap;
                        bottom = repeat_y
                            + self.text.measure_wrapped_styled(
                                &t(repeat_label(repeat)),
                                metrics.style(SMALL),
                                content_width as f32,
                            );
                    }
                }
                Some(InputRect::new(
                    x + inset_px,
                    actions_y,
                    button_width,
                    button_height,
                ))
            };
            let card = InputRect::new(x, y, width, bottom + inset_px - y);
            events.push(EventLayout {
                card,
                title_height,
                when,
                actions_y,
                button,
                repeat_y,
            });
            y = bottom + inset_px + GAP;
        }
        let height = pad
            + if entries.is_empty() {
                list_top + body_line
            } else {
                y - GAP
            };
        AgendaLayout {
            heading,
            heading_height,
            list_top,
            events,
            height,
        }
    }

    fn agenda(
        &mut self,
        rect: InputRect,
        stack: bool,
        entries: &[aurora_ics::Entry<'_>],
        layout: &AgendaLayout,
    ) -> Vec<Node> {
        let palette = self.palette;
        let metrics = self.metrics;
        let pad = metrics.px(PAD);
        let gap = metrics.px(GAP);

        let mut nodes = Vec::new();
        nodes.push(self.rect_node(rect, 0.0, palette.theme.sidebar, [0; 4]));
        let (line_w, line_h) = if stack {
            (rect.width, 1)
        } else {
            (1, rect.height)
        };
        nodes.push(self.rect_node(
            InputRect::new(rect.x, rect.y, line_w, line_h),
            0.0,
            palette.line,
            [0; 4],
        ));

        let mut body = inset(rect, pad);
        if !stack {
            body.x += 1;
            body.width -= 1;
        }
        nodes.push(self.label_node(
            &layout.heading,
            InputRect::new(body.x, body.y, body.width, layout.heading_height),
            HEADING,
            palette.theme.text,
            TextAlign::Left,
            false,
            false,
        ));
        nodes.push(self.label_node(
            &one(Key::Total, entries.len()),
            InputRect::new(
                body.x,
                body.y + layout.heading_height + metrics.px(2),
                body.width,
                metrics.px(16),
            ),
            SMALL,
            palette.muted,
            TextAlign::Left,
            false,
            true,
        ));
        if entries.is_empty() {
            let y = rect.y + layout.list_top;
            nodes.push(self.label_node(
                &aurora_i18n::common::calendar_empty(),
                InputRect::new(body.x, y, body.width, metrics.px(16)),
                SMALL,
                palette.muted,
                TextAlign::Left,
                false,
                true,
            ));
        }
        for (index, (entry, item)) in entries.iter().zip(&layout.events).enumerate() {
            let place = |mut child: InputRect| {
                child.x += rect.x;
                child.y += rect.y;
                child
            };
            let card = place(item.card);
            nodes.push(self.rect_node(card, 9.0, palette.card, palette.line));
            let content = inset(card, gap + 1);
            nodes.push(self.label_node(
                &entry.event.title,
                InputRect::new(content.x, content.y, content.width, item.title_height),
                BODY.weight(WEIGHT_TITLE),
                palette.theme.text,
                TextAlign::Left,
                false,
                false,
            ));
            nodes.push(self.label_node(
                &item.when,
                InputRect::new(
                    content.x,
                    content.y + item.title_height + metrics.px(2),
                    content.width,
                    metrics.px(32),
                ),
                SMALL,
                palette.muted,
                TextAlign::Left,
                false,
                false,
            ));
            let actions = rect.y + item.actions_y;
            if let Some(button) = item.button {
                let button = place(button);
                let repeat = entry
                    .series
                    .map_or(CalendarRepeat::None, |series| series.repeat);
                let edit = t(if repeat == CalendarRepeat::None {
                    Key::Edit
                } else {
                    Key::EditSeries
                });
                nodes.extend(self.button_nodes(&edit, button, Control::Edit(index), false, BODY));
                if repeat != CalendarRepeat::None {
                    let (x, y, w) = if item.repeat_y == item.actions_y {
                        let x = button.x + button.width + gap;
                        (
                            x,
                            button.y + (button.height - metrics.px(16)) / 2,
                            content.x + content.width - x,
                        )
                    } else {
                        (content.x, rect.y + item.repeat_y, content.width)
                    };
                    nodes.push(self.label_node(
                        &t(repeat_label(repeat)),
                        InputRect::new(x, y, w.max(1), metrics.px(16)),
                        SMALL,
                        palette.muted,
                        TextAlign::Left,
                        false,
                        false,
                    ));
                }
            } else {
                nodes.push(self.label_node(
                    &t(Key::Imported),
                    InputRect::new(content.x, actions, content.width, metrics.px(16)),
                    SMALL,
                    palette.muted,
                    TextAlign::Left,
                    false,
                    false,
                ));
            }
        }
        nodes
    }

    #[allow(clippy::too_many_arguments)]
    fn form(
        &mut self,
        width: i32,
        height: i32,
        form: &mut Form,
        requested_scroll: i32,
        reveal_focus: bool,
        input_focus: Option<Control>,
        title_preedit: Option<ImePreview>,
    ) -> (Vec<Node>, i32, i32) {
        let palette = self.palette;
        let metrics = self.metrics;
        let pad = metrics.px(PAD);
        let gap = metrics.px(GAP);
        let button = metrics.px(BUTTON);
        let stack = width <= FORM_STACK_AT;
        let form_width = FORM_WIDTH.min(width - 2 * PAD).max(1);
        let inner_width = (form_width - 2 * (pad + 1)).max(1);
        let heading = t(form.heading());
        let heading_height =
            self.text
                .measure_wrapped_styled(&heading, metrics.style(HEADING), inner_width as f32);
        let fields = [
            Field::Title,
            Field::Date,
            Field::Mode,
            Field::Start,
            Field::End,
            Field::Zone,
            Field::Repeat,
        ];
        let half = (inner_width - gap) / 2;
        let mut positions = Vec::with_capacity(fields.len());
        let mut y = pad + heading_height;
        let rows = fields[..1]
            .chunks(1)
            .chain(fields[1..].chunks(if stack { 1 } else { 2 }));
        for row in rows {
            y += gap;
            let mut bottom = y;
            for (column, &field) in row.iter().enumerate() {
                let (x, field_width) = match (row.len(), column) {
                    (1, _) => (pad, inner_width),
                    (_, 0) => (pad, half),
                    _ => (pad + half + gap, inner_width - half - gap),
                };
                let label_height = self.text.measure_wrapped_styled(
                    &t(field.label()),
                    metrics.style(SMALL),
                    field_width as f32,
                );
                let rect =
                    InputRect::new(x, y + label_height + FORM_LABEL_GAP, field_width, button);
                positions.push((field, y, rect));
                bottom = bottom.max(rect.y + rect.height);
            }
            y = bottom;
        }
        let error_height = form.error.map_or(0, |error| {
            self.text
                .measure_wrapped_styled(&t(error), metrics.style(BODY), inner_width as f32)
        });
        let error_y = y + gap;
        let footer_y = error_y + error_height + if error_height > 0 { gap } else { 0 } + 4;
        let content_height = footer_y + button + pad + 2;
        let box_height = content_height.min((height - 2 * PAD).max(1));
        let rect = InputRect::new(
            (width - form_width) / 2,
            ((height - box_height - aurora_common::theme::METRICS.titlebar_h) / 2).max(PAD),
            form_width,
            box_height,
        );
        self.dump("calendar.form", rect, 0);
        let viewport = inset(rect, 1);

        let max_scroll = content_height - box_height;
        let mut scroll = requested_scroll.clamp(0, max_scroll);
        if reveal_focus {
            let target = match input_focus {
                Some(Control::Field(field)) => positions
                    .iter()
                    .find(|(key, _, _)| *key == field)
                    .map(|(_, y, r)| InputRect::new(r.x, *y, r.width, r.y + r.height - *y)),
                Some(Control::Save | Control::Cancel) => {
                    Some(InputRect::new(0, footer_y, form_width, button))
                }
                _ => None,
            };
            if let Some(target) = target {
                scroll = reveal(scroll, viewport.height, target).clamp(0, max_scroll);
            }
        }

        let mut modal_nodes = Vec::new();
        modal_nodes.push(self.rect_node(
            InputRect::new(0, 0, width, height),
            0.0,
            [0, 0, 0, 136],
            [0; 4],
        ));
        modal_nodes.push(self.rect_node(rect, 14.0, palette.theme.surface, palette.line));

        let mut panel = Node::new(self.ids.next_id(), to_rect(viewport));
        panel.clip_children = true;

        panel.children.push(self.label_node(
            &heading,
            InputRect::new(pad, pad - scroll, inner_width, heading_height),
            HEADING,
            palette.theme.text,
            TextAlign::Left,
            false,
            false,
        ));

        let mut dropdown = None;
        for (field, label_y, mut field_rect) in positions {
            field_rect.y -= scroll;
            if field == Field::Date {
                self.dump("calendar.form.date", field_rect, 0);
            }
            if field == Field::Mode {
                self.dump("calendar.form.mode", field_rect, 0);
            }
            panel.children.push(self.label_node(
                &t(field.label()),
                InputRect::new(
                    field_rect.x,
                    label_y - scroll,
                    field_rect.width,
                    field_rect.y + scroll - label_y - FORM_LABEL_GAP,
                ),
                SMALL,
                palette.theme.text_2,
                TextAlign::Left,
                false,
                false,
            ));
            let control = Control::Field(field);
            if let Some(input) = form.input(field) {
                let enabled = input_focus == Some(control);
                let (body, padding) = metrics.form_input();
                let style = InputStyle {
                    font_size: body.font_size,
                    line_height: body.line_height,
                    family: body.family,
                    text: color(palette.theme.text),
                    placeholder: color(palette.muted),
                    background: color(palette.card),
                    border: color(palette.line),
                    accent: color(palette.ink),
                    radius: 7.0,
                    padding,
                };
                let input_node = if field == Field::Title
                    && enabled
                    && let Some(mut preview) = title_preedit.clone()
                {
                    let node = text_input_node(
                        self.ids,
                        to_rect(field_rect),
                        self.text,
                        &mut preview.field,
                        &style,
                        preview.show_caret,
                        "",
                        Some(preview.preedit_range),
                        None,
                    );
                    input.set_scroll(preview.field.scroll());
                    node
                } else {
                    text_input_node(
                        self.ids,
                        to_rect(field_rect),
                        self.text,
                        input,
                        &style,
                        enabled,
                        "",
                        None,
                        None,
                    )
                };
                panel.children.push(input_node);
                self.register(control, field_rect);
            } else if let Some(option) = form.option(field) {
                let label = option_label(field, option);
                panel
                    .children
                    .extend(self.select_field_nodes(field_rect, &label, control, false));
                if let Some((open, highlighted)) = form.choices
                    && open == field
                {
                    dropdown = Some((field, field_rect, highlighted));
                }
            } else {
                let text_value = if field == Field::Zone {
                    zone_choice(form.zone)
                } else if field == Field::Start {
                    form.start.text().to_string()
                } else {
                    form.end.text().to_string()
                };
                panel.children.extend(self.select_field_nodes(
                    field_rect,
                    &text_value,
                    control,
                    true,
                ));
            }
            if let Some(ring) = self.focus_ring_node(control, field_rect) {
                panel.children.push(ring);
            }
        }

        let footer_y = footer_y - scroll;
        if let Some(error) = form.error {
            panel.children.push(self.label_node(
                &t(error),
                InputRect::new(pad, error_y - scroll, inner_width, error_height),
                BODY,
                palette.error,
                TextAlign::Left,
                false,
                false,
            ));
        }

        let save = t(Key::Save);
        let cancel = aurora_i18n::common::switcher_cancel();
        let save_width = self.button_width(&save, true).min(inner_width / 2);
        let cancel_width = self
            .button_width(&cancel, false)
            .min(inner_width - gap - save_width);
        let save_x = pad + inner_width - save_width;
        panel.children.extend(self.button_nodes(
            &cancel,
            InputRect::new(save_x - gap - cancel_width, footer_y, cancel_width, button),
            Control::Cancel,
            false,
            BODY,
        ));
        panel.children.extend(self.button_nodes(
            &save,
            InputRect::new(save_x, footer_y, save_width, button),
            Control::Save,
            true,
            BODY,
        ));

        if let Some((field, anchor, index)) = dropdown {
            let rows = option_count(field) as i32;
            let menu_height = rows * button + 2;
            let y = if anchor.y + button + menu_height <= viewport.height {
                anchor.y + button
            } else {
                anchor.y - menu_height
            }
            .clamp(0, (viewport.height - menu_height).max(0));
            panel.children.push(self.rect_node(
                InputRect::new(anchor.x, y, anchor.width, menu_height),
                7.0,
                palette.theme.surface,
                palette.line,
            ));
            for row in 0..rows {
                let item =
                    InputRect::new(anchor.x + 1, y + 1 + row * button, anchor.width - 2, button);
                let fill = if row as usize == index {
                    palette.selection
                } else {
                    [0; 4]
                };
                let mut cell = self.rect_node(item, 6.0, fill, [0; 4]);
                cell.interactive = true;
                cell.cursor = CursorHint::Pointer;
                let pad_x = self.metrics.px(8) + 1;
                cell.children.push(self.label_node(
                    &option_label(field, row as usize),
                    InputRect::new(pad_x, 0, (item.width - 2 * pad_x).max(1), item.height),
                    BODY,
                    palette.theme.text,
                    TextAlign::Left,
                    true,
                    true,
                ));
                panel.children.push(cell);
                self.register(Control::Choice(row as usize), item);
            }
        }

        modal_nodes.push(panel);
        for hit in &mut self.hits {
            hit.rect.x += viewport.x;
            hit.rect.y += viewport.y;
            hit.clip = Some(viewport);
        }
        if max_scroll > 0 {
            modal_nodes.push(self.scroll_bar(viewport, scroll, content_height, palette.muted));
        }

        (modal_nodes, scroll, max_scroll)
    }

    fn select_field_nodes(
        &mut self,
        rect: InputRect,
        value: &str,
        control: Control,
        disabled: bool,
    ) -> Vec<Node> {
        let palette = self.palette;
        let fill = if self.hover == Some(control) && !disabled {
            palette.hover
        } else {
            palette.card
        };
        let mut box_node = self.rect_node(rect, 7.0, fill, palette.line);
        box_node.interactive = !disabled;
        box_node.cursor = if disabled {
            CursorHint::Default
        } else {
            CursorHint::Pointer
        };
        let select = matches!(
            control,
            Control::Field(Field::Mode | Field::Zone | Field::Repeat)
        );
        let arrow = self.metrics.px(17);
        let pad_x = self.metrics.px(8) + 1;
        let text_w = (rect.width - 2 * pad_x - if select { arrow } else { 0 }).max(1);
        box_node.children.push(self.label_node(
            value,
            InputRect::new(pad_x, 0, text_w, rect.height),
            BODY,
            if disabled {
                palette.muted
            } else {
                palette.theme.text
            },
            TextAlign::Left,
            true,
            true,
        ));
        if select {
            box_node.children.push(self.label_node(
                "⌄",
                InputRect::new(rect.width - arrow - 3, 0, arrow, rect.height),
                BODY,
                palette.theme.text_2,
                TextAlign::Center,
                true,
                true,
            ));
        }
        if !disabled {
            self.register(control, rect);
        }
        vec![box_node]
    }

    fn scroll_bar(
        &mut self,
        viewport: InputRect,
        offset: i32,
        content_height: i32,
        mut ink: [u8; 4],
    ) -> Node {
        let state = ScrollState {
            offset,
            content_height,
            viewport_height: viewport.height,
        };
        let track = SceneRect::xywh(
            viewport.x + viewport.width - 8,
            viewport.y,
            5,
            viewport.height,
        );
        let thumb = state.thumb_rect(track).unwrap_or(track);
        ink[3] = 128;
        scrollbar_nodes(self.ids, track, thumb, [0; 4], ink, None)
    }
}

fn to_rect(r: InputRect) -> SceneRect {
    SceneRect::xywh(r.x, r.y, r.width, r.height)
}

fn month_cell(metrics: Metrics, width: i32, height: i32, index: usize) -> InputRect {
    let pad = metrics.px(PAD);
    let grid_top = pad + metrics.px(WEEKDAYS) + GAP;
    let grid_width = width - 2 * pad - 6 * CELL_GAP;
    let grid_height = height - grid_top - pad - 5 * CELL_GAP;
    let (col, row) = ((index % 7) as i32, (index / 7) as i32);
    let edge = |index: i32, extent: i32, tracks: i32| (index * extent + tracks / 2) / tracks;
    InputRect::new(
        pad + edge(col, grid_width, 7) + col * CELL_GAP,
        grid_top + edge(row, grid_height, 6) + row * CELL_GAP,
        edge(col + 1, grid_width, 7) - edge(col, grid_width, 7),
        edge(row + 1, grid_height, 6) - edge(row, grid_height, 6),
    )
}

fn color([r, g, b, a]: [u8; 4]) -> TextColor {
    TextColor::rgba(r, g, b, a)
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
    // stage-three.html combines 8 px scroll padding with a 4 px target margin.
    let top = rect.y - 12;
    let bottom = rect.y + rect.height + 12;
    if top < scroll {
        top
    } else if bottom > scroll + height {
        bottom - height
    } else {
        scroll
    }
}

fn zone_name(zone: &str) -> String {
    match zone {
        "Asia/Shanghai" => t(Key::Shanghai),
        "America/New_York" => t(Key::NewYork),
        "Europe/London" => t(Key::London),
        _ => zone.to_string(),
    }
}

fn zone_choice(index: usize) -> String {
    if index == 0 {
        t(Key::ShanghaiChoice)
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

fn option_label(field: Field, index: usize) -> String {
    match field {
        Field::Mode => t(if index == 0 { Key::Timed } else { Key::AllDay }),
        Field::Zone => zone_choice(index),
        Field::Repeat => t(repeat_label(crate::model::REPEATS[index])),
        _ => String::new(),
    }
}
