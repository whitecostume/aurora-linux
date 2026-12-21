use crate::tr::{self, Key as K};
use aurora_common::{
    account_management::User,
    settings::Settings,
    theme::{self, Theme},
};
use aurora_text::{
    Canvas, InputRect, InputStyle, TextColor, TextRenderer, TextStyle, TextWeight, WEIGHT_BODY,
    WEIGHT_LABEL, WEIGHT_TITLE, draw_text_input,
};

use crate::{
    Action,
    accounts::{Accounts, Control, Field, Form, Screen},
    draw_polyline,
    layout::{self, Rect},
};

// settings-accounts.css .account-row, .account-avatar, .account-input and .account-form.
const ROW_H: i32 = 48;
const ROW_GAP: i32 = 10;
const AVATAR: i32 = 30;
const INPUT: i32 = 34;
const FORM_WIDTH: i32 = 420;
const FIELD_GAP: i32 = 12;
const CARD_PAD_Y: i32 = 14;
const CARD_HEADER_H: i32 = 17;
const CARD_HEADER_GAP: i32 = 8;
const BUTTON_H: i32 = 27;
const ACTION_GAP: i32 = 8;
// settings.html .head inside .account-settings inherits the 1.55 line-height.
const HEAD_TITLE_LINE: f32 = 35.65;
const HEAD_DESCRIPTION_LINE: f32 = 15.5;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Normal,
    Primary,
    Danger,
    Avatar,
    Role,
    Selected,
}

enum Element {
    Text(Rect, String, TextStyle, bool, bool),
    Card(Rect),
    Rule(Rect),
    Button(Rect, String, Button, bool, Control),
    Avatar(Rect, String, u8),
    Input(Rect, Field, bool),
}

struct Row {
    title: String,
    detail: String,
    avatar: Option<(String, u8)>,
    action: Option<(K, Control, Button, bool)>,
}

impl Row {
    fn new(title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            detail: detail.into(),
            avatar: None,
            action: None,
        }
    }

    fn avatar(mut self, user: &User) -> Self {
        self.avatar = Some((display(user).into(), user.avatar));
        self
    }

    fn action(mut self, key: K, action: Control, enabled: bool) -> Self {
        self.action = Some((key, action, Button::Normal, enabled));
        self
    }

    fn danger(mut self, key: K, action: Control, enabled: bool) -> Self {
        self.action = Some((key, action, Button::Danger, enabled));
        self
    }
}

pub(crate) struct Page {
    elements: Vec<Element>,
    pub extent: i32,
    scale: f32,
    reduce_transparency: bool,
}

struct Layout<'a> {
    page: Page,
    text: &'a mut TextRenderer,
    content: Rect,
    y: i32,
}

fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn ink([r, g, b, a]: [u8; 4]) -> TextColor {
    TextColor::rgba(r, g, b, a)
}

fn display(user: &User) -> &str {
    if user.display.is_empty() {
        &user.name
    } else {
        &user.display
    }
}

fn role(admin: bool) -> String {
    tr::t(if admin {
        K::AccountAdmin
    } else {
        K::AccountStandard
    })
}

fn error_key(error: &str) -> K {
    match error {
        "invalid" => K::AccountInvalid,
        "exists" => K::AccountExists,
        "protected" => K::AccountProtected,
        "busy" => K::AccountCloseSessions,
        "last_admin" => K::AccountLastAdmin,
        "password" => K::AccountBadPassword,
        "mismatch" => K::AccountMismatch,
        "stale" => K::AccountStale,
        "denied" => K::AccountDenied,
        _ => K::AccountFailed,
    }
}

impl Page {
    pub fn new(
        state: &Accounts,
        text: &mut TextRenderer,
        content: Rect,
        scale: f32,
        settings: &Settings,
    ) -> Self {
        let mut view = Layout {
            page: Self {
                elements: Vec::new(),
                extent: 0,
                scale,
                reduce_transparency: settings.reduce_transparency,
            },
            text,
            content,
            y: content.y,
        };
        if state.busy() && matches!(state.screen, Screen::Form(_)) {
            view.heading(&tr::t(K::Accounts), &tr::t(K::AccountsSubtitle));
            view.card(K::AccountWorking, None, |view| {
                view.note(&tr::t(K::AccountApplying), false);
                view.actions(&[(K::AccountSave, Button::Primary, Control::Submit, false)]);
            });
        } else {
            match (state.screen, state.target()) {
                (Screen::Detail, Some(user)) => view.detail(state, user),
                (Screen::Sessions, Some(user)) => view.sessions(state, user),
                (Screen::Form(form @ (Form::Create | Form::Migrate)), _) => {
                    view.form(state, form, None)
                }
                (Screen::Form(form), Some(user)) => view.form(state, form, Some(user)),
                _ => view.list(state),
            }
        }
        view.page.extent = view.y + view.px(layout::CONTENT_PAD_Y);
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            let cards: Vec<_> = view
                .page
                .elements
                .iter()
                .filter_map(|el| match el {
                    Element::Card(r) => Some((r.x, r.y, r.width, r.height)),
                    _ => None,
                })
                .collect();
            let inputs = view
                .page
                .elements
                .iter()
                .filter(|el| matches!(el, Element::Input(..)))
                .count();
            eprintln!(
                "settings-accounts page={:?} rows={} row_height={} input_height={} fields={inputs} busy={} error={:?} cards={cards:?}",
                state.screen,
                state.snapshot.as_ref().map_or(0, |data| data.users.len()),
                view.px(ROW_H),
                view.px(INPUT),
                state.busy(),
                state.error
            );
            for (at, control) in view.page.controls() {
                eprintln!(
                    "settings-account-control {control:?} {} {} {} {}",
                    at.x, at.y, at.width, at.height
                );
            }
        }
        view.page
    }

    pub fn controls(&self) -> impl Iterator<Item = (Rect, Control)> + '_ {
        self.elements.iter().filter_map(|el| match el {
            Element::Button(at, _, _, true, control) => Some((*at, control.clone())),
            Element::Input(at, field, _) => Some((*at, Control::Field(*field))),
            _ => None,
        })
    }

    pub fn draw(
        &self,
        canvas: &mut Canvas,
        text: &mut TextRenderer,
        state: &mut Accounts,
        paint: Draw<'_>,
    ) {
        let card = if paint.theme.high_contrast || !self.reduce_transparency {
            paint.theme.card()
        } else if paint.theme.dark {
            // settings-accounts.css .reduce-transparency .account-settings --card.
            [24, 30, 34, 255]
        } else {
            [244, 245, 244, 255]
        };
        let colors = &paint.theme;
        let danger = if colors.dark || colors.high_contrast {
            colors.danger
        } else {
            [166, 27, 41, 255]
        };
        for el in &self.elements {
            let source = match el {
                Element::Text(at, ..)
                | Element::Card(at)
                | Element::Rule(at)
                | Element::Button(at, ..)
                | Element::Avatar(at, ..)
                | Element::Input(at, ..) => at,
            };
            let mut at = *source;
            at.y -= paint.offset;
            if at.y >= paint.height || at.y + at.height <= 0 {
                continue;
            }
            match el {
                Element::Text(_, value, style, muted, error) => {
                    let color = if *error {
                        danger
                    } else if *muted {
                        colors.text_2
                    } else {
                        colors.text
                    };
                    text.draw_styled(
                        canvas,
                        value,
                        at.x,
                        at.y,
                        at.width as f32,
                        *style,
                        ink(color),
                    );
                }
                Element::Card(_) => {
                    fill(canvas, at, layout::CARD_RADIUS, card);
                    stroke(canvas, at, layout::CARD_RADIUS, colors.hairline);
                }
                Element::Rule(_) => canvas.fill_rect(at.x, at.y, at.width, 1, ink(colors.hairline)),
                Element::Avatar(_, name, avatar) => {
                    avatar_draw(canvas, text, colors, at, name, *avatar, self.scale)
                }
                Element::Input(_, field, invalid) => {
                    let focused = paint.focus == Some(&Action::Account(Control::Field(*field)));
                    let style = InputStyle {
                        font_size: 11.0 * self.scale,
                        line_height: 17.0 * self.scale,
                        family: "Inter",
                        text: ink(colors.text),
                        placeholder: ink(colors.text_2),
                        background: ink(colors.surface),
                        border: TextColor::rgba(0, 0, 0, 0),
                        accent: ink(colors.focus),
                        radius: 8.0,
                        padding: 10.0 * self.scale,
                    };
                    draw_text_input(
                        canvas,
                        text,
                        state.field(*field),
                        InputRect::new(at.x, at.y, at.width, at.height),
                        &style,
                        focused,
                        "",
                    );
                    if !focused || *invalid {
                        stroke(
                            canvas,
                            at,
                            8.0,
                            if *invalid { danger } else { colors.hairline },
                        );
                    }
                }
                Element::Button(_, label, kind, enabled, control) => {
                    let hovered = *enabled && state.hover.as_ref() == Some(control);
                    let mut bg = match kind {
                        Button::Primary => colors.accent,
                        Button::Role => colors.surface,
                        Button::Selected => colors.accent_soft,
                        _ if hovered => colors.card_hover(),
                        _ => card,
                    };
                    let mut fg = match kind {
                        Button::Primary => colors.on_accent,
                        Button::Danger => danger,
                        Button::Role => colors.text,
                        _ if hovered => colors.text,
                        _ => colors.text_2,
                    };
                    let mut edge = if *kind == Button::Selected {
                        colors.focus
                    } else {
                        colors.hairline
                    };
                    if !enabled {
                        for color in [&mut bg, &mut fg, &mut edge] {
                            color[3] = (f32::from(color[3]) * 0.42) as u8;
                        }
                    }
                    let radius = match kind {
                        Button::Role | Button::Avatar | Button::Selected => 8.0,
                        _ => 6.0,
                    };
                    fill(canvas, at, radius, bg);
                    if *kind != Button::Primary {
                        stroke(canvas, at, radius, edge);
                    }
                    let icon = match control {
                        Control::Back if *label == tr::t(K::AccountBack) => Some(false),
                        Control::Form(Form::Create) => Some(true),
                        _ => None,
                    };
                    let padding = (10.0 * self.scale).round() as i32;
                    let mut label_rect = rect(
                        at.x + padding,
                        at.y,
                        (at.width - 2 * padding).max(1),
                        at.height,
                    );
                    if let Some(plus) = icon {
                        let size = (11.0 * self.scale).round() as i32;
                        let x = label_rect.x + size / 2;
                        let y = at.y + at.height / 2;
                        let points = if plus {
                            [(x - 3, y), (x + 3, y), (x + 3, y)]
                        } else {
                            [(x + 1, y - 3), (x - 2, y), (x + 1, y + 3)]
                        };
                        draw_polyline(canvas, &points, ink(fg));
                        if plus {
                            draw_polyline(canvas, &[(x, y - 3), (x, y + 3)], ink(fg));
                        } else {
                            draw_polyline(canvas, &[(x - 2, y), (x + 4, y)], ink(fg));
                        }
                        label_rect.x += size + 5;
                        label_rect.width = (label_rect.width - size - 5).max(1);
                    }
                    if let Control::Avatar(avatar) = control {
                        let avatar_size = (AVATAR as f32 * self.scale).round() as i32;
                        let name = state.display_text();
                        let name = if name.trim().is_empty() {
                            state.target.as_ref().map_or("", |(_, name)| name)
                        } else {
                            name
                        };
                        avatar_draw(
                            canvas,
                            text,
                            colors,
                            rect(
                                at.x + (at.width - avatar_size) / 2,
                                at.y + (5.0 * self.scale).round() as i32,
                                avatar_size,
                                avatar_size,
                            ),
                            name,
                            *avatar,
                            self.scale,
                        );
                        label_rect.y += (39.0 * self.scale).round() as i32;
                        label_rect.height -= (39.0 * self.scale).round() as i32;
                    }
                    let style = TextStyle::new(9.0 * self.scale, 13.0 * self.scale, "Inter")
                        .weight(if *kind == Button::Primary {
                            WEIGHT_TITLE
                        } else {
                            WEIGHT_BODY
                        });
                    let text_height =
                        text.measure_wrapped_styled(label, style, label_rect.width as f32);
                    let w = text.measure_styled(label, style).ceil() as i32;
                    let left = if *kind == Button::Role || w >= label_rect.width {
                        label_rect.x
                    } else {
                        label_rect.x + (label_rect.width - w) / 2
                    };
                    text.draw_styled(
                        canvas,
                        label,
                        left,
                        label_rect.y + (label_rect.height - text_height) / 2,
                        (label_rect.x + label_rect.width - left).max(1) as f32,
                        style,
                        ink(fg),
                    );
                    if *kind == Button::Role && *control == Control::ChooseRole {
                        let x = at.x + at.width - 9;
                        let y = at.y + at.height / 2;
                        draw_polyline(
                            canvas,
                            &[(x - 3, y - 2), (x, y + 1), (x + 3, y - 2)],
                            ink(fg),
                        );
                    }
                }
            }
        }
    }
}

pub(crate) struct Draw<'a> {
    pub theme: &'a Theme,
    pub focus: Option<&'a Action>,
    pub offset: i32,
    pub height: i32,
}

fn fill(canvas: &mut Canvas, at: Rect, radius: f32, color: [u8; 4]) {
    canvas.fill_rounded_rect(
        at.x as f32,
        at.y as f32,
        at.width as f32,
        at.height as f32,
        radius,
        ink(color),
    );
}

fn stroke(canvas: &mut Canvas, at: Rect, radius: f32, color: [u8; 4]) {
    canvas.stroke_rounded_rect(
        at.x as f32,
        at.y as f32,
        at.width as f32,
        at.height as f32,
        radius,
        ink(color),
    );
}

pub(crate) fn person(canvas: &mut Canvas, x: i32, y: i32, size: i32, color: TextColor) {
    let middle = x + size / 2;
    let head = (size / 3).max(3);
    let h = rect(middle - head / 2, y + size / 9, head, head);
    stroke(canvas, h, head as f32 / 2.0, color.as_rgba());
    let a = size / 3;
    draw_polyline(
        canvas,
        &[
            (middle - a, y + size - 2),
            (middle - a, y + size * 2 / 3),
            (middle - a / 2, y + size * 3 / 5),
            (middle + a / 2, y + size * 3 / 5),
            (middle + a, y + size * 2 / 3),
            (middle + a, y + size - 2),
        ],
        color,
    );
}

fn avatar_draw(
    canvas: &mut Canvas,
    text: &mut TextRenderer,
    _colors: &Theme,
    at: Rect,
    name: &str,
    avatar: u8,
    scale: f32,
) {
    let radius = at.width as f32 / 2.0;
    let foreground = if let Some(&rgb) = avatar
        .checked_sub(1)
        .and_then(|id| theme::ACCENTS.get(id as usize))
    {
        fill(canvas, at, radius, [rgb[0], rgb[1], rgb[2], 255]);
        if avatar == 4 {
            TextColor::rgb(0x17, 0x10, 0x06)
        } else {
            ink(theme::on_accent(rgb))
        }
    } else {
        // settings-accounts.css .account-avatar uses the greeter gradient.
        canvas.fill_rounded_rect_with(
            at.x as f32,
            at.y as f32,
            at.width as f32,
            at.height as f32,
            radius,
            |x, y| {
                let t = (x + y - (at.x + at.y) as f32) / (at.width + at.height) as f32;
                let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
                TextColor::rgb(mix(74, 34), mix(123, 197), mix(255, 138))
            },
        );
        TextColor::rgb(255, 255, 255)
    };
    let initial: String = name
        .trim()
        .chars()
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .collect();
    let style = TextStyle::new(11.0 * scale, 16.0 * scale, "Inter").weight(WEIGHT_TITLE);
    let width = text.measure_styled(&initial, style).ceil() as i32;
    text.draw_styled(
        canvas,
        &initial,
        at.x + (at.width - width) / 2,
        at.y + (at.height - (16.0 * scale).round() as i32) / 2,
        (width + 2) as f32,
        style,
        foreground,
    );
}

impl Layout<'_> {
    fn px(&self, val: i32) -> i32 {
        (val as f32 * self.page.scale).round() as i32
    }

    fn style(&self, size: f32, line: f32, weight: TextWeight) -> TextStyle {
        TextStyle::new(size * self.page.scale, line * self.page.scale, "Inter").weight(weight)
    }

    fn text(&mut self, value: &str, at: Rect, style: TextStyle, muted: bool, error: bool) -> i32 {
        if value.is_empty() {
            return 0;
        }
        let height = self
            .text
            .measure_wrapped_styled(value, style, at.width.max(1) as f32);
        self.page.elements.push(Element::Text(
            rect(at.x, at.y, at.width, height),
            value.to_owned(),
            style,
            muted,
            error,
        ));
        height
    }

    fn heading(&mut self, title: &str, subtitle: &str) {
        self.y += self.text(
            title,
            rect(self.content.x, self.y, self.content.width, 0),
            self.style(layout::HEAD_H1, HEAD_TITLE_LINE, WEIGHT_TITLE)
                .tracking(-0.01),
            false,
            false,
        );
        if !subtitle.is_empty() {
            self.y += self.px(layout::HEAD_GAP);
            self.y += self.text(
                subtitle,
                rect(self.content.x, self.y, self.content.width, 0),
                self.style(layout::HEAD_SUB, HEAD_DESCRIPTION_LINE, WEIGHT_BODY),
                true,
                false,
            );
        }
    }

    fn button_size(&mut self, label: &str, kind: Button, icon: bool) -> (i32, i32) {
        let style = self.style(
            9.0,
            13.0,
            if kind == Button::Primary {
                WEIGHT_TITLE
            } else {
                WEIGHT_BODY
            },
        );
        let pad = self.px(10);
        let icon = if icon { self.px(16) } else { 0 };
        let measured = self.text.measure_styled(label, style).ceil() as i32;
        let width = (measured + 2 * pad + icon + 1).min((self.content.width / 2).max(1));
        let lines =
            self.text
                .measure_wrapped_styled(label, style, (width - 2 * pad - icon).max(1) as f32);
        (width, self.px(BUTTON_H).max(lines + self.px(6)))
    }

    fn button(&mut self, at: Rect, key: K, kind: Button, enabled: bool, control: Control) {
        self.page.elements.push(Element::Button(
            at,
            tr::t(key).into(),
            kind,
            enabled,
            control,
        ));
    }

    fn back(&mut self) {
        let (w, h) = self.button_size(&tr::t(K::AccountBack), Button::Normal, true);
        self.button(
            rect(self.content.x, self.y, w, h),
            K::AccountBack,
            Button::Normal,
            true,
            Control::Back,
        );
        self.y += h + self.px(8);
    }

    fn card(&mut self, title: K, action: Option<(K, Control, bool)>, body: impl FnOnce(&mut Self)) {
        self.y += self.px(layout::CARD_GAP);
        let outer = self.content;
        let top = self.y;
        let pad = self.px(layout::CARD_PAD) + 1;
        let pad_y = self.px(CARD_PAD_Y) + 1;
        self.content.x += pad;
        self.content.width = (self.content.width - 2 * pad).max(1);
        self.y += pad_y;
        let index = self.page.elements.len();
        self.page
            .elements
            .push(Element::Card(rect(outer.x, top, outer.width, 0)));
        let (width, height) = action.as_ref().map_or((0, 0), |(key, _, _)| {
            self.button_size(&tr::t(*key), Button::Primary, true)
        });
        let header_width =
            (self.content.width - if width > 0 { width + self.px(8) } else { 0 }).max(1);
        let style = self.style(11.5, CARD_HEADER_H as f32, WEIGHT_TITLE);
        let title_height =
            self.text
                .measure_wrapped_styled(&tr::t(title), style, header_width as f32);
        let header_height = title_height.max(height).max(self.px(CARD_HEADER_H));
        self.text(
            &tr::t(title),
            rect(
                self.content.x,
                self.y + (header_height - title_height) / 2,
                header_width,
                title_height,
            ),
            style,
            false,
            false,
        );
        if let Some((label, control, enabled)) = action {
            self.button(
                rect(
                    self.content.x + self.content.width - width,
                    self.y + (header_height - height) / 2,
                    width,
                    height,
                ),
                label,
                Button::Primary,
                enabled,
                control,
            );
        }
        self.y += header_height + self.px(CARD_HEADER_GAP);
        body(self);
        self.y += pad_y;
        self.page.elements[index] = Element::Card(rect(outer.x, top, outer.width, self.y - top));
        self.content = outer;
    }

    fn note(&mut self, note: &str, error: bool) {
        self.y += self.text(
            note,
            rect(self.content.x, self.y, self.content.width, 0),
            self.style(11.0, 17.0, WEIGHT_BODY),
            !error,
            error,
        );
    }

    fn status(&mut self, state: &Accounts) {
        if let Some(error) = state.error.as_deref() {
            self.note(&tr::t(error_key(error)), true);
        }
        if let Some(form) = state.complete {
            self.note(
                &tr::t(if form == Form::Delete {
                    K::AccountDeleted
                } else {
                    K::AccountUpdated
                }),
                false,
            );
        }
    }

    fn row(&mut self, row: Row) {
        let x = self.content.x;
        let w = self.content.width;
        let avatar = if row.avatar.is_some() {
            self.px(AVATAR) + self.px(ROW_GAP)
        } else {
            0
        };
        let (bw, bh) = row.action.as_ref().map_or((0, 0), |(key, _, kind, _)| {
            self.button_size(&tr::t(*key), *kind, false)
        });
        let amount = if bw > 0 { bw + self.px(ROW_GAP) } else { 0 };
        let tw = (w - avatar - amount).max(1);
        let title_style = self.style(11.0, 16.0, WEIGHT_LABEL);
        let detail_style = self.style(9.0, 13.0, WEIGHT_BODY);
        let title = one_line(self.text, &row.title, title_style, tw);
        let detail_h = if row.detail.is_empty() {
            0
        } else {
            self.text
                .measure_wrapped_styled(&row.detail, detail_style, tw as f32)
        };
        let th = self.px(16) + detail_h;
        let h = self
            .px(ROW_H)
            .max(bh.max(th).max(self.px(AVATAR)) + 2 * self.px(7));
        self.page
            .elements
            .push(Element::Rule(rect(x, self.y, w, 1)));
        self.text(
            &title,
            rect(x + avatar, self.y + (h - th) / 2, tw, self.px(16)),
            title_style,
            false,
            false,
        );
        self.text(
            &row.detail,
            rect(
                x + avatar,
                self.y + (h - th) / 2 + self.px(16),
                tw,
                detail_h,
            ),
            detail_style,
            true,
            false,
        );
        if let Some((name, color)) = row.avatar {
            self.page.elements.push(Element::Avatar(
                rect(
                    x,
                    self.y + (h - self.px(AVATAR)) / 2,
                    self.px(AVATAR),
                    self.px(AVATAR),
                ),
                name,
                color,
            ));
        }
        if let Some((key, action, kind, enabled)) = row.action {
            self.button(
                rect(x + w - bw, self.y + (h - bh) / 2, bw, bh),
                key,
                kind,
                enabled,
                action,
            );
        }
        self.y += h;
    }

    fn actions(&mut self, buttons: &[(K, Button, Control, bool)]) {
        self.y += self.px(16);
        let mut x = self.content.x;
        let mut tallest = 0;
        for (key, kind, action, enabled) in buttons {
            let (w, h) = self.button_size(&tr::t(*key), *kind, false);
            if x + w > self.content.x + self.content.width && tallest > 0 {
                self.y += tallest + self.px(ACTION_GAP);
                x = self.content.x;
                tallest = 0;
            }
            self.button(rect(x, self.y, w, h), *key, *kind, *enabled, action.clone());
            x += w + self.px(ACTION_GAP);
            tallest = tallest.max(h);
        }
        self.y += tallest;
    }

    fn list(&mut self, state: &Accounts) {
        self.heading(&tr::t(K::Accounts), &tr::t(K::AccountsSubtitle));
        if state.snapshot.is_some() {
            self.status(state);
        }
        self.card(
            K::LocalAccounts,
            Some((
                K::AccountAdd,
                Control::Form(Form::Create),
                state.snapshot.is_some() && !state.busy(),
            )),
            |view| {
                if state.busy() {
                    view.note(&tr::t(K::AccountLoading), false);
                } else if let Some(data) = &state.snapshot {
                    let mut users: Vec<_> = data.users.iter().collect();
                    users.sort_by_key(|user| (user.uid != data.caller, user.uid));
                    if users.is_empty() {
                        view.note(&tr::t(K::AccountEmpty), false);
                    }
                    for user in users {
                        let detail = identity(user, data.caller, true);
                        view.row(Row::new(display(user), detail).avatar(user).action(
                            K::AccountView,
                            Control::User(user.uid),
                            true,
                        ));
                    }
                } else {
                    view.note(&tr::t(K::AccountLoadError), true);
                    view.actions(&[(K::AccountRetry, Button::Normal, Control::Retry, true)]);
                }
            },
        );
        self.card(K::AccountLoginMode, None, |view| {
            match state.snapshot.as_ref() {
                Some(data) if data.pending => view.row(Row::new(
                    tr::t(K::AccountLoginPending),
                    tr::t(K::AccountAfterRestart),
                )),
                Some(data) if data.legacy => view.row(
                    Row::new(tr::t(K::AccountLegacy), tr::t(K::AccountLegacyNote)).action(
                        K::AccountLoginEnable,
                        Control::Form(Form::Migrate),
                        !state.busy(),
                    ),
                ),
                _ => view.row(Row::new(tr::t(K::AccountLogin), tr::t(K::AccountLoginNote))),
            }
        });
    }

    fn detail(&mut self, state: &Accounts, user: &User) {
        self.back();
        self.heading(
            display(user),
            &identity(
                user,
                state.snapshot.as_ref().map_or(u32::MAX, |data| data.caller),
                false,
            ),
        );
        self.status(state);
        let myself = state.myself();
        let last_admin = user.admin
            && !user.disabled
            && state.snapshot.as_ref().is_some_and(|data| {
                data.users
                    .iter()
                    .filter(|entry| entry.admin && !entry.disabled)
                    .count()
                    == 1
            });
        let has_sessions = !user.sessions.is_empty();
        let restriction = if myself {
            Some(K::AccountProtected)
        } else if last_admin {
            Some(K::AccountLastAdmin)
        } else {
            None
        };
        self.card(K::AccountProfile, None, |view| {
            view.row(
                Row::new(tr::t(K::AccountProfileLabel), display(user))
                    .avatar(user)
                    .action(K::AccountEdit, Control::Form(Form::Profile), true),
            )
        });
        self.card(K::Accounts, None, |view| {
            let password = if myself {
                K::AccountChangePassword
            } else {
                K::AccountResetPassword
            };
            view.row(Row::new(tr::t(K::AccountPassword), tr::t(password)).action(
                password,
                Control::Form(Form::Password),
                true,
            ));
            let role_text = if last_admin {
                format!("{} · {}", role(user.admin), tr::t(K::AccountLastAdmin))
            } else {
                role(user.admin).into()
            };
            view.row(Row::new(tr::t(K::AccountType), role_text).action(
                K::AccountChangeType,
                Control::Form(Form::Role),
                restriction.is_none(),
            ));
            let status = restriction.unwrap_or(if user.disabled {
                K::AccountLoginBlocked
            } else {
                K::AccountLoginAllowed
            });
            view.row(
                Row::new(tr::t(K::AccountLoginPermission), tr::t(status)).action(
                    if user.disabled {
                        K::AccountEnable
                    } else {
                        K::AccountDisable
                    },
                    Control::Form(Form::Disable),
                    !myself && (user.disabled || (!last_admin && !has_sessions)),
                ),
            );
        });
        self.card(K::AccountSessions, None, |view| {
            let title = if has_sessions {
                tr::one(K::AccountSessionCount, user.sessions.len())
            } else {
                tr::t(K::AccountNoSessions).into()
            };
            let detail = if has_sessions {
                tr::t(K::AccountLocalSession)
            } else {
                String::new()
            };
            view.row(Row::new(title, detail).action(
                K::AccountViewSessions,
                Control::Sessions,
                true,
            ));
        });
        self.card(K::AccountDelete, None, |view| {
            view.row(
                Row::new(
                    tr::t(K::AccountRemove),
                    tr::t(restriction.unwrap_or(if has_sessions {
                        K::AccountCloseSessions
                    } else {
                        K::AccountKeepHome
                    })),
                )
                .danger(
                    K::AccountDelete,
                    Control::Form(Form::Delete),
                    restriction.is_none() && !has_sessions,
                ),
            )
        });
    }

    fn sessions(&mut self, state: &Accounts, user: &User) {
        self.back();
        self.heading(&tr::t(K::AccountSessions), display(user));
        self.status(state);
        self.card(K::AccountLocalSessions, None, |view| {
            if user.sessions.is_empty() {
                view.note(&tr::t(K::AccountNoSessions), false);
            }
            for session in &user.sessions {
                let current =
                    state.myself() && std::env::var("XDG_SESSION_ID").as_ref() == Ok(session);
                view.row(
                    Row::new(
                        tr::t(if current {
                            K::AccountCurrent
                        } else {
                            K::AccountLocalSession
                        }),
                        state.session_label(session),
                    )
                    .danger(
                        K::AccountEndSession,
                        Control::End(session.clone()),
                        !state.myself(),
                    ),
                );
            }
        });
    }

    fn form(&mut self, state: &Accounts, form: Form, user: Option<&User>) {
        let title = match form {
            Form::Create => K::AccountAdd,
            Form::Profile => K::AccountEdit,
            Form::Password if state.myself() => K::AccountChangePassword,
            Form::Password => K::AccountResetPassword,
            Form::Role => K::AccountChangeType,
            Form::Disable if user.is_some_and(|user| user.disabled) => K::AccountEnable,
            Form::Disable => K::AccountDisable,
            Form::Delete => K::AccountDelete,
            Form::Terminate => K::AccountEndSession,
            Form::Migrate => K::AccountLoginEnable,
        };
        let subtitle = if form == Form::Create {
            tr::t(K::AccountCreatedNote)
        } else {
            user.map_or("", display).to_string()
        };
        self.back();
        self.heading(&tr::t(title), &subtitle);
        self.card(title, None, |view| {
            let outer = view.content;
            view.content.width = view.content.width.min(view.px(FORM_WIDTH));
            let error = state.error.as_deref();
            let text = |key| tr::t(key);
            match form {
                Form::Create => {
                    view.field(
                        K::AccountUsername,
                        Field::Name,
                        matches!(error, Some("invalid" | "exists")),
                    );
                    view.y += view.px(5);
                    view.y += view.text(
                        &text(K::AccountUsernameHint),
                        rect(view.content.x, view.y, view.content.width, 0),
                        view.style(9.0, 13.0, WEIGHT_BODY),
                        true,
                        false,
                    );
                    view.y += view.px(FIELD_GAP);
                    view.field(K::AccountDisplayName, Field::Display, false);
                    view.y += view.px(FIELD_GAP);
                    view.role(state);
                    view.y += view.px(FIELD_GAP);
                    view.passwords(K::AccountPassword, error);
                }
                Form::Profile => {
                    view.field(
                        K::AccountDisplayName,
                        Field::Display,
                        error == Some("invalid"),
                    );
                    view.y += view.px(FIELD_GAP);
                    view.avatars(state);
                }
                Form::Password => {
                    view.passwords(K::AccountNewPassword, error);
                    view.y += view.px(FIELD_GAP);
                    view.note(&text(K::AccountVerify), false);
                }
                Form::Role => {
                    view.role(state);
                    view.y += view.px(FIELD_GAP);
                    view.note(&text(K::AccountRoleNote), false);
                }
                Form::Disable => view.note(
                    &text(if title == K::AccountEnable {
                        K::AccountEnableNote
                    } else {
                        K::AccountDisableNote
                    }),
                    false,
                ),
                Form::Delete => view.note(&text(K::AccountDeleteNote), false),
                Form::Terminate => view.note(
                    &tr::two(
                        K::AccountEndNote,
                        user.map_or("", display),
                        state.session_label(state.session()),
                    ),
                    false,
                ),
                Form::Migrate => view.note(&text(K::AccountMigrateNote), false),
            }
            if let Some(error) = error {
                view.y += view.px(FIELD_GAP);
                view.note(&text(error_key(error)), true);
            }
            view.content = outer;
            let submit = match form {
                Form::Profile | Form::Password => K::AccountSave,
                Form::Role => K::AccountApply,
                _ => title,
            };
            let kind = if matches!(
                title,
                K::AccountDisable | K::AccountDelete | K::AccountEndSession
            ) {
                Button::Danger
            } else {
                Button::Primary
            };
            view.actions(&[
                (K::AccountCancel, Button::Normal, Control::Cancel, true),
                (submit, kind, Control::Submit, true),
            ]);
        });
    }

    fn field_label(&mut self, key: K) {
        self.y += self.text(
            &tr::t(key),
            rect(self.content.x, self.y, self.content.width, 0),
            self.style(10.5, 15.0, WEIGHT_LABEL),
            false,
            false,
        ) + self.px(5);
    }

    fn field(&mut self, key: K, field: Field, error: bool) {
        self.field_label(key);
        self.page.elements.push(Element::Input(
            rect(self.content.x, self.y, self.content.width, self.px(INPUT)),
            field,
            error,
        ));
        self.y += self.px(INPUT);
    }

    fn passwords(&mut self, key: K, error: Option<&str>) {
        self.field(key, Field::Password, error == Some("password"));
        self.y += self.px(FIELD_GAP);
        self.field(
            K::AccountConfirmPassword,
            Field::Confirm,
            error == Some("mismatch"),
        );
    }

    fn role(&mut self, state: &Accounts) {
        self.field_label(K::AccountType);
        self.button(
            rect(self.content.x, self.y, self.content.width, self.px(INPUT)),
            if state.admin {
                K::AccountAdmin
            } else {
                K::AccountStandard
            },
            Button::Role,
            true,
            Control::ChooseRole,
        );
        self.y += self.px(INPUT);
        if state.role_open {
            for admin in [false, true] {
                self.button(
                    rect(self.content.x, self.y, self.content.width, self.px(INPUT)),
                    if admin {
                        K::AccountAdmin
                    } else {
                        K::AccountStandard
                    },
                    Button::Role,
                    true,
                    Control::Admin(admin),
                );
                self.y += self.px(INPUT);
            }
        }
    }

    fn avatars(&mut self, state: &Accounts) {
        self.field_label(K::AccountAvatar);
        let mut x = self.content.x;
        let height = self.px(57);
        for (id, key) in [
            (0, K::AccountAvatarDefault),
            (3, K::AccountAvatarMint),
            (1, K::AccountAvatarBlue),
            (2, K::AccountAvatarViolet),
            (4, K::AccountAvatarAmber),
        ] {
            let w = self
                .button_size(&tr::t(key), Button::Normal, false)
                .0
                .max(self.px(54))
                .min(self.content.width);
            if x + w > self.content.x + self.content.width {
                self.y += height + self.px(8);
                x = self.content.x;
            }
            self.button(
                rect(x, self.y, w, height),
                key,
                if id == state.avatar {
                    Button::Selected
                } else {
                    Button::Avatar
                },
                true,
                Control::Avatar(id),
            );
            x += w + self.px(8);
        }
        self.y += height;
    }
}

fn one_line(text: &mut TextRenderer, value: &str, style: TextStyle, width: i32) -> String {
    if text.measure_styled(value, style) <= width as f32 {
        return value.into();
    }
    let suffix = "…";
    let mut result = String::new();
    for ch in value.chars() {
        result.push(ch);
        if text.measure_styled(&format!("{result}{suffix}"), style) > width as f32 {
            result.pop();
            break;
        }
    }
    result.push_str(suffix);
    result
}

fn identity(user: &User, caller: u32, show_role: bool) -> String {
    let mut items = vec![user.name.clone()];
    if user.uid == caller {
        items.push(tr::t(K::AccountCurrent));
    }
    if show_role {
        items.push(role(user.admin));
    }
    if user.disabled {
        items.push(tr::t(K::AccountDisabled));
    }
    items.join(" · ")
}
