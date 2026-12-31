//! Aurora AI: the typed action protocol, deterministic local planner and
//! approval session.
//!
//! The service is deliberately not a model: it turns a small set of explicit
//! local requests into [`AiAction`]s, shows the plan, and only executes after
//! the user approves it with the plan's nonce. A model, when one is added,
//! must emit the same typed actions — nothing here ever builds a shell string
//! from user or model text.
//!
//! The split in this module is deliberate:
//!
//! * [`Planner`] is pure: registry + settings + prompt in, [`AiPlan`] out.
//! * [`Session`] is the approval state machine and has no I/O.
//! * [`record_plan`]/[`record_execution`] extend the appd audit chain.
//! * [`History`] is the small UI-facing record kept in the state directory.
//!
//! The service binary wires those together over `$XDG_RUNTIME_DIR/aurora-ai.sock`
//! and is the only process that spawns or writes anything.
//!
//! # Wire protocol
//!
//! One JSON object per line in each direction, tagged by `type`:
//!
//! * requests: `plan`, `execute`, `undo`, `cancel`, `history`.
//! * responses: `plan`, `started`, `progress`, `done`, `cancelled`, `undone`,
//!   `error`, `history`.
//!
//! Execution streams `started` (total), one `progress` per completed action
//! (done/total and a per-file detail), then `done` with a human undo hint. A
//! plan that fails halfway returns `error` but keeps the typed inverse of the
//! completed part; the shell can send `undo { plan_id }` and receive either
//! `undone { plan_id, detail }` or an `error` describing a partial undo. `undo`
//! is one-shot and lives for the service's lifetime (bounded by
//! [`UNDO_CAP`]). `cancel` answers `cancelled { plan_id, detail }` immediately;
//! if the plan is already executing, the executor rolls the completed moves
//! back and sends a second `cancelled` carrying the rollback detail.
//!
//! Adding a request or response variant is a deliberate protocol change: the
//! shell matches `AiResponse` exhaustively, so it must gain an arm in the same
//! change.

use std::{
    collections::{HashMap, VecDeque},
    env, fs,
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use anyhow::{Context, Result};
pub use aurora_ai_proto::*;
use aurora_apps::{AppEntry, AppSource, Registry};
use aurora_common::i18n::Language;

pub mod l10n {
    include!(concat!(env!("OUT_DIR"), "/i18n_ai.rs"));
}
use aurora_common::ipc::{
    CONTROL_SOCKET_NAME, ControlClientError, ControlRequest, OutputInfo, control_call,
};
use aurora_common::settings::Settings;
use serde::{Deserialize, Serialize};

/// Localized display label for a [`SettingKey`] inside the AI service.
pub fn setting_key_label(key: SettingKey) -> String {
    match key {
        SettingKey::Dark => l10n::t(l10n::Key::AiKeyDark),
        SettingKey::ReduceMotion => l10n::t(l10n::Key::AiKeyReduceMotion),
        SettingKey::ReduceTransparency => l10n::t(l10n::Key::AiKeyReduceTransparency),
    }
}

/// A plan that has not been approved yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanState {
    AwaitingApproval,
    Executing,
    Done,
    Cancelled,
}

/// Planner errors are user-facing strings, not panics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiError {
    EmptyPrompt,
    Unsupported(String),
    NoMatch(String),
    Rejected(String),
    Expired,
    Execution(String),
}

impl std::fmt::Display for AiError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyPrompt => formatter.write_str(&l10n::t(l10n::Key::AiEmptyPrompt)),
            Self::Unsupported(message) | Self::NoMatch(message) | Self::Rejected(message) => {
                formatter.write_str(message)
            }
            Self::Expired => formatter.write_str(&l10n::t(l10n::Key::AiExpired)),
            Self::Execution(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for AiError {}

/// One completed filesystem or settings change, in the order it happened.
///
/// The planner's [`AiPlan::undo`] string is for the drawer; this type is what
/// the executor accumulates and what [`Session`] keeps. A rename is its own
/// variant rather than a move so a history/audit reader can tell them apart,
/// even though reversing both is the same two-path operation.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum UndoOp {
    Move { from: PathBuf, to: PathBuf },
    Rename { from: PathBuf, to: PathBuf },
    Setting { key: SettingKey, value: bool },
}

/// The typed inverse of one plan.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct UndoRecord {
    pub ops: Vec<UndoOp>,
}

impl UndoRecord {
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn push(&mut self, op: UndoOp) {
        self.ops.push(op);
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }
}

/// What reversing a record achieved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UndoOutcome {
    /// File and rename operations that were reversed.
    pub restored: usize,
    /// Old setting values for the caller to write (the service owns the file).
    pub settings: Vec<(SettingKey, bool)>,
    /// One human-readable line per operation that could not be reversed.
    pub failures: Vec<String>,
}

/// Why a path was refused.
///
/// The variants are the contract the planner and the executor share: the
/// caller turns them into the language's own message, with the file name it
/// already has.
#[derive(Debug)]
pub enum PathError {
    /// Lexically outside the allowed root, or containing `..`.
    Outside,
    /// An existing component under the root is a symlink.
    Symlink,
    /// The path exists but is not a regular file (or, for a directory, a dir).
    NotRegular,
    /// The path does not exist.
    Missing,
    Io(std::io::Error),
}

impl std::fmt::Display for PathError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Outside => formatter.write_str("path is outside the allowed folders"),
            Self::Symlink => formatter.write_str("a path component is a symbolic link"),
            Self::NotRegular => formatter.write_str("path is not a regular file"),
            Self::Missing => formatter.write_str("path does not exist"),
            Self::Io(error) => write!(formatter, "{error}"),
        }
    }
}

impl From<std::io::Error> for PathError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// The deterministic local planner.
///
/// There is no model here: a small vocabulary of explicit requests maps to the
/// typed actions the service can execute. Anything else is refused with a
/// message naming what is available, rather than guessing.
pub struct Planner {
    registry: Registry,
    settings: Settings,
    roots: Vec<PathBuf>,
    downloads: Option<PathBuf>,
    documents: Option<PathBuf>,
    pictures: Option<PathBuf>,
}

impl Planner {
    pub fn load() -> Self {
        Self {
            registry: Registry::load(),
            settings: Settings::load(),
            roots: aurora_search::search_roots(),
            downloads: aurora_search::user_dir("XDG_DOWNLOAD_DIR"),
            documents: aurora_search::user_dir("XDG_DOCUMENTS_DIR"),
            pictures: aurora_search::user_dir("XDG_PICTURES_DIR"),
        }
    }

    /// Explicit inputs, used by tests and by a caller that already loaded the
    /// registry and the XDG user directories.
    pub fn with_user_dirs(
        registry: Registry,
        settings: Settings,
        roots: Vec<PathBuf>,
        downloads: Option<PathBuf>,
        documents: Option<PathBuf>,
        pictures: Option<PathBuf>,
    ) -> Self {
        Self {
            registry,
            settings,
            roots,
            downloads,
            documents,
            pictures,
        }
    }

    /// The original constructor, kept for tests that only exercise app,
    /// search and setting intents.
    pub fn new(registry: Registry, settings: Settings, roots: Vec<PathBuf>) -> Self {
        Self::with_user_dirs(registry, settings, roots, None, None, None)
    }

    pub fn plan(&self, prompt: &str) -> Result<AiPlan, AiError> {
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return Err(AiError::EmptyPrompt);
        }
        if prompt.chars().count() > 500 {
            return Err(AiError::Unsupported(
                l10n::t(l10n::Key::AiPromptTooLong).to_string(),
            ));
        }
        let lower = prompt.to_lowercase();
        // File intents come before the setting matcher: a file called
        // `透明.png` is a filename, not a request to change transparency.
        // Rename and move also come before the screenshot words, otherwise
        // "move screenshot.png to Projects" would plan a screen capture.
        if let Some((source, name)) = parse_rename(prompt) {
            return self.rename_plan(prompt, source, name);
        }
        if let Some((source, destination)) = parse_move(prompt) {
            return self.move_plan(prompt, source, destination);
        }
        if self.is_tidy_intent(&lower) {
            return self.tidy_plan(prompt);
        }
        if self.is_display_intent(&lower) {
            return Ok(self.display_plan(prompt));
        }
        if self.is_screenshot_intent(&lower) {
            return self.screenshot_plan(prompt);
        }
        if let Some((key, value)) = self.setting_intent(&lower) {
            return Ok(self.setting_plan(prompt, key, value));
        }
        if let Some(target) = strip_intent_prefix(prompt, l10n::Key::AiIntentOpen) {
            let Some(entry) = find_app(&self.registry, target) else {
                return Err(AiError::NoMatch(l10n::one(l10n::Key::AiNoSuchApp, target)));
            };
            return Ok(self.open_plan(prompt, entry));
        }
        if let Some(query) = strip_intent_prefix(prompt, l10n::Key::AiIntentSearch) {
            if self.roots.is_empty() {
                return Err(AiError::Unsupported(
                    l10n::t(l10n::Key::AiNoSearchDirs).to_string(),
                ));
            }
            return Ok(self.search_plan(prompt, query));
        }
        Err(AiError::Unsupported(l10n::one(
            l10n::Key::AiUnsupported,
            shorten(prompt, 60),
        )))
    }

    fn is_tidy_intent(&self, lower: &str) -> bool {
        if label_matches(lower, aurora_i18n::common::Key::AiSuggestionArchive) {
            return true;
        }
        has_intent(lower, l10n::Key::AiIntentTidyVerb)
            && has_intent(lower, l10n::Key::AiIntentTidyTarget)
    }

    fn is_display_intent(&self, lower: &str) -> bool {
        label_matches(lower, aurora_i18n::common::Key::AiSuggestionDisplay)
            || has_intent(lower, l10n::Key::AiIntentDisplay)
    }

    fn is_screenshot_intent(&self, lower: &str) -> bool {
        label_matches(lower, aurora_i18n::common::Key::AiSuggestionScreenshot)
            || has_intent(lower, l10n::Key::AiIntentScreenshot)
    }

    fn tidy_plan(&self, prompt: &str) -> Result<AiPlan, AiError> {
        let Some(downloads) = self.downloads.clone() else {
            return Err(AiError::Unsupported(
                l10n::t(l10n::Key::AiNoSearchDirs).to_string(),
            ));
        };
        let Some(documents) = self.documents.clone() else {
            return Err(AiError::Unsupported(
                l10n::t(l10n::Key::AiNoSearchDirs).to_string(),
            ));
        };
        if !downloads.is_dir() {
            return Err(AiError::Unsupported(
                l10n::t(l10n::Key::AiNoSearchDirs).to_string(),
            ));
        }
        let files = scan_downloads(&downloads)?;
        if files.is_empty() {
            return Err(AiError::Unsupported(
                l10n::t(l10n::Key::AiTidyNothing).to_string(),
            ));
        }
        let folder = l10n::t(l10n::Key::AiArchiveFolder);
        let destination = documents.join(folder);
        let download_label = aurora_search::shorten_home(&downloads);
        let destination_label = aurora_search::shorten_home(&destination);
        let count = files.len();
        let steps = vec![
            AiPlanStep {
                label: l10n::two(l10n::Key::AiTidyScanStep, &download_label, count),
                scope: l10n::t(l10n::Key::AiScopeReadOnly).to_string(),
                icon: "search".to_string(),
            },
            AiPlanStep {
                label: l10n::one(l10n::Key::AiTidyArchiveStep, &destination_label),
                scope: l10n::t(l10n::Key::AiScopeWriteFiles).to_string(),
                icon: "folder".to_string(),
            },
            AiPlanStep {
                label: l10n::t(l10n::Key::AiTidySkipStep).to_string(),
                scope: l10n::t(l10n::Key::AiScopeReadOnly).to_string(),
                icon: "download".to_string(),
            },
            AiPlanStep {
                label: l10n::t(l10n::Key::AiTidyAuditStep).to_string(),
                scope: l10n::t(l10n::Key::AiScopeWriteFiles).to_string(),
                icon: "shield".to_string(),
            },
        ];
        let actions: Vec<AiAction> = files
            .iter()
            .map(|file| AiAction::MoveFiles {
                items: vec![file.clone()],
                destination: destination.clone(),
            })
            .collect();
        let writes = files
            .iter()
            .filter_map(|file| file.file_name())
            .map(|name| planned_destination(&destination, &name.to_string_lossy()))
            .collect();
        Ok(AiPlan {
            id: new_plan_id(),
            prompt: prompt.to_string(),
            summary: l10n::t(l10n::Key::AiTidySummary).to_string(),
            actions,
            steps,
            writes,
            network: false,
            undo: Some(l10n::t(l10n::Key::AiUndoHint).to_string()),
            created: now(),
        })
    }

    fn display_plan(&self, prompt: &str) -> AiPlan {
        let summary =
            aurora_i18n::common::t(aurora_i18n::common::Key::AiSuggestionDisplay).to_string();
        AiPlan {
            id: new_plan_id(),
            prompt: prompt.to_string(),
            summary: summary.clone(),
            actions: vec![AiAction::Display {
                action: DisplayAction::EnableSecond,
            }],
            steps: vec![AiPlanStep {
                label: summary,
                scope: l10n::t(l10n::Key::AiScopeDisplay).to_string(),
                icon: "monitor".to_string(),
            }],
            writes: Vec::new(),
            network: false,
            undo: None,
            created: now(),
        }
    }

    fn screenshot_plan(&self, prompt: &str) -> Result<AiPlan, AiError> {
        let Some(pictures) = self.pictures.clone() else {
            return Err(AiError::Unsupported(
                l10n::t(l10n::Key::AiNoSearchDirs).to_string(),
            ));
        };
        let path = pictures
            .join("Screenshots")
            .join(format!("aurora-ai-{}.png", now()));
        let annotate = has_intent(&prompt.to_lowercase(), l10n::Key::AiIntentAnnotate);
        let mut steps = vec![AiPlanStep {
            label: l10n::one(
                l10n::Key::AiScreenshotStep,
                aurora_search::shorten_home(&path),
            ),
            scope: l10n::t(l10n::Key::AiScopeWriteFiles).to_string(),
            icon: "image".to_string(),
        }];
        if annotate {
            // Say now that annotation is not implemented; capturing a clean
            // image and claiming it was annotated would be a lie in the plan.
            steps.push(AiPlanStep {
                label: l10n::t(l10n::Key::AiScreenshotAnnotateNote).to_string(),
                scope: l10n::t(l10n::Key::AiScopeReadOnly).to_string(),
                icon: "info".to_string(),
            });
        }
        Ok(AiPlan {
            id: new_plan_id(),
            prompt: prompt.to_string(),
            summary: l10n::t(l10n::Key::AiScreenshotSummary).to_string(),
            actions: vec![AiAction::Screenshot {
                mode: ScreenshotMode::Full,
                annotate,
            }],
            steps,
            writes: vec![path],
            network: false,
            undo: None,
            created: now(),
        })
    }

    fn rename_plan(&self, prompt: &str, source: &str, name: &str) -> Result<AiPlan, AiError> {
        let path = self.resolve_source(source)?;
        let name = unquote(name);
        if name.is_empty()
            || name == "."
            || name == ".."
            || name.contains('/')
            || name.contains('\0')
        {
            return Err(AiError::Rejected(
                l10n::t(l10n::Key::AiRenameInvalid).to_string(),
            ));
        }
        let Some(parent) = path.parent() else {
            return Err(AiError::Rejected(
                l10n::t(l10n::Key::AiPathOutside).to_string(),
            ));
        };
        let target = parent.join(name);
        if fs::symlink_metadata(&target).is_ok() {
            return Err(AiError::Rejected(l10n::one(
                l10n::Key::AiRenameExists,
                name,
            )));
        }
        let old_name = path.file_name().unwrap_or_default().to_string_lossy();
        Ok(AiPlan {
            id: new_plan_id(),
            prompt: prompt.to_string(),
            summary: l10n::two(l10n::Key::AiRenameSummary, &old_name, name),
            actions: vec![AiAction::RenameFile {
                path: path.clone(),
                name: name.to_string(),
            }],
            steps: vec![AiPlanStep {
                label: l10n::one(l10n::Key::AiRenameStep, name),
                scope: l10n::t(l10n::Key::AiScopeWriteFiles).to_string(),
                icon: "files".to_string(),
            }],
            writes: vec![target],
            network: false,
            undo: Some(l10n::t(l10n::Key::AiUndoHint).to_string()),
            created: now(),
        })
    }

    fn move_plan(&self, prompt: &str, source: &str, destination: &str) -> Result<AiPlan, AiError> {
        let Some(documents) = self.documents.clone() else {
            return Err(AiError::Unsupported(
                l10n::t(l10n::Key::AiNoSearchDirs).to_string(),
            ));
        };
        let path = self.resolve_source(source)?;
        let destination = canonical_destination(&documents, destination)?;
        let file_name = path.file_name().unwrap_or_default().to_string_lossy();
        Ok(AiPlan {
            id: new_plan_id(),
            prompt: prompt.to_string(),
            summary: l10n::two(
                l10n::Key::AiMoveSummary,
                &file_name,
                aurora_search::shorten_home(&destination),
            ),
            actions: vec![AiAction::MoveFiles {
                items: vec![path.clone()],
                destination: destination.clone(),
            }],
            steps: vec![AiPlanStep {
                label: l10n::one(l10n::Key::AiMoveStep, &file_name),
                scope: l10n::t(l10n::Key::AiScopeWriteFiles).to_string(),
                icon: "folder".to_string(),
            }],
            writes: vec![planned_destination(&destination, file_name.as_ref())],
            network: false,
            undo: Some(l10n::t(l10n::Key::AiUndoHint).to_string()),
            created: now(),
        })
    }

    /// Resolve a user-written file reference against Downloads first, then
    /// Documents. An absolute path must be inside one of them.
    fn resolve_source(&self, text: &str) -> Result<PathBuf, AiError> {
        let text = unquote(text.trim());
        let roots: Vec<PathBuf> = [self.downloads.clone(), self.documents.clone()]
            .into_iter()
            .flatten()
            .collect();
        if roots.is_empty() {
            return Err(AiError::Unsupported(
                l10n::t(l10n::Key::AiNoSearchDirs).to_string(),
            ));
        }
        let candidate = PathBuf::from(&text);
        if candidate.is_absolute() {
            return match safe_source(&roots, &candidate) {
                Ok(path) => Ok(path),
                Err(PathError::Missing) => {
                    Err(AiError::NoMatch(l10n::one(l10n::Key::AiNoSuchFile, text)))
                }
                Err(_) => Err(AiError::Rejected(
                    l10n::t(l10n::Key::AiPathOutside).to_string(),
                )),
            };
        }
        for root in &roots {
            let candidate = root.join(text);
            match safe_source(std::slice::from_ref(root), &candidate) {
                Ok(path) => return Ok(path),
                Err(PathError::Missing) => continue,
                Err(_) => {
                    return Err(AiError::Rejected(
                        l10n::t(l10n::Key::AiPathOutside).to_string(),
                    ));
                }
            }
        }
        Err(AiError::NoMatch(l10n::one(l10n::Key::AiNoSuchFile, text)))
    }

    fn setting_intent(&self, lower: &str) -> Option<(SettingKey, bool)> {
        let off = has_intent(lower, l10n::Key::AiIntentOff);
        let on = has_intent(lower, l10n::Key::AiIntentOn);
        if has_intent(lower, l10n::Key::AiIntentMotion) {
            let value = if off {
                false
            } else if on {
                true
            } else {
                !self.settings.reduce_motion
            };
            return Some((SettingKey::ReduceMotion, value));
        }
        if has_intent(lower, l10n::Key::AiIntentTransparency) {
            let value = if off {
                false
            } else if on {
                true
            } else {
                !self.settings.reduce_transparency
            };
            return Some((SettingKey::ReduceTransparency, value));
        }
        if has_intent(lower, l10n::Key::AiIntentDark) {
            return Some((SettingKey::Dark, true));
        }
        if has_intent(lower, l10n::Key::AiIntentLight) {
            return Some((SettingKey::Dark, false));
        }
        if has_intent(lower, l10n::Key::AiIntentTheme) {
            return Some((SettingKey::Dark, !self.settings.dark));
        }
        None
    }

    fn setting_plan(&self, prompt: &str, key: SettingKey, value: bool) -> AiPlan {
        let sentence = if value {
            l10n::one(l10n::Key::AiTurnOn, setting_key_label(key))
        } else {
            l10n::one(l10n::Key::AiTurnOff, setting_key_label(key))
        };
        let old = match key {
            SettingKey::Dark => self.settings.dark,
            SettingKey::ReduceMotion => self.settings.reduce_motion,
            SettingKey::ReduceTransparency => self.settings.reduce_transparency,
        };
        let undo = serde_json::json!({
            "kind": "toggle_setting",
            "key": key,
            "value": old,
        })
        .to_string();
        AiPlan {
            id: new_plan_id(),
            prompt: prompt.to_string(),
            summary: sentence.clone(),
            actions: vec![AiAction::ToggleSetting { key, value }],
            steps: vec![AiPlanStep {
                label: sentence,
                scope: l10n::t(l10n::Key::AiScopeWriteSettings).to_string(),
                icon: "settings".to_string(),
            }],
            writes: Settings::path().into_iter().collect(),
            network: false,
            undo: Some(undo),
            created: now(),
        }
    }

    fn open_plan(&self, prompt: &str, entry: &AppEntry) -> AiPlan {
        AiPlan {
            id: new_plan_id(),
            prompt: prompt.to_string(),
            summary: l10n::one(l10n::Key::AiOpenSummary, &entry.name),
            actions: vec![AiAction::OpenApp {
                id: entry.id.clone(),
            }],
            steps: vec![AiPlanStep {
                label: l10n::one(l10n::Key::AiLaunchStep, &entry.name),
                scope: l10n::t(l10n::Key::AiScopeLaunch).to_string(),
                icon: "arrow-right".to_string(),
            }],
            writes: Vec::new(),
            network: false,
            undo: None,
            created: now(),
        }
    }

    fn search_plan(&self, prompt: &str, query: &str) -> AiPlan {
        AiPlan {
            id: new_plan_id(),
            prompt: prompt.to_string(),
            summary: l10n::one(l10n::Key::AiSearchSummary, query),
            actions: vec![AiAction::SearchFiles {
                query: query.to_string(),
                roots: self.roots.clone(),
            }],
            steps: vec![AiPlanStep {
                label: l10n::one(l10n::Key::AiSearchStep, query),
                scope: l10n::t(l10n::Key::AiScopeReadOnly).to_string(),
                icon: "search".to_string(),
            }],
            writes: Vec::new(),
            network: false,
            undo: None,
            created: now(),
        }
    }
}

/// Whether `lower` contains the chip label for `key` in any interface
/// language. The AI tab shows the current language's label, but a user may
/// paste another language's wording; the planner is a local vocabulary and
/// accepting all nine is cheap.
fn label_matches(lower: &str, key: aurora_i18n::common::Key) -> bool {
    Language::ALL
        .iter()
        .any(|language| lower.contains(&aurora_i18n::common::text(*language, key).to_lowercase()))
}

/// Top-level files in Downloads that are safe and complete.
///
/// Directories, dotfiles and in-progress downloads stay put: tidying a folder
/// must never move a `.git`-like directory or a browser's `.crdownload` that is
/// still being written.
fn scan_downloads(directory: &Path) -> Result<Vec<PathBuf>, AiError> {
    let entries = fs::read_dir(directory)
        .map_err(|error| AiError::Execution(format!("{}: {error}", directory.display())))?;
    let mut files = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else { continue };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        // No symlinks: a link to a file outside Downloads would carry this
        // plan outside the boundary the modal promises.
        if file_type.is_symlink() || !file_type.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || is_partial_download(&name) {
            continue;
        }
        files.push(entry.path());
    }
    files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    Ok(files)
}

fn is_partial_download(name: &str) -> bool {
    let name = name.to_lowercase();
    [".part", ".crdownload", ".download", ".tmp"]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

/// Resolve the destination of a general move. A relative reference is joined
/// to Documents; an absolute one must already be inside it.
fn canonical_destination(documents: &Path, text: &str) -> Result<PathBuf, AiError> {
    let text = unquote(text.trim());
    if text.is_empty() {
        return Err(AiError::Rejected(
            l10n::t(l10n::Key::AiPathOutside).to_string(),
        ));
    }
    let candidate = PathBuf::from(&text);
    let destination = if candidate.is_absolute() {
        candidate
    } else {
        documents.join(text)
    };
    if !path_within(documents, &destination) || destination == documents {
        return Err(AiError::Rejected(
            l10n::t(l10n::Key::AiPathOutside).to_string(),
        ));
    }
    Ok(destination)
}

fn parse_rename(prompt: &str) -> Option<(&str, &str)> {
    parse_pair_intent(prompt, l10n::Key::AiIntentRenamePatterns)
}

fn parse_move(prompt: &str) -> Option<(&str, &str)> {
    parse_pair_intent(prompt, l10n::Key::AiIntentMovePatterns)
}

fn parse_pair_intent(prompt: &str, key: l10n::Key) -> Option<(&str, &str)> {
    let trimmed = prompt.trim();
    let lower = trimmed.to_lowercase();
    for language in Language::ALL {
        let patterns = l10n::text(language, key);
        for entry in patterns.split('|').filter(|s| !s.is_empty()) {
            let Some((prefix, separator)) = entry.split_once('>') else {
                continue;
            };
            let prefix_lower = prefix.to_lowercase();
            let sep_lower = separator.to_lowercase();
            if !lower.starts_with(&prefix_lower) {
                continue;
            }
            let prefix_chars = prefix.chars().count();
            let orig_offset = trimmed
                .char_indices()
                .nth(prefix_chars)
                .map(|(idx, _)| idx)
                .unwrap_or(trimmed.len());
            let rest_lower = &lower[prefix_lower.len()..];
            let rest_orig = &trimmed[orig_offset..];
            let match_pos = if sep_lower.chars().count() == 1 {
                rest_lower.rfind(&sep_lower)
            } else {
                rest_lower.find(&sep_lower)
            };
            if let Some(lower_idx) = match_pos {
                let before_chars = rest_lower[..lower_idx].chars().count();
                let sep_chars = sep_lower.chars().count();
                let orig_split = rest_orig
                    .char_indices()
                    .nth(before_chars)
                    .map(|(idx, _)| idx)
                    .unwrap_or(rest_orig.len());
                let orig_after = rest_orig[orig_split..]
                    .char_indices()
                    .nth(sep_chars)
                    .map(|(idx, _)| orig_split + idx)
                    .unwrap_or(rest_orig.len());
                return non_empty_pair(&rest_orig[..orig_split], &rest_orig[orig_after..]);
            }
        }
    }
    None
}

fn non_empty_pair<'a>(source: &'a str, target: &'a str) -> Option<(&'a str, &'a str)> {
    let source = source.trim().trim_matches(|character: char| {
        character.is_whitespace() || character == ':' || character == '：'
    });
    let target = target.trim();
    if source.is_empty() || target.is_empty() {
        None
    } else {
        Some((source, target))
    }
}

/// The path a move will probably use, for the plan's `writes` row.
///
/// The executor re-checks and may still pick a later number if the folder
/// changed between planning and approval; this only keeps the preview honest
/// when the destination already has the same name.
fn planned_destination(directory: &Path, name: &str) -> PathBuf {
    unique_destination(directory, name).unwrap_or_else(|_| directory.join(name))
}

/// Strip one pair of the quotation marks the UI and users type around names.
fn unquote(text: &str) -> &str {
    let text = text.trim();
    for (open, close) in [
        ('“', '”'),
        ('"', '"'),
        ('「', '」'),
        ('‘', '’'),
        ('\'', '\''),
    ] {
        if let Some(inner) = text
            .strip_prefix(open)
            .and_then(|rest| rest.strip_suffix(close))
        {
            return inner.trim();
        }
    }
    text
}

fn find_app<'a>(registry: &'a Registry, target: &str) -> Option<&'a AppEntry> {
    let needle = target.to_lowercase();
    registry
        .entries()
        .iter()
        .filter(|entry| entry.id != "aurora-test-client")
        .find(|entry| entry.name.to_lowercase() == needle || entry.id.to_lowercase() == needle)
        .or_else(|| {
            registry
                .entries()
                .iter()
                .filter(|entry| entry.id != "aurora-test-client")
                .find(|entry| {
                    entry.name.to_lowercase().contains(&needle)
                        || entry.id.to_lowercase().contains(&needle)
                })
        })
}

/// Strip one of `prefixes` from `prompt`, returning the remaining argument.
///
/// Matching is case-insensitive for the English verbs but the returned text is
/// the user's original spelling.
fn strip_intent_prefix(prompt: &str, key: l10n::Key) -> Option<&str> {
    let lower = prompt.to_lowercase();
    for language in Language::ALL {
        let words = l10n::text(language, key);
        for prefix in words.split('|').filter(|s| !s.is_empty()) {
            let prefix_lower = prefix.to_lowercase();
            if lower.starts_with(&prefix_lower) {
                let prefix_chars = prefix.chars().count();
                let orig_offset = prompt
                    .char_indices()
                    .nth(prefix_chars)
                    .map(|(idx, _)| idx)
                    .unwrap_or(prompt.len());
                let rest = &prompt[orig_offset..];
                let rest = rest.trim_start_matches(|character: char| {
                    character.is_whitespace() || character == '，' || character == ','
                });
                if !rest.is_empty() {
                    return Some(rest);
                }
            }
        }
    }
    None
}

fn has_intent(haystack: &str, key: l10n::Key) -> bool {
    Language::ALL.iter().any(|language| {
        let words = l10n::text(*language, key).to_lowercase();
        words
            .split('|')
            .filter(|needle| !needle.is_empty())
            .any(|needle| haystack.contains(needle))
    })
}

fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

/// The approval state machine. No I/O, so the transition rules are unit-tested
/// without spawning a service or touching the filesystem.
pub struct Session {
    plans: HashMap<String, PendingPlan>,
    history: History,
    /// Completed plans whose actions can still be reversed. The insertion
    /// order is kept separately so the map evicts the oldest record, not a
    /// random one (`HashMap` iteration order is not stable).
    undo: HashMap<String, UndoEntry>,
    undo_order: VecDeque<String>,
}

struct PendingPlan {
    plan: AiPlan,
    nonce: String,
    state: PlanState,
    created: u64,
}

struct UndoEntry {
    plan: AiPlan,
    record: UndoRecord,
}

impl Session {
    pub fn new(history: History) -> Self {
        Self {
            plans: HashMap::new(),
            history,
            undo: HashMap::new(),
            undo_order: VecDeque::new(),
        }
    }

    /// Register a freshly planned action and return the nonce the shell must
    /// send back with `Execute`.
    pub fn register(&mut self, plan: AiPlan) -> String {
        // A long-lived shell can plan many things without executing them.
        // Keeping the map bounded is enough; each plan also has a TTL.
        if self.plans.len() >= 32 {
            let oldest = self
                .plans
                .iter()
                .min_by_key(|(_, pending)| pending.created)
                .map(|(id, _)| id.clone());
            if let Some(id) = oldest {
                self.plans.remove(&id);
            }
        }
        let nonce = new_nonce();
        self.plans.insert(
            plan.id.clone(),
            PendingPlan {
                created: now(),
                plan,
                nonce: nonce.clone(),
                state: PlanState::AwaitingApproval,
            },
        );
        nonce
    }

    /// Verify the nonce and move the plan to `Executing`.
    pub fn approve(&mut self, plan_id: &str, nonce: &str) -> Result<AiPlan, AiError> {
        let Some(pending) = self.plans.get_mut(plan_id) else {
            return Err(AiError::Rejected(
                l10n::t(l10n::Key::AiPlanGone).to_string(),
            ));
        };
        if pending.state != PlanState::AwaitingApproval {
            return Err(AiError::Rejected(
                l10n::t(l10n::Key::AiPlanRunning).to_string(),
            ));
        }
        if now().saturating_sub(pending.created) > PLAN_TTL_SECS {
            return Err(AiError::Expired);
        }
        if pending.nonce != nonce {
            return Err(AiError::Rejected(
                l10n::t(l10n::Key::AiPlanVerifyFailed).to_string(),
            ));
        }
        pending.state = PlanState::Executing;
        Ok(pending.plan.clone())
    }

    pub fn is_cancelled(&self, plan_id: &str) -> bool {
        self.plans
            .get(plan_id)
            .is_some_and(|pending| pending.state == PlanState::Cancelled)
    }

    /// Cancel a plan that has not finished. Executing plans stop after the
    /// current action; the executor checks `is_cancelled` between steps.
    pub fn cancel(&mut self, plan_id: &str) -> Result<(), AiError> {
        let Some(pending) = self.plans.get_mut(plan_id) else {
            return Err(AiError::Rejected(
                l10n::t(l10n::Key::AiPlanGone).to_string(),
            ));
        };
        if matches!(pending.state, PlanState::Done | PlanState::Cancelled) {
            return Err(AiError::Rejected(
                l10n::t(l10n::Key::AiPlanFinished).to_string(),
            ));
        }
        pending.state = PlanState::Cancelled;
        Ok(())
    }

    pub fn finish(&mut self, plan_id: &str, status: &str, detail: &str) {
        let Some(pending) = self.plans.get_mut(plan_id) else {
            return;
        };
        pending.state = PlanState::Done;
        self.history.push(AiHistoryEntry {
            plan_id: pending.plan.id.clone(),
            summary: pending.plan.summary.clone(),
            status: status.to_string(),
            detail: detail.to_string(),
            time: now(),
        });
    }

    /// Keep the typed inverse of a finished (or partly finished) plan.
    ///
    /// This is deliberately in memory only: a restart is a new session with no
    /// undo promise, and persisting paths to be moved back would be a second
    /// state file to keep in sync with the filesystem.
    pub fn remember_undo(&mut self, plan: &AiPlan, record: UndoRecord) {
        if record.is_empty() {
            return;
        }
        self.undo_order.retain(|id| id != &plan.id);
        self.undo.insert(
            plan.id.clone(),
            UndoEntry {
                plan: plan.clone(),
                record,
            },
        );
        self.undo_order.push_back(plan.id.clone());
        while self.undo_order.len() > UNDO_CAP {
            if let Some(oldest) = self.undo_order.pop_front() {
                self.undo.remove(&oldest);
            }
        }
    }

    /// Take the record for a plan; undo is offered once.
    pub fn take_undo(&mut self, plan_id: &str) -> Option<(AiPlan, UndoRecord)> {
        self.undo_order.retain(|id| id != plan_id);
        self.undo
            .remove(plan_id)
            .map(|entry| (entry.plan, entry.record))
    }

    pub fn has_undo(&self, plan_id: &str) -> bool {
        self.undo.contains_key(plan_id)
    }

    /// Replace the plan's history row with an `undone` one, keeping the
    /// summary the user already knows.
    pub fn finish_undo(&mut self, plan: &AiPlan, detail: &str) {
        self.history.push(AiHistoryEntry {
            plan_id: plan.id.clone(),
            summary: plan.summary.clone(),
            status: "undone".to_string(),
            detail: detail.to_string(),
            time: now(),
        });
    }

    pub fn state(&self, plan_id: &str) -> Option<PlanState> {
        self.plans.get(plan_id).map(|pending| pending.state)
    }

    pub fn history(&self, limit: usize) -> Vec<AiHistoryEntry> {
        self.history.entries(limit)
    }

    pub fn history_mut(&mut self) -> &mut History {
        &mut self.history
    }
}

/// The UI-facing history file (`$XDG_STATE_HOME/aurora/ai-history.json`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct History {
    entries: Vec<AiHistoryEntry>,
}

impl History {
    pub fn path() -> Option<PathBuf> {
        let base = env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("state"))
            })?;
        Some(base.join("aurora").join("ai-history.json"))
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Load from an explicit path (tests and the service's `--history`).
    pub fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let Some(path) = Self::path() else {
            return Ok(());
        };
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).ok();
        }
        let text = serde_json::to_string_pretty(self).context("serializing AI history")?;
        // Create with 0600 rather than chmod afterwards: the summaries can
        // contain file and app names, and a create-then-chmod gap is readable.
        let mut file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("opening {}", path.display()))?;
        file.write_all(text.as_bytes())
            .with_context(|| format!("writing {}", path.display()))?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).ok();
        Ok(())
    }

    /// Newest first, capped at [`HISTORY_CAP`].
    pub fn push(&mut self, entry: AiHistoryEntry) {
        self.entries
            .retain(|existing| existing.plan_id != entry.plan_id);
        self.entries.insert(0, entry);
        self.entries.truncate(HISTORY_CAP);
    }

    pub fn entries(&self, limit: usize) -> Vec<AiHistoryEntry> {
        self.entries.iter().take(limit).cloned().collect()
    }
}

/// Append the plan to the appd audit chain (`~/.local/state/aurora/audit/apps.log`).
///
/// The caller resolves [`audit_path`] and treats a failure as fatal: a plan
/// that cannot be audited must not be offered.
pub fn record_plan(path: &Path, plan: &AiPlan) -> Result<()> {
    record(path, "plan", plan, "pending", "")
}

/// Record that execution is about to start. This is a separate entry so a
/// crash halfway through still leaves evidence that the user approved it.
pub fn record_execution_start(path: &Path, plan: &AiPlan) -> Result<()> {
    record(path, "execute", plan, "started", "")
}

pub fn record_execution(path: &Path, plan: &AiPlan, result: &str, detail: &str) -> Result<()> {
    record(path, "execute", plan, result, detail)
}

/// Record the undo phase, including a partial one.
pub fn record_undo(path: &Path, plan: &AiPlan, result: &str, detail: &str) -> Result<()> {
    record(path, "undo", plan, result, detail)
}

/// The audit file the service must use.
pub fn audit_path() -> Option<PathBuf> {
    aurora_appd::AuditLog::path()
}

fn record(path: &Path, phase: &str, plan: &AiPlan, result: &str, detail: &str) -> Result<()> {
    let mut entry = serde_json::Map::new();
    entry.insert("time".into(), serde_json::json!(now()));
    entry.insert("event".into(), serde_json::json!("ai"));
    entry.insert("phase".into(), serde_json::json!(phase));
    entry.insert(
        "user".into(),
        serde_json::json!(env::var("USER").unwrap_or_default()),
    );
    entry.insert("plan".into(), serde_json::json!(plan.id));
    entry.insert("prompt".into(), serde_json::json!(plan.prompt));
    entry.insert("summary".into(), serde_json::json!(plan.summary));
    entry.insert("actions".into(), serde_json::json!(plan.actions));
    entry.insert("writes".into(), serde_json::json!(plan.writes));
    entry.insert("network".into(), serde_json::json!(plan.network));
    entry.insert("result".into(), serde_json::json!(result));
    entry.insert("detail".into(), serde_json::json!(detail));
    aurora_appd::AuditLog::append_to(path, entry)
}

/// The AI service's own app space, used to validate future write actions.
pub fn app_space() -> Option<PathBuf> {
    let id = aurora_appd::AppId::parse("aurora-ai").ok()?;
    aurora_appd::AppSpace::for_current_user(&id)
        .ok()
        .map(|space| space.root().to_path_buf())
}

/// A lexical containment check for a path inside a root.
///
/// It deliberately does not canonicalize: a destination that does not exist
/// yet (the usual case for "create this folder") cannot be canonicalized, and
/// following symlinks before the write would validate the link target instead
/// of the path the action will use. `..` components are refused explicitly —
/// `Path::starts_with` is component-wise and would accept
/// `<root>/../another-app`.
pub fn path_within(root: &Path, path: &Path) -> bool {
    path.is_absolute()
        && path.starts_with(root)
        && !path
            .components()
            .any(|component| component == Component::ParentDir)
}

/// The app-space containment rule, kept for the existing callers and tests.
pub fn inside_app_space(root: &Path, path: &Path) -> bool {
    path_within(root, path)
}

/// Reject a path whose existing components *under* `root` include a symlink.
///
/// `root` itself is the configured boundary and may be a symlink (a user can
/// point `~/Downloads` at another disk); components below it may not be,
/// because a link there could point outside the boundary while the lexical
/// check still passes. Missing components are fine: they cannot hide a link,
/// and [`ensure_directory`] creates them one at a time.
fn no_symlinked_parent(root: &Path, path: &Path) -> Result<(), PathError> {
    let relative = path.strip_prefix(root).map_err(|_| PathError::Outside)?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(PathError::Outside);
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(PathError::Symlink);
                }
                if current != path && !metadata.is_dir() {
                    return Err(PathError::NotRegular);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(PathError::Io(error)),
        }
    }
    Ok(())
}

/// Resolve an existing regular file that must sit under one of `roots`.
pub fn safe_source(roots: &[PathBuf], path: &Path) -> Result<PathBuf, PathError> {
    if path
        .components()
        .any(|component| component == Component::ParentDir)
    {
        return Err(PathError::Outside);
    }
    let Some(root) = roots.iter().find(|root| path_within(root, path)) else {
        return Err(PathError::Outside);
    };
    if path == root {
        return Err(PathError::NotRegular);
    }
    if !root.is_dir() {
        return Err(PathError::Missing);
    }
    no_symlinked_parent(root, path)?;
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(PathError::Missing);
        }
        Err(error) => return Err(PathError::Io(error)),
    };
    if metadata.file_type().is_symlink() {
        return Err(PathError::Symlink);
    }
    if !metadata.is_file() {
        return Err(PathError::NotRegular);
    }
    Ok(path.to_path_buf())
}

/// Create `directory` below `root`, refusing any symlinked component.
///
/// This creates the root itself when it is missing (a fresh account may not
/// have `~/Documents` yet). The root is the user's configured boundary, so its
/// own parents are not re-checked; everything below it is.
pub fn ensure_directory(root: &Path, directory: &Path) -> Result<(), PathError> {
    if !path_within(root, directory) {
        return Err(PathError::Outside);
    }
    match fs::symlink_metadata(root) {
        Ok(_) => {
            if !fs::metadata(root)
                .map(|meta| meta.is_dir())
                .unwrap_or(false)
            {
                return Err(PathError::NotRegular);
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => fs::create_dir_all(root)?,
        Err(error) => return Err(PathError::Io(error)),
    }
    let relative = directory
        .strip_prefix(root)
        .map_err(|_| PathError::Outside)?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(PathError::Outside);
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(PathError::Symlink);
                }
                if !metadata.is_dir() {
                    return Err(PathError::NotRegular);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current)?;
            }
            Err(error) => return Err(PathError::Io(error)),
        }
    }
    Ok(())
}

/// `name`, or `name 2.ext`, `name 3.ext`, … until the path is free.
///
/// The check uses `symlink_metadata`, so a dangling symlink also reserves its
/// name: moving onto it would replace the link, not the file it names.
pub fn unique_destination(directory: &Path, name: &str) -> Result<PathBuf, PathError> {
    let first = directory.join(name);
    match fs::symlink_metadata(&first) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(first),
        Ok(_) => {}
        Err(error) => return Err(PathError::Io(error)),
    }
    let path = Path::new(name);
    // Keep the extension as an `OsStr`: a non-UTF-8 suffix must not be
    // dropped when the number is inserted.
    let stem = path.file_stem().unwrap_or(path.as_os_str());
    let extension = path.extension();
    for index in 2..1000 {
        let mut candidate = std::ffi::OsString::from(stem);
        candidate.push(format!(" {index}"));
        if let Some(extension) = extension {
            candidate.push(".");
            candidate.push(extension);
        }
        let candidate = directory.join(candidate);
        match fs::symlink_metadata(&candidate) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(candidate),
            Ok(_) => continue,
            Err(error) => return Err(PathError::Io(error)),
        }
    }
    Err(PathError::Io(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "no free destination name",
    )))
}

/// Move one file, including across filesystems.
///
/// `fs::rename` preserves timestamps but fails with `EXDEV` when the XDG user
/// directories live on different mounts. The fallback copies, restores the
/// source's access/modify times (the design's plan promises the timestamps are
/// kept) and only then removes the source.
pub fn move_path(from: &Path, to: &Path) -> std::io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => return Ok(()),
        Err(error) if error.raw_os_error() == Some(libc::EXDEV) => {}
        Err(error) => return Err(error),
    }
    let metadata = fs::metadata(from)?;
    let mut times = fs::FileTimes::new();
    if let Ok(accessed) = metadata.accessed() {
        times = times.set_accessed(accessed);
    }
    if let Ok(modified) = metadata.modified() {
        times = times.set_modified(modified);
    }
    if let Err(error) = fs::copy(from, to) {
        // A failed copy can leave a partial destination; do not let it look
        // like a file the plan created.
        let _ = fs::remove_file(to);
        return Err(error);
    }
    let restored = fs::OpenOptions::new()
        .write(true)
        .open(to)
        .and_then(|file| file.set_times(times));
    if let Err(error) = restored {
        let _ = fs::remove_file(to);
        return Err(error);
    }
    fs::remove_file(from)
}

/// Reverse one move/rename operation. Setting ops are returned to the caller
/// by [`rollback`] instead of being written here.
pub fn undo_file_op(op: &UndoOp) -> Result<(), PathError> {
    let (from, to) = match op {
        UndoOp::Move { from, to } | UndoOp::Rename { from, to } => (from, to),
        UndoOp::Setting { .. } => return Ok(()),
    };
    let metadata = match fs::symlink_metadata(to) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(PathError::Missing);
        }
        Err(error) => return Err(PathError::Io(error)),
    };
    if metadata.file_type().is_symlink() {
        return Err(PathError::Symlink);
    }
    if !metadata.is_file() {
        return Err(PathError::NotRegular);
    }
    let Some(parent) = from.parent() else {
        return Err(PathError::Outside);
    };
    if !parent.is_dir() {
        return Err(PathError::Missing);
    }
    let Some(name) = from.file_name() else {
        return Err(PathError::Outside);
    };
    let target = match fs::symlink_metadata(from) {
        Ok(_) => unique_destination(parent, &name.to_string_lossy())?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => from.clone(),
        Err(error) => return Err(PathError::Io(error)),
    };
    move_path(to, &target).map_err(PathError::Io)
}

/// Reverse a record in completion order (last action first).
///
/// Moves and renames are performed here; setting values are collected for the
/// service to write through its checked `settings.json` path.
pub fn rollback(record: &UndoRecord) -> UndoOutcome {
    let mut outcome = UndoOutcome::default();
    for op in record.ops.iter().rev() {
        match op {
            UndoOp::Move { .. } | UndoOp::Rename { .. } => match undo_file_op(op) {
                Ok(()) => outcome.restored += 1,
                Err(error) => {
                    let path = match op {
                        UndoOp::Move { to, .. } | UndoOp::Rename { to, .. } => to,
                        UndoOp::Setting { .. } => unreachable!(),
                    };
                    outcome
                        .failures
                        .push(format!("{}: {error}", path.display()));
                }
            },
            UndoOp::Setting { key, value } => outcome.settings.push((*key, *value)),
        }
    }
    outcome
}

/// The session's control socket, when the runtime directory is set.
pub fn control_socket_path() -> Option<PathBuf> {
    env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .map(|runtime| runtime.join(CONTROL_SOCKET_NAME))
}

/// One request/response over the compositor's line-delimited control socket.
///
/// The socket path is a parameter so tests can point at a fake listener; the
/// service passes [`control_socket_path`].
pub fn control_request(
    socket: &Path,
    request: &ControlRequest,
) -> Result<aurora_common::ipc::ControlResponse, String> {
    // A screen capture is answered on the compositor's next frame; a display
    // query is immediate. Ten seconds is long enough for a 4K readback and
    // short enough that the AI tab cannot hang forever.
    control_call(socket, request, Duration::from_secs(10)).map_err(|error| match error {
        ControlClientError::Connect(_) | ControlClientError::EmptyReply => {
            l10n::t(l10n::Key::AiControlUnavailable).to_string()
        }
        other => l10n::one(l10n::Key::AiControlRejected, other),
    })
}

/// Ask the compositor for a screen capture and verify it wrote the file.
pub fn request_screenshot(socket: &Path, path: &Path) -> Result<(), String> {
    let request = ControlRequest::Screenshot {
        path: path.display().to_string(),
    };
    let response = control_request(socket, &request)?;
    if !response.ok {
        return Err(l10n::one(l10n::Key::AiScreenshotFailed, response.error));
    }
    match fs::symlink_metadata(path) {
        Ok(metadata)
            if metadata.is_file() && !metadata.file_type().is_symlink() && metadata.len() > 0 =>
        {
            Ok(())
        }
        _ => Err(l10n::t(l10n::Key::AiScreenshotMissing).to_string()),
    }
}

/// The compositor's current outputs.
pub fn list_outputs(socket: &Path) -> Result<Vec<OutputInfo>, String> {
    let response = control_request(socket, &ControlRequest::DisplayList)?;
    if !response.ok {
        return Err(l10n::one(l10n::Key::AiDisplayFailed, response.error));
    }
    serde_json::from_str(&response.data)
        .map_err(|error| l10n::one(l10n::Key::AiDisplayFailed, error))
}

/// Bring the second output online by re-applying its current scale.
///
/// The compositor's `display.scale` is the observable, idempotent operation
/// the control socket offers for an already-attached output. A session with
/// one output is refused rather than reported as a success.
pub fn enable_second_display(socket: &Path) -> Result<OutputInfo, String> {
    let outputs = list_outputs(socket)?;
    let Some(second) = outputs.get(1).cloned() else {
        return Err(l10n::t(l10n::Key::AiDisplayOne).to_string());
    };
    let request = ControlRequest::DisplayScale {
        output: second.name.clone(),
        scale: second.scale,
    };
    let response = control_request(socket, &request)?;
    if !response.ok {
        return Err(l10n::one(l10n::Key::AiDisplayFailed, response.error));
    }
    Ok(second)
}

/// Launch a registry entry through appd, matching the shell's launch shape.
pub fn launch_app(entry: &AppEntry) -> Result<u32> {
    let appd = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|directory| directory.join("aurora-appd")))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("aurora-appd"));
    let mut command = std::process::Command::new(&appd);
    match &entry.source {
        AppSource::SteamGame { game } => {
            command.args(aurora_apps::steam::appd_args(*game));
        }
        AppSource::AppImage { .. } => {
            command.args(["app-image", "--id", &entry.id]);
        }
        AppSource::Flatpak { app_id } => {
            command.arg("flatpak").arg("--id").arg(app_id);
        }
        AppSource::System { .. } => {
            command.arg("run").arg("--id").arg(&entry.id).arg("--");
            command.args(entry.launch_parts());
        }
    }
    let child = command
        .spawn()
        .with_context(|| format!("starting {} through {}", entry.name, appd.display()))?;
    Ok(child.id())
}

static PLAN_COUNTER: AtomicU64 = AtomicU64::new(1);
static NONCE_COUNTER: AtomicU64 = AtomicU64::new(1);

fn new_plan_id() -> String {
    format!(
        "ai-{}-{}",
        now(),
        PLAN_COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

fn new_nonce() -> String {
    use std::io::Read;
    let mut bytes = [0u8; 16];
    if let Ok(mut file) = fs::File::open("/dev/urandom")
        && file.read_exact(&mut bytes).is_ok()
    {
        return bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    }
    format!(
        "{:x}{:x}{}",
        now(),
        std::process::id(),
        NONCE_COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests;
