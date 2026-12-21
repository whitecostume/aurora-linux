use aurora_common::{
    i18n,
    settings::{Settings, Wallpaper},
    wallpaper::{self, Studio},
};
use aurora_text::{TextColor, WEIGHT_LIGHT};

use super::{Card, Column, Paint, Rect, Row, color, fill, rect, stroke};
use crate::{Action, layout, tr};

// settings-accessibility.css .wall, .wall-grid and .phoneprev.
const WALL_HEIGHT: i32 = 110;
const WALL_GAP: i32 = 8;
const LOCK_PREVIEW_HEIGHT: i32 = 150;
const LOCK_CARD_WIDTH: i32 = 220;
const SAMPLE_WIDTH: usize = 512;
const SAMPLE_HEIGHT: usize = 288;

pub(super) struct WallpaperPreviews {
    dark: Option<Vec<u8>>,
    light: Option<Vec<u8>>,
}

impl WallpaperPreviews {
    pub(super) fn load() -> Self {
        let sample = |studio| {
            wallpaper::load(studio, SAMPLE_WIDTH as i32, SAMPLE_HEIGHT as i32, 1.0)
                .map(|loaded| loaded.pixels)
        };
        Self {
            dark: sample(Studio::Dark),
            light: sample(Studio::Light),
        }
    }

    fn sample(&self, at: Rect, dark: bool, x: f32, y: f32) -> TextColor {
        let source = if dark { &self.dark } else { &self.light };
        let tx = (x - at.x as f32) / at.width as f32;
        let ty = (y - at.y as f32) / at.height as f32;
        if let Some(pixels) = source {
            let scale = (at.width as f32 / SAMPLE_WIDTH as f32)
                .max(at.height as f32 / SAMPLE_HEIGHT as f32);
            let x = SAMPLE_WIDTH as f32 / 2.0 + (tx - 0.5) * at.width as f32 / scale;
            let y = SAMPLE_HEIGHT as f32 / 2.0 + (ty - 0.5) * at.height as f32 / scale;
            let index = (y as usize * SAMPLE_WIDTH + x as usize) * 4;
            if let Some(pixel) = pixels.get(index..index + 3) {
                return TextColor::rgb(pixel[0], pixel[1], pixel[2]);
            }
        }
        let (from, to): ([u8; 3], [u8; 3]) = if dark {
            ([5, 9, 11], [30, 75, 60])
        } else {
            ([244, 248, 246], [200, 222, 214])
        };
        let blend = |i: usize| {
            (f32::from(from[i]) + (f32::from(to[i]) - f32::from(from[i])) * (tx * 0.35 + ty * 0.65))
                .round() as u8
        };
        TextColor::rgb(blend(0), blend(1), blend(2))
    }
}

impl Paint<'_> {
    pub(super) fn wallpaper(
        &mut self,
        col: &mut Column,
        bounds: Rect,
        settings: &Settings,
        previews: &WallpaperPreviews,
    ) {
        let mut card = Card::new(self, bounds);
        let gallery = self.px(WALL_HEIGHT);
        let spacing = self.px(WALL_GAP);
        let (switch_w, switch_h) = self.toggle_size();
        let row_width = (card.inner.width - self.px(12) - switch_w).max(1);
        let row = Row::new(
            self,
            row_width,
            tr::Key::FollowTheme,
            tr::Key::FollowThemeDetail,
        );
        card.finish(gallery + self.px(6) + row.height);
        self.card(col, card.outer, layout::CARD_RADIUS);
        let auto = settings.wallpaper == Wallpaper::Auto;
        self.card_header(
            col,
            card.header(),
            &tr::t(tr::Key::DesktopWallpaper),
            &tr::t(if auto {
                tr::Key::FollowTheme
            } else {
                tr::Key::Manual
            }),
        );
        let available = card.inner.width - spacing;
        for (index, choice) in [Wallpaper::Dark, Wallpaper::Light].into_iter().enumerate() {
            let offset = available * index as i32 / 2;
            let at = rect(
                card.inner.x + offset + index as i32 * spacing,
                card.inner.y,
                available * (index as i32 + 1) / 2 - offset,
                gallery,
            );
            let dark = choice == Wallpaper::Dark;
            let selected = settings.wallpaper.is_dark(settings.dark) == dark;
            col.canvas.fill_rounded_rect_with(
                at.x as f32,
                at.y as f32,
                at.width as f32,
                at.height as f32,
                8.0,
                |x, y| previews.sample(at, dark, x, y),
            );
            stroke(
                &mut col.canvas,
                at,
                8.0,
                color(if selected {
                    self.theme.focus
                } else {
                    self.theme.hairline
                }),
            );
            if selected {
                stroke(
                    &mut col.canvas,
                    rect(at.x + 1, at.y + 1, at.width - 2, at.height - 2),
                    7.0,
                    color(self.theme.focus),
                );
            }
            let label = choice.label();
            let style = self.style(8.0, 11.0);
            let width = (self.text.measure_styled(label, style).ceil() as i32 + 2 * self.px(6))
                .min(at.width - self.px(16));
            let label_height = self.px(11) + 2 * self.px(3);
            let label_at = rect(
                at.x + self.px(8),
                at.y + at.height - self.px(7) - label_height,
                width,
                label_height,
            );
            fill(
                &mut col.canvas,
                label_at,
                4.0,
                TextColor::rgba(
                    4,
                    7,
                    10,
                    if settings.reduce_transparency {
                        255
                    } else {
                        179
                    },
                ),
            );
            self.center(col, label, label_at, style, [255, 255, 255, 255]);
            col.control(at, Action::Wallpaper(choice));
        }
        let y = card.inner.y + gallery + self.px(6);
        row.draw(
            self,
            col,
            rect(card.inner.x, y, card.inner.width, row.height),
            true,
        );
        let switch = rect(
            card.inner.x + card.inner.width - switch_w,
            y + (row.height - switch_h) / 2,
            switch_w,
            switch_h,
        );
        self.appearance_toggle(
            &mut col.canvas,
            switch,
            auto,
            Some(&Action::ToggleWallpaperAuto),
        );
        col.control(switch, Action::ToggleWallpaperAuto);

        let mut lock = Card::new(self, card.next(self.px(16)));
        let choices = [
            (
                tr::Key::SameAsDesktop,
                tr::Key::SameAsDesktopDetail,
                tr::Key::Enabled,
            ),
            (
                tr::Key::BlurStrength,
                tr::Key::BlurStrengthDetail,
                tr::Key::Slight,
            ),
        ];
        let style = self.style(9.0, 13.0);
        let rows = choices.map(|(label, detail, value)| {
            let label_width =
                self.text.measure_styled(&tr::t(value), style).ceil() as i32 + 2 * self.px(8) + 2;
            (
                Row::new(
                    self,
                    (lock.inner.width - self.px(12) - label_width).max(1),
                    label,
                    detail,
                ),
                value,
                label_width,
            )
        });
        lock.finish(rows.iter().map(|(row, _, _)| row.height).sum());
        self.card(col, lock.outer, layout::CARD_RADIUS);
        self.card_header(col, lock.header(), &tr::t(tr::Key::LockWallpaper), "");
        let mut y = lock.inner.y;
        for (index, (row, value, width)) in rows.into_iter().enumerate() {
            row.draw(
                self,
                col,
                rect(lock.inner.x, y, lock.inner.width, row.height),
                index > 0,
            );
            let height = self.px(26);
            let at = rect(
                lock.inner.x + lock.inner.width - width,
                y + (row.height - height) / 2,
                width,
                height,
            );
            fill(&mut col.canvas, at, 6.0, color(self.theme.card()));
            stroke(&mut col.canvas, at, 6.0, color(self.theme.hairline));
            self.center(col, &tr::t(value), at, style, self.theme.text_2);
            y += row.height;
        }
        col.extent = lock.outer.y + lock.outer.height + self.px(layout::CONTENT_PAD_Y);
    }

    pub(super) fn lock_settings(&mut self, col: &mut Column, bounds: Rect, settings: &Settings) {
        let preview = rect(
            bounds.x,
            bounds.y,
            bounds.width,
            self.px(LOCK_PREVIEW_HEIGHT),
        );
        self.lock_preview(col, preview, settings.reduce_transparency);
        let next = rect(
            bounds.x,
            preview.y + preview.height + self.px(16),
            bounds.width,
            0,
        );
        let content = self.toggle_card(
            col,
            next,
            tr::Key::LockContent,
            [
                (
                    tr::Key::ShowMedia,
                    tr::Key::ShowMediaDetail,
                    settings.lock.media,
                    Action::LockMedia,
                ),
                (
                    tr::Key::ShowNotifications,
                    tr::Key::ShowNotificationsDetail,
                    settings.lock.notifications,
                    Action::LockNotifications,
                ),
                (
                    tr::Key::MultiUser,
                    tr::Key::MultiUserDetail,
                    settings.lock.users,
                    Action::LockUsers,
                ),
            ],
        );
        let mut card = Card::new(self, content.next(self.px(16)));
        let style = self.style(9.0, 13.0);
        let width = self
            .text
            .measure_styled(&tr::t(tr::Key::PowerPageLink), style)
            .ceil() as i32
            + 2 * (self.px(10) + 1);
        let row = Row::new(
            self,
            (card.inner.width - width - self.px(12)).max(1),
            tr::Key::LockAfterIdle,
            tr::Key::LockAfterIdleDetail,
        );
        card.finish(row.height);
        self.card(col, card.outer, layout::CARD_RADIUS);
        self.card_header(col, card.header(), &tr::t(tr::Key::AutoLock), "");
        row.draw(
            self,
            col,
            rect(card.inner.x, card.inner.y, card.inner.width, row.height),
            false,
        );
        let height = self.toggle_size().1;
        let at = rect(
            card.inner.x + card.inner.width - width,
            card.inner.y + (row.height - height) / 2,
            width,
            height,
        );
        fill(&mut col.canvas, at, 6.0, color(self.theme.card_hover()));
        stroke(&mut col.canvas, at, 6.0, color(self.theme.hairline));
        self.center(
            col,
            &tr::t(tr::Key::PowerPageLink),
            at,
            style,
            self.theme.text,
        );
        col.control(at, Action::LockAuto);
        col.extent = card.outer.y + card.outer.height + self.px(layout::CONTENT_PAD_Y);
    }

    fn lock_preview(&mut self, col: &mut Column, at: Rect, opaque: bool) {
        col.canvas.fill_rounded_rect_with(
            at.x as f32,
            at.y as f32,
            at.width as f32,
            at.height as f32,
            10.0,
            |x, y| {
                let dx = ((x - at.x as f32) / at.width as f32 - 0.7) / 0.9;
                let dy = ((y - at.y as f32) / at.height as f32 - 0.2) / 0.8;
                let depth = (1.0 - (dx * dx + dy * dy).sqrt() / 0.65).max(0.0) * 0.18;
                TextColor::rgb(
                    (5.0 + 56.0 * depth) as u8,
                    (8.0 + 211.0 * depth) as u8,
                    (9.0 + 151.0 * depth) as u8,
                )
            },
        );
        stroke(&mut col.canvas, at, 10.0, color(self.theme.hairline));
        let width = self.px(LOCK_CARD_WIDTH).min(at.width * 9 / 10);
        let padding = self.px(10) + 1;
        let height =
            2 * padding + self.px(26) + self.px(2) + self.px(11) + self.px(7) + self.px(20);
        let card = rect(
            at.x + (at.width - width) / 2,
            at.y + (at.height - height) / 2,
            width,
            height,
        );
        let border = TextColor::rgba(255, 255, 255, 31);
        fill(
            &mut col.canvas,
            card,
            10.0,
            TextColor::rgba(13, 20, 24, if opaque { 255 } else { 199 }),
        );
        stroke(&mut col.canvas, card, 10.0, border);
        self.center(
            col,
            "15:08",
            rect(card.x, card.y + padding, width, self.px(26)),
            self.style(19.0, 26.0).weight(WEIGHT_LIGHT),
            [237, 246, 242, 255],
        );
        let y = card.y + padding + self.px(26) + self.px(2);
        self.center(
            col,
            &i18n::lock_date(2026, 12, 4, 4),
            rect(card.x, y, width, self.px(11)),
            self.style(8.0, 11.0),
            [196, 209, 204, 255],
        );
        let field = rect(
            card.x + padding,
            y + self.px(11) + self.px(7),
            width - 2 * padding,
            self.px(20),
        );
        fill(
            &mut col.canvas,
            field,
            4.0,
            TextColor::rgba(255, 255, 255, 20),
        );
        stroke(&mut col.canvas, field, 4.0, border);
        self.text(
            col,
            &tr::t(tr::Key::PasswordPlaceholder),
            rect(
                field.x + self.px(6),
                field.y + self.px(5),
                field.width - self.px(12),
                0,
            ),
            self.style(7.0, 10.0),
            [196, 209, 204, 255],
        );
    }
}
