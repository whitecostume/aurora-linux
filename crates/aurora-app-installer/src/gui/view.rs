//! Format-specific labels and metadata for the shared installer layout.
use aurora_apps::{PackageInstaller, Risk};

use super::{App, State};
use crate::{
    appimage::install::Phase,
    backend::{Package, Stage},
    strings,
};

pub(super) struct PermissionRow {
    pub label: String,
    pub risk: Risk,
}

pub(super) struct Presentation {
    pub rows: [String; 6],
    pub eyebrow: String,
    pub glyph: &'static str,
    pub metadata: String,
    pub extra_metadata: Option<String>,
    pub permissions: Vec<PermissionRow>,
    pub progress: (String, String),
    pub show_error: bool,
}

fn state_rows(state: State) -> [String; 6] {
    use strings::Key;
    let keys = match state {
        State::Checking => [
            Key::InstallerCheckingTitle,
            Key::InstallerCheckingDescription,
            Key::InstallerCheckingStatus,
            Key::InstallerCheckingDetail,
            Key::InstallerCheckingSecondary,
            Key::InstallerCheckingPrimary,
        ],
        State::Confirm => [
            Key::InstallerConfirmTitle,
            Key::InstallerConfirmDescription,
            Key::InstallerConfirmStatus,
            Key::InstallerConfirmDetail,
            Key::InstallerConfirmSecondary,
            Key::InstallerConfirmPrimary,
        ],
        State::Replace => [
            Key::InstallerReplaceTitle,
            Key::InstallerReplaceDescription,
            Key::InstallerReplaceStatus,
            Key::InstallerReplaceDetail,
            Key::InstallerReplaceSecondary,
            Key::InstallerReplacePrimary,
        ],
        State::Installing => {
            return [
                strings::t(Key::InstallerInstallingTitle),
                strings::t(Key::InstallerInstallingDescription),
                strings::t(Key::InstallerInstallingStatus),
                strings::installer_progress_copied("46"),
                strings::t(Key::InstallerInstallingSecondary),
                strings::t(Key::InstallerInstallingPrimary),
            ];
        }
        State::Success => [
            Key::InstallerSuccessTitle,
            Key::InstallerSuccessDescription,
            Key::InstallerSuccessStatus,
            Key::InstallerSuccessDetail,
            Key::InstallerSuccessSecondary,
            Key::InstallerSuccessPrimary,
        ],
        State::Error => [
            Key::InstallerErrorTitle,
            Key::InstallerErrorDescription,
            Key::InstallerErrorStatus,
            Key::InstallerErrorDetail,
            Key::InstallerErrorSecondary,
            Key::InstallerErrorPrimary,
        ],
        State::CancelConfirm => [
            Key::InstallerCancelConfirmTitle,
            Key::InstallerCancelConfirmDescription,
            Key::InstallerCancelConfirmStatus,
            Key::InstallerCancelConfirmDetail,
            Key::InstallerCancelConfirmSecondary,
            Key::InstallerCancelConfirmPrimary,
        ],
        State::Cancelled => [
            Key::InstallerCancelledTitle,
            Key::InstallerCancelledDescription,
            Key::InstallerCancelledStatus,
            Key::InstallerCancelledDetail,
            Key::InstallerCancelledSecondary,
            Key::InstallerCancelledPrimary,
        ],
    };
    keys.map(strings::t)
}

fn appimage_progress(phase: Phase, fraction: f32) -> (String, String) {
    use strings::Key;
    let heading = match phase {
        Phase::Copy => strings::t(Key::InstallerInstallingStatus),
        Phase::Metadata => strings::t(Key::InstallerPhaseMetadata),
        Phase::Register => strings::t(Key::InstallerPhaseRegister),
    };
    let percent = format!("{:.0}", fraction * 100.0);
    (heading, strings::installer_progress_copied(&percent))
}

impl Presentation {
    pub fn for_app(app: &App) -> Self {
        use strings::Key;
        let mut rows = state_rows(app.state);
        let flatpak = matches!(app.format, PackageInstaller::Flatpak);
        let flat_reference = app.flatpak();
        let kind = if flatpak {
            app.path
                .extension()
                .filter(|ext| ext.eq_ignore_ascii_case("flatpakref"))
                .map_or("Flatpak", |_| "Flatpakref")
        } else {
            "AppImage"
        };
        let mut raw_permissions = Vec::new();
        if flatpak {
            match app.state {
                State::Confirm | State::Replace => {
                    if app.state == State::Replace {
                        rows[1] = strings::t(Key::InstallerFlatpakReplace);
                    }
                    rows[2] = strings::t(Key::InstallerFlatpakPermissions);
                    rows[3] = strings::t(Key::InstallerFlatpakUnknown);
                    if let Some(reference) = flat_reference
                        && reference.from_bundle
                    {
                        raw_permissions = reference.permissions();
                        raw_permissions
                            .sort_by_key(|permission| std::cmp::Reverse(permission.risk));
                        rows[3] = if raw_permissions.is_empty() {
                            strings::t(Key::InstallerFlatpakNone)
                        } else {
                            String::new()
                        };
                    }
                }
                State::Installing => rows[1] = strings::t(Key::InstallerFlatpakInstalling),
                State::CancelConfirm => {
                    rows[1] = strings::t(Key::InstallerFlatpakCancelDescription);
                    rows[2] = strings::t(Key::InstallerFlatpakCancelStatus);
                    rows[3] = strings::t(Key::InstallerFlatpakCancelDetail);
                }
                State::Cancelled => {
                    rows[1] = strings::t(Key::InstallerFlatpakCancelled);
                    rows[2] = strings::t(Key::InstallerFlatpakCancelledStatus);
                    rows[3] = strings::t(Key::InstallerFlatpakCancelledDetail);
                }
                State::Error => {
                    rows[1] = strings::t(Key::InstallerFlatpakFailed);
                    rows[2] = strings::t(Key::InstallerFlatpakError);
                    rows[3] = strings::t(Key::InstallerFlatpakErrorDetail);
                }
                State::Success if flat_reference.is_some_and(|reference| reference.is_runtime) => {
                    rows[1] = strings::t(Key::InstallerFlatpakRuntimeSuccess);
                    rows[2] = strings::t(Key::InstallerFlatpakScope);
                    rows[3] = String::new();
                    rows[5] = rows[4].clone();
                }
                _ => {}
            }
        }
        let eyebrow = strings::installer_eyebrow(kind);
        let metadata = if flatpak {
            flat_reference.map_or_else(
                || format!("{kind} · —"),
                |reference| format!("{} · {}", reference.name, reference.branch),
            )
        } else if app.preview {
            format!(
                "Type 2 · {} MiB",
                aurora_i18n::format_fixed_current(24.0, 1)
            )
        } else if let Some(Package::AppImage(source)) = app.source.as_ref() {
            format!(
                "Type 2 · {} MiB",
                aurora_i18n::format_fixed_current(source.size as f64 / 1048576.0, 1)
            )
        } else {
            "AppImage · —".to_string()
        };
        let progress = match app.stage {
            Stage::AppImage(phase) => appimage_progress(phase, app.progress),
            Stage::Resolve => (
                strings::t(Key::InstallerFlatpakResolve),
                strings::t(Key::InstallerFlatpakScope),
            ),
            stage @ (Stage::Download | Stage::Deploy) => {
                let label = if matches!(stage, Stage::Deploy) {
                    strings::t(Key::InstallerFlatpakDeploy)
                } else {
                    strings::t(Key::InstallerFlatpakDownload)
                };
                let percent = format!("{:.0}%", app.progress * 100.0);
                let detail = app
                    .progress_target
                    .as_ref()
                    .map_or_else(|| percent.clone(), |target| format!("{target} · {percent}"));
                (label, detail)
            }
        };

        let permissions = raw_permissions
            .into_iter()
            .map(|permission| {
                let label = match permission.label {
                    "Network access" => strings::t(Key::InstallerPermNetwork),
                    "Full access to your home folder" => strings::t(Key::InstallerPermHome),
                    "Wayland display" => strings::t(Key::InstallerPermWayland),
                    other => other.to_string(),
                };
                PermissionRow {
                    label,
                    risk: permission.risk,
                }
            })
            .collect();
        Self {
            rows,
            eyebrow,
            glyph: if flatpak { "F" } else { "A" },
            metadata,
            extra_metadata: flat_reference
                .and_then(|reference| reference.runtime())
                .map(|runtime| {
                    format!("{} · {}", strings::t(Key::InstallerFlatpakRuntime), runtime)
                }),
            permissions,
            progress,
            show_error: flatpak,
        }
    }
}
