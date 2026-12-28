//! Reusable Aurora Studio UI widgets built on top of [`crate::flex::Element`]
//! and [`aurora_common::theme::Theme`] tokens.
//!
//! Distills recurring components from Settings, Files, Store, Calendar, and
//! dialogs (cards, setting/list rows, switches, buttons, badges, segmented
//! controls, scroll areas, and text inputs) into one shared declarative
//! vocabulary that compiles directly to [`aurora_scene::Node`] trees.

pub mod chrome;
pub mod motion;

use std::ops::Range;

use aurora_common::theme::Theme;
use aurora_scene::{
    CursorHint, Label as SceneLabel, NodeState, Rect as SceneRect, Semantics, TextAlign,
};
use aurora_text::{InputStyle, TextInput, TextStyle, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_TITLE};

use crate::{
    flex::{Element, LayoutAlignItems, LayoutJustify},
    scene::{scrollbar_nodes, text_input_node},
};

/// Studio button emphasis levels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    Primary,
    #[default]
    Secondary,
    Danger,
    Ghost,
}

/// Semantic tone for status badges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeTone {
    #[default]
    Neutral,
    Ok,
    Warn,
    Err,
    Info,
}

/// Common interactive options for buttons, rows, and switches.
#[derive(Clone, Debug, Default)]
pub struct ControlOpts {
    pub name: Option<String>,
    pub disabled: bool,
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
    pub selected: bool,
}

impl ControlOpts {
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: Some(name.into()),
            ..Self::default()
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn hovered(mut self, hovered: bool) -> Self {
        self.hovered = hovered;
        self
    }

    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

/// Derived Studio palette colors computed from [`Theme`] tokens so widgets
/// survive dark/light modes, all four accents, and high contrast.
#[derive(Clone, Copy, Debug)]
pub struct StudioPalette {
    pub surface: [u8; 4],
    pub surface_2: [u8; 4],
    pub card: [u8; 4],
    pub card_hover: [u8; 4],
    pub text: [u8; 4],
    pub text_2: [u8; 4],
    pub text_3: [u8; 4],
    pub accent: [u8; 4],
    pub accent_soft: [u8; 4],
    pub on_accent: [u8; 4],
    pub hairline: [u8; 4],
    pub focus: [u8; 4],
    pub danger: [u8; 4],
    pub ok: [u8; 4],
    pub warn: [u8; 4],
    pub info: [u8; 4],
}

impl StudioPalette {
    pub fn from_theme(theme: &Theme) -> Self {
        Self {
            surface: theme.surface,
            surface_2: theme.surface_2,
            card: theme.card(),
            card_hover: theme.card_hover(),
            text: theme.text,
            text_2: theme.text_2,
            text_3: theme.text_3,
            accent: theme.accent,
            accent_soft: theme.accent_soft,
            on_accent: theme.on_accent,
            hairline: theme.hairline,
            focus: theme.focus,
            danger: theme.danger,
            ok: if theme.dark {
                [52, 211, 153, 255]
            } else {
                [16, 133, 86, 255]
            },
            warn: if theme.dark {
                [245, 185, 76, 255]
            } else {
                [180, 108, 0, 255]
            },
            info: if theme.dark {
                [111, 168, 255, 255]
            } else {
                [29, 79, 147, 255]
            },
        }
    }
}

/// Studio rounded button (`radius: 8`, `height: 34 * scale`, focus ring and
/// pointing-hand cursor when enabled).
pub fn button(
    theme: &Theme,
    label: impl Into<String>,
    variant: ButtonVariant,
    scale: f32,
    opts: ControlOpts,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let label_str = label.into();
    let style = TextStyle::new(12.0 * scale, (18.0 * scale).round(), "Inter").weight(WEIGHT_LABEL);
    let (bg, fg, border) = match (variant, opts.disabled) {
        (ButtonVariant::Primary, false) => (
            p.accent,
            p.on_accent,
            if opts.focused { p.focus } else { p.accent },
        ),
        (ButtonVariant::Primary, true) => (p.surface_2, p.text_3, p.hairline),
        (ButtonVariant::Danger, false) => (
            p.danger,
            p.on_accent,
            if opts.focused { p.focus } else { p.danger },
        ),
        (ButtonVariant::Danger, true) => (p.surface_2, p.text_3, p.hairline),
        (ButtonVariant::Secondary, false) => (
            if opts.hovered || opts.pressed {
                p.card_hover
            } else {
                p.surface_2
            },
            p.text,
            if opts.focused { p.focus } else { p.hairline },
        ),
        (ButtonVariant::Secondary, true) => (p.surface_2, p.text_3, p.hairline),
        (ButtonVariant::Ghost, false) => (
            if opts.hovered || opts.pressed {
                p.card_hover
            } else {
                [0, 0, 0, 0]
            },
            p.text,
            if opts.focused { p.focus } else { [0, 0, 0, 0] },
        ),
        (ButtonVariant::Ghost, true) => ([0, 0, 0, 0], p.text_3, [0, 0, 0, 0]),
    };

    let height = (34.0 * scale).round();
    let min_w = (84.0 * scale).round();
    let pad_x = (16.0 * scale).round();

    let mut el = Element::row()
        .h(height)
        .min_w(min_w)
        .px(pad_x)
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::CENTER)
        .bg(bg)
        .radius(8.0)
        .border(border, if opts.focused { 1.5 } else { 1.0 })
        .cursor(if opts.disabled {
            CursorHint::Default
        } else {
            CursorHint::Pointer
        })
        .semantics(Semantics::new("button", label_str.clone()).disabled(opts.disabled))
        .state(NodeState {
            focused: opts.focused,
            selected: opts.selected,
            ..NodeState::default()
        })
        .child(
            Element::label(
                SceneLabel::new(label_str, style)
                    .color(fg)
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            )
            .h_full(),
        );
    if !opts.disabled {
        el = el.interactive();
    }
    if let Some(name) = opts.name {
        el = el.name(name);
    }
    el
}

/// Studio pill toggle switch (`28×16` logical base size scaled by `scale`).
pub fn switch(
    theme: &Theme,
    checked: bool,
    aria_label: impl Into<String>,
    scale: f32,
    opts: ControlOpts,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let w = (28.0 * scale).round();
    let h = (16.0 * scale).round();
    let pad = (2.0 * scale).round();
    let thumb_d = (h - 2.0 * pad).max(4.0);
    let track_bg = if opts.disabled {
        p.surface_2
    } else if checked {
        p.accent
    } else if opts.hovered {
        p.card_hover
    } else {
        p.surface_2
    };
    let thumb_color = if opts.disabled {
        p.text_3
    } else if checked {
        p.on_accent
    } else {
        p.text
    };
    let border = if opts.focused { p.focus } else { p.hairline };

    let mut el = Element::row()
        .size(w, h)
        .p(pad)
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(if checked {
            LayoutJustify::END
        } else {
            LayoutJustify::START
        })
        .bg(track_bg)
        .radius(h * 0.5)
        .border(border, if opts.focused { 1.5 } else { 1.0 })
        .cursor(if opts.disabled {
            CursorHint::Default
        } else {
            CursorHint::Pointer
        })
        .semantics(Semantics::new("switch", aria_label).disabled(opts.disabled))
        .state(NodeState {
            checked: Some(checked),
            focused: opts.focused,
            ..NodeState::default()
        })
        .child(
            Element::box_()
                .size(thumb_d, thumb_d)
                .bg(thumb_color)
                .radius(thumb_d * 0.5),
        );
    if !opts.disabled {
        el = el.interactive();
    }
    if let Some(name) = opts.name {
        el = el.name(name);
    }
    el
}

/// Compact rounded pill badge (`Neutral`, `Ok`, `Warn`, `Err`, `Info`).
pub fn badge(theme: &Theme, label: impl Into<String>, tone: BadgeTone, scale: f32) -> Element {
    let p = StudioPalette::from_theme(theme);
    let (bg, fg) = match tone {
        BadgeTone::Neutral => (p.surface_2, p.text_2),
        BadgeTone::Ok => ([p.ok[0], p.ok[1], p.ok[2], 36], p.ok),
        BadgeTone::Warn => ([p.warn[0], p.warn[1], p.warn[2], 36], p.warn),
        BadgeTone::Err => ([p.danger[0], p.danger[1], p.danger[2], 36], p.danger),
        BadgeTone::Info => ([p.info[0], p.info[1], p.info[2], 36], p.info),
    };
    let style = TextStyle::new(10.0 * scale, (14.0 * scale).round(), "Inter").weight(WEIGHT_LABEL);
    let h = (20.0 * scale).round();
    Element::row()
        .h(h)
        .px((8.0 * scale).round())
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::CENTER)
        .bg(bg)
        .radius(h * 0.5)
        .child(
            Element::label(
                SceneLabel::new(label, style)
                    .color(fg)
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            )
            .h_full(),
        )
}

/// Hairline horizontal divider.
pub fn divider(theme: &Theme) -> Element {
    Element::box_().w_full().h(1.0).bg(theme.hairline)
}

/// Section heading above a card or list.
pub fn section_header(theme: &Theme, title: impl Into<String>, scale: f32) -> Element {
    let style = TextStyle::new(12.0 * scale, (16.0 * scale).round(), "Inter").weight(WEIGHT_TITLE);
    Element::text(title, style)
        .text_color(theme.text_2)
        .single_line()
}

/// Rounded Studio card container with optional header title/subtitle and child
/// rows (matching Settings `.card` / Files sidebar cards).
pub fn card(
    theme: &Theme,
    title: Option<&str>,
    subtitle: Option<&str>,
    scale: f32,
    children: impl IntoIterator<Item = Element>,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let pad = (14.0 * scale).round();
    let title_style =
        TextStyle::new(13.0 * scale, (18.0 * scale).round(), "Inter").weight(WEIGHT_TITLE);
    let sub_style = TextStyle::new(11.0 * scale, (15.0 * scale).round(), "Inter");

    let mut container = Element::column()
        .w_full()
        .p(pad)
        .gap((8.0 * scale).round())
        .bg(p.card)
        .radius(12.0)
        .border(p.hairline, 1.0);

    if title.is_some() || subtitle.is_some() {
        let mut header = Element::column().w_full().gap((2.0 * scale).round());
        if let Some(t) = title {
            header = header.child(
                Element::text(t, title_style)
                    .text_color(p.text)
                    .single_line(),
            );
        }
        if let Some(s) = subtitle {
            header = header.child(
                Element::text(s, sub_style)
                    .text_color(p.text_2)
                    .max_lines(2),
            );
        }
        container = container.child(header);
    }

    container.children(children)
}

/// Horizontal setting row with label, optional secondary description, and an
/// optional right-aligned control (such as [`switch`], [`button`], or [`badge`]).
pub fn setting_row(
    theme: &Theme,
    label: impl Into<String>,
    description: Option<&str>,
    trailing: Option<Element>,
    scale: f32,
    opts: ControlOpts,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let label_str = label.into();
    let label_style =
        TextStyle::new(12.5 * scale, (17.0 * scale).round(), "Inter").weight(WEIGHT_LABEL);
    let desc_style = TextStyle::new(11.0 * scale, (15.0 * scale).round(), "Inter");

    let mut text_col = Element::column().flex_1().gap((2.0 * scale).round()).child(
        Element::text(label_str.clone(), label_style)
            .text_color(if opts.disabled { p.text_3 } else { p.text })
            .single_line(),
    );
    if let Some(desc) = description {
        text_col = text_col.child(
            Element::text(desc, desc_style)
                .text_color(p.text_2)
                .max_lines(2),
        );
    }

    let bg = if opts.selected {
        p.accent_soft
    } else if opts.hovered {
        p.card_hover
    } else {
        [0, 0, 0, 0]
    };

    let mut row = Element::row()
        .w_full()
        .px((10.0 * scale).round())
        .py((9.0 * scale).round())
        .gap((12.0 * scale).round())
        .align_items(LayoutAlignItems::CENTER)
        .bg(bg)
        .radius(8.0)
        .child(text_col)
        .maybe_child(trailing);

    if opts.focused {
        row = row.border(p.focus, 1.5);
    }
    if let Some(name) = opts.name {
        row = row
            .name(name)
            .interactive()
            .cursor(if opts.disabled {
                CursorHint::Default
            } else {
                CursorHint::Pointer
            })
            .semantics(Semantics::new("listitem", label_str).disabled(opts.disabled))
            .state(NodeState {
                selected: opts.selected,
                focused: opts.focused,
                ..NodeState::default()
            });
    }
    row
}

/// Selectable list row for file lists, navigation sidebars, and agenda lists.
pub fn list_row(
    theme: &Theme,
    title: impl Into<String>,
    subtitle: Option<&str>,
    leading: Option<Element>,
    trailing: Option<Element>,
    scale: f32,
    opts: ControlOpts,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let title_str = title.into();
    let title_style =
        TextStyle::new(12.5 * scale, (17.0 * scale).round(), "Inter").weight(if opts.selected {
            WEIGHT_LABEL
        } else {
            WEIGHT_BODY
        });
    let sub_style = TextStyle::new(11.0 * scale, (15.0 * scale).round(), "Inter");

    let mut col = Element::column().flex_1().gap((1.0 * scale).round()).child(
        Element::text(title_str.clone(), title_style)
            .text_color(if opts.selected { p.accent } else { p.text })
            .single_line(),
    );
    if let Some(sub) = subtitle {
        col = col.child(
            Element::text(sub, sub_style)
                .text_color(p.text_2)
                .single_line(),
        );
    }

    let bg = if opts.selected {
        p.accent_soft
    } else if opts.hovered {
        p.card_hover
    } else {
        [0, 0, 0, 0]
    };

    let mut row = Element::row()
        .w_full()
        .px((10.0 * scale).round())
        .py((7.0 * scale).round())
        .gap((8.0 * scale).round())
        .align_items(LayoutAlignItems::CENTER)
        .bg(bg)
        .radius(8.0)
        .maybe_child(leading)
        .child(col)
        .maybe_child(trailing)
        .interactive()
        .cursor(if opts.disabled {
            CursorHint::Default
        } else {
            CursorHint::Pointer
        })
        .semantics(Semantics::new("listitem", title_str).disabled(opts.disabled))
        .state(NodeState {
            selected: opts.selected,
            focused: opts.focused,
            ..NodeState::default()
        });

    if opts.focused {
        row = row.border(p.focus, 1.5);
    }
    if let Some(name) = opts.name {
        row = row.name(name);
    }
    row
}

/// Horizontal segmented control (mutually exclusive pill tabs).
pub fn segmented_control(
    theme: &Theme,
    items: &[(&str, &str)],
    selected: usize,
    focused_index: Option<usize>,
    scale: f32,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let style = TextStyle::new(11.5 * scale, (16.0 * scale).round(), "Inter").weight(WEIGHT_LABEL);
    let pad = (3.0 * scale).round();
    let item_h = (26.0 * scale).round();

    let mut bar = Element::row()
        .p(pad)
        .gap((2.0 * scale).round())
        .bg(p.surface_2)
        .radius(9.0)
        .border(p.hairline, 1.0);

    for (idx, (name, label)) in items.iter().enumerate() {
        let is_sel = idx == selected;
        let is_foc = focused_index == Some(idx);
        let bg = if is_sel { p.accent } else { [0, 0, 0, 0] };
        let fg = if is_sel { p.on_accent } else { p.text_2 };
        let mut cell = Element::row()
            .h(item_h)
            .px((12.0 * scale).round())
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .bg(bg)
            .radius(6.0)
            .interactive()
            .cursor(CursorHint::Pointer)
            .name(*name)
            .semantics(Semantics::new("tab", *label))
            .state(NodeState {
                selected: is_sel,
                focused: is_foc,
                ..NodeState::default()
            })
            .child(
                Element::label(
                    SceneLabel::new(*label, style)
                        .color(fg)
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                )
                .h_full(),
            );
        if is_foc {
            cell = cell.border(p.focus, 1.5);
        }
        bar = bar.child(cell);
    }
    bar
}

/// First-class [`TextInput`] element participating in `taffy` layout and
/// rendering directly via [`text_input_node`].
#[allow(clippy::too_many_arguments)]
pub fn text_input(
    input: &TextInput,
    style: InputStyle<'static>,
    focused: bool,
    placeholder: impl Into<String>,
    preedit_range: Option<Range<usize>>,
    height: f32,
    name: Option<String>,
) -> Element {
    let placeholder_str = placeholder.into();
    let mut input_copy = input.clone();
    let name_for_node = name.clone();
    let mut el = Element::custom(move |ids, bounds, fonts| {
        if let Some(fonts) = fonts {
            text_input_node(
                ids,
                bounds,
                fonts,
                &mut input_copy,
                &style,
                focused,
                &placeholder_str,
                preedit_range,
                name_for_node.as_deref(),
            )
        } else {
            let mut fallback = aurora_scene::Node::new(ids.next_id(), bounds);
            fallback.fill = Some(aurora_scene::Fill::Solid(style.background.as_rgba()));
            fallback.radius = style.radius;
            fallback.name = name_for_node;
            fallback
        }
    })
    .w_full()
    .h(height);
    if let Some(n) = name {
        el = el.name(n);
    }
    el
}

/// Retained vertical scroll state shared across Settings, Files, Store, and
/// Calendar scroll viewports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrollState {
    pub offset: i32,
    pub content_height: i32,
    pub viewport_height: i32,
}

impl ScrollState {
    pub fn max_offset(&self) -> i32 {
        (self.content_height - self.viewport_height).max(0)
    }

    pub fn scrollable(&self) -> bool {
        self.max_offset() > 0
    }

    pub fn clamp(&mut self) {
        self.offset = self.offset.clamp(0, self.max_offset());
    }

    /// Apply a vertical scroll delta in logical pixels; returns `true` if offset changed.
    pub fn scroll_by(&mut self, delta: i32) -> bool {
        let next = self
            .offset
            .saturating_add(delta)
            .clamp(0, self.max_offset());
        let changed = next != self.offset;
        self.offset = next;
        changed
    }

    /// Adjust `offset` minimally so `[top, bottom]` stays visible inside the
    /// viewport with `margin` pixels of breathing room.
    pub fn ensure_visible(&mut self, top: i32, bottom: i32, margin: i32) -> bool {
        let old = self.offset;
        let view_top = self.offset + margin;
        let view_bottom = self.offset + self.viewport_height - margin;
        if top < view_top {
            self.offset = top - margin;
        } else if bottom > view_bottom {
            self.offset = bottom - self.viewport_height + margin;
        }
        self.clamp();
        self.offset != old
    }

    /// Compute the rounded scrollbar thumb rectangle inside `track`.
    pub fn thumb_rect(&self, track: SceneRect) -> Option<SceneRect> {
        let max = self.max_offset();
        if max <= 0 || self.content_height <= 0 || track.height() <= 0 {
            return None;
        }
        let ratio = (self.viewport_height as f32 / self.content_height as f32).clamp(0.05, 1.0);
        let thumb_h = ((track.height() as f32 * ratio).round() as i32)
            .clamp(24.min(track.height()), track.height());
        let travel = (track.height() - thumb_h).max(0);
        let frac = self.offset as f32 / max as f32;
        let thumb_y = track.top + (travel as f32 * frac).round() as i32;
        Some(SceneRect::xywh(track.left, thumb_y, track.width(), thumb_h))
    }

    /// Convert a pointer drag delta along `track` into a new scroll offset.
    pub fn offset_for_thumb_top(&self, track: SceneRect, thumb_top: i32) -> i32 {
        let Some(thumb) = self.thumb_rect(track) else {
            return 0;
        };
        let travel = (track.height() - thumb.height()).max(1);
        let frac = ((thumb_top - track.top) as f32 / travel as f32).clamp(0.0, 1.0);
        (frac * self.max_offset() as f32).round() as i32
    }
}

/// Clipped vertical scroll viewport with an optional thin Studio scrollbar
/// overlay when `state.scrollable()` is true.
pub fn scroll_area(
    theme: &Theme,
    state: ScrollState,
    content: Element,
    scrollbar_name: Option<String>,
) -> Element {
    let viewport = Element::column()
        .w_full()
        .h_full()
        .clip()
        .scroll_offset(0, state.offset)
        .child(content);

    let mut outer = Element::box_().flex_1().w_full().clip().child(viewport);

    if state.scrollable() {
        let track_color = if theme.dark {
            [255, 255, 255, 18]
        } else {
            [0, 0, 0, 18]
        };
        let thumb_color = if theme.dark {
            [255, 255, 255, 96]
        } else {
            [0, 0, 0, 88]
        };
        let sb_name = scrollbar_name.clone();
        let sb = Element::custom(move |ids, bounds, _fonts| {
            let thumb = state.thumb_rect(bounds).unwrap_or(bounds);
            scrollbar_nodes(
                ids,
                bounds,
                thumb,
                track_color,
                thumb_color,
                sb_name.as_deref(),
            )
        })
        .absolute()
        .inset(Some(4.0), Some(3.0), Some(4.0), None)
        .w(6.0);
        outer = outer.child(sb);
    }

    outer
}

/// Studio horizontal progress bar (`0.0..=1.0`, rounded track + accent fill).
pub fn progress_bar(theme: &Theme, fraction: f32, height: f32, name: Option<String>) -> Element {
    let p = StudioPalette::from_theme(theme);
    let frac = fraction.clamp(0.0, 1.0);
    let r = height * 0.5;
    let mut track = Element::row()
        .w_full()
        .h(height)
        .bg(p.surface_2)
        .radius(r)
        .border(p.hairline, 1.0)
        .clip()
        .child(
            Element::box_()
                .width_fraction(frac)
                .h_full()
                .bg(p.accent)
                .radius(r),
        );
    if let Some(n) = name {
        track = track.name(n);
    }
    track
}

/// Studio horizontal slider (`0.0..=1.0`) with track, active fill, and thumb.
pub fn slider(
    theme: &Theme,
    fraction: f32,
    aria_label: impl Into<String>,
    scale: f32,
    opts: ControlOpts,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let frac = fraction.clamp(0.0, 1.0);
    let hit_h = (24.0 * scale).round();
    let track_h = (4.0 * scale).round().max(3.0);
    let thumb_d = (14.0 * scale).round();
    let fill_color = if opts.disabled { p.text_3 } else { p.accent };
    let thumb_color = if opts.disabled {
        p.text_3
    } else if opts.pressed || opts.hovered {
        p.text
    } else {
        [255, 255, 255, 255]
    };

    let mut root = Element::row()
        .w_full()
        .h(hit_h)
        .align_items(LayoutAlignItems::CENTER)
        .relative()
        .cursor(if opts.disabled {
            CursorHint::Default
        } else {
            CursorHint::Pointer
        })
        .semantics(Semantics::new("slider", aria_label).disabled(opts.disabled))
        .state(NodeState {
            focused: opts.focused,
            ..NodeState::default()
        })
        .child(
            Element::row()
                .w_full()
                .h(track_h)
                .bg(p.surface_2)
                .radius(track_h * 0.5)
                .clip()
                .child(
                    Element::box_()
                        .width_fraction(frac)
                        .h_full()
                        .bg(fill_color)
                        .radius(track_h * 0.5),
                ),
        )
        .child(
            Element::row()
                .absolute()
                .inset(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .align_items(LayoutAlignItems::CENTER)
                .child(Element::box_().width_fraction(frac).h(1.0))
                .child(
                    Element::box_()
                        .size(thumb_d, thumb_d)
                        .bg(thumb_color)
                        .radius(thumb_d * 0.5)
                        .border(if opts.focused { p.focus } else { p.hairline }, 1.5)
                        .translate(-thumb_d * 0.5, 0.0),
                ),
        );
    if !opts.disabled {
        root = root.interactive();
    }
    if let Some(n) = opts.name {
        root = root.name(n);
    }
    root
}

/// Studio checkbox with label.
pub fn checkbox(
    theme: &Theme,
    checked: bool,
    label: impl Into<String>,
    scale: f32,
    opts: ControlOpts,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let label_str = label.into();
    let box_sz = (16.0 * scale).round();
    let style = TextStyle::new(12.0 * scale, (17.0 * scale).round(), "Inter").weight(WEIGHT_BODY);
    let box_bg = if checked { p.accent } else { p.surface_2 };
    let box_border = if opts.focused {
        p.focus
    } else if checked {
        p.accent
    } else {
        p.hairline
    };
    let check_style =
        TextStyle::new(11.0 * scale, (14.0 * scale).round(), "Inter").weight(WEIGHT_TITLE);

    let indicator = Element::row()
        .size(box_sz, box_sz)
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::CENTER)
        .bg(box_bg)
        .radius(4.0)
        .border(box_border, if opts.focused { 1.5 } else { 1.0 })
        .maybe_child(checked.then(|| {
            Element::label(
                SceneLabel::new("✓", check_style)
                    .color(p.on_accent)
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            )
        }));

    let mut row = Element::row()
        .gap((8.0 * scale).round())
        .align_items(LayoutAlignItems::CENTER)
        .cursor(if opts.disabled {
            CursorHint::Default
        } else {
            CursorHint::Pointer
        })
        .semantics(Semantics::new("checkbox", label_str.clone()).disabled(opts.disabled))
        .state(NodeState {
            checked: Some(checked),
            focused: opts.focused,
            ..NodeState::default()
        })
        .child(indicator)
        .child(
            Element::text(label_str, style)
                .text_color(if opts.disabled { p.text_3 } else { p.text })
                .single_line(),
        );
    if !opts.disabled {
        row = row.interactive();
    }
    if let Some(n) = opts.name {
        row = row.name(n);
    }
    row
}

/// Studio radio selection row (circle indicator + title + optional subtitle).
pub fn radio_row(
    theme: &Theme,
    selected: bool,
    title: impl Into<String>,
    subtitle: Option<&str>,
    scale: f32,
    opts: ControlOpts,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let title_str = title.into();
    let outer_d = (16.0 * scale).round();
    let inner_d = (8.0 * scale).round();
    let ring = Element::row()
        .size(outer_d, outer_d)
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::CENTER)
        .radius(outer_d * 0.5)
        .border(if selected { p.accent } else { p.hairline }, 1.5)
        .maybe_child(selected.then(|| {
            Element::box_()
                .size(inner_d, inner_d)
                .bg(p.accent)
                .radius(inner_d * 0.5)
        }));
    let mut row_opts = opts;
    row_opts.selected = selected;
    list_row(
        theme,
        title_str,
        subtitle,
        Some(ring),
        None,
        scale,
        row_opts,
    )
}

/// Studio sidebar navigation item (with optional leading icon & trailing badge).
pub fn sidebar_nav_item(
    theme: &Theme,
    label: impl Into<String>,
    badge_text: Option<&str>,
    leading: Option<Element>,
    scale: f32,
    opts: ControlOpts,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let label_str = label.into();
    let style =
        TextStyle::new(12.5 * scale, (18.0 * scale).round(), "Inter").weight(if opts.selected {
            WEIGHT_LABEL
        } else {
            WEIGHT_BODY
        });
    let bg = if opts.selected {
        p.accent_soft
    } else if opts.hovered {
        p.card_hover
    } else {
        [0, 0, 0, 0]
    };
    let fg = if opts.disabled {
        p.text_3
    } else if opts.selected {
        p.accent
    } else {
        p.text
    };
    let mut row = Element::row()
        .w_full()
        .h((34.0 * scale).round())
        .px((10.0 * scale).round())
        .gap((8.0 * scale).round())
        .align_items(LayoutAlignItems::CENTER)
        .bg(bg)
        .radius(8.0)
        .maybe_child(leading)
        .child(
            Element::text(label_str.clone(), style)
                .text_color(fg)
                .single_line()
                .flex_1()
                .min_w(0.0),
        )
        .maybe_child(badge_text.map(|b| badge(theme, b, BadgeTone::Neutral, scale)))
        .cursor(if opts.disabled {
            CursorHint::Default
        } else {
            CursorHint::Pointer
        })
        .semantics(Semantics::new("tab", label_str).disabled(opts.disabled))
        .state(NodeState {
            selected: opts.selected,
            focused: opts.focused,
            ..NodeState::default()
        });
    if opts.focused {
        row = row.border(p.focus, 1.5);
    }
    if !opts.disabled {
        row = row.interactive();
    }
    if let Some(n) = opts.name {
        row = row.name(n);
    }
    row
}

/// Studio vertical sidebar navigation rail with optional header, items, and footer.
pub fn sidebar_nav(
    theme: &Theme,
    width: f32,
    header: Option<Element>,
    items: impl IntoIterator<Item = Element>,
    footer: Option<Element>,
    scale: f32,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    Element::column()
        .w(width)
        .h_full()
        .flex_shrink(0.0)
        .p((12.0 * scale).round())
        .gap((4.0 * scale).round())
        .bg(p.surface_2)
        .border(p.hairline, 1.0)
        .maybe_child(header)
        .children(items)
        .maybe_child(footer.map(|f| {
            Element::column()
                .w_full()
                .margin(8.0, 0.0, 0.0, 0.0)
                .child(f)
        }))
}

/// Studio two-column key-value detail row (summary cards, metadata tables).
pub fn key_value_row(
    theme: &Theme,
    label: impl Into<String>,
    value: impl Into<String>,
    label_width: f32,
    scale: f32,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let label_style =
        TextStyle::new(12.0 * scale, (17.0 * scale).round(), "Inter").weight(WEIGHT_LABEL);
    let value_style = TextStyle::new(12.0 * scale, (17.0 * scale).round(), "Inter");
    Element::row()
        .w_full()
        .py((6.0 * scale).round())
        .gap((12.0 * scale).round())
        .align_items(LayoutAlignItems::CENTER)
        .child(
            Element::text(label, label_style)
                .text_color(p.text_2)
                .single_line()
                .w(label_width)
                .flex_shrink(0.0),
        )
        .child(
            Element::text(value, value_style)
                .text_color(p.text)
                .single_line()
                .flex_1()
                .min_w(0.0),
        )
}

/// Studio tabular row (`columns`: `(text, weight_or_fixed_px)` where positive
/// weights use flex grow and negative values specify fixed pixel widths).
pub fn table_row(
    theme: &Theme,
    cells: &[(&str, f32)],
    is_header: bool,
    scale: f32,
    opts: ControlOpts,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let style = TextStyle::new(
        if is_header { 11.0 } else { 12.0 } * scale,
        (16.0 * scale).round(),
        "Inter",
    )
    .weight(if is_header { WEIGHT_LABEL } else { WEIGHT_BODY });
    let fg = if is_header { p.text_2 } else { p.text };
    let bg = if is_header {
        [0, 0, 0, 0]
    } else if opts.selected {
        p.accent_soft
    } else if opts.hovered {
        p.card_hover
    } else {
        [0, 0, 0, 0]
    };

    let mut row = Element::row()
        .w_full()
        .px((10.0 * scale).round())
        .py((if is_header { 6.0 } else { 8.0 } * scale).round())
        .gap((10.0 * scale).round())
        .align_items(LayoutAlignItems::CENTER)
        .bg(bg)
        .radius(if is_header { 0.0 } else { 6.0 });

    for &(text, spec) in cells {
        let mut cell = Element::text(text, style)
            .text_color(fg)
            .single_line()
            .min_w(0.0);
        if spec < 0.0 {
            cell = cell.w(-spec).flex_shrink(0.0);
        } else {
            cell = cell.flex_grow(spec.max(0.1)).flex_shrink(1.0);
        }
        row = row.child(cell);
    }

    if !is_header && let Some(name) = opts.name {
        row = row
            .name(name)
            .interactive()
            .cursor(CursorHint::Pointer)
            .state(NodeState {
                selected: opts.selected,
                focused: opts.focused,
                ..NodeState::default()
            });
        if opts.focused {
            row = row.border(p.focus, 1.5);
        }
    }
    row
}

/// Studio status / feedback banner with tone-tinted background and hairline.
pub fn banner(
    theme: &Theme,
    message: impl Into<String>,
    tone: BadgeTone,
    scale: f32,
    action: Option<Element>,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let (tint, fg) = match tone {
        BadgeTone::Neutral => (p.card, p.text_2),
        BadgeTone::Ok => ([p.ok[0], p.ok[1], p.ok[2], 28], p.ok),
        BadgeTone::Warn => ([p.warn[0], p.warn[1], p.warn[2], 28], p.warn),
        BadgeTone::Err => ([p.danger[0], p.danger[1], p.danger[2], 32], p.danger),
        BadgeTone::Info => ([p.info[0], p.info[1], p.info[2], 28], p.info),
    };
    let style = TextStyle::new(12.0 * scale, (17.0 * scale).round(), "Inter");
    Element::row()
        .w_full()
        .px((12.0 * scale).round())
        .py((9.0 * scale).round())
        .gap((10.0 * scale).round())
        .align_items(LayoutAlignItems::CENTER)
        .bg(tint)
        .radius(8.0)
        .border(p.hairline, 1.0)
        .child(
            Element::text(message, style)
                .text_color(fg)
                .max_lines(3)
                .flex_1()
                .min_w(0.0),
        )
        .maybe_child(action)
}

/// Studio centered empty-state placeholder for lists and panels.
pub fn empty_state(
    theme: &Theme,
    title: impl Into<String>,
    subtitle: Option<&str>,
    action: Option<Element>,
    scale: f32,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let title_style =
        TextStyle::new(14.0 * scale, (20.0 * scale).round(), "Inter").weight(WEIGHT_TITLE);
    let sub_style = TextStyle::new(12.0 * scale, (18.0 * scale).round(), "Inter");
    Element::column()
        .w_full()
        .flex_1()
        .p((24.0 * scale).round())
        .gap((8.0 * scale).round())
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::CENTER)
        .child(Element::label(
            SceneLabel::new(title, title_style)
                .color(p.text)
                .align(TextAlign::Center),
        ))
        .maybe_child(subtitle.map(|s| {
            Element::label(
                SceneLabel::new(s, sub_style)
                    .color(p.text_2)
                    .align(TextAlign::Center)
                    .max_lines(3),
            )
        }))
        .maybe_child(action)
}

/// Studio dialog shell with title, optional subtitle, flexible body, and
/// right-aligned action strip.
pub fn dialog_shell(
    theme: &Theme,
    title: impl Into<String>,
    subtitle: Option<&str>,
    body: Element,
    actions: impl IntoIterator<Item = Element>,
    scale: f32,
) -> Element {
    let p = StudioPalette::from_theme(theme);
    let pad = (24.0 * scale).round();
    let title_style =
        TextStyle::new(18.0 * scale, (24.0 * scale).round(), "Inter").weight(WEIGHT_TITLE);
    let sub_style = TextStyle::new(12.0 * scale, (18.0 * scale).round(), "Inter");

    let mut header = Element::column().w_full().gap((4.0 * scale).round()).child(
        Element::text(title, title_style)
            .text_color(p.text)
            .single_line(),
    );
    if let Some(sub) = subtitle {
        header = header.child(
            Element::text(sub, sub_style)
                .text_color(p.text_2)
                .max_lines(2),
        );
    }

    let action_strip = Element::row()
        .w_full()
        .gap((8.0 * scale).round())
        .justify_content(LayoutJustify::END)
        .align_items(LayoutAlignItems::CENTER)
        .children(actions);

    Element::column()
        .w_full()
        .h_full()
        .p(pad)
        .gap((14.0 * scale).round())
        .bg(p.surface)
        .child(header)
        .child(body.flex_1().min_h(0.0).w_full())
        .child(divider(theme))
        .child(action_strip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flex::layout_to_scene;
    use aurora_common::settings::Settings;

    #[test]
    fn scroll_state_clamps_reveals_and_computes_thumb() {
        let mut s = ScrollState {
            offset: 0,
            content_height: 1000,
            viewport_height: 250,
        };
        assert!(s.scrollable());
        assert_eq!(s.max_offset(), 750);
        assert!(s.scroll_by(120));
        assert_eq!(s.offset, 120);
        assert!(!s.scroll_by(-500) || s.offset == 0);
        assert_eq!(s.offset, 0);

        assert!(s.ensure_visible(400, 460, 10));
        assert_eq!(s.offset, 220);

        let track = SceneRect::xywh(0, 0, 6, 200);
        let thumb = s.thumb_rect(track).expect("thumb");
        assert_eq!(thumb.height(), 50);
        assert!(thumb.top > 0 && thumb.bottom < 200);
    }

    #[test]
    fn studio_widgets_compile_cleanly_to_scene_tree() {
        let theme = Theme::from(&Settings::default());
        let ui = Element::column()
            .size(480.0, 400.0)
            .p(16.0)
            .gap(10.0)
            .bg(theme.surface)
            .child(card(
                &theme,
                Some("Appearance"),
                Some("Theme and accent"),
                1.0,
                [
                    setting_row(
                        &theme,
                        "Dark mode",
                        Some("Use dark surfaces"),
                        Some(switch(
                            &theme,
                            true,
                            "Dark mode",
                            1.0,
                            ControlOpts::named("sw.dark"),
                        )),
                        1.0,
                        ControlOpts::named("row.dark"),
                    ),
                    divider(&theme),
                    list_row(
                        &theme,
                        "Documents",
                        Some("42 items"),
                        None,
                        Some(badge(&theme, "Pinned", BadgeTone::Ok, 1.0)),
                        1.0,
                        ControlOpts::named("row.docs").selected(true),
                    ),
                ],
            ))
            .child(segmented_control(
                &theme,
                &[("tab.a", "All"), ("tab.b", "Installed")],
                0,
                Some(0),
                1.0,
            ))
            .child(
                Element::row()
                    .w_full()
                    .justify_content(LayoutJustify::END)
                    .gap(8.0)
                    .child(button(
                        &theme,
                        "Cancel",
                        ButtonVariant::Secondary,
                        1.0,
                        ControlOpts::named("btn.cancel"),
                    ))
                    .child(button(
                        &theme,
                        "Save",
                        ButtonVariant::Primary,
                        1.0,
                        ControlOpts::named("btn.save").focused(true),
                    )),
            );

        let out = layout_to_scene(ui, 480, 400, None);
        assert!(out.rect("sw.dark").is_some());
        assert!(out.rect("btn.save").is_some());
        assert!(out.rect("tab.a").is_some());
        let snap = out.root.snapshot(&theme);
        let save_rect = out.rect("btn.save").unwrap();
        let hit = snap
            .hit_info(save_rect.left + 4, save_rect.top + 4)
            .expect("hit save button");
        assert_eq!(hit.name.as_deref(), Some("btn.save"));
        assert_eq!(hit.cursor, CursorHint::Pointer);
    }

    #[test]
    fn shared_round7_widgets_layout_and_hittest() {
        let theme = Theme::from(&Settings::default());
        let body = Element::column()
            .w_full()
            .gap(8.0)
            .child(progress_bar(&theme, 0.65, 8.0, Some("prog.main".into())))
            .child(slider(
                &theme,
                0.4,
                "Volume",
                1.0,
                ControlOpts::named("sld.vol"),
            ))
            .child(checkbox(
                &theme,
                true,
                "Remember choice",
                1.0,
                ControlOpts::named("chk.remember"),
            ))
            .child(radio_row(
                &theme,
                true,
                "Erase disk",
                Some("Recommended for clean install"),
                1.0,
                ControlOpts::named("rad.erase"),
            ))
            .child(key_value_row(&theme, "Language", "zh_CN.UTF-8", 120.0, 1.0))
            .child(table_row(
                &theme,
                &[("Name", 2.0), ("Size", -80.0)],
                true,
                1.0,
                ControlOpts::default(),
            ))
            .child(table_row(
                &theme,
                &[("nvme0n1", 2.0), ("512 GB", -80.0)],
                false,
                1.0,
                ControlOpts::named("tbl.row0").selected(true),
            ))
            .child(banner(
                &theme,
                "Ready to install",
                BadgeTone::Info,
                1.0,
                None,
            ))
            .child(empty_state(
                &theme,
                "No items",
                Some("Nothing here yet"),
                None,
                1.0,
            ));

        let nav = sidebar_nav(
            &theme,
            180.0,
            None,
            [sidebar_nav_item(
                &theme,
                "General",
                Some("1"),
                None,
                1.0,
                ControlOpts::named("nav.general").selected(true),
            )],
            None,
            1.0,
        );
        let root = Element::row().size(720.0, 560.0).child(nav).child(
            Element::box_().flex_1().h_full().child(dialog_shell(
                &theme,
                "Install",
                Some("Review options"),
                body,
                [button(
                    &theme,
                    "Continue",
                    ButtonVariant::Primary,
                    1.0,
                    ControlOpts::named("btn.ok"),
                )],
                1.0,
            )),
        );
        let out = layout_to_scene(root, 720, 560, None);
        for name in [
            "nav.general",
            "prog.main",
            "sld.vol",
            "chk.remember",
            "rad.erase",
            "tbl.row0",
            "btn.ok",
        ] {
            let r = out.rect(name).unwrap_or_else(|| panic!("missing {name}"));
            assert!(r.width() > 0 && r.height() > 0, "empty rect for {name}");
        }
        let snap = out.root.snapshot(&theme);
        let ok = out.rect("btn.ok").unwrap();
        let hit = snap.hit_info(ok.left + 8, ok.top + 8).expect("hit btn.ok");
        assert_eq!(hit.name.as_deref(), Some("btn.ok"));
    }
}
