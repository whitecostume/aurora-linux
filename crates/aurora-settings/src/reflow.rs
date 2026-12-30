//! Scrollable settings pages at enlarged text sizes. Each column keeps its own
//! scroll position, and controls keep their identity when their geometry moves.
use std::borrow::Cow;

use aurora_common::{settings::TextSize, theme::Theme};
use aurora_text::{
    InputRect, TextColor, TextRenderer, TextStyle, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_MEDIUM,
    WEIGHT_TITLE,
};
use aurora_ui::scene::GpuPainter;

use crate::{
    Action, App, DisplayInfo, Language, Region, Tab, accessibility, display, display_tag,
    draw_check, draw_globe, draw_polyline, draw_search_icon, format_refresh,
    layout::{self, Rect},
    tr,
};
mod hardware;

mod appearance;
mod connections;
mod defaults;
mod devices;
mod personalization;
mod readouts;
pub use devices::device_key;

pub fn enabled(size: TextSize) -> bool {
    size != TextSize::Normal
}

// settings-accessibility.css: .nav, @media (max-width: 940px), .content.
const NAV_WIDTH: i32 = 224;
const COMPACT_NAV_WIDTH: i32 = 176;
const COMPACT_WIDTH: i32 = 940;
const SCROLL_GUTTER: i32 = 10;
const FOCUS_MARGIN: i32 = 6;

pub struct View {
    nav: Scroll,
    body: Scroll,
    list_offset: i32,
    pub reveal: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            nav: Scroll::default(),
            body: Scroll::default(),
            list_offset: 0,
            reveal: true,
        }
    }
}

#[derive(Default)]
struct Scroll {
    offset: i32,
    max: i32,
}

impl Scroll {
    fn move_by(&mut self, delta: i32) -> bool {
        let next = self.offset.saturating_add(delta).clamp(0, self.max);
        let changed = self.offset != next;
        self.offset = next;
        changed
    }

    fn fit(&mut self, extent: i32, height: i32, target: Option<Rect>) {
        self.max = (extent - height).max(0);
        if let Some(target) = target {
            let below = target.y + target.height + FOCUS_MARGIN - height;
            let above = target.y - FOCUS_MARGIN;
            self.offset = self.offset.max(below).min(above);
        }
        self.offset = self.offset.clamp(0, self.max);
    }

    fn thumb(&self, height: i32) -> Option<(i32, i32)> {
        if self.max <= 0 {
            return None;
        }
        let track = height - 12;
        let thumb = (track * height / (height + self.max)).max(12);
        Some((6 + (track - thumb) * self.offset / self.max, thumb))
    }
}

fn nav_width(width: i32, reference_accounts: bool) -> i32 {
    if width + 2 <= COMPACT_WIDTH {
        COMPACT_NAV_WIDTH
    } else if reference_accounts {
        layout::NAV_W
    } else {
        NAV_WIDTH
    }
}

impl View {
    pub fn reset_body(&mut self) {
        self.body = Scroll::default();
        self.reveal = true;
    }

    pub fn scroll_body(&mut self, delta: i32) -> bool {
        self.body.move_by(delta)
    }

    pub fn enter_detail(&mut self) {
        self.list_offset = self.body.offset;
        self.reset_body();
    }

    pub fn leave_detail(&mut self) {
        self.body.offset = self.list_offset;
        self.reveal = true;
    }

    pub fn fit_standard_nav(&mut self, extent: i32, height: i32, target: Option<Region>) -> i32 {
        let target = target.map(|region| {
            rect(
                region.x as i32,
                region.y as i32,
                region.width as i32,
                region.height as i32,
            )
        });
        let reveal = std::mem::take(&mut self.reveal);
        self.nav.fit(extent, height, target.filter(|_| reveal));
        self.nav.offset
    }

    pub fn scroll_standard_nav(&mut self, delta: i32) -> bool {
        self.nav.move_by(delta)
    }

    pub fn scroll(&mut self, x: f64, width: i32, reference_accounts: bool, delta: i32) -> bool {
        if x < f64::from(nav_width(width, reference_accounts)) {
            self.nav.move_by(delta)
        } else {
            self.scroll_body(delta)
        }
    }
}

struct Column {
    canvas: GpuPainter,
    canvas_y: i32,
    controls: Vec<(Rect, Action)>,
    width: i32,
    extent: i32,
}

impl Column {
    fn new(width: i32, height: i32) -> Self {
        Self {
            canvas: GpuPainter::new(width, height),
            canvas_y: 0,
            controls: Vec::new(),
            width,
            extent: 0,
        }
    }

    fn control(&mut self, rect: Rect, action: Action) {
        self.controls.push((rect, action));
    }

    fn bounds(&self, action: &Action) -> Option<Rect> {
        self.controls
            .iter()
            .find_map(|(rect, control)| (control == action).then_some(*rect))
    }

    fn clip_to_viewport(&mut self, offset: i32, height: i32) {
        // Long lists paint after scrolling is known. Carry the heading into
        // the viewport while retaining document coordinates for the controls.
        let mut viewport = GpuPainter::new(self.width, height);
        let prev = std::mem::replace(&mut self.canvas, GpuPainter::new(1, 1));
        viewport.draw_sub_painter(prev, 0, -offset);
        self.canvas = viewport;
        self.canvas_y = offset;
    }

    fn display(self, frame: &mut Frame<'_>, scroll: &Scroll, divider: TextColor) {
        frame
            .canvas
            .draw_sub_painter(self.canvas, frame.x, self.canvas_y - scroll.offset);
        if let Some((top, height)) = scroll.thumb(frame.height) {
            frame.canvas.fill_rounded_rect(
                (frame.x + self.width - 6) as f32,
                top as f32,
                5.0,
                height as f32,
                3.0,
                divider,
            );
        }
        for (mut rect, action) in self.controls {
            rect.x += frame.x;
            rect.y -= scroll.offset;
            frame.regions.push((Region::from(rect), action));
        }
    }
}

struct Frame<'a> {
    canvas: &'a mut GpuPainter,
    regions: &'a mut Vec<(Region, Action)>,
    x: i32,
    height: i32,
}

fn color(rgba: [u8; 4]) -> TextColor {
    let [r, g, b, a] = rgba;
    TextColor::rgba(r, g, b, a)
}

fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn fill(canvas: &mut GpuPainter, rect: Rect, radius: f32, paint: TextColor) {
    canvas.fill_rounded_rect(
        rect.x as f32,
        rect.y as f32,
        rect.width as f32,
        rect.height as f32,
        radius,
        paint,
    );
}

fn stroke(canvas: &mut GpuPainter, rect: Rect, radius: f32, paint: TextColor) {
    canvas.stroke_rounded_rect(
        rect.x as f32,
        rect.y as f32,
        rect.width as f32,
        rect.height as f32,
        radius,
        paint,
    );
}

fn ring(canvas: &mut GpuPainter, rect: Rect, theme: &Theme) {
    accessibility::focus_ring(
        canvas,
        InputRect::new(rect.x, rect.y, rect.width, rect.height),
        theme.focus,
    );
}

pub(crate) struct Paint<'a> {
    pub(crate) switches: &'a mut aurora_ui::Switches<Action>,
    pub(crate) text: &'a mut TextRenderer,
    pub(crate) theme: &'a Theme,
    pub(crate) scale: f32,
}

impl Paint<'_> {
    fn px(&self, base: i32) -> i32 {
        (base as f32 * self.scale).round() as i32
    }

    fn style(&self, size: f32, line: f32) -> TextStyle {
        TextStyle::new(size * self.scale, line * self.scale, "Inter")
    }

    fn text(
        &mut self,
        col: &mut Column,
        value: &str,
        at: Rect,
        style: TextStyle,
        ink: [u8; 4],
    ) -> i32 {
        // Muted labels in the enlarged layout carry information such as
        // the mode, language code and operation outcome.
        let ink = if ink == self.theme.text_3 {
            self.theme.text_2
        } else {
            ink
        };
        col.canvas.draw_styled_h(
            self.text,
            value,
            at.x,
            at.y,
            at.width.max(1) as f32,
            style,
            color(ink),
        )
    }

    fn center(&mut self, col: &mut Column, value: &str, at: Rect, style: TextStyle, ink: [u8; 4]) {
        let width = self.text.measure_styled(value, style).ceil() as i32;
        self.text(
            col,
            value,
            rect(
                at.x + (at.width - width) / 2,
                at.y + (at.height - style.line_height.ceil() as i32) / 2,
                width + 2,
                0,
            ),
            style,
            ink,
        );
    }

    fn card(&self, col: &mut Column, bounds: Rect, radius: f32) {
        fill(&mut col.canvas, bounds, radius, color(self.theme.card()));
        stroke(&mut col.canvas, bounds, radius, color(self.theme.hairline));
    }

    fn card_header(&mut self, col: &mut Column, bounds: Rect, title: &str, note: &str) {
        let style = self.style(8.5, 12.0);
        let note_width = self.text.measure_styled(note, style).ceil() as i32 + 1;
        self.text(
            col,
            title,
            rect(
                bounds.x,
                bounds.y,
                bounds.width - note_width - self.px(8),
                0,
            ),
            self.style(11.5, 16.0).weight(WEIGHT_TITLE),
            self.theme.text,
        );
        self.text(
            col,
            note,
            rect(
                bounds.x + bounds.width - note_width,
                bounds.y + self.px(3),
                note_width,
                0,
            ),
            style,
            self.theme.text_3,
        );
    }

    fn nav(
        &mut self,
        col: &mut Column,
        current: Tab,
        query: &mut aurora_text::TextInput,
        focused: bool,
        ime: &aurora_ui::ime::TextInputSession,
    ) {
        let mut y = layout::NAV_PAD_Y;
        let x = layout::NAV_PAD_X;
        let reference_accounts =
            matches!(current, Tab::Accounts | Tab::Pointer | Tab::Keyboard) && self.scale == 1.0;
        let width = col.width
            - 2 * x
            - if reference_accounts || matches!(current, Tab::InputMethod | Tab::Wallpaper) {
                1
            } else {
                SCROLL_GUTTER
            };
        let search = rect(x, y, width, self.px(layout::SEARCH_H));
        self.card(col, search, layout::SEARCH_RADIUS);
        draw_search_icon(
            &mut col.canvas,
            x + 9,
            y + (search.height - 12) / 2,
            color(self.theme.text_3),
        );
        let style = self.style(10.0, 14.0);
        let line_h = self.px(14);
        let text_box = rect(x + 28, y + (search.height - line_h) / 2, width - 37, line_h);
        if focused || !query.is_empty() || ime.has_preedit() {
            let input_style = aurora_text::InputStyle {
                font_size: style.font_size,
                line_height: style.line_height,
                family: "Inter",
                text: color(self.theme.text),
                placeholder: color(self.theme.text_3),
                background: TextColor::rgba(0, 0, 0, 0),
                border: TextColor::rgba(0, 0, 0, 0),
                accent: color(self.theme.accent),
                radius: 0.0,
                padding: 0.0,
            };
            ime.draw_field_gpu(
                &mut col.canvas,
                self.text,
                query,
                InputRect::new(text_box.x, text_box.y, text_box.width, text_box.height),
                &input_style,
                focused,
                focused,
                &tr::t(tr::Key::NavSearch),
            );
        } else {
            self.text(
                col,
                &tr::t(tr::Key::NavSearch),
                rect(text_box.x, text_box.y, text_box.width, 0),
                style,
                self.theme.text_3,
            );
        }
        col.control(search, Action::NavFocus);
        y += search.height + 11;

        let shown = layout::filter(query.text());
        if shown.is_empty() {
            y += self.text(
                col,
                &tr::t(tr::Key::NavNoMatches),
                rect(x + 8, y + 8, width - 16, 0),
                self.style(9.5, 13.0),
                self.theme.text_2,
            ) + 8;
        }
        for row in layout::nav_rows(&shown) {
            let page = &layout::PAGES[row.page];
            if row.heading.is_some() {
                self.text(
                    col,
                    &aurora_i18n::group_label(page.info.group),
                    rect(x + 8, y + 9, width - 16, 0),
                    self.style(8.5, 12.0).weight(WEIGHT_TITLE).tracking(0.11),
                    self.theme.text_3,
                );
                y += 13 + self.px(12);
            }
            let item_width = if reference_accounts {
                // At 100%, settings.html uses intrinsic-width navigation
                // items. The enlarged layout makes the whole row a target.
                let style = self.style(10.5, 14.0).weight(WEIGHT_LABEL);
                let label = aurora_i18n::page_label(page.info.id);
                (2 * layout::ITEM_PAD_X
                    + layout::ITEM_ICON
                    + layout::ITEM_GAP
                    + self.text.measure_styled(&label, style).ceil() as i32)
                    .min(width)
            } else {
                width
            };
            let bounds = rect(x, y, item_width, self.px(layout::ITEM_H));
            let active = layout::nav_tab(current) == page.tab;
            if active {
                fill(
                    &mut col.canvas,
                    bounds,
                    layout::ITEM_RADIUS,
                    color(self.theme.accent_soft),
                );
            }
            let ink = if active {
                self.theme.focus
            } else {
                self.theme.text_2
            };
            crate::draw_nav_icon(
                &mut col.canvas,
                page.tab,
                x + 8,
                y + (bounds.height - 14) / 2,
                color(ink),
            );
            let weight = if active { WEIGHT_LABEL } else { WEIGHT_BODY };
            self.text(
                col,
                &aurora_i18n::page_label(page.info.id),
                rect(x + 31, y + (bounds.height - self.px(14)) / 2, width - 39, 0),
                self.style(10.5, 14.0).weight(weight),
                ink,
            );
            col.control(bounds, Action::Tab(page.tab));
            y += bounds.height;
        }
        col.extent = y + layout::NAV_PAD_Y;
    }

    fn heading(
        &mut self,
        col: &mut Column,
        page: Tab,
        width: i32,
        x: i32,
        text_size: TextSize,
        output_scale: f32,
    ) -> Rect {
        let page_id = layout::page_id_for(page);
        let mut y = self.px(layout::CONTENT_PAD_Y);
        let (title, subtitle) = if page == Tab::About {
            (
                tr::t(tr::Key::AboutUnifiedTitle),
                tr::t(tr::Key::AboutUnifiedSubtitle),
            )
        } else if page_id == aurora_common::pages::PageId::Language {
            (tr::page_title(page_id), tr::t(tr::Key::LanguageSubtitle))
        } else {
            (tr::page_title(page_id), tr::page_subtitle(page_id))
        };
        y += self.text(
            col,
            &title,
            rect(x, y, width, 0),
            self.style(23.0, 34.0).weight(WEIGHT_TITLE).tracking(-0.01),
            self.theme.text,
        ) + self.px(4);
        y += self.text(
            col,
            &subtitle,
            rect(x, y, width, 0),
            self.style(10.0, 15.0),
            self.theme.text_3,
        ) + self.px(16);
        let sub_tabs = layout::sub_tabs(page);
        if !sub_tabs.is_empty() {
            let (mut node, controls, _) = crate::about_view::build_sub_tabs(
                sub_tabs,
                page,
                self.theme,
                self.text,
                rect(0, self.px(layout::CONTENT_PAD_Y) + 4, width, 0),
                text_size,
                output_scale,
            );
            let bar_w = controls.last().map_or(0, |(r, _)| r.x + r.width + 4);
            let shift_x = x + (width - bar_w).max(0);
            node.bounds.left += shift_x;
            node.bounds.right += shift_x;
            col.canvas.push_node(node);
            for (mut r, act) in controls {
                r.x += shift_x;
                col.control(r, act);
            }
        }
        rect(x, y, width, 0)
    }

    fn language(
        &mut self,
        col: &mut Column,
        mut bounds: Rect,
        current: Language,
        hover: Option<usize>,
    ) {
        // .lang-list / .lang-row, including the fixed 1 px row gap.
        let pad_x = self.px(layout::LANG_CARD_PAD_X) + 1;
        let pad_y = self.px(layout::LANG_CARD_PAD_Y) + 1;
        let row_h = self.px(layout::LANG_ROW_H);
        let gap = layout::LANG_LIST_GAP;
        let head_h = self.px(16) + self.px(8) + layout::LANG_LIST_MARGIN;
        bounds.height = 2 * pad_y + head_h + (row_h + gap) * Language::ALL.len() as i32 - gap;
        self.card(col, bounds, layout::LANG_CARD_RADIUS);
        let x = bounds.x + pad_x;
        let width = bounds.width - 2 * pad_x;
        self.card_header(
            col,
            rect(x, bounds.y + pad_y, width, 0),
            &tr::t(tr::Key::LanguageCardTitle),
            &tr::t(tr::Key::LanguageCardSummary),
        );
        let name_style = self.style(11.0, 16.0).weight(WEIGHT_LABEL);
        let code_style = TextStyle::new(8.5 * self.scale, 12.0 * self.scale, "JetBrains Mono");
        let tag_style = self.style(8.0, 11.0);
        let row_pad = self.px(layout::LANG_ROW_PAD_X) + 1;
        let tick = self.px(layout::LANG_TICK);
        for (index, language) in Language::ALL.into_iter().enumerate() {
            let y = bounds.y + pad_y + head_h + index as i32 * (row_h + gap);
            let row = rect(x, y, width, row_h);
            let selected = language == current;
            if selected || hover == Some(index) {
                let (fill_color, edge) = if selected {
                    (self.theme.accent_soft, self.theme.accent)
                } else {
                    (self.theme.card_hover(), self.theme.hairline)
                };
                fill(
                    &mut col.canvas,
                    row,
                    layout::LANG_ROW_RADIUS,
                    color(fill_color),
                );
                stroke(&mut col.canvas, row, layout::LANG_ROW_RADIUS, color(edge));
            }
            let label = language.label();
            let name_width = self.text.measure_styled(label, name_style).ceil() as i32 + 2;
            self.text(
                col,
                label,
                rect(x + row_pad, y + (row_h - self.px(16)) / 2, name_width, 0),
                name_style,
                self.theme.text,
            );
            let code_x = x + row_pad + name_width + self.px(layout::LANG_ROW_GAP);
            self.text(
                col,
                display_tag(language),
                rect(code_x, y + (row_h - self.px(12)) / 2, self.px(55), 0),
                code_style,
                self.theme.text_3,
            );
            let tick_x = x + width - row_pad - tick;
            if index == 0 {
                let label = tr::t(tr::Key::DefaultTag);
                let label_width = self.text.measure_styled(&label, tag_style).ceil() as i32 + 2;
                self.text(
                    col,
                    &label,
                    rect(
                        tick_x - label_width - 8,
                        y + (row_h - self.px(11)) / 2,
                        label_width,
                        0,
                    ),
                    tag_style,
                    self.theme.text_3,
                );
            }
            if selected {
                draw_check(
                    &mut col.canvas,
                    tick_x,
                    y + (row_h - tick) / 2,
                    tick,
                    color(self.theme.accent),
                );
            }
            col.control(row, Action::Language(language));
        }
        let y = bounds.y + bounds.height + self.px(layout::LANG_HINT_MARGIN);
        let hint = tr::t(tr::Key::LanguageHint)
            .replace('`', "")
            .replace("**", "");
        let style = self.style(8.5, 13.0);
        let hint_pad = self.px(layout::LANG_HINT_PAD_X) + 1;
        let hint_y = self.px(layout::LANG_HINT_PAD_Y) + 1;
        let inset = hint_pad + layout::LANG_HINT_ICON + layout::LANG_HINT_GAP;
        let width = bounds.width - inset - hint_pad;
        let height = self.text.measure_wrapped_styled(&hint, style, width as f32) + 2 * hint_y;
        self.card(
            col,
            rect(bounds.x, y, bounds.width, height),
            layout::LANG_HINT_RADIUS,
        );
        draw_globe(
            &mut col.canvas,
            bounds.x + hint_pad,
            y + hint_y + 2,
            layout::LANG_HINT_ICON,
            color(self.theme.info),
        );
        self.text(
            col,
            &hint,
            rect(bounds.x + inset, y + hint_y, width, 0),
            style,
            self.theme.text_3,
        );
        col.extent = y + height + self.px(layout::CONTENT_PAD_Y);
    }
}

struct Card {
    outer: Rect,
    inner: Rect,
    title_y: i32,
    pad_y: i32,
}

impl Card {
    fn new(paint: &Paint<'_>, bounds: Rect) -> Self {
        // .card and .card-h keep the shared border, scaled padding and title.
        let pad_x = paint.px(16) + 1;
        let pad_y = paint.px(14) + 1;
        let title_y = bounds.y + pad_y;
        Self {
            outer: bounds,
            inner: rect(
                bounds.x + pad_x,
                title_y + paint.px(16) + paint.px(8),
                bounds.width - 2 * pad_x,
                0,
            ),
            title_y,
            pad_y,
        }
    }

    fn finish(&mut self, height: i32) {
        self.outer.height = self.inner.y - self.outer.y + height + self.pad_y;
    }

    fn header(&self) -> Rect {
        rect(self.inner.x, self.title_y, self.inner.width, 0)
    }

    fn next(&self, gap: i32) -> Rect {
        rect(
            self.outer.x,
            self.outer.y + self.outer.height + gap,
            self.outer.width,
            0,
        )
    }
}

struct Row {
    label: Cow<'static, str>,
    detail: Cow<'static, str>,
    width: i32,
    label_h: i32,
    detail_h: i32,
    height: i32,
}

impl Row {
    fn new(paint: &mut Paint<'_>, width: i32, label: tr::Key, detail: tr::Key) -> Self {
        Self::with_text(paint, width, tr::t(label).into(), tr::t(detail).into())
    }

    fn with_text(
        paint: &mut Paint<'_>,
        width: i32,
        label: Cow<'static, str>,
        detail: Cow<'static, str>,
    ) -> Self {
        // .row and .row .txt. Measure wraps before reserving the control column.
        let label_style = paint.style(10.5, 14.0).weight(WEIGHT_LABEL);
        let detail_style = paint.style(8.5, 12.0);
        let label_h = paint
            .text
            .measure_wrapped_styled(&label, label_style, width as f32);
        let detail_h = paint
            .text
            .measure_wrapped_styled(&detail, detail_style, width as f32);
        Self {
            label,
            detail,
            width,
            label_h,
            detail_h,
            height: paint
                .px(layout::ROW_H)
                .max(label_h + detail_h + 1 + 2 * paint.px(6)),
        }
    }

    fn draw(&self, paint: &mut Paint<'_>, col: &mut Column, at: Rect, rule: bool) {
        if rule {
            col.canvas
                .fill_rect(at.x, at.y, at.width, 1, color(paint.theme.hairline));
        }
        let y = at.y + (self.height - self.label_h - self.detail_h) / 2;
        paint.text(
            col,
            &self.label,
            rect(at.x, y, self.width, 0),
            paint.style(10.5, 14.0).weight(WEIGHT_LABEL),
            paint.theme.text,
        );
        paint.text(
            col,
            &self.detail,
            rect(at.x, y + self.label_h + 1, self.width, 0),
            paint.style(8.5, 12.0),
            paint.theme.text_2,
        );
    }
}

struct Display<'a> {
    fullscreen_vrr: bool,
    output: Option<&'a DisplayInfo>,
    menu: &'a display::ResolutionMenu,
    pending_scale: Option<f64>,
    status: &'a str,
    failed: bool,
}

impl Paint<'_> {
    fn monitor(&mut self, col: &mut Column, at: Rect, mode: Option<(i32, i32, i32)>) {
        // .monitor, .screenbox and .stand retain their own pixel geometry.
        let base = self.theme.surface;
        let tint = self.theme.info;
        let accent = self.theme.accent;
        let wash = |c: [u8; 4], amount: f32| {
            let channel = |i: usize| {
                (f32::from(base[i]) * (1. - amount) + f32::from(c[i]) * amount).round() as u8
            };
            TextColor::rgb(channel(0), channel(1), channel(2))
        };
        col.canvas.fill_linear_gradient_css(
            at.into(),
            10.,
            0.6,
            [(0., wash(tint, 0.18)), (1., wash(accent, 0.08))],
        );
        stroke(&mut col.canvas, at, 10.0, color(self.theme.hairline));
        let screen_w = 230.min(at.width - 32).max(20);
        let screen = rect(at.x + (at.width - screen_w) / 2, at.y + 14, screen_w, 112);
        fill(
            &mut col.canvas,
            screen,
            6.0,
            color(Theme::from(&aurora_common::settings::Settings::default()).sidebar),
        );
        stroke(
            &mut col.canvas,
            screen,
            6.0,
            TextColor::rgba(255, 255, 255, 46),
        );
        fill(
            &mut col.canvas,
            rect(screen.x + 8, screen.y + 8, screen.width - 16, 6),
            3.0,
            TextColor::rgba(255, 255, 255, 30),
        );
        fill(
            &mut col.canvas,
            rect(at.x + (at.width - 70) / 2, at.y + at.height - 13, 70, 5),
            3.0,
            TextColor::rgba(255, 255, 255, 50),
        );
        if let Some((w, h, _)) = mode {
            let style = TextStyle::new(9.0 * self.scale, 13.0 * self.scale, "JetBrains Mono");
            self.center(
                col,
                &format!("{w} × {h}"),
                screen,
                style,
                [255, 255, 255, 152],
            );
        }
    }

    fn display_body(&mut self, col: &mut Column, mut card: Rect, display: &Display<'_>) {
        let mode = display.output.and_then(|output| output.mode);
        let count = display
            .output
            .map_or(0, |output| output.available_modes.len());
        let mode_detail = match mode {
            _ if display.menu.failed => tr::t(tr::Key::ResolutionFailed).to_string(),
            Some(_) if count < 2 => tr::t(tr::Key::ResolutionUnavailable).to_string(),
            Some((w, h, refresh)) => tr::three(tr::Key::CurrentMode, w, h, format_refresh(refresh)),
            None => tr::t(tr::Key::NoMode).to_string(),
        };
        let mode_label = mode.map_or_else(
            || tr::t(tr::Key::Unavailable).to_string(),
            |(w, h, refresh)| display::mode_label(w, h, refresh),
        );
        let scale = display.output.map_or(1.0, |output| output.scale);
        let output_name = display
            .output
            .map_or_else(|| tr::t(tr::Key::NoOutputs), |output| output.name.clone());
        let scale_detail = tr::t(tr::Key::ScaleDetail);
        let orientation_detail = tr::t(tr::Key::OrientationDetail);
        let vrr_detail = tr::t(tr::Key::FullscreenVrrDetail);
        let hdr_detail = tr::t(tr::Key::HdrDetail);
        let rows = [
            (tr::t(tr::Key::Resolution), mode_detail.as_str(), mode_label),
            (
                tr::t(tr::Key::Scale),
                scale_detail.as_str(),
                format!("{:.0}%", scale * 100.0),
            ),
            (
                tr::t(tr::Key::Orientation),
                orientation_detail.as_str(),
                tr::t(tr::Key::Landscape),
            ),
            (
                tr::t(tr::Key::FullscreenVrr),
                vrr_detail.as_str(),
                String::new(),
            ),
            (
                "HDR".to_string(),
                hdr_detail.as_str(),
                tr::t(tr::Key::Unavailable),
            ),
        ];
        let pad_x = self.px(16) + 1;
        let pad_y = self.px(14) + 1;
        let head_h = self.px(16) + self.px(8);
        let x = card.x + pad_x;
        let width = card.width - 2 * pad_x;
        let preview = rect(x, card.y + pad_y + head_h, width, crate::MONITOR_H);
        let start = preview.y + preview.height + self.px(8);
        let label_style = self.style(10.5, 14.0).weight(WEIGHT_LABEL);
        let detail_style = self.style(8.5, 12.0);
        let sizes: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(index, (label, detail, _))| {
                let control_width = self.px(if index == 0 {
                    display::TRIGGER_WIDTH
                } else {
                    96
                });
                let text_width = (width - control_width - self.px(12)).max(1);
                let label_h =
                    self.text
                        .measure_wrapped_styled(label, label_style, text_width as f32);
                let detail_h =
                    self.text
                        .measure_wrapped_styled(detail, detail_style, text_width as f32);
                let height = self
                    .px(layout::ROW_H)
                    .max(label_h + detail_h + 1 + 2 * self.px(6));
                (height, control_width, text_width, label_h, detail_h)
            })
            .collect();
        card.height = start - card.y + sizes.iter().map(|size| size.0).sum::<i32>() + pad_y;
        self.card(col, card, layout::CARD_RADIUS);
        self.card_header(
            col,
            rect(x, card.y + pad_y, width, 0),
            &tr::t(tr::Key::Displays),
            &output_name,
        );
        self.monitor(col, preview, mode);

        let mut y = start;
        for (index, ((label, detail, value), (height, control_w, text_w, label_h, detail_h))) in
            rows.iter().zip(sizes).enumerate()
        {
            col.canvas
                .fill_rect(x, y, width, 1, color(self.theme.hairline));
            let top = y + (height - label_h - detail_h - 1) / 2;
            let title_ink = if index == 4 {
                self.theme.text_3
            } else {
                self.theme.text
            };
            let detail_ink = if index == 0 && display.menu.failed {
                self.theme.danger
            } else {
                self.theme.text_3
            };
            self.text(col, label, rect(x, top, text_w, 0), label_style, title_ink);
            self.text(
                col,
                detail,
                rect(x, top + label_h + 1, text_w, 0),
                detail_style,
                detail_ink,
            );
            let control_h = self.px(26);
            let control = rect(
                x + width - control_w,
                y + (height - control_h) / 2,
                control_w,
                control_h,
            );
            if index == 3 {
                let (w, h) = self.toggle_size();
                let at = rect(control.x + control.width - w, y + (height - h) / 2, w, h);
                let action = Action::ToggleFullscreenVrr;
                self.appearance_toggle(&mut col.canvas, at, display.fullscreen_vrr, Some(&action));
                col.control(at, action);
            } else if index == 4 {
                let style = self.style(8.0, 11.0).weight(WEIGHT_LABEL);
                self.center(col, value, control, style, self.theme.text_3);
            } else {
                self.card(col, control, 6.0);
                let style = self.style(9.0, 13.0);
                self.text(
                    col,
                    value,
                    rect(
                        control.x + 8,
                        control.y + (control.height - self.px(13)) / 2,
                        control.width - 24,
                        0,
                    ),
                    style,
                    self.theme.text_2,
                );
                let arrow_x = control.x + control.width - 14;
                let arrow_y = control.y + control.height / 2;
                draw_polyline(
                    &mut col.canvas,
                    &[
                        (arrow_x - 3, arrow_y - 1),
                        (arrow_x, arrow_y + 2),
                        (arrow_x + 3, arrow_y - 1),
                    ],
                    color(self.theme.text_3),
                );
                if index == 0 && count > 1 {
                    col.control(control, Action::ToggleResolution);
                }
            }
            y += height;
        }
        let y = card.y + card.height + self.px(16);
        self.scale_card(col, rect(card.x, y, card.width, 0), display, scale);
    }

    fn scale_card(&mut self, col: &mut Column, mut card: Rect, display: &Display<'_>, scale: f64) {
        // .scale-presets stays grouped. .scale-apply wraps below it as needed.
        let pad_x = self.px(16) + 1;
        let pad_y = self.px(14) + 1;
        let x = card.x + pad_x;
        let y = card.y + pad_y + self.px(16) + self.px(8);
        let width = card.width - 2 * pad_x;
        let gap = self.px(10);
        let height = self.px(32);
        let preset_w = self.px(64);
        let apply_w = self.px(96);
        let group_width = 4 * preset_w + 3 * gap;
        let per_row = ((width + gap) / (preset_w + gap)).clamp(1, 4);
        let apply = if group_width + gap + apply_w <= width {
            rect(x + group_width + gap, y, apply_w, height)
        } else {
            rect(x, y + (3 / per_row + 1) * (height + gap), apply_w, height)
        };
        let status_y = apply.y + height + self.px(6);
        let status = if display.status.is_empty() {
            tr::t(tr::Key::ApplyToPrimary)
        } else {
            display.status.to_string()
        };
        let status_style = self.style(8.5, 12.0);
        let status_h = self
            .text
            .measure_wrapped_styled(&status, status_style, width as f32);
        card.height = status_y - card.y + status_h + pad_y;
        self.card(col, card, layout::CARD_RADIUS);
        self.text(
            col,
            &tr::t(tr::Key::Scale),
            rect(x, card.y + pad_y, width, 0),
            self.style(11.5, 16.0).weight(WEIGHT_TITLE),
            self.theme.text,
        );
        let active_scale = display.pending_scale.unwrap_or(scale);
        let style = self.style(12.0, 16.0).weight(WEIGHT_MEDIUM);
        for (index, preset) in [1.0_f64, 1.25, 1.5, 2.0].into_iter().enumerate() {
            let index = index as i32;
            let bounds = rect(
                x + index % per_row * (preset_w + gap),
                y + index / per_row * (height + gap),
                preset_w,
                height,
            );
            let selected = (preset - active_scale).abs() < 0.001;
            let (fill_color, edge) = if selected {
                (self.theme.accent_soft, self.theme.focus)
            } else {
                (self.theme.card_hover(), self.theme.hairline)
            };
            fill(&mut col.canvas, bounds, 8.0, color(fill_color));
            stroke(&mut col.canvas, bounds, 8.0, color(edge));
            self.center(col, &format!("{preset}x"), bounds, style, self.theme.text);
            col.control(bounds, Action::SelectScale(preset));
        }
        fill(&mut col.canvas, apply, 8.0, color(self.theme.accent));
        self.center(
            col,
            &tr::t(tr::Key::Apply),
            apply,
            style,
            self.theme.on_accent,
        );
        col.control(apply, Action::ApplyScale);
        let ink = if display.failed {
            self.theme.danger
        } else {
            self.theme.text_3
        };
        self.text(col, &status, rect(x, status_y, width, 0), status_style, ink);
        col.extent = card.y + card.height + self.px(layout::CONTENT_PAD_Y);
    }
}

impl App {
    pub(super) fn reflow_canvas(
        &mut self,
        width: i32,
        height: i32,
        theme: &Theme,
        ime: &aurora_ui::ime::TextInputSession,
    ) -> GpuPainter {
        if self.tab == Tab::Defaults {
            self.load_defaults();
        }
        if self.tab == Tab::Network {
            self.network.refresh_if_due();
        }
        if self.tab == Tab::Bluetooth {
            self.bluetooth.refresh_if_due();
        }
        let scale = self.settings.text_size.factor();
        let mut paint = Paint {
            switches: &mut self.switches,
            text: &mut self.text,
            theme,
            scale,
        };
        let reference_accounts =
            matches!(self.tab, Tab::Accounts | Tab::Pointer | Tab::Keyboard) && scale == 1.0;
        let nav_w = nav_width(width, reference_accounts);
        let body_w = (width - nav_w).max(1);
        let side_pad = paint.px(if width + 2 <= COMPACT_WIDTH {
            18
        } else {
            layout::CONTENT_PAD_X
        });
        let display = Display {
            fullscreen_vrr: self.settings.fullscreen_vrr,
            output: self.outputs.first(),
            menu: &self.resolution,
            pending_scale: self.pending_scale,
            status: &self.display_status,
            failed: self.display_failed,
        };
        let mut nav = Column::new(nav_w, paint.px(720));
        let mut body = Column::new(
            body_w,
            if matches!(
                self.tab,
                Tab::Accounts
                    | Tab::Bluetooth
                    | Tab::Defaults
                    | Tab::Network
                    | Tab::Permissions
                    | Tab::Updates
            ) {
                height
            } else {
                let sound_rows = if self.tab == Tab::Sound {
                    self.sound.cards().len() as i32
                } else {
                    0
                };
                let hardware_rows = if crate::hardware::is_tab(self.tab) {
                    self.hardware.row_count()
                } else {
                    0
                };
                paint.px(900 + sound_rows * layout::ROW_H + hardware_rows * 100)
            },
        );
        paint.nav(
            &mut nav,
            self.tab,
            &mut self.nav_query,
            self.nav_focused,
            ime,
        );
        let gutter = if reference_accounts || self.tab == Tab::InputMethod {
            0
        } else {
            SCROLL_GUTTER
        };
        let body_width = (body_w - 2 * side_pad - gutter).max(1);
        let bounds = if matches!(self.tab, Tab::Accounts | Tab::Wallpaper) {
            let top_y = paint.px(layout::CONTENT_PAD_Y);
            let sub_tabs = layout::sub_tabs(self.tab);
            if !sub_tabs.is_empty() {
                let (mut node, controls, _) = crate::about_view::build_sub_tabs(
                    sub_tabs,
                    self.tab,
                    theme,
                    paint.text,
                    rect(0, top_y + 4, body_width, 0),
                    self.settings.text_size,
                    self.output_scale,
                );
                let bar_w = controls.last().map_or(0, |(r, _)| r.x + r.width + 4);
                let shift_x = side_pad + (body_width - bar_w).max(0);
                node.bounds.left += shift_x;
                node.bounds.right += shift_x;
                body.canvas.push_node(node);
                for (mut r, act) in controls {
                    r.x += shift_x;
                    body.control(r, act);
                }
            }
            rect(side_pad, top_y, body_width, 0)
        } else {
            paint.heading(
                &mut body,
                self.tab,
                body_width,
                side_pad,
                self.settings.text_size,
                self.output_scale,
            )
        };
        let accounts = (self.tab == Tab::Accounts).then(|| {
            let page = crate::account_view::Page::new(
                &self.accounts,
                paint.text,
                bounds,
                scale,
                &self.settings,
            );
            body.extent = page.extent;
            for (rect, control) in page.controls() {
                body.control(rect, Action::Account(control));
            }
            page
        });
        let defaults = (self.tab == Tab::Defaults).then(|| {
            let rows = self
                .defaults
                .as_ref()
                .map_or(&[][..], |(_, rows)| rows.as_slice());
            defaults::DefaultsPage::new(
                &mut paint,
                &mut body,
                bounds,
                rows,
                self.defaults_open,
                &self.defaults_status,
            )
        });
        let connections = match self.tab {
            Tab::Bluetooth => Some(connections::ConnectionPage::bluetooth(
                &mut paint,
                &mut body,
                bounds,
                &self.bluetooth,
            )),
            Tab::Network => Some(connections::ConnectionPage::network(
                &mut paint,
                &mut body,
                bounds,
                &self.network,
            )),
            _ => None,
        };
        let system = match self.tab {
            Tab::Updates => Some(connections::SystemPage::updates(
                &mut paint,
                &mut body,
                bounds,
                &self.update,
            )),
            _ => None,
        };
        let accessibility_layout = (self.tab == Tab::Accessibility).then(|| {
            let layout =
                accessibility::draw(&mut body.canvas, paint.text, &self.settings, theme, bounds);
            body.extent = layout.extent;
            for (at, control) in &layout.controls {
                body.control(
                    rect(at.x, at.y, at.width, at.height),
                    Action::Accessibility(*control),
                );
            }
            layout
        });
        let mut about_dump_rects: Vec<(String, aurora_scene::Rect)> = Vec::new();
        match self.tab {
            Tab::About => match self.about_subpage {
                crate::AboutSubpage::Overview => {
                    let device_name = crate::about_view::resolve_device_name(
                        self.settings.device_name.as_deref(),
                    );
                    let copied = self
                        .about_copied_until
                        .is_some_and(|until| std::time::Instant::now() < until);
                    let data = crate::about_view::AboutData {
                        device_name: &device_name,
                        renaming: self.about_renaming,
                        machine: &self.machine,
                        display: self.outputs.first(),
                        update: &self.update,
                        storage: &self.about_storage,
                        advanced_open: self.about_advanced_open,
                        copied,
                        compact: width + 2 <= COMPACT_WIDTH,
                        text_size: self.settings.text_size,
                        output_scale: self.output_scale,
                    };
                    let about = crate::about_view::build_overview(&data, theme, paint.text, bounds);
                    body.canvas.push_node(about.node);
                    if let Some(field) = about.rename_field {
                        crate::about_view::paint_rename_input(
                            &mut body.canvas,
                            paint.text,
                            &mut self.about_rename_input,
                            ime,
                            field,
                            theme,
                            self.settings.text_size,
                        );
                    }
                    for (r, act) in about.controls {
                        body.control(r, act);
                    }
                    body.extent = bounds.y + about.height + paint.px(layout::CONTENT_PAD_Y);
                    about_dump_rects = about.dump_rects;
                }
                crate::AboutSubpage::Licenses => {
                    let lic = crate::about_view::build_licenses(
                        theme,
                        paint.text,
                        bounds,
                        self.settings.text_size,
                        self.output_scale,
                    );
                    body.canvas.push_node(lic.node);
                    for (r, act) in lic.controls {
                        body.control(r, act);
                    }
                    body.extent = bounds.y + lic.height + paint.px(layout::CONTENT_PAD_Y);
                }
                crate::AboutSubpage::Drivers | crate::AboutSubpage::Storage => {
                    let back_label = tr::t(tr::Key::AboutBackOverview);
                    let style = paint.style(9.5, 14.0);
                    let back_w = paint.text.measure_styled(&back_label, style).ceil() as i32
                        + 2 * (paint.px(10) + 1);
                    let back_h = paint.px(26);
                    let back_btn = rect(bounds.x, bounds.y, back_w, back_h);
                    fill(&mut body.canvas, back_btn, 7.0, color(theme.card()));
                    stroke(&mut body.canvas, back_btn, 7.0, color(theme.hairline));
                    paint.center(&mut body, &back_label, back_btn, style, theme.text_2);
                    body.control(
                        back_btn,
                        Action::AboutSubpage(crate::AboutSubpage::Overview),
                    );
                    let sub_bounds =
                        rect(bounds.x, bounds.y + back_h + paint.px(12), bounds.width, 0);
                    let hw_tab = if self.about_subpage == crate::AboutSubpage::Drivers {
                        Tab::Drivers
                    } else {
                        Tab::Storage
                    };
                    paint.hardware_page(
                        &mut body,
                        sub_bounds,
                        &mut self.hardware,
                        hw_tab,
                        width + 2 <= COMPACT_WIDTH,
                        self.keyboard_focus.as_ref(),
                    );
                }
                crate::AboutSubpage::Privacy => paint.about_page(
                    &mut body,
                    bounds,
                    (&self.machine, &self.update),
                    self.sandbox.apps.len(),
                    width + 2 <= COMPACT_WIDTH,
                    self.about_subpage,
                ),
            },
            Tab::Appearance => {
                self.device_overlay = Some(paint.appearance(
                    &mut body,
                    bounds,
                    &self.settings,
                    self.keyboard_focus.as_ref(),
                ))
            }
            Tab::InputMethod | Tab::Drivers | Tab::Printers | Tab::Startup | Tab::Storage => paint
                .hardware_page(
                    &mut body,
                    bounds,
                    &mut self.hardware,
                    self.tab,
                    width + 2 <= COMPACT_WIDTH,
                    self.keyboard_focus.as_ref(),
                ),
            Tab::Permissions => {
                let (page, controls) = crate::permissions::Page {
                    apps: &self.sandbox.apps,
                    view: &self.permission_view,
                    icons: &mut self.icon_cache,
                    theme,
                    text: paint.text,
                    scale,
                    output_scale: self.output_scale,
                    focus: self.keyboard_focus.as_ref(),
                }
                .layout(bounds.width);
                for (name, action) in controls {
                    let r = page.rect(&name).expect("named permission control");
                    body.control(
                        rect(bounds.x + r.left, bounds.y + r.top, r.width(), r.height()),
                        action,
                    );
                }
                body.extent =
                    bounds.y + page.root.bounds.height() + paint.px(layout::CONTENT_PAD_Y);
                self.device_overlay = Some(page.root);
            }
            Tab::Accessibility
            | Tab::Accounts
            | Tab::Bluetooth
            | Tab::Defaults
            | Tab::Network
            | Tab::Updates => {}
            Tab::Language => paint.language(
                &mut body,
                bounds,
                self.settings.language,
                self.language_hover,
            ),
            Tab::Lock => paint.lock_settings(&mut body, bounds, &self.settings),
            Tab::Pointer | Tab::Keyboard => {
                let (page, controls) = crate::input_devices::page(
                    self.tab,
                    &self.settings,
                    &self.typing,
                    &self.pointer_status,
                    self.keyboard_focus.as_ref(),
                    &mut paint,
                    bounds.width,
                );
                if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                    if self.tab == Tab::Keyboard {
                        self.typing.dump_counts();
                    }
                    for name in [
                        "mouse",
                        "touchpad",
                        "test",
                        "repeat",
                        "typing",
                        "pointer-status",
                        "wheel-fill",
                        "wheel-rail",
                        "rate-fill",
                        "rate-rail",
                    ]
                    .into_iter()
                    .chain(controls.iter().map(|(name, _)| *name))
                    {
                        if let Some(r) = page.rect(name) {
                            eprintln!(
                                "settings-input name={name} x={} y={} w={} h={}",
                                nav_w + bounds.x + r.left,
                                bounds.y + r.top,
                                r.width(),
                                r.height()
                            );
                        }
                    }
                }
                for (name, action) in controls {
                    let r = page.rect(name).expect("named input control");
                    body.control(
                        rect(bounds.x + r.left, bounds.y + r.top, r.width(), r.height()),
                        action,
                    );
                }
                body.extent =
                    bounds.y + page.root.bounds.height() + paint.px(layout::CONTENT_PAD_Y);
                self.device_overlay = Some(page.root);
            }
            Tab::Power => paint.power_page(
                &mut body,
                bounds,
                &self.settings.power,
                self.power_daemon_connected,
                &self.power_status,
            ),
            Tab::Sound => {
                let data = crate::sound_view::SoundData {
                    sink: self.sound.sink(),
                    sinks: self.sound.sinks(),
                    sources: self.sound.sources(),
                    streams: self.sound.streams(),
                    active_mic_apps: self.sound.active_mic_apps(),
                    cards: self.sound.cards(),
                    sound_settings: &self.settings.sound,
                    compact: width + 2 <= COMPACT_WIDTH,
                    text_size: self.settings.text_size,
                    output_scale: self.output_scale,
                };
                let snd = crate::sound_view::build_sound_page(&data, theme, paint.text, bounds);
                body.canvas.push_node(snd.node);
                for (r, act) in snd.controls {
                    body.control(r, act);
                }
                body.extent = bounds.y + snd.height + paint.px(layout::CONTENT_PAD_Y);
                about_dump_rects = snd.dump_rects;
            }
            Tab::Wallpaper => {
                self.paper.request(&self.settings);
                let (page, controls) = crate::paper::page(
                    &self.paper,
                    &self.settings,
                    self.keyboard_focus.as_ref(),
                    &mut paint,
                    bounds.width,
                    width + 2 <= 960,
                );
                for (name, action) in controls {
                    let r = page.rect(&name).unwrap();
                    let at = rect(bounds.x + r.left, bounds.y + r.top, r.width(), r.height());
                    if name.starts_with("remove-") {
                        let idx = body.controls.len() - 1;
                        body.controls.insert(idx, (at, action));
                    } else {
                        body.control(at, action);
                    }
                }
                if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                    for name in [
                        "preview",
                        "current",
                        "pick-0",
                        "pick-1",
                        "pick-2",
                        "pick-3",
                        "add",
                        "sync",
                        "mode-Fit",
                        "mode-Center",
                        "mode-Stretch",
                        "mode-Fill",
                        "remove-3",
                    ] {
                        if let Some(r) = page.rect(name) {
                            eprintln!(
                                "paper name={name} x={} y={} w={} h={}",
                                nav_w + bounds.x + r.left,
                                bounds.y + r.top,
                                r.width(),
                                r.height()
                            );
                        }
                    }
                }
                body.extent =
                    bounds.y + page.root.bounds.height() + paint.px(layout::CONTENT_PAD_Y);
                self.device_overlay = Some(page.root);
            }
            Tab::Display => paint.display_body(&mut body, bounds, &display),
        };

        let mode_list = display
            .output
            .map_or(&[][..], |output| output.available_modes.as_slice());
        let trigger = body.bounds(&Action::ToggleResolution);
        let popup = trigger
            .filter(|_| display.menu.focus.is_some())
            .map(|trigger| display::ResolutionMenu::bounds(trigger, mode_list.len(), scale));
        let focus = self.keyboard_focus.clone().or_else(|| {
            (self.tab == Tab::Language)
                .then_some(self.language_focus)
                .flatten()
                .map(|index| Action::Language(Language::ALL[index]))
        });
        let nav_focus = focus.as_ref().and_then(|action| nav.bounds(action));
        let body_focus = focus.as_ref().and_then(|action| body.bounds(action));
        let reveal = std::mem::take(&mut self.reflow.reveal);
        let nav_target = nav_focus.or_else(|| nav.bounds(&Action::Tab(layout::nav_tab(self.tab))));
        self.reflow
            .nav
            .fit(nav.extent, height, nav_target.filter(|_| reveal));
        let popup_extent = popup.map_or(0, |bounds| bounds.y + bounds.height + FOCUS_MARGIN);
        let scroll_target = if let (Some(trigger), Some(popup)) = (trigger, popup) {
            Some(rect(
                trigger.x,
                trigger.y,
                trigger.width,
                popup.y + popup.height - trigger.y,
            ))
        } else {
            body_focus.filter(|_| reveal)
        };
        self.reflow
            .body
            .fit(body.extent.max(popup_extent), height, scroll_target);

        if let Some(node) = &mut self.device_overlay {
            let x = nav_w + bounds.x;
            let y = bounds.y - self.reflow.body.offset;
            node.bounds.left += x;
            node.bounds.right += x;
            node.bounds.top += y;
            node.bounds.bottom += y;
        }
        if let Some(layout) = &accessibility_layout {
            layout.dump(nav_w, height, nav_w, self.reflow.body.offset);
        }
        if let Some(page) = &accounts {
            body.canvas_y = self.reflow.body.offset;
            page.draw(
                &mut body.canvas,
                paint.text,
                &mut self.accounts,
                crate::account_view::Draw {
                    theme,
                    focus: self.keyboard_focus.as_ref(),
                    offset: self.reflow.body.offset,
                    height,
                },
            );
        }
        if let Some(defaults) = &defaults {
            defaults.draw(
                &mut paint,
                &mut body,
                &mut self.icon_cache,
                self.reflow.body.offset,
                height,
            );
        }
        if let Some(connections) = &connections {
            connections.draw(&mut paint, &mut body, self.reflow.body.offset, height);
        }
        if let Some(system) = &system {
            system.draw(&mut paint, &mut body, self.reflow.body.offset, height);
        }

        if let Some(focus) = nav_focus {
            ring(&mut nav.canvas, focus, theme);
        }
        if let Some(mut focus) = body_focus.filter(|_| {
            popup.is_none() && (self.device_overlay.is_none() || self.tab == Tab::Appearance)
        }) {
            focus.y -= body.canvas_y;
            ring(&mut body.canvas, focus, theme);
        }
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            let focused_visible = if let Some(panel) = popup {
                panel.y >= self.reflow.body.offset
                    && panel.y + panel.height <= self.reflow.body.offset + height
            } else if let Some(target) = body_focus {
                target.y >= self.reflow.body.offset
                    && target.y + target.height <= self.reflow.body.offset + height
            } else {
                false
            };
            let trigger_height = trigger.map_or(0, |bounds| bounds.height);
            let popup_height = popup.map_or(0, |bounds| bounds.height);
            let stop_height = body_focus.map_or(0, |bounds| bounds.height);
            let body_stops = body.controls.len();
            match self.tab {
                Tab::InputMethod | Tab::Drivers | Tab::Printers | Tab::Startup | Tab::Storage => {
                    eprintln!(
                        "settings-hardware page={:?} rows={} busy={} form={} controls={}",
                        self.tab,
                        self.hardware.row_count(),
                        self.hardware.busy(),
                        self.hardware.add_printer || self.hardware.dictionary.is_some(),
                        body_stops
                    );
                    if self.tab == Tab::InputMethod {
                        for (bounds, action) in &body.controls {
                            if let Action::Hardware(crate::hardware::Control::Dictionary(import)) =
                                action
                            {
                                eprintln!(
                                    "settings-dictionary import={import} {} {} {} {}",
                                    bounds.x, bounds.y, bounds.width, bounds.height
                                );
                            }
                        }
                    }
                }
                Tab::Sound => {
                    eprintln!(
                        "settings-sound hardware={} sink_volume={:?} sink_muted={:?} sink_name={:?}",
                        self.sound.cards().len(),
                        self.sound.sink().map(|(_, volume, _)| *volume),
                        self.sound.sink().map(|(_, _, muted)| *muted),
                        self.sound.sink().map(|(name, _, _)| name)
                    );
                    for (name, r) in &about_dump_rects {
                        eprintln!(
                            "settings-sound-rect name={name} x={} y={} w={} h={}",
                            nav_w + r.left,
                            r.top - self.reflow.body.offset,
                            r.width(),
                            r.height()
                        );
                    }
                }
                Tab::Display => eprintln!(
                    "settings-display outputs={} primary={:?}",
                    self.outputs.len(),
                    self.outputs
                        .first()
                        .map(|output| (&output.name, output.mode))
                ),
                Tab::About => {
                    eprintln!(
                        "settings-about subpage={:?} columns={}",
                        self.about_subpage,
                        if width + 2 <= COMPACT_WIDTH { 1 } else { 2 }
                    );
                    eprintln!(
                        "settings-updates phase={} progress={:.2} available={} flatpak={} dark={} accent={} reduce_motion={} reduce_transparency={}",
                        self.update.phase,
                        self.update.progress,
                        self.update.update_available,
                        self.update.apps.total,
                        self.settings.dark,
                        self.settings.accent,
                        self.settings.reduce_motion,
                        self.settings.reduce_transparency
                    );
                    for (name, r) in &about_dump_rects {
                        eprintln!(
                            "settings-about-rect name={name} x={} y={} w={} h={}",
                            nav_w + r.left,
                            r.top - self.reflow.body.offset,
                            r.width(),
                            r.height()
                        );
                    }
                    if matches!(
                        self.about_subpage,
                        crate::AboutSubpage::Drivers | crate::AboutSubpage::Storage
                    ) {
                        let hw_page = if self.about_subpage == crate::AboutSubpage::Drivers {
                            Tab::Drivers
                        } else {
                            Tab::Storage
                        };
                        eprintln!(
                            "settings-hardware page={hw_page:?} rows={} busy={} form=false controls={}",
                            self.hardware.row_count(),
                            self.hardware.busy(),
                            body_stops
                        );
                    }
                }
                Tab::Permissions => eprintln!(
                    "settings-permissions spaces={} launches={}",
                    self.sandbox.apps.len(),
                    self.permission_view.launches.len()
                ),
                Tab::Updates => eprintln!(
                    "settings-updates phase={} progress={:.2} available={} dark={} accent={} reduce_motion={} reduce_transparency={}",
                    self.update.phase,
                    self.update.progress,
                    self.update.update_available,
                    self.settings.dark,
                    self.settings.accent,
                    self.settings.reduce_motion,
                    self.settings.reduce_transparency
                ),
                _ => {}
            }
            eprintln!(
                "settings-reflow page={:?} width={width} height={height} nav={nav_w} scale={scale} scroll={} max={} body_stops={body_stops} stop_height={stop_height} rows={} row_height={} defaults_rows={} access_points={} display_rows={} trigger_height={trigger_height} popup_height={popup_height} visible={focused_visible} focus={}",
                self.tab,
                self.reflow.body.offset,
                self.reflow.body.max,
                if self.tab == Tab::Language {
                    Language::ALL.len()
                } else {
                    0
                },
                paint.px(layout::LANG_ROW_H),
                defaults
                    .as_ref()
                    .map_or(0, defaults::DefaultsPage::row_count),
                connections
                    .as_ref()
                    .map_or(0, connections::ConnectionPage::access_points),
                if self.tab == Tab::Display { 5 } else { 0 },
                focus.as_ref().map_or(String::new(), |action| match action {
                    Action::Language(language) => format!("language-{}", display_tag(*language)),
                    Action::ToggleResolution if display.menu.focus.is_some() =>
                        format!("resolution-{}", display.menu.focus.unwrap_or_default()),
                    Action::ToggleResolution => "resolution".into(),
                    Action::SelectScale(scale) => format!("scale-{scale}"),
                    Action::ApplyScale => "apply".into(),
                    Action::ToggleDarkIf(false) => "theme-light".into(),
                    Action::ToggleDarkIf(true) => "theme-dark".into(),
                    Action::Accent(index) => format!("accent-{index}"),
                    Action::ToggleFullscreenVrr => "fullscreen-vrr".into(),
                    Action::ToggleMotion => "motion".into(),
                    Action::ToggleTransparency => "transparency".into(),
                    Action::DockPosition(position) =>
                        format!("dock-{position:?}").to_ascii_lowercase(),
                    Action::ToggleDockAutoHide => "dock".into(),
                    Action::ToggleTopbarAutoHide => "topbar".into(),
                    Action::DefaultOpen(index) => format!("default-{index}"),
                    Action::DefaultPick(index, choice) =>
                        format!("default-{index}-candidate-{choice}"),
                    Action::DefaultsRestore => "defaults-restore".into(),
                    Action::AboutSubpage(crate::AboutSubpage::Overview) => "about-overview".into(),
                    Action::AboutSubpage(crate::AboutSubpage::Drivers) => "about-drivers".into(),
                    Action::AboutSubpage(crate::AboutSubpage::Storage) => "about-storage".into(),
                    Action::AboutSubpage(crate::AboutSubpage::Licenses) => "about-licenses".into(),
                    Action::AboutSubpage(crate::AboutSubpage::Privacy) => "about-privacy".into(),
                    Action::AboutRenameStart => "about-rename".into(),
                    Action::AboutRenameFocus => "about-rename-input".into(),
                    Action::AboutRenameSave => "about-rename-save".into(),
                    Action::AboutRenameCancel => "about-rename-cancel".into(),
                    Action::AboutToggleAdvanced => "about-advanced".into(),
                    Action::AboutCopyInfo => "about-copy".into(),
                    Action::AboutCheckApps => "about-check-apps".into(),
                    Action::AboutOpenStore => "about-store".into(),
                    Action::NetworkToggleRadio => "wifi".into(),
                    Action::NetworkScan => "scan".into(),
                    Action::NetworkConnect(ssid) => format!("connect-{ssid}"),
                    Action::NetworkForget(ssid) => format!("forget-{ssid}"),
                    Action::NetworkDisconnect => "disconnect".into(),
                    Action::NetworkPromptField => "password".into(),
                    Action::NetworkPromptSubmit => "submit".into(),
                    Action::BluetoothTogglePower => "bluetooth".into(),
                    Action::BluetoothScan => "bluetooth-scan".into(),
                    Action::BluetoothPair(name) => format!("pair-{name}"),
                    Action::BluetoothConnect(name) => format!("bt-connect-{name}"),
                    Action::BluetoothDisconnect(name) => format!("bt-disconnect-{name}"),
                    Action::BluetoothForget(name) => format!("bt-forget-{name}"),
                    Action::Paper(control) => format!("paper-{control:?}"),
                    Action::LockMedia => "lock-media".into(),
                    Action::LockNotifications => "lock-notifications".into(),
                    Action::LockUsers => "lock-users".into(),
                    Action::LockAuto => "lock-power".into(),
                    Action::AppScreenshot(id) => format!("app-screenshot-{id}"),
                    Action::PermissionBack => "permission-back".into(),
                    Action::PermissionOpen(id) => format!("permission-open-{id}"),
                    Action::AppNetwork(id) => self
                        .sandbox
                        .apps
                        .iter()
                        .position(|app| &app.id == id)
                        .map_or_else(String::new, |index| format!("app-network-{index}")),
                    Action::UpdateCheck => "update-check".into(),
                    Action::UpdateDownload => "update-download".into(),
                    Action::UpdateApply => "update-install".into(),
                    Action::UpdateRollback => "update-rollback".into(),
                    Action::Range(slider) => slider.name().into(),
                    Action::MouseNaturalScroll => "mouse-natural-scroll".into(),
                    Action::KeyTest => "key-test".into(),
                    Action::PointerAcceleration(true) => "adaptive".into(),
                    Action::PointerAcceleration(false) => "flat".into(),
                    Action::PointerNaturalScroll => "natural-scroll".into(),
                    Action::PointerTapToClick => "tap-to-click".into(),
                    Action::PointerTouchpadGestures => "touchpad-gestures".into(),
                    Action::PointerNaturalGestures => "natural-gestures".into(),
                    Action::PowerMode(profile) => format!("power-mode-{}", profile.dbus_name()),
                    Action::PowerBlank(false) => "blank-down".into(),
                    Action::PowerBlank(true) => "blank-up".into(),
                    Action::PowerSuspend(false) => "suspend-down".into(),
                    Action::PowerSuspend(true) => "suspend-up".into(),
                    Action::PowerInhibit => "inhibit".into(),
                    _ => "nav".into(),
                })
            );
        }
        let mut canvas = GpuPainter::new(width, height);
        canvas.fill_rect(0, 0, width, height, color(theme.surface));
        canvas.fill_rect(0, 0, nav_w, height, color(theme.sidebar));
        let mut frame = Frame {
            canvas: &mut canvas,
            regions: &mut self.regions,
            x: 0,
            height,
        };
        nav.display(&mut frame, &self.reflow.nav, color(theme.hairline));
        frame.x = nav_w;
        body.display(&mut frame, &self.reflow.body, color(theme.hairline));
        if self.tab == Tab::Wallpaper && self.paper.confirm.is_some() {
            let (dialog, controls) = crate::paper::dialog(
                &self.paper,
                &self.settings,
                self.keyboard_focus.as_ref(),
                &mut paint,
                width,
                height,
            );
            if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                let r = dialog.rect("confirm-panel").unwrap();
                eprintln!(
                    "paper confirm x={} y={} w={} h={}",
                    r.left,
                    r.top,
                    r.width(),
                    r.height()
                );
            }
            self.regions.clear();
            for (name, action) in controls {
                let r = dialog.rect(&name).unwrap();
                self.regions
                    .push((Region::new(r.left, r.top, r.width(), r.height()), action));
            }
            let mut overlay = aurora_scene::Node::new(999999, dialog.root.bounds);
            overlay.children = vec![self.device_overlay.take().unwrap(), dialog.root];
            self.device_overlay = Some(overlay);
        }
        canvas.fill_rect(nav_w, 0, 1, height, color(theme.hairline));
        if let Some(mut trigger) = trigger.filter(|_| popup.is_some()) {
            trigger.x += nav_w;
            trigger.y -= self.reflow.body.offset;
            display.menu.draw(
                &mut canvas,
                paint.text,
                display::MenuPaint {
                    trigger,
                    scale,
                    focus: color(theme.focus),
                    modes: mode_list,
                    current: display.output.and_then(|output| output.mode),
                    keyboard_focus: self.keyboard_focus == Some(Action::ToggleResolution),
                    background: color(theme.surface),
                    border: color(theme.hairline),
                    text: color(theme.text),
                    hover: color(theme.card_hover()),
                    accent: color(theme.accent),
                    accent_soft: color(theme.accent_soft),
                },
                &mut self.regions,
            );
        }
        if self.tab == Tab::Network && self.network.prompt_ssid.is_some() {
            connections::draw_prompt(
                &mut paint,
                &mut canvas,
                &mut self.regions,
                rect(nav_w + bounds.x, 0, bounds.width, height),
                &mut self.network,
                self.keyboard_focus.as_ref(),
            );
        }
        canvas
    }
}
