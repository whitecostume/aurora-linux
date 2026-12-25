use aurora_common::settings::Settings;
use aurora_text::{TextColor, WEIGHT_LIGHT};

use super::{Card, Column, Paint, Rect, Row, color, fill, rect, stroke};
use crate::{Action, layout, tr};

const LOCK_PREVIEW_HEIGHT: i32 = 150;
const LOCK_CARD_WIDTH: i32 = 220;

impl Paint<'_> {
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
        col.canvas.fill_radial_gradient(
            at.into(),
            10.,
            (0.7, 0.2),
            (0.9 * 0.65, 0.8 * 0.65),
            [TextColor::rgb(15, 46, 36), TextColor::rgb(5, 8, 9)],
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
            &aurora_i18n::lock_date(2026, 12, 4, 4),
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
