use aurora_common::{
    i18n,
    i18n_apps::settings::{Key, t},
    settings::{Settings, TextSize},
    theme::{METRICS, Theme},
};
use aurora_text::{
    Canvas, InputRect, TextColor, TextRenderer, TextStyle, WEIGHT_LABEL, WEIGHT_TITLE,
};
use smithay_client_toolkit::seat::keyboard::Keysym;

use crate::{Tab, draw_nav_icon, draw_polyline, layout};

// stage-three.html .window, .a11y-body and @media rules. These are client
// bounds, so the two 1 px window borders and SSD height are outside them.
const FRAME: (u32, u32) = (1120, 720);
const MARGIN: u32 = 12;
const SIDEBAR: i32 = 224;
const NARROW_SIDEBAR: i32 = 176;
const NARROW: i32 = 940 - 2;
const STACKED: i32 = 560 - 2;
const CONTROL: i32 = 34;
const SELECT_WIDTH: i32 = 106;
const FOCUS_OFFSET: i32 = 2;
const FOCUS_WIDTH: i32 = 2;

pub fn initial_size(output: (u32, u32)) -> (u32, u32) {
    let width = FRAME
        .0
        .min(output.0.saturating_sub(METRICS.work_left as u32 + MARGIN));
    let height = FRAME
        .1
        .min(output.1.saturating_sub(METRICS.topbar_h as u32 + MARGIN));
    (
        width.saturating_sub(2).max(1),
        height.saturating_sub(METRICS.titlebar_h as u32 + 2).max(1),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    Page(Tab),
    TextSize,
    Contrast,
    Motion,
    Transparency,
    SizeOption(TextSize),
}

const CONTROLS: [Control; 4] = [
    Control::TextSize,
    Control::Contrast,
    Control::Motion,
    Control::Transparency,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Page(Tab),
    SetSize(TextSize),
    Contrast,
    Motion,
    Transparency,
    Redraw,
}

#[derive(Clone, Copy)]
struct Hit {
    rect: InputRect,
    control: Control,
}

#[derive(Default)]
pub struct View {
    focus: Option<Control>,
    visible_focus: bool,
    reveal: bool,
    menu: Option<usize>,
    hits: Vec<Hit>,
    scroll: i32,
    nav_scroll: i32,
    max_scroll: i32,
    max_nav_scroll: i32,
    sidebar: i32,
    body_top: i32,
    body_height: i32,
    nav_ready: bool,
}

impl View {
    pub fn reset(&mut self, keyboard: bool) {
        *self = Self {
            focus: keyboard.then_some(Control::TextSize),
            visible_focus: keyboard,
            ..Self::default()
        };
    }

    pub fn unfocus(&mut self) -> bool {
        self.menu.take().is_some() | std::mem::take(&mut self.visible_focus)
    }

    pub fn press(&mut self, x: f64, y: f64, size: TextSize) -> Action {
        let control = self.hits.iter().rev().find_map(|hit| {
            (hit.rect.contains(x, y)
                && (y >= f64::from(self.body_top) || matches!(hit.control, Control::Page(_)))
                && (self.menu.is_none() || matches!(hit.control, Control::SizeOption(_))))
            .then_some(hit.control)
        });
        if let Some(control) = control {
            self.focus = Some(control);
            self.visible_focus = false;
            self.activate(control, size)
        } else {
            self.menu = None;
            Action::Redraw
        }
    }

    pub fn scroll(&mut self, x: f64, delta: i32) -> bool {
        if self.menu.is_some() {
            return false;
        }
        let nav = x < f64::from(self.sidebar);
        let (scroll, max) = if nav {
            (&mut self.nav_scroll, self.max_nav_scroll)
        } else {
            (&mut self.scroll, self.max_scroll)
        };
        let next = scroll.saturating_add(delta).clamp(0, max);
        let changed = next != *scroll;
        *scroll = next;
        changed
    }

    pub fn key(&mut self, key: Keysym, shift: bool, size: TextSize) -> Option<Action> {
        if let Some(index) = self.menu {
            let count = TextSize::ALL.len();
            match key {
                Keysym::Escape => self.menu = None,
                Keysym::Up => self.menu = Some((index + count - 1) % count),
                Keysym::Down => self.menu = Some((index + 1) % count),
                Keysym::Home => self.menu = Some(0),
                Keysym::End => self.menu = Some(count - 1),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    self.menu = None;
                    return Some(Action::SetSize(TextSize::ALL[index]));
                }
                Keysym::Tab | Keysym::ISO_Left_Tab => {
                    self.menu = None;
                    self.hits
                        .retain(|hit| !matches!(hit.control, Control::SizeOption(_)));
                    self.step_focus(shift || key == Keysym::ISO_Left_Tab);
                }
                _ => return Some(Action::Redraw),
            }
            self.visible_focus = true;
            return Some(Action::Redraw);
        }
        match key {
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                self.step_focus(shift || key == Keysym::ISO_Left_Tab);
            }
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                let control = self.focus.unwrap_or(Control::TextSize);
                self.focus = Some(control);
                self.visible_focus = true;
                return Some(self.activate(control, size));
            }
            Keysym::Down | Keysym::Up if self.focus == Some(Control::TextSize) => {
                self.menu = TextSize::ALL.iter().position(|value| *value == size);
                self.visible_focus = true;
            }
            Keysym::Page_Down | Keysym::Page_Up => {
                self.scroll(
                    f64::from(self.sidebar),
                    if key == Keysym::Page_Down { 140 } else { -140 },
                );
            }
            _ => return None,
        }
        Some(Action::Redraw)
    }

    fn step_focus(&mut self, reverse: bool) {
        let controls: Vec<_> = self.hits.iter().map(|hit| hit.control).collect();
        if controls.is_empty() {
            return;
        }
        let index = self
            .focus
            .and_then(|focus| controls.iter().position(|control| *control == focus));
        self.focus = Some(match index {
            None => Control::TextSize,
            Some(index) => {
                controls[if reverse {
                    (index + controls.len() - 1) % controls.len()
                } else {
                    (index + 1) % controls.len()
                }]
            }
        });
        self.visible_focus = true;
        self.reveal = true;
    }

    fn activate(&mut self, control: Control, size: TextSize) -> Action {
        match control {
            Control::Page(Tab::Accessibility) => Action::Redraw,
            Control::Page(tab) => Action::Page(tab),
            Control::TextSize => {
                self.menu = TextSize::ALL.iter().position(|value| *value == size);
                Action::Redraw
            }
            Control::SizeOption(size) => {
                self.focus = Some(Control::TextSize);
                self.menu = None;
                Action::SetSize(size)
            }
            Control::Contrast => Action::Contrast,
            Control::Motion => Action::Motion,
            Control::Transparency => Action::Transparency,
        }
    }

    pub fn draw(
        &mut self,
        text: &mut TextRenderer,
        settings: &Settings,
        width: i32,
        height: i32,
        query: &str,
    ) -> Canvas {
        let theme = Theme::from(settings);
        let scale = settings.text_size.factor();
        let metrics = Metrics { scale };
        let stacked = width <= STACKED;
        self.sidebar = if stacked {
            0
        } else if width <= NARROW {
            NARROW_SIDEBAR
        } else {
            SIDEBAR
        };
        self.body_top = if stacked {
            metrics.px(16.0) * 2 + metrics.px(34.0)
        } else {
            0
        };
        let mut canvas = Canvas::new_transparent(width, height);
        canvas.fill_rect(0, 0, width, height, color(theme.surface));
        self.hits.clear();
        self.draw_nav(&mut canvas, text, theme, &metrics, width, height, query);
        self.draw_body(
            &mut canvas,
            text,
            settings,
            theme,
            &metrics,
            width,
            height,
            stacked,
        );
        self.reveal = false;
        canvas
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_nav(
        &mut self,
        canvas: &mut Canvas,
        text: &mut TextRenderer,
        theme: Theme,
        metrics: &Metrics,
        width: i32,
        height: i32,
        query: &str,
    ) {
        let stacked = self.sidebar == 0;
        let (width, height) = if stacked {
            (width, self.body_top)
        } else {
            (self.sidebar, height)
        };
        let padding = metrics.px(16.0);
        let row_height = metrics.px(34.0);
        let mut nav = Canvas::new_transparent(width, height.max(1));
        nav.fill_rect(0, 0, width, height, color(theme.sidebar));
        let mut y = padding;
        let mut rows = Vec::new();
        let mut last_group = None;
        for index in layout::filter(query) {
            let page = layout::PAGES[index];
            if stacked && page.tab != Tab::Accessibility {
                continue;
            }
            let group =
                (!stacked && last_group != Some(page.info.group)).then_some(page.info.group);
            if !stacked {
                last_group = Some(page.info.group);
            }
            y += if group.is_some() { metrics.px(20.0) } else { 0 };
            let rect = InputRect::new(padding, y, (width - 2 * padding).max(1), row_height);
            rows.push((page, group, rect));
            y += row_height + 2;
        }
        self.max_nav_scroll = (y + padding - height).max(0);
        let nav_focus = if !self.nav_ready {
            self.nav_ready = true;
            Some(Tab::Accessibility)
        } else if self.reveal
            && let Some(Control::Page(tab)) = self.focus
        {
            Some(tab)
        } else {
            None
        };
        if let Some(tab) = nav_focus
            && let Some((_, _, rect)) = rows.iter().find(|(page, _, _)| page.tab == tab)
        {
            self.nav_scroll = reveal(self.nav_scroll, height, *rect);
        }
        self.nav_scroll = self.nav_scroll.clamp(0, self.max_nav_scroll);
        for (page, group, mut rect) in rows {
            rect.y -= self.nav_scroll;
            if let Some(group) = group {
                text.draw_styled(
                    &mut nav,
                    i18n::group_label(group),
                    rect.x + 8,
                    rect.y - metrics.px(19.0),
                    (rect.width - 12).max(1) as f32,
                    metrics.style(9.0),
                    color(theme.text_3),
                );
            }
            if page.tab == Tab::Accessibility {
                round(&mut nav, rect, 7.0, theme.accent_soft, [0; 4]);
            }
            if rect.y + rect.height > 0 && rect.y < height {
                let active = page.tab == Tab::Accessibility;
                let ink = color(if active { theme.focus } else { theme.text_2 });
                let label = i18n::page_label(page.info.id);
                let mut label_x = rect.x + 8;
                if !active {
                    draw_nav_icon(
                        &mut nav,
                        page.tab,
                        label_x,
                        rect.y + (rect.height - layout::ITEM_ICON) / 2,
                        ink,
                    );
                    label_x += layout::ITEM_ICON + layout::ITEM_GAP;
                }
                let style =
                    metrics
                        .style(13.0)
                        .weight(if active { WEIGHT_TITLE } else { WEIGHT_LABEL });
                let max_width = (rect.x + rect.width - label_x - 8).max(1) as f32;
                let bitmap = text.rasterize_styled(label, style, ink.as_rgba(), max_width);
                nav.blend_bitmap(
                    &bitmap,
                    label_x,
                    rect.y + ((rect.height as f32 - style.line_height) / 2.0).round() as i32,
                );
            }
            let control = Control::Page(page.tab);
            if self.visible_focus && self.focus == Some(control) {
                focus_ring(&mut nav, rect, theme.focus);
            }
            self.hits.push(Hit { rect, control });
        }
        if stacked {
            nav.fill_rect(0, height - 1, width, 1, color(theme.hairline));
        } else {
            nav.fill_rect(width - 1, 0, 1, height, color(theme.hairline));
        }
        canvas.blend_canvas(&nav, 0, 0);
        dump("accessibility.sidebar", InputRect::new(0, 0, width, height));
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_body(
        &mut self,
        canvas: &mut Canvas,
        text: &mut TextRenderer,
        settings: &Settings,
        theme: Theme,
        metrics: &Metrics,
        width: i32,
        height: i32,
        stacked: bool,
    ) {
        let width = (width - self.sidebar).max(1);
        let height = (height - self.body_top).max(1);
        self.body_height = height;
        let pad_x = metrics.px(if stacked { 16.0 } else { 28.0 });
        let pad_y = metrics.px(if stacked { 16.0 } else { 24.0 });
        let pad = metrics.px(16.0);
        let content_w = (width - 2 * pad_x).max(1);
        let heading = metrics.style(23.0).weight(WEIGHT_TITLE);
        let subtitle = metrics.style(15.0).weight(WEIGHT_TITLE);
        let label = t(Key::Accessibility);
        let heading_height = text.measure_wrapped_styled(label, heading, content_w as f32);
        let card_y = pad_y + heading_height + 16;
        let inner_x = pad_x + pad + 1;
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
            let label_h = text.measure_wrapped_styled(t(label), label_style, label_w as f32);
            let detail_h = text
                .measure_wrapped_styled(t(detail), caption_style, label_w as f32)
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
        self.max_scroll = (y + pad + 1 + pad_y - height).max(0);
        if self.reveal
            && let Some(index) = self
                .focus
                .and_then(|focus| CONTROLS.iter().position(|control| *control == focus))
        {
            self.scroll = reveal(self.scroll, height, layout[index].8);
        }
        self.scroll = self.scroll.clamp(0, self.max_scroll);
        let scroll = self.scroll;
        let mut body = Canvas::new_transparent(width, height);
        text.draw_styled(
            &mut body,
            label,
            pad_x,
            pad_y - scroll,
            content_w as f32,
            heading,
            color(theme.text),
        );
        let card = InputRect::new(pad_x, card_y - scroll, content_w, card_h);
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
        round(&mut body, card, 14.0, theme.card(), line);
        text.draw_styled(
            &mut body,
            t(Key::Vision),
            inner_x,
            card_y + pad + 1 - scroll,
            inner_w as f32,
            subtitle,
            color(theme.text),
        );
        self.dump_body("accessibility.card", card);
        for (index, (row_y, text_y, label_w, label_h, label, detail, enabled, value, mut button)) in
            layout.into_iter().enumerate()
        {
            if index > 0 {
                body.fill_rect(inner_x, row_y - scroll, inner_w, 1, color(line));
            }
            text.draw_styled(
                &mut body,
                t(label),
                inner_x,
                text_y - scroll,
                label_w as f32,
                label_style,
                color(theme.text),
            );
            text.draw_styled(
                &mut body,
                t(detail),
                inner_x,
                text_y + label_h - scroll,
                label_w as f32,
                caption_style,
                color(muted),
            );
            button.y -= scroll;
            let control = CONTROLS[index];
            let fill = if enabled {
                theme.accent_soft
            } else if theme.high_contrast {
                theme.card()
            } else {
                theme.card_hover()
            };
            round(
                &mut body,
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
            let label_y =
                button.y + ((button.height as f32 - style.line_height) / 2.0).round() as i32;
            let label_x = if index == 0 {
                button.x + metrics.px(12.0)
            } else {
                button.x + (button.width - text.measure_styled(&value, style).ceil() as i32) / 2
            };
            text.draw_styled(
                &mut body,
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
                    &mut body,
                    &[(x - 3, y - 1), (x, y + 2), (x + 3, y - 1)],
                    color(theme.text),
                );
            }
            if self.visible_focus && self.focus == Some(control) {
                focus_ring(&mut body, button, theme.focus);
            }
            self.body_hit(button, control);
            self.dump_body(
                [
                    "accessibility.size",
                    "accessibility.contrast",
                    "accessibility.motion",
                    "accessibility.transparency",
                ][index],
                button,
            );
        }
        canvas.blend_canvas(&body, self.sidebar, self.body_top);
        if let Some(index) = self.menu
            && let Some(hit) = self
                .hits
                .iter()
                .find(|hit| hit.control == Control::TextSize)
        {
            // Paint popup last so it occludes rows, and put its hit regions
            // after the normal controls in reverse hit-test order.
            let mut anchor = hit.rect;
            anchor.x -= self.sidebar;
            anchor.y -= self.body_top;
            self.draw_menu(canvas, text, theme, anchor, index, button_style);
        }
    }

    fn draw_menu(
        &mut self,
        canvas: &mut Canvas,
        text: &mut TextRenderer,
        theme: Theme,
        anchor: InputRect,
        selected: usize,
        style: TextStyle,
    ) {
        let x = self.sidebar + anchor.x;
        let height = anchor.height * TextSize::ALL.len() as i32;
        let below = self.body_top + anchor.y + anchor.height;
        let y = if below + height <= self.body_top + self.body_height {
            below
        } else {
            (self.body_top + anchor.y - height).max(self.body_top)
        };
        let menu = InputRect::new(x, y, anchor.width, height);
        round(canvas, menu, 7.0, theme.surface, theme.hairline);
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
            self.hits.push(Hit {
                rect,
                control: Control::SizeOption(size),
            });
        }
    }

    fn body_hit(&mut self, mut rect: InputRect, control: Control) {
        rect.x += self.sidebar;
        rect.y += self.body_top;
        self.hits.push(Hit { rect, control });
    }

    fn dump_body(&self, name: &str, mut rect: InputRect) {
        rect.x += self.sidebar;
        rect.y += self.body_top;
        dump(name, rect);
    }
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

fn reveal(current: i32, height: i32, rect: InputRect) -> i32 {
    let inset = FOCUS_OFFSET + FOCUS_WIDTH;
    if rect.y - inset < current {
        rect.y - inset
    } else if rect.y + rect.height + inset > current + height {
        rect.y + rect.height + inset - height
    } else {
        current
    }
}

fn color([r, g, b, a]: [u8; 4]) -> TextColor {
    TextColor::rgba(r, g, b, a)
}

fn round(canvas: &mut Canvas, rect: InputRect, radius: f32, fill: [u8; 4], line: [u8; 4]) {
    let (x, y, w, h) = (
        rect.x as f32,
        rect.y as f32,
        rect.width as f32,
        rect.height as f32,
    );
    canvas.fill_rounded_rect(x, y, w, h, radius, color(fill));
    canvas.stroke_rounded_rect(x, y, w, h, radius, color(line));
}

pub fn focus_ring(canvas: &mut Canvas, rect: InputRect, ink: [u8; 4]) {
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
