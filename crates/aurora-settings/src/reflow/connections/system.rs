use super::{ConnectionPage, Control};
use crate::reflow::{Column, Paint, Rect};
use crate::{Action, SandboxSummary, UpdateInfo, tr};

pub(in crate::reflow) struct SystemPage([ConnectionPage; 3]);

impl SystemPage {
    pub(in crate::reflow) fn permissions(
        paint: &mut Paint<'_>,
        column: &mut Column,
        bounds: Rect,
        sandbox: &SandboxSummary,
        launches: &[(String, String)],
    ) -> Self {
        let mut guarantees = ConnectionPage::new(paint, bounds, "App Space");
        guarantees.indicator = tr::t(tr::Key::Enabled).into();
        guarantees.row(
            paint,
            tr::t(tr::Key::SystemReadOnly),
            tr::t(tr::Key::SystemReadOnlyDetail),
            [Control::value(tr::Key::ReadOnly)],
            None,
        );
        guarantees.row(
            paint,
            tr::t(tr::Key::AppWriteScope),
            tr::t(tr::Key::AppWriteScopeDetail),
            [Control::value(tr::Key::Restricted)],
            None,
        );
        guarantees.row(
            paint,
            tr::t(tr::Key::AuditLog),
            tr::t(tr::Key::AuditLogDetail),
            None,
            None,
        );
        guarantees.finish(paint, column, "");

        let bounds = guarantees.card.next(paint.px(16));
        let mut apps = ConnectionPage::new(paint, bounds, &tr::t(tr::Key::Apps));
        let summary = tr::two(tr::Key::SandboxSummary, sandbox.total, sandbox.with_network);
        if sandbox.apps.is_empty() {
            apps.row(
                paint,
                tr::t(tr::Key::NoAppSpaces),
                tr::t(tr::Key::NoAppSpacesDetail),
                None,
                None,
            );
        }
        for app in &sandbox.apps {
            let key = if app.network {
                tr::Key::NetworkPolicyOn
            } else {
                tr::Key::NetworkPolicyOff
            };
            apps.row(
                paint,
                app.id.to_string(),
                tr::one(key, app.memory_mb),
                [Control::toggle(
                    app.network,
                    Action::AppNetwork(app.id.clone()),
                )],
                None,
            );
        }
        apps.finish(paint, column, "");
        apps.indicator = summary.into();

        let bounds = apps.card.next(paint.px(16));
        let mut audit = ConnectionPage::new(paint, bounds, &tr::t(tr::Key::RecentLaunches));
        audit.indicator = tr::t(tr::Key::ArgsNotRecorded).into();
        if launches.is_empty() {
            audit.row(
                paint,
                tr::t(tr::Key::NoAuditRecords),
                tr::t(tr::Key::NoAuditRecordsDetail),
                None,
                None,
            );
        }
        for (id, program) in launches {
            audit.row(paint, id.clone(), program.clone(), None, None);
        }
        audit.finish(paint, column, &tr::t(tr::Key::PermissionsNote));
        Self([guarantees, apps, audit])
    }

    pub(in crate::reflow) fn updates(
        paint: &mut Paint<'_>,
        column: &mut Column,
        bounds: Rect,
        update: &UpdateInfo,
    ) -> Self {
        let mut current = ConnectionPage::new(paint, bounds, &tr::t(tr::Key::CurrentSystem));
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
        let mut available = ConnectionPage::new(paint, bounds, &tr::t(tr::Key::AvailableUpdate));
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
                    (update.phase == "staged" || update.flatpak_updates > 0)
                        .then_some(Action::UpdateApply),
                ),
            ],
            None,
        );
        if update.phase == "downloading" {
            available.progress = Some((update.progress.clamp(0.0, 1.0) * 100.0).round() as u8);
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
        let mut channel = ConnectionPage::new(paint, bounds, &tr::t(tr::Key::UpdateChannel));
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
