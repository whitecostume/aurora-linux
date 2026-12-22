//! Format-specific labels and metadata for the shared installer layout.
use aurora_apps::{PackageInstaller, Permission};
use aurora_common::i18n::{self, Language};

use super::{App, State};
use crate::{
    backend::{Package, Stage},
    copy, flatpak_copy,
};

pub(super) struct Presentation {
    pub rows: [&'static str; 6],
    pub eyebrow: String,
    pub glyph: &'static str,
    pub metadata: String,
    pub extra_metadata: Option<String>,
    pub permissions: Vec<Permission>,
    pub progress: (String, String),
    pub show_error: bool,
}

impl Presentation {
    pub fn for_app(app: &App) -> Self {
        let mut rows = copy::rows(app.state.name());
        let flatpak = matches!(app.format, PackageInstaller::Flatpak);
        let flat_reference = app.flatpak();
        let flat_copy = flatpak_copy::text();
        let kind = if flatpak {
            app.path
                .extension()
                .filter(|ext| ext.eq_ignore_ascii_case("flatpakref"))
                .map_or("Flatpak", |_| "Flatpakref")
        } else {
            "AppImage"
        };
        let mut permissions = Vec::new();
        if flatpak {
            match app.state {
                State::Confirm | State::Replace => {
                    if app.state == State::Replace {
                        rows[1] = flat_copy.replace;
                    }
                    rows[2] = flat_copy.permissions;
                    rows[3] = flat_copy.unknown;
                    if let Some(reference) = flat_reference
                        && reference.from_bundle
                    {
                        permissions = reference.permissions();
                        permissions.sort_by_key(|permission| std::cmp::Reverse(permission.risk));
                        rows[3] = if permissions.is_empty() {
                            flat_copy.none
                        } else {
                            ""
                        };
                    }
                }
                State::Installing => rows[1] = flat_copy.installing,
                State::CancelConfirm => {
                    rows[1] = flat_copy.cancel_description;
                    rows[2] = flat_copy.cancel_status;
                    rows[3] = flat_copy.cancel_detail;
                }
                State::Cancelled => {
                    rows[1] = flat_copy.cancelled;
                    rows[2] = flat_copy.cancelled_status;
                    rows[3] = flat_copy.cancelled_detail;
                }
                State::Error => {
                    rows[1] = flat_copy.failed;
                    rows[2] = flat_copy.error;
                    rows[3] = flat_copy.error_detail;
                }
                State::Success if flat_reference.is_some_and(|reference| reference.is_runtime) => {
                    rows[1] = flat_copy.runtime_success;
                    rows[2] = flat_copy.scope;
                    rows[3] = "";
                    rows[5] = rows[4];
                }
                _ => {}
            }
        }
        let eyebrow = if i18n::language() == Language::ZhCn {
            format!("本地应用 · {kind}")
        } else {
            format!("Local app · {kind}")
        };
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
            Stage::AppImage(phase) => copy::progress(phase, app.progress),
            Stage::Resolve => (flat_copy.resolve.to_owned(), flat_copy.scope.to_owned()),
            stage @ (Stage::Download | Stage::Deploy) => {
                let label = if matches!(stage, Stage::Deploy) {
                    flat_copy.deploy
                } else {
                    flat_copy.download
                };
                let percent = format!("{:.0}%", app.progress * 100.0);
                let detail = app
                    .progress_target
                    .as_ref()
                    .map_or_else(|| percent.clone(), |target| format!("{target} · {percent}"));
                (label.to_owned(), detail)
            }
        };

        for permission in &mut permissions {
            permission.label = match permission.label {
                "Network access" => flat_copy.examples[0],
                "Full access to your home folder" => flat_copy.examples[1],
                "Wayland display" => flat_copy.examples[2],
                other => other,
            };
        }
        Self {
            rows,
            eyebrow,
            glyph: if flatpak { "F" } else { "A" },
            metadata,
            extra_metadata: flat_reference
                .and_then(|reference| reference.runtime())
                .map(|runtime| format!("{} · {}", flat_copy.runtime, runtime)),
            permissions,
            progress,
            show_error: flatpak,
        }
    }
}
