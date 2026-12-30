use super::{ConnectionPage, Control};
use crate::reflow::{Column, Paint, Rect};
use crate::{Action, UpdateInfo, tr};

pub(in crate::reflow) struct SystemPage([ConnectionPage; 3]);

impl SystemPage {
    pub(in crate::reflow) fn updates(
        paint: &mut Paint<'_>,
        column: &mut Column,
        bounds: Rect,
        update: &UpdateInfo,
    ) -> Self {
        let mut current = ConnectionPage::new(paint, bounds, tr::t(tr::Key::CurrentSystem));
        current.row(
            paint,
            tr::one(
                tr::Key::ImmutableCurrent,
                update.current.as_deref().unwrap_or("Aurora"),
            ),
            tr::t(tr::Key::SignedBeforeStage),
            [Control::primary(
                tr::Key::CheckUpdates,
                (update.phase != "checking").then_some(Action::UpdateCheck),
            )],
            None,
        );
        current.finish(paint, column, "");

        let bounds = current.card.next(paint.px(16));
        let mut available = ConnectionPage::new(paint, bounds, tr::t(tr::Key::AvailableUpdate));
        let (headline, detail) = update.headline();
        if update.update_available && update.phase == "idle" {
            available.indicator = tr::t(tr::Key::RebootTonight).into();
        }
        available.row(
            paint,
            headline,
            detail,
            [
                Control::button(
                    tr::Key::Download,
                    (update.update_available && update.phase == "idle")
                        .then_some(Action::UpdateDownload),
                ),
                Control::primary(
                    tr::Key::Install,
                    (update.phase == "staged").then_some(Action::UpdateApply),
                ),
            ],
            None,
        );
        if let Some(fraction) = update.transfer_fraction() {
            available.progress = Some((fraction * 100.0).floor() as u8);
            if update.download_bytes_per_second.is_some()
                && update.error.is_empty()
                && std::env::var_os("AURORA_LAYOUT_DUMP").is_some()
            {
                let row = &available.rows[0].row;
                eprintln!(
                    "settings-download row={} detail_height={} meter_height={} rate={}",
                    row.height,
                    row.detail_h,
                    paint.px(4),
                    row.detail,
                );
            }
        }
        if let Some(staged) = &update.staged {
            available.row(paint, tr::one(tr::Key::StagedImage, staged), "", None, None);
        }
        available.finish(paint, column, "");

        let bounds = available.card.next(paint.px(16));
        let mut channel = ConnectionPage::new(paint, bounds, tr::t(tr::Key::UpdateChannel));
        channel.indicator = tr::t(tr::Key::ReadOnly).into();
        channel.row(
            paint,
            tr::t(tr::Key::ReleaseChannel),
            tr::t(tr::Key::StableChannelDetail),
            None,
            None,
        );
        channel.row(
            paint,
            tr::t(tr::Key::Rollback),
            tr::t(tr::Key::RollbackDetail),
            [Control::button(
                tr::Key::Rollback,
                Some(Action::UpdateRollback),
            )],
            None,
        );
        channel.finish(paint, column, &tr::t(tr::Key::UpdatePolicyNote));
        Self([current, available, channel])
    }

    pub(in crate::reflow) fn draw(
        &self,
        paint: &mut Paint<'_>,
        column: &mut Column,
        offset: i32,
        height: i32,
    ) {
        column.clip_to_viewport(offset, height);
        for card in &self.0 {
            card.draw_card(paint, column, offset, height);
        }
    }
}
