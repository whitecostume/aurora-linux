//! Standalone Calendar view laid out declaratively with `aurora_ui::flex`
//! (`taffy` Flexbox + CSS Grid) and compiled directly into pure GPU
//! `aurora_scene::Node` trees.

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
    flex::{Element, LayoutAlignItems, LayoutJustify, layout_with_ids},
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

fn from_scene_rect(r: SceneRect) -> InputRect {
    InputRect::new(r.left, r.top, r.width(), r.height())
}

fn to_rect(r: InputRect) -> SceneRect {
    SceneRect::xywh(r.x, r.y, r.width, r.height)
}

fn make_button(
    palette: Palette,
    metrics: Metrics,
    name: impl Into<String>,
    value: &str,
    control: Control,
    primary: bool,
    style: TextStyle,
    fixed_w: Option<f32>,
    focus: Option<Control>,
    hover: Option<Control>,
) -> Element {
    let (fill, line, ink) = if primary {
        let fill = if hover == Some(control) {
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
            if hover == Some(control) {
                palette.hover
            } else {
                palette.card
            },
            palette.line,
            palette.theme.text,
        )
    };
    let text_style = metrics.style(if primary {
        style.weight(WEIGHT_TITLE)
    } else {
        style
    });
    let btn_h = metrics.px(BUTTON) as f32;
    let pad_x = (metrics.px(11) + 1) as f32;
    let mut el = Element::row()
        .name(name)
        .h(btn_h)
        .radius(7.0)
        .bg(fill)
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::CENTER)
        .interactive()
        .cursor(CursorHint::Pointer)
        .semantics(Semantics::new("button", value))
        .state(NodeState {
            focused: focus == Some(control),
            ..NodeState::default()
        })
        .child(
            Element::label(
                Label::new(value, text_style)
                    .color(ink)
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            )
            .h_full(),
        );
    if let Some(w) = fixed_w {
        el = el.w(w).flex_shrink(0.0);
    } else {
        el = el.px(pad_x).flex_shrink(0.0);
    }
    if line[3] > 0 {
        el = el.border(line, 1.0);
    }
    el
}

fn focus_ring_node(ids: &mut IdGen, rect: InputRect, ink: [u8; 4]) -> Node {
    let ring = inset(rect, -4);
    let mut node = Node::new(ids.next_id(), to_rect(ring));
    node.radius = 11.0;
    node.stroke = Some(Stroke::new(ink, 2.0));
    node
}

pub fn build(text: &TextRenderer, scene: Scene<'_>) -> Frame {
    let metrics = Metrics(scene.settings.text_size.factor());
    let palette = Palette::new(scene.settings);
    let mut ids = IdGen::new(1);
    let mut hits = Vec::new();
    let mut dumps = Vec::new();
    let dump_enabled = std::env::var_os("AURORA_LAYOUT_DUMP").is_some();

    let pad = metrics.px(PAD);
    let gap = metrics.px(GAP);
    let button_h = metrics.px(BUTTON);

    // ---- 1. Toolbar (taffy Flex) ------------------------------------------
    let today_str = aurora_i18n::common::today();
    let new_str = t(Key::New);
    let title_str = aurora_i18n::month_year(scene.selected.year(), scene.selected.month());
    let btn_w = |s: &str, primary: bool| {
        let style = if primary {
            BODY.weight(WEIGHT_TITLE)
        } else {
            BODY
        };
        text.measure_styled(s, metrics.style(style)).ceil() as i32 + 2 * metrics.px(11) + 2
    };
    let today_w = btn_w(&today_str, false);
    let new_w = btn_w(&new_str, true).min(scene.width - 2 * pad);
    let title_w = text
        .measure_styled(&title_str, metrics.style(MONTH))
        .ceil() as i32;
    let left_cluster_w = button_h * 2 + gap * 2 + today_w;
    let available = scene.width - 2 * pad - left_cluster_w - new_w;
    let wrap = available < title_w + 2 * gap;
    let split = wrap && scene.width - 2 * pad < title_w + new_w + gap;

    let arrow = TextStyle::new(18.0, 25.2, "Inter");
    let prev_el = make_button(
        palette,
        metrics,
        "cal.prev",
        "‹",
        Control::Previous,
        false,
        arrow,
        Some(button_h as f32),
        scene.focus,
        scene.hover,
    );
    let next_el = make_button(
        palette,
        metrics,
        "cal.next",
        "›",
        Control::Next,
        false,
        arrow,
        Some(button_h as f32),
        scene.focus,
        scene.hover,
    );
    let today_el = make_button(
        palette,
        metrics,
        "cal.today",
        &today_str,
        Control::Today,
        false,
        BODY,
        Some(today_w as f32),
        scene.focus,
        scene.hover,
    );
    let new_el = make_button(
        palette,
        metrics,
        "cal.new",
        &new_str,
        Control::New,
        true,
        BODY,
        Some(new_w as f32),
        scene.focus,
        scene.hover,
    );
    let title_el = Element::label(
        Label::new(&title_str, metrics.style(MONTH))
            .color(palette.theme.text)
            .align(TextAlign::Center)
            .single_line()
            .vertical_center(),
    )
    .h(button_h as f32)
    .flex_1()
    .min_w(0.0);

    let toolbar_el = if !wrap {
        Element::column()
            .w(scene.width as f32)
            .child(
                Element::row()
                    .w_full()
                    .p(pad as f32)
                    .gap(gap as f32)
                    .align_items(LayoutAlignItems::CENTER)
                    .child(prev_el)
                    .child(next_el)
                    .child(today_el)
                    .child(title_el)
                    .child(new_el),
            )
            .child(Element::box_().w_full().h(1.0).bg(palette.line))
    } else if !split {
        Element::column()
            .w(scene.width as f32)
            .child(
                Element::column()
                    .w_full()
                    .p(pad as f32)
                    .gap(gap as f32)
                    .child(
                        Element::row()
                            .w_full()
                            .gap(gap as f32)
                            .align_items(LayoutAlignItems::CENTER)
                            .child(prev_el)
                            .child(next_el)
                            .child(today_el),
                    )
                    .child(
                        Element::row()
                            .w_full()
                            .gap(gap as f32)
                            .align_items(LayoutAlignItems::CENTER)
                            .child(title_el)
                            .child(new_el),
                    ),
            )
            .child(Element::box_().w_full().h(1.0).bg(palette.line))
    } else {
        Element::column()
            .w(scene.width as f32)
            .child(
                Element::column()
                    .w_full()
                    .p(pad as f32)
                    .gap(gap as f32)
                    .child(
                        Element::row()
                            .w_full()
                            .gap(gap as f32)
                            .align_items(LayoutAlignItems::CENTER)
                            .child(prev_el)
                            .child(next_el)
                            .child(today_el),
                    )
                    .child(Element::row().w_full().child(title_el))
                    .child(
                        Element::row()
                            .w_full()
                            .justify_content(LayoutJustify::END)
                            .child(new_el),
                    ),
            )
            .child(Element::box_().w_full().h(1.0).bg(palette.line))
    };

    let toolbar_h = if split {
        2 * pad + 3 * button_h + 2 * gap + 1
    } else if wrap {
        2 * pad + 2 * button_h + gap + 1
    } else {
        2 * pad + button_h + 1
    };
    let mut toolbar_out =
        layout_with_ids(toolbar_el, scene.width, toolbar_h, Some(text), &mut ids);
    for (name, ctrl) in [
        ("cal.prev", Control::Previous),
        ("cal.next", Control::Next),
        ("cal.today", Control::Today),
        ("cal.new", Control::New),
    ] {
        if let Some(r) = toolbar_out.rect(name) {
            let ir = from_scene_rect(r);
            hits.push(Hit {
                control: ctrl,
                rect: ir,
                clip: None,
            });
            if scene.focus == Some(ctrl) {
                toolbar_out
                    .root
                    .children
                    .push(focus_ring_node(&mut ids, ir, palette.ink));
            }
            if name == "cal.new" && dump_enabled {
                dumps.push(("calendar.tools.new".into(), ir, 0));
            }
        }
    }

    // ---- 2. Body: Month CSS Grid + Agenda Flex column ---------------------
    let body_top = toolbar_h;
    let viewport = InputRect::new(0, body_top, scene.width, (scene.height - body_top).max(1));
    if dump_enabled {
        dumps.push(("calendar.body".into(), viewport, 0));
    }

    let stack = scene.width <= STACK_AT;
    let month_width = if stack {
        scene.width
    } else {
        scene.width - AGENDA
    };
    let min_month_h =
        2 * pad + metrics.px(WEEKDAYS) + GAP + metrics.px(DAY_MIN) * 6 + CELL_GAP * 5;
    let month_height = if stack {
        min_month_h
    } else {
        min_month_h.max(viewport.height)
    };
    let agenda_width = if stack { scene.width } else { AGENDA };
    let entries = scene.agenda.on(scene.selected);

    // Build month grid declaratively using taffy CSS Grid (7 cols x 6 rows).
    let mut weekday_grid = Element::grid_fr(7, 1)
        .w_full()
        .h(metrics.px(WEEKDAYS) as f32)
        .gap(CELL_GAP as f32);
    for idx in 0..7 {
        weekday_grid = weekday_grid.child(Element::label(
            Label::new(aurora_i18n::weekday_short(idx), metrics.style(SMALL))
                .color(palette.theme.text_2)
                .align(TextAlign::Center)
                .single_line()
                .vertical_center(),
        ));
    }

    let dates = month_days(scene.selected);
    let pad_in = (metrics.px(5) + 1) as f32;
    let day_cell_inner_w = ((month_width - 2 * pad - 6 * CELL_GAP) / 7 - 2 * (metrics.px(5) + 1)).max(1);
    let mut day_grid = Element::grid_fr(7, 6)
        .w_full()
        .flex_1()
        .gap(CELL_GAP as f32)
        .margin(GAP as f32, 0.0, 0.0, 0.0);

    for (index, date) in dates.iter().copied().enumerate() {
        let active = date == scene.selected;
        let outside = date.month() != scene.selected.month();
        let control = Control::Day(date);
        let (fill, line) = if active {
            (palette.selection, palette.ink)
        } else if scene.hover == Some(control) {
            (palette.hover, palette.line)
        } else if outside {
            ([0; 4], palette.line)
        } else {
            (palette.card, palette.line)
        };
        let day = date.day().to_string();
        let is_today = date == scene.today;
        let ink = if is_today {
            palette.ink
        } else if outside {
            palette.muted
        } else {
            palette.theme.text
        };
        let style = if is_today {
            BODY.weight(WEIGHT_STRONG)
        } else {
            BODY
        };
        let underline = is_today.then(|| {
            let uw = text
                .measure_styled(&day, metrics.style(style))
                .round()
                .max(1.0);
            Element::box_().size(uw, 1.0).bg(ink)
        });

        let count = scene.agenda.on(date).len();
        let count_el = (count > 0).then(|| {
            let count_style = TextStyle::new(10.0, 14.0, "Inter");
            let caption = one(Key::Count, count);
            let caption = if month_width <= FORM_STACK_AT
                || text.measure_styled(&caption, metrics.style(count_style))
                    > day_cell_inner_w as f32
            {
                "•".to_owned()
            } else {
                caption
            };
            Element::text(caption, metrics.style(count_style))
                .text_color(palette.theme.text_2)
                .single_line()
        });

        let card = Element::column()
            .name(format!("cal.day.{index}"))
            .p(pad_in)
            .radius(7.0)
            .bg(fill)
            .border(line, 1.0)
            .interactive()
            .cursor(CursorHint::Pointer)
            .semantics(Semantics::new("gridcell", date.to_string()))
            .state(NodeState {
                selected: active,
                focused: scene.focus == Some(control),
                ..NodeState::default()
            })
            .child(
                Element::column()
                    .child(
                        Element::text(&day, metrics.style(style))
                            .text_color(ink)
                            .single_line(),
                    )
                    .maybe_child(underline),
            )
            .child(Element::spacer())
            .maybe_child(count_el);
        day_grid = day_grid.child(card);
    }

    let month_el = Element::column()
        .name("cal.month")
        .w(month_width as f32)
        .h(month_height as f32)
        .flex_shrink(0.0)
        .p(pad as f32)
        .child(weekday_grid)
        .child(day_grid);

    // Build agenda panel declaratively using taffy Flex.
    let weekday = scene.selected.weekday().num_days_from_monday() as usize;
    let agenda_heading = aurora_i18n::month_day(scene.selected.month(), scene.selected.day(), weekday);
    let mut agenda_inner = Element::column()
        .w_full()
        .p(pad as f32)
        .child(
            Element::text(&agenda_heading, metrics.style(HEADING))
                .text_color(palette.theme.text),
        )
        .child(
            Element::text(one(Key::Total, entries.len()), metrics.style(SMALL))
                .margin(metrics.px(2) as f32, 0.0, AGENDA_HEAD_MARGIN as f32, 0.0)
                .text_color(palette.muted)
                .single_line(),
        );

    if entries.is_empty() {
        agenda_inner = agenda_inner.child(
            Element::text(aurora_i18n::common::calendar_empty(), metrics.style(SMALL))
                .text_color(palette.muted)
                .single_line(),
        );
    } else {
        let mut cards = Element::column().w_full().gap(GAP as f32);
        let inset_px = (gap + 1) as f32;
        for (index, entry) in entries.iter().enumerate() {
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
            let footer_el = if entry.imported {
                Element::text(t(Key::Imported), metrics.style(SMALL))
                    .text_color(palette.muted)
            } else {
                let repeat = entry
                    .series
                    .map_or(CalendarRepeat::None, |s| s.repeat);
                let edit = t(if repeat == CalendarRepeat::None {
                    Key::Edit
                } else {
                    Key::EditSeries
                });
                let edit_btn = make_button(
                    palette,
                    metrics,
                    format!("cal.edit.{index}"),
                    &edit,
                    Control::Edit(index),
                    false,
                    BODY,
                    None,
                    scene.focus,
                    scene.hover,
                );
                let mut row = Element::row()
                    .w_full()
                    .wrap()
                    .gap(gap as f32)
                    .align_items(LayoutAlignItems::CENTER)
                    .child(edit_btn);
                if repeat != CalendarRepeat::None {
                    row = row.child(
                        Element::text(t(repeat_label(repeat)), metrics.style(SMALL))
                            .text_color(palette.muted),
                    );
                }
                row
            };

            let card = Element::column()
                .w_full()
                .p(inset_px)
                .gap(GAP as f32)
                .radius(9.0)
                .bg(palette.card)
                .border(palette.line, 1.0)
                .child(
                    Element::column()
                        .w_full()
                        .gap(metrics.px(2) as f32)
                        .child(
                            Element::text(
                                &entry.event.title,
                                metrics.style(BODY.weight(WEIGHT_TITLE)),
                            )
                            .text_color(palette.theme.text),
                        )
                        .child(Element::text(when, metrics.style(SMALL)).text_color(palette.muted)),
                )
                .child(footer_el);
            cards = cards.child(card);
        }
        agenda_inner = agenda_inner.child(cards);
    }

    let agenda_measure = layout_with_ids(
        Element::column()
            .w(agenda_width as f32)
            .child(if stack {
                Element::box_().w_full().h(1.0).bg(palette.line)
            } else {
                Element::box_()
            })
            .child(agenda_inner),
        agenda_width,
        4096,
        Some(text),
        &mut IdGen::new(100_000),
    );
    let agenda_content_h = agenda_measure.content_size.1.max(1);
    let body_height = if stack {
        month_height + agenda_content_h
    } else {
        month_height.max(agenda_content_h)
    };
    let agenda_box_h = if stack { agenda_content_h } else { body_height };

    // Rebuild agenda at final height (taffy layout pass for full body).
    let mut agenda_inner_final = Element::column()
        .flex_1()
        .min_w(0.0)
        .p(pad as f32)
        .child(
            Element::text(&agenda_heading, metrics.style(HEADING))
                .text_color(palette.theme.text),
        )
        .child(
            Element::text(one(Key::Total, entries.len()), metrics.style(SMALL))
                .margin(metrics.px(2) as f32, 0.0, AGENDA_HEAD_MARGIN as f32, 0.0)
                .text_color(palette.muted)
                .single_line(),
        );
    if entries.is_empty() {
        agenda_inner_final = agenda_inner_final.child(
            Element::text(aurora_i18n::common::calendar_empty(), metrics.style(SMALL))
                .text_color(palette.muted)
                .single_line(),
        );
    } else {
        let mut cards = Element::column().w_full().gap(GAP as f32);
        let inset_px = (gap + 1) as f32;
        for (index, entry) in entries.iter().enumerate() {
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
            let footer_el = if entry.imported {
                Element::text(t(Key::Imported), metrics.style(SMALL)).text_color(palette.muted)
            } else {
                let repeat = entry
                    .series
                    .map_or(CalendarRepeat::None, |s| s.repeat);
                let edit = t(if repeat == CalendarRepeat::None {
                    Key::Edit
                } else {
                    Key::EditSeries
                });
                let edit_btn = make_button(
                    palette,
                    metrics,
                    format!("cal.edit.{index}"),
                    &edit,
                    Control::Edit(index),
                    false,
                    BODY,
                    None,
                    scene.focus,
                    scene.hover,
                );
                let mut row = Element::row()
                    .w_full()
                    .wrap()
                    .gap(gap as f32)
                    .align_items(LayoutAlignItems::CENTER)
                    .child(edit_btn);
                if repeat != CalendarRepeat::None {
                    row = row.child(
                        Element::text(t(repeat_label(repeat)), metrics.style(SMALL))
                            .text_color(palette.muted),
                    );
                }
                row
            };
            cards = cards.child(
                Element::column()
                    .w_full()
                    .p(inset_px)
                    .gap(GAP as f32)
                    .radius(9.0)
                    .bg(palette.card)
                    .border(palette.line, 1.0)
                    .child(
                        Element::column()
                            .w_full()
                            .gap(metrics.px(2) as f32)
                            .child(
                                Element::text(
                                    &entry.event.title,
                                    metrics.style(BODY.weight(WEIGHT_TITLE)),
                                )
                                .text_color(palette.theme.text),
                            )
                            .child(
                                Element::text(when, metrics.style(SMALL)).text_color(palette.muted),
                            ),
                    )
                    .child(footer_el),
            );
        }
        agenda_inner_final = agenda_inner_final.child(cards);
    }

    let agenda_el = if stack {
        Element::column()
            .name("cal.agenda")
            .w(agenda_width as f32)
            .h(agenda_box_h as f32)
            .bg(palette.theme.sidebar)
            .child(Element::box_().w_full().h(1.0).bg(palette.line))
            .child(agenda_inner_final)
    } else {
        Element::row()
            .name("cal.agenda")
            .w(agenda_width as f32)
            .h(agenda_box_h as f32)
            .bg(palette.theme.sidebar)
            .child(Element::box_().w(1.0).h_full().bg(palette.line))
            .child(agenda_inner_final)
    };

    let body_content = if stack {
        Element::column()
            .w(scene.width as f32)
            .h(body_height as f32)
            .child(month_el)
            .child(agenda_el)
    } else {
        Element::row()
            .w(scene.width as f32)
            .h(body_height as f32)
            .child(month_el)
            .child(agenda_el)
    };

    let body_out = layout_with_ids(body_content, scene.width, body_height, Some(text), &mut ids);

    let max_scroll = (body_height - viewport.height).max(0);
    let mut scroll = scene.background_scroll.clamp(0, max_scroll);
    if scene.reveal_focus
        && scene.form.is_none()
        && let Some(focus) = scene.input_focus
    {
        let target = match focus {
            Control::Day(date) => dates
                .iter()
                .position(|d| *d == date)
                .and_then(|i| body_out.rect(&format!("cal.day.{i}")))
                .map(from_scene_rect),
            Control::Edit(index) => body_out
                .rect(&format!("cal.edit.{index}"))
                .map(from_scene_rect),
            _ => None,
        };
        if let Some(rect) = target {
            let next = reveal(scroll, viewport.height, rect);
            scroll = if stack && matches!(focus, Control::Edit(_)) && next != scroll {
                rect.y + (rect.height - viewport.height) / 2
            } else {
                next
            }
            .clamp(0, max_scroll);
        }
    }

    let mut body_viewport_node = Node::new(ids.next_id(), to_rect(viewport));
    body_viewport_node.clip_children = true;
    let body_rects = body_out.rects;
    let mut scrolled_body = body_out.root;
    scrolled_body.bounds = SceneRect::xywh(0, -scroll, scene.width, body_height);

    // Register body hits and focus ring using taffy-computed rectangles.
    for (index, date) in dates.iter().copied().enumerate() {
        if let Some(&r) = body_rects.get(&format!("cal.day.{index}")) {
            let mut ir = from_scene_rect(r);
            ir.y += body_top - scroll;
            hits.push(Hit {
                control: Control::Day(date),
                rect: ir,
                clip: Some(viewport),
            });
            if scene.focus == Some(Control::Day(date)) {
                let mut local = from_scene_rect(r);
                local.y -= scroll;
                body_viewport_node
                    .children
                    .push(focus_ring_node(&mut ids, local, palette.ink));
            }
            if dump_enabled && index == 0 {
                let mut d = from_scene_rect(r);
                d.y -= scroll;
                dumps.push(("calendar.first_day".into(), d, body_top));
            }
            if dump_enabled && index == 41 {
                let mut d = from_scene_rect(r);
                d.y -= scroll;
                dumps.push(("calendar.last_day".into(), d, body_top));
            }
        }
    }
    for index in 0..entries.len() {
        if let Some(&r) = body_rects.get(&format!("cal.edit.{index}")) {
            let mut ir = from_scene_rect(r);
            ir.y += body_top - scroll;
            hits.push(Hit {
                control: Control::Edit(index),
                rect: ir,
                clip: Some(viewport),
            });
            if scene.focus == Some(Control::Edit(index)) {
                let mut local = from_scene_rect(r);
                local.y -= scroll;
                body_viewport_node
                    .children
                    .push(focus_ring_node(&mut ids, local, palette.ink));
            }
        }
    }
    if dump_enabled && let Some(&r) = body_rects.get("cal.agenda") {
        let mut d = from_scene_rect(r);
        d.y -= scroll;
        dumps.push(("calendar.agenda".into(), d, body_top));
    }

    // Put scrolled body first, focus rings on top.
    body_viewport_node.children.insert(0, scrolled_body);

    let mut root = Node::new(
        ids.next_id(),
        SceneRect::xywh(0, 0, scene.width, scene.height),
    );
    root.fill = Some(Fill::Solid(palette.theme.surface));
    root.children.push(toolbar_out.root);
    root.children.push(body_viewport_node);

    if max_scroll > 0 {
        root.children
            .push(scroll_bar(&mut ids, viewport, scroll, body_height, palette.muted));
    }

    // ---- 3. Event modal form (taffy Flex/Grid) ----------------------------
    let (final_scroll, final_max) = if let Some(form) = scene.form {
        hits.clear();
        let (modal_nodes, form_scroll, form_max) = build_form(
            &mut ids,
            text,
            metrics,
            palette,
            scene.width,
            scene.height,
            form,
            scene.scroll,
            scene.reveal_focus,
            scene.focus,
            scene.input_focus,
            scene.hover,
            scene.title_preedit,
            &mut hits,
            &mut dumps,
        );
        root.children.extend(modal_nodes);
        (form_scroll, form_max)
    } else {
        (scroll, max_scroll)
    };

    if let Some(focus) = scene.focus
        && dump_enabled
        && let Some(hit) = hits.iter().copied().find(|hit| hit.control == focus)
    {
        dumps.push((format!("calendar.focus.{focus:?}"), hit.rect, 0));
        if let Some(clip) = hit.clip {
            dumps.push(("calendar.focus_clip".into(), clip, 0));
        }
    }

    Frame {
        root,
        hits,
        scroll: final_scroll,
        scroll_max: final_max,
        dumps,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_form(
    ids: &mut IdGen,
    text: &TextRenderer,
    metrics: Metrics,
    palette: Palette,
    width: i32,
    height: i32,
    form: &mut Form,
    requested_scroll: i32,
    reveal_focus: bool,
    focus: Option<Control>,
    input_focus: Option<Control>,
    hover: Option<Control>,
    title_preedit: Option<ImePreview>,
    hits: &mut Vec<Hit>,
    dumps: &mut Vec<(String, InputRect, i32)>,
) -> (Vec<Node>, i32, i32) {
    let dump_enabled = std::env::var_os("AURORA_LAYOUT_DUMP").is_some();
    let pad = metrics.px(PAD);
    let gap = metrics.px(GAP);
    let button = metrics.px(BUTTON);
    let stack = width <= FORM_STACK_AT;
    let form_width = FORM_WIDTH.min(width - 2 * PAD).max(1);
    let inner_width = (form_width - 2 * (pad + 1)).max(1);
    let heading = t(form.heading());

    let build_field_el = |field: Field, form: &mut Form, title_preedit: &Option<ImePreview>| {
        let control = Control::Field(field);
        let name = format!("cal.field.{field:?}");
        let widget = if let Some(input) = form.input(field) {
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
            let mut input_copy = input.clone();
            let preedit_opt = if field == Field::Title && enabled {
                title_preedit.clone()
            } else {
                None
            };
            if let Some(ref preview) = preedit_opt {
                input.set_scroll(preview.field.scroll());
            }
            Element::custom(move |ids, bounds, fonts| {
                if let Some(fonts) = fonts {
                    if let Some(mut preview) = preedit_opt {
                        text_input_node(
                            ids,
                            bounds,
                            fonts,
                            &mut preview.field,
                            &style,
                            preview.show_caret,
                            "",
                            Some(preview.preedit_range),
                            None,
                        )
                    } else {
                        text_input_node(
                            ids,
                            bounds,
                            fonts,
                            &mut input_copy,
                            &style,
                            enabled,
                            "",
                            None,
                            None,
                        )
                    }
                } else {
                    Node::new(ids.next_id(), bounds)
                }
            })
            .name(name)
            .w_full()
            .h(button as f32)
        } else {
            let (value, disabled) = if let Some(option) = form.option(field) {
                (option_label(field, option), false)
            } else if field == Field::Zone {
                (zone_choice(form.zone), true)
            } else if field == Field::Start {
                (form.start.text().to_string(), true)
            } else {
                (form.end.text().to_string(), true)
            };
            let fill = if hover == Some(control) && !disabled {
                palette.hover
            } else {
                palette.card
            };
            let select = matches!(field, Field::Mode | Field::Zone | Field::Repeat);
            let pad_x = (metrics.px(8) + 1) as f32;
            let mut el = Element::row()
                .name(name)
                .w_full()
                .h(button as f32)
                .px(pad_x)
                .gap(4.0)
                .radius(7.0)
                .bg(fill)
                .border(palette.line, 1.0)
                .align_items(LayoutAlignItems::CENTER)
                .cursor(if disabled {
                    CursorHint::Default
                } else {
                    CursorHint::Pointer
                })
                .child(
                    Element::label(
                        Label::new(value, metrics.style(BODY))
                            .color(if disabled {
                                palette.muted
                            } else {
                                palette.theme.text
                            })
                            .align(TextAlign::Left)
                            .single_line()
                            .vertical_center(),
                    )
                    .flex_1()
                    .h_full()
                    .min_w(0.0),
                )
                .maybe_child(select.then(|| {
                    Element::label(
                        Label::new("⌄", metrics.style(BODY))
                            .color(palette.theme.text_2)
                            .align(TextAlign::Center)
                            .single_line()
                            .vertical_center(),
                    )
                    .w(metrics.px(17) as f32)
                    .h_full()
                    .flex_shrink(0.0)
                }));
            if !disabled {
                el = el.interactive();
            }
            el
        };

        Element::column()
            .flex_1()
            .min_w(0.0)
            .gap(FORM_LABEL_GAP as f32)
            .child(
                Element::text(t(field.label()), metrics.style(SMALL))
                    .text_color(palette.theme.text_2),
            )
            .child(widget)
    };

    let fields = [
        Field::Title,
        Field::Date,
        Field::Mode,
        Field::Start,
        Field::End,
        Field::Zone,
        Field::Repeat,
    ];
    let mut form_col = Element::column()
        .w((form_width - 2) as f32)
        .p(pad as f32)
        .gap(gap as f32)
        .child(Element::text(&heading, metrics.style(HEADING)).text_color(palette.theme.text))
        .child(build_field_el(fields[0], form, &title_preedit));

    if stack {
        for &field in &fields[1..] {
            form_col = form_col.child(build_field_el(field, form, &title_preedit));
        }
    } else {
        for pair in fields[1..].chunks(2) {
            let mut row = Element::row().w_full().gap(gap as f32);
            for &field in pair {
                row = row.child(build_field_el(field, form, &title_preedit));
            }
            form_col = form_col.child(row);
        }
    }

    if let Some(error) = form.error {
        form_col = form_col.child(
            Element::text(t(error), metrics.style(BODY)).text_color(palette.error),
        );
    }

    let save_label = t(Key::Save);
    let cancel_label = aurora_i18n::common::switcher_cancel();
    let footer = Element::row()
        .w_full()
        .margin(4.0, 0.0, 0.0, 0.0)
        .gap(gap as f32)
        .justify_content(LayoutJustify::END)
        .child(make_button(
            palette,
            metrics,
            "cal.cancel",
            &cancel_label,
            Control::Cancel,
            false,
            BODY,
            None,
            focus,
            hover,
        ))
        .child(make_button(
            palette,
            metrics,
            "cal.save",
            &save_label,
            Control::Save,
            true,
            BODY,
            None,
            focus,
            hover,
        ));
    form_col = form_col.child(footer);

    let form_out = layout_with_ids(form_col, form_width - 2, 4096, Some(text), ids);
    let content_height = form_out
        .rect("cal.save")
        .map_or(form_out.content_size.1, |r| r.bottom + pad)
        + 2;
    let box_height = content_height.min((height - 2 * PAD).max(1));
    let rect = InputRect::new(
        (width - form_width) / 2,
        ((height - box_height - aurora_common::theme::METRICS.titlebar_h) / 2).max(PAD),
        form_width,
        box_height,
    );
    if dump_enabled {
        dumps.push(("calendar.form".into(), rect, 0));
    }
    let viewport = inset(rect, 1);

    let max_scroll = (content_height - box_height).max(0);
    let mut scroll = requested_scroll.clamp(0, max_scroll);
    if reveal_focus {
        let target = match input_focus {
            Some(Control::Field(field)) => form_out
                .rect(&format!("cal.field.{field:?}"))
                .map(from_scene_rect),
            Some(Control::Save) => form_out.rect("cal.save").map(from_scene_rect),
            Some(Control::Cancel) => form_out.rect("cal.cancel").map(from_scene_rect),
            _ => None,
        };
        if let Some(target) = target {
            scroll = reveal(scroll, viewport.height, target).clamp(0, max_scroll);
        }
    }

    let mut scrim = Node::new(ids.next_id(), SceneRect::xywh(0, 0, width, height));
    scrim.fill = Some(Fill::Solid([0, 0, 0, 136]));
    let mut shell = Node::new(ids.next_id(), to_rect(rect));
    shell.fill = Some(Fill::Solid(palette.theme.surface));
    shell.radius = 14.0;
    shell.stroke = Some(Stroke::new(palette.line, 1.0));

    let mut panel = Node::new(ids.next_id(), to_rect(viewport));
    panel.clip_children = true;
    let form_rects = form_out.rects;
    let mut content_node = form_out.root;
    content_node.bounds = SceneRect::xywh(0, -scroll, form_width - 2, content_height);
    panel.children.push(content_node);

    let mut dropdown = None;
    for field in fields {
        if let Some(&r) = form_rects.get(&format!("cal.field.{field:?}")) {
            let mut local = from_scene_rect(r);
            local.y -= scroll;
            if dump_enabled && field == Field::Date {
                dumps.push(("calendar.form.date".into(), local, 0));
            }
            if dump_enabled && field == Field::Mode {
                dumps.push(("calendar.form.mode".into(), local, 0));
            }
            let control = Control::Field(field);
            let interactive = form.input(field).is_some() || form.option(field).is_some();
            if interactive {
                hits.push(Hit {
                    control,
                    rect: local,
                    clip: Some(viewport),
                });
            }
            if focus == Some(control) {
                panel
                    .children
                    .push(focus_ring_node(ids, local, palette.ink));
            }
            if let Some((open, highlighted)) = form.choices
                && open == field
            {
                dropdown = Some((field, local, highlighted));
            }
        }
    }
    for (name, ctrl) in [("cal.cancel", Control::Cancel), ("cal.save", Control::Save)] {
        if let Some(&r) = form_rects.get(name) {
            let mut local = from_scene_rect(r);
            local.y -= scroll;
            hits.push(Hit {
                control: ctrl,
                rect: local,
                clip: Some(viewport),
            });
            if focus == Some(ctrl) {
                panel
                    .children
                    .push(focus_ring_node(ids, local, palette.ink));
            }
        }
    }

    if let Some((field, anchor, index)) = dropdown {
        let rows = option_count(field) as i32;
        let menu_height = rows * button + 2;
        let y = if anchor.y + button + menu_height <= viewport.height {
            anchor.y + button
        } else {
            anchor.y - menu_height
        }
        .clamp(0, (viewport.height - menu_height).max(0));
        let mut menu_el = Element::column()
            .size(anchor.width as f32, menu_height as f32)
            .p(1.0)
            .radius(7.0)
            .bg(palette.theme.surface)
            .border(palette.line, 1.0);
        let pad_x = (metrics.px(8) + 1) as f32;
        for row in 0..rows {
            let fill = if row as usize == index {
                palette.selection
            } else {
                [0; 4]
            };
            menu_el = menu_el.child(
                Element::row()
                    .name(format!("cal.choice.{row}"))
                    .w_full()
                    .h(button as f32)
                    .px(pad_x)
                    .radius(6.0)
                    .bg(fill)
                    .align_items(LayoutAlignItems::CENTER)
                    .interactive()
                    .cursor(CursorHint::Pointer)
                    .child(
                        Element::label(
                            Label::new(option_label(field, row as usize), metrics.style(BODY))
                                .color(palette.theme.text)
                                .align(TextAlign::Left)
                                .single_line()
                                .vertical_center(),
                        )
                        .h_full(),
                    ),
            );
        }
        let mut menu_out = layout_with_ids(menu_el, anchor.width, menu_height, Some(text), ids);
        menu_out.root.bounds = SceneRect::xywh(anchor.x, y, anchor.width, menu_height);
        for row in 0..rows {
            if let Some(r) = menu_out.rect(&format!("cal.choice.{row}")) {
                let mut ir = from_scene_rect(r);
                ir.x += anchor.x;
                ir.y += y;
                hits.push(Hit {
                    control: Control::Choice(row as usize),
                    rect: ir,
                    clip: Some(viewport),
                });
            }
        }
        panel.children.push(menu_out.root);
    }

    for hit in hits.iter_mut() {
        hit.rect.x += viewport.x;
        hit.rect.y += viewport.y;
        hit.clip = Some(viewport);
    }
    let _ = inner_width;
    let mut modal_nodes = vec![scrim, shell, panel];
    if max_scroll > 0 {
        modal_nodes.push(scroll_bar(ids, viewport, scroll, content_height, palette.muted));
    }
    (modal_nodes, scroll, max_scroll)
}

fn scroll_bar(
    ids: &mut IdGen,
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
    scrollbar_nodes(ids, track, thumb, [0; 4], ink, None)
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
