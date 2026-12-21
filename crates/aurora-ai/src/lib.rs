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
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        net::UnixStream,
    },
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use aurora_apps::{AppEntry, AppSource, Registry};
use aurora_common::i18n::Language;

pub mod l10n {
    include!(concat!(env!("OUT_DIR"), "/i18n_ai.rs"));
}
use aurora_common::ipc::{CONTROL_SOCKET_NAME, ControlRequest, OutputInfo};
use aurora_common::settings::Settings;
use serde::{Deserialize, Serialize};

/// The AI service's socket in `$XDG_RUNTIME_DIR`.
pub const SOCKET_NAME: &str = "aurora-ai.sock";
/// How many completed plans the UI history keeps.
pub const HISTORY_CAP: usize = 50;
/// How many completed plans keep a typed undo record in memory.
///
/// The record is session state, not a file: undoing a move is only offered
/// while the service that made it is running, and the map is intentionally
/// bounded so a long session cannot grow it without limit.
pub const UNDO_CAP: usize = 32;
/// How long an unapproved plan can be executed.
pub const PLAN_TTL_SECS: u64 = 300;
/// A request line longer than this is refused before parsing.
pub const MAX_REQUEST_BYTES: u64 = 64 * 1024;

/// One typed action. The enum is the contract with the UI and, later, with a
/// model; adding a variant is a deliberate protocol change.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AiAction {
    OpenApp {
        id: String,
    },
    SearchFiles {
        query: String,
        roots: Vec<PathBuf>,
    },
    MoveFiles {
        items: Vec<PathBuf>,
        destination: PathBuf,
    },
    RenameFile {
        path: PathBuf,
        name: String,
    },
    ToggleSetting {
        key: SettingKey,
        value: bool,
    },
    Screenshot {
        mode: ScreenshotMode,
        annotate: bool,
    },
    Display {
        action: DisplayAction,
    },
}

/// A setting the local planner is allowed to change.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SettingKey {
    Dark,
    ReduceMotion,
    ReduceTransparency,
}

impl SettingKey {
    pub fn label(self) -> String {
        match self {
            Self::Dark => l10n::t(l10n::Key::AiKeyDark),
            Self::ReduceMotion => l10n::t(l10n::Key::AiKeyReduceMotion),
            Self::ReduceTransparency => l10n::t(l10n::Key::AiKeyReduceTransparency),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScreenshotMode {
    Full,
    Window,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DisplayAction {
    /// Bring the second connected output online at its current scale.
    ///
    /// The compositor already has the output; the action is the user-visible
    /// confirmation that a second screen is part of the session.
    EnableSecond,
    Scale {
        output: Option<String>,
        scale: f64,
    },
    Mode {
        output: String,
        width: u32,
        height: u32,
    },
}

/// One row of the permission modal.
///
/// This is UI metadata generated by the planner, not something the executor
/// interprets. The design's modal pairs a human sentence with a scope tag, and
/// only the planner knows the app name, file count or setting involved.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AiPlanStep {
    pub label: String,
    pub scope: String,
    /// A system icon name from the Aurora theme.
    pub icon: String,
}

/// The full plan shown before execution.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AiPlan {
    pub id: String,
    /// The request exactly as the user typed it.
    pub prompt: String,
    pub summary: String,
    pub actions: Vec<AiAction>,
    pub steps: Vec<AiPlanStep>,
    /// Files the plan may write. Empty for read-only plans.
    pub writes: Vec<PathBuf>,
    /// Whether executing the plan needs the network. Always false for the
    /// local planner; a cloud backend must set it before approval.
    pub network: bool,
    /// A short human string for the drawer, or the serialized old setting
    /// value. The executor builds the authoritative typed record itself; this
    /// field is a promise to the user, not the undo implementation.
    pub undo: Option<String>,
    pub created: u64,
}

/// One line sent by the shell.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AiRequest {
    Plan {
        prompt: String,
    },
    Execute {
        plan_id: String,
        nonce: String,
    },
    /// Reverse a plan that finished, including one that failed halfway.
    Undo {
        plan_id: String,
    },
    Cancel {
        plan_id: String,
    },
    History {
        limit: usize,
    },
}

/// One line sent back by the service.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AiResponse {
    Plan {
        plan: AiPlan,
        /// Kept by the shell and sent back with `Execute`. It is an
        /// anti-staleness token, not the permission itself.
        nonce: String,
    },
    Started {
        plan_id: String,
        total: usize,
    },
    Progress {
        plan_id: String,
        done: usize,
        total: usize,
        detail: String,
    },
    Done {
        plan_id: String,
        summary: String,
        undo: Option<String>,
    },
    Cancelled {
        plan_id: String,
        /// What cancellation did: an executing plan says how many completed
        /// moves were rolled back, an unstarted one says nothing ran.
        detail: String,
    },
    Undone {
        plan_id: String,
        /// How many operations were reversed, or the partial-failure list.
        detail: String,
    },
    Error {
        plan_id: Option<String>,
        message: String,
    },
    History {
        entries: Vec<AiHistoryEntry>,
    },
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
        if let Some(target) = strip_prefix(prompt, &["打开", "启动", "open", "launch", "run"]) {
            let Some(entry) = find_app(&self.registry, target) else {
                return Err(AiError::NoMatch(l10n::one(l10n::Key::AiNoSuchApp, target)));
            };
            return Ok(self.open_plan(prompt, entry));
        }
        if let Some(query) = strip_prefix(prompt, &["搜索", "查找", "寻找", "search", "find"])
        {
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
        has_any(lower, &["整理", "归档", "tidy", "organize", "sort"])
            && has_any(lower, &["下载", "download"])
    }

    fn is_display_intent(&self, lower: &str) -> bool {
        label_matches(lower, aurora_i18n::common::Key::AiSuggestionDisplay)
            || has_any(
                lower,
                &[
                    "第二块屏",
                    "第二块屏幕",
                    "第二显示器",
                    "副屏",
                    "双屏",
                    "扩展屏",
                    "second display",
                    "second screen",
                    "second monitor",
                    "dual display",
                    "dual monitor",
                ],
            )
    }

    fn is_screenshot_intent(&self, lower: &str) -> bool {
        label_matches(lower, aurora_i18n::common::Key::AiSuggestionScreenshot)
            || has_any(
                lower,
                &[
                    "截屏",
                    "截图",
                    "screenshot",
                    "screen shot",
                    "screen capture",
                ],
            )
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
        let annotate = has_any(
            &prompt.to_lowercase(),
            &[
                "标注",
                "annotate",
                "annotation",
                "mark up",
                "markup",
                "highlight",
            ],
        );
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
        let off = has_any(lower, &["关闭", "关掉", "停用", "disable", "off"]);
        let on = has_any(lower, &["开启", "启用", "打开", "enable", "on"]);
        if has_any(lower, &["减少动效", "动画", "reduce motion", "motion"]) {
            let value = if off {
                false
            } else if on {
                true
            } else {
                !self.settings.reduce_motion
            };
            return Some((SettingKey::ReduceMotion, value));
        }
        if has_any(lower, &["透明", "transparency"]) {
            let value = if off {
                false
            } else if on {
                true
            } else {
                !self.settings.reduce_transparency
            };
            return Some((SettingKey::ReduceTransparency, value));
        }
        if has_any(lower, &["深色", "夜间", "dark"]) {
            return Some((SettingKey::Dark, true));
        }
        if has_any(lower, &["浅色", "light"]) {
            return Some((SettingKey::Dark, false));
        }
        if has_any(lower, &["主题", "theme"]) {
            return Some((SettingKey::Dark, !self.settings.dark));
        }
        None
    }

    fn setting_plan(&self, prompt: &str, key: SettingKey, value: bool) -> AiPlan {
        let sentence = if value {
            l10n::one(l10n::Key::AiTurnOn, key.label())
        } else {
            l10n::one(l10n::Key::AiTurnOff, key.label())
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
    let trimmed = prompt.trim();
    let lower = trimmed.to_lowercase();
    if let Some(rest) = lower.strip_prefix("rename ") {
        let offset = "rename ".len();
        let original = &trimmed[offset..];
        if let Some(index) = rest.find(" to ") {
            return non_empty_pair(&original[..index], &original[index + 4..]);
        }
    }
    if let Some(rest) = trimmed.strip_prefix('把')
        && let Some(index) = rest.find("重命名为")
    {
        return non_empty_pair(&rest[..index], &rest[index + "重命名为".len()..]);
    }
    if let Some(rest) = trimmed.strip_prefix("重命名") {
        if let Some(index) = rest.find(" 为 ") {
            return non_empty_pair(&rest[..index], &rest[index + " 为 ".len()..]);
        }
        if let Some(index) = rest.rfind('为') {
            return non_empty_pair(&rest[..index], &rest[index + '为'.len_utf8()..]);
        }
    }
    None
}

fn parse_move(prompt: &str) -> Option<(&str, &str)> {
    let trimmed = prompt.trim();
    let lower = trimmed.to_lowercase();
    if let Some(rest) = lower.strip_prefix("move ") {
        let offset = "move ".len();
        let original = &trimmed[offset..];
        if let Some(index) = rest.find(" to ") {
            return non_empty_pair(&original[..index], &original[index + 4..]);
        }
    }
    if let Some(rest) = trimmed.strip_prefix('把') {
        for marker in ["移动到", "移到"] {
            if let Some(index) = rest.find(marker) {
                return non_empty_pair(&rest[..index], &rest[index + marker.len()..]);
            }
        }
    }
    if let Some(rest) = trimmed.strip_prefix("移动")
        && let Some(index) = rest.find('到')
    {
        return non_empty_pair(&rest[..index], &rest[index + '到'.len_utf8()..]);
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
fn strip_prefix<'a>(prompt: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let lower = prompt.to_lowercase();
    for prefix in prefixes {
        if lower.starts_with(prefix) {
            // The prefixes are ASCII verbs or Chinese characters, whose UTF-8
            // byte length does not change under lowercasing, so slicing the
            // original by the prefix's byte length preserves the user's case
            // in the argument.
            let rest = &prompt[prefix.len()..];
            let rest = rest.trim_start_matches(|character: char| {
                character.is_whitespace() || character == '，' || character == ','
            });
            if !rest.is_empty() {
                return Some(rest);
            }
        }
    }
    None
}

fn has_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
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

/// One completed plan, as the drawer shows it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AiHistoryEntry {
    pub plan_id: String,
    pub summary: String,
    /// `done`, `error`, `cancelled` or `undone`.
    pub status: String,
    pub detail: String,
    pub time: u64,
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
    let mut stream = UnixStream::connect(socket)
        .map_err(|_| l10n::t(l10n::Key::AiControlUnavailable).to_string())?;
    // A screen capture is answered on the compositor's next frame; a display
    // query is immediate. Ten seconds is long enough for a 4K readback and
    // short enough that the AI tab cannot hang forever.
    let timeout = Duration::from_secs(10);
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let mut body = serde_json::to_vec(request)
        .map_err(|error| l10n::one(l10n::Key::AiControlRejected, error))?;
    body.push(b'\n');
    stream
        .write_all(&body)
        .map_err(|error| l10n::one(l10n::Key::AiControlRejected, error))?;
    stream
        .flush()
        .map_err(|error| l10n::one(l10n::Key::AiControlRejected, error))?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|error| l10n::one(l10n::Key::AiControlRejected, error))?;
    if line.trim().is_empty() {
        return Err(l10n::t(l10n::Key::AiControlUnavailable).to_string());
    }
    serde_json::from_str(line.trim())
        .map_err(|error| l10n::one(l10n::Key::AiControlRejected, error))
}

/// Ask the compositor for a screen capture and verify it wrote the file.
pub fn request_screenshot(socket: &Path, path: &Path) -> Result<(), String> {
    let request = ControlRequest {
        kind: "screenshot".to_string(),
        path: path.display().to_string(),
        ..ControlRequest::default()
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
    let request = ControlRequest {
        kind: "display.list".to_string(),
        ..ControlRequest::default()
    };
    let response = control_request(socket, &request)?;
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
    let request = ControlRequest {
        kind: "display.scale".to_string(),
        output: second.name.clone(),
        scale: Some(second.scale),
        ..ControlRequest::default()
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
        AppSource::Flatpak { app_id } => {
            command.arg("flatpak").arg("--id").arg(app_id);
        }
        AppSource::AppImage { .. } | AppSource::System { .. } => {
            command.arg("run").arg("--id").arg(&entry.id).arg("--");
            command.args(entry.launch_parts());
        }
    }
    let child = command
        .spawn()
        .with_context(|| format!("starting {} through {}", entry.name, appd.display()))?;
    Ok(child.id())
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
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
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let path = env::temp_dir().join(format!(
            "aurora-ai-{name}-{}-{}",
            std::process::id(),
            PLAN_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("temp dir");
        path
    }

    fn registry_with_editor(root: &Path) -> Registry {
        let applications = root.join("applications");
        fs::create_dir_all(&applications).expect("applications dir");
        fs::write(
            applications.join("org.example.Editor.desktop"),
            "[Desktop Entry]\nType=Application\nName=Editor\nExec=/usr/bin/true\n",
        )
        .expect("desktop entry");
        Registry::load_from(&[applications], None)
    }

    fn planner(settings: Settings) -> (Planner, PathBuf) {
        let root = temp_dir("planner");
        let registry = registry_with_editor(&root);
        (
            Planner::new(registry, settings, vec![root.join("Documents")]),
            root,
        )
    }

    /// A planner with the three XDG directories this task writes to.
    fn file_planner(name: &str) -> (Planner, PathBuf, PathBuf, PathBuf) {
        let root = temp_dir(name);
        let downloads = root.join("Downloads");
        let documents = root.join("Documents");
        let pictures = root.join("Pictures");
        fs::create_dir_all(&downloads).expect("downloads");
        fs::create_dir_all(&documents).expect("documents");
        fs::create_dir_all(&pictures).expect("pictures");
        let registry = registry_with_editor(&root);
        (
            Planner::with_user_dirs(
                registry,
                Settings::default(),
                vec![documents.clone()],
                Some(downloads.clone()),
                Some(documents.clone()),
                Some(pictures.clone()),
            ),
            root,
            downloads,
            documents,
        )
    }

    #[test]
    fn an_open_request_resolves_the_registry_entry() {
        let (planner, root) = planner(Settings::default());
        let plan = planner.plan("打开 Editor").expect("plan");
        assert_eq!(plan.summary, "打开 Editor");
        assert_eq!(
            plan.actions,
            vec![AiAction::OpenApp {
                id: "org.example.Editor".to_string()
            }]
        );
        assert_eq!(plan.steps[0].scope, "启动应用");
        assert!(plan.writes.is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_missing_app_is_a_refusal_not_a_guess() {
        let (planner, root) = planner(Settings::default());
        let error = planner.plan("打开 NoSuchApp").expect_err("no match");
        assert!(matches!(error, AiError::NoMatch(_)));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn setting_intents_turn_into_a_typed_toggle() {
        let (planner, root) = planner(Settings::default());
        let plan = planner.plan("切换到浅色主题").expect("plan");
        assert_eq!(
            plan.actions,
            vec![AiAction::ToggleSetting {
                key: SettingKey::Dark,
                value: false
            }]
        );
        assert_eq!(plan.steps[0].scope, "写入设置");
        assert!(plan.undo.is_some(), "the old value must be available");

        let motion = planner.plan("开启减少动效").expect("motion plan");
        assert_eq!(
            motion.actions,
            vec![AiAction::ToggleSetting {
                key: SettingKey::ReduceMotion,
                value: true
            }]
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_search_request_carries_its_roots() {
        let (planner, root) = planner(Settings::default());
        let plan = planner.plan("搜索 发票").expect("plan");
        match &plan.actions[0] {
            AiAction::SearchFiles { query, roots } => {
                assert_eq!(query, "发票");
                assert_eq!(roots, &vec![root.join("Documents")]);
            }
            other => panic!("unexpected action {other:?}"),
        }
        assert_eq!(plan.steps[0].scope, "只读");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn an_unknown_task_is_refused_with_the_supported_set() {
        let (planner, root) = planner(Settings::default());
        let error = planner
            .plan("帮我写一封给供应商的邮件")
            .expect_err("unsupported");
        match error {
            AiError::Unsupported(message) => {
                assert!(message.contains("打开应用"));
                assert!(message.contains("帮我写一封给供应商的邮件"));
            }
            other => panic!("unexpected error {other:?}"),
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn plans_are_ordered_by_the_match_not_by_the_registry() {
        let root = temp_dir("order");
        let applications = root.join("applications");
        fs::create_dir_all(&applications).expect("applications");
        for (id, name) in [("org.example.Red", "Red"), ("org.example.Blue", "Blue")] {
            fs::write(
                applications.join(format!("{id}.desktop")),
                format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/usr/bin/true\n"),
            )
            .expect("desktop entry");
        }
        let registry = Registry::load_from(&[applications], None);
        let planner = Planner::new(registry, Settings::default(), Vec::new());
        let plan = planner.plan("open Blue").expect("plan");
        assert_eq!(
            plan.actions,
            vec![AiAction::OpenApp {
                id: "org.example.Blue".to_string()
            }]
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_session_requires_the_plan_nonce_exactly_once() {
        let (planner, root) = planner(Settings::default());
        let plan = planner.plan("打开 Editor").expect("plan");
        let mut session = Session::new(History::default());
        let nonce = session.register(plan.clone());

        assert!(session.approve(&plan.id, "wrong").is_err());
        let approved = session.approve(&plan.id, &nonce).expect("approved");
        assert_eq!(approved.id, plan.id);
        assert_eq!(session.state(&plan.id), Some(PlanState::Executing));
        assert!(
            session.approve(&plan.id, &nonce).is_err(),
            "a consumed nonce must not execute twice"
        );
        assert!(!session.is_cancelled(&plan.id));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cancelling_an_unapproved_plan_blocks_execution() {
        let (planner, root) = planner(Settings::default());
        let plan = planner.plan("打开 Editor").expect("plan");
        let mut session = Session::new(History::default());
        let nonce = session.register(plan.clone());
        session.cancel(&plan.id).expect("cancel");
        assert_eq!(session.state(&plan.id), Some(PlanState::Cancelled));
        assert!(session.approve(&plan.id, &nonce).is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn finishing_a_plan_adds_one_history_row() {
        let (planner, root) = planner(Settings::default());
        let plan = planner.plan("打开 Editor").expect("plan");
        let mut session = Session::new(History::default());
        session.register(plan.clone());
        session.finish(&plan.id, "done", "已打开");
        assert_eq!(session.state(&plan.id), Some(PlanState::Done));
        let entries = session.history(10);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].summary, "打开 Editor");
        assert_eq!(entries[0].status, "done");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn history_is_newest_first_capped_and_owner_only() {
        let root = temp_dir("history");
        let path = root.join("ai-history.json");
        let mut history = History::default();
        for index in 0..(HISTORY_CAP + 5) {
            history.push(AiHistoryEntry {
                plan_id: format!("plan-{index}"),
                summary: format!("task {index}"),
                status: "done".to_string(),
                detail: String::new(),
                time: index as u64,
            });
        }
        assert_eq!(history.entries(usize::MAX).len(), HISTORY_CAP);
        assert_eq!(history.entries(1)[0].plan_id, "plan-54");
        history.save_to(&path).expect("save");
        let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let loaded = History::load_from(&path);
        assert_eq!(loaded.entries(3).len(), 3);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn plan_and_execution_entries_extend_the_audit_chain() {
        let root = temp_dir("audit");
        let path = root.join("apps.log");
        let (planner, planner_root) = planner(Settings::default());
        let plan = planner.plan("打开 Editor").expect("plan");
        record_plan(&path, &plan).expect("audit plan");
        record_execution_start(&path, &plan).expect("audit start");
        record_execution(&path, &plan, "done", "").expect("audit done");
        record_undo(&path, &plan, "done", "").expect("audit undo");
        let verification = aurora_appd::AuditLog::verify_file(&path).expect("verify");
        assert_eq!(verification.entries, 4);
        assert_eq!(verification.broken_at, None);
        let text = fs::read_to_string(&path).expect("read");
        assert!(text.contains("\"event\":\"ai\""));
        assert!(text.contains("\"phase\":\"plan\""));
        assert!(text.contains("\"phase\":\"undo\""));
        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(planner_root);
    }

    #[test]
    fn an_app_space_destination_must_be_under_its_root() {
        let root = Path::new("/home/aurora/.local/share/aurora/apps/aurora-ai");
        assert!(inside_app_space(root, &root.join("home/Documents")));
        assert!(!inside_app_space(root, Path::new("/home/aurora/Documents")));
        assert!(!inside_app_space(root, &root.join("../another-app/home")));
    }

    #[test]
    fn a_plan_keeps_the_prompt_and_a_unique_id() {
        let (planner, root) = planner(Settings::default());
        let first = planner.plan("打开 Editor").expect("plan");
        let second = planner.plan("打开 Editor").expect("plan");
        assert_eq!(first.prompt, "打开 Editor");
        assert_ne!(first.id, second.id);
        assert!(first.id.starts_with("ai-"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn an_empty_prompt_is_rejected() {
        let (planner, root) = planner(Settings::default());
        assert!(matches!(planner.plan("   "), Err(AiError::EmptyPrompt)));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_icon_names_are_from_the_shipped_theme() {
        // The drawer paints these with `paint_system_icon`; a typo would leave
        // a blank step row rather than a failure.
        let (planner, root, downloads, _) = file_planner("icons");
        fs::write(downloads.join("note.txt"), b"x").expect("write");
        let plans = [
            planner.plan("打开 Editor").expect("open"),
            planner.plan("搜索 发票").expect("search"),
            planner.plan("开启减少动效").expect("setting"),
            planner.plan("整理下载文件夹").expect("tidy"),
            planner
                .plan("把 note.txt 重命名为 memo.txt")
                .expect("rename"),
            planner.plan("把 note.txt 移动到 项目").expect("move"),
            planner.plan("截屏并标注重点").expect("screenshot"),
            planner.plan("连接第二块屏幕").expect("display"),
        ];
        for plan in plans {
            for step in plan.steps {
                assert!(
                    [
                        "arrow-right",
                        "search",
                        "settings",
                        "folder",
                        "download",
                        "shield",
                        "files",
                        "image",
                        "info",
                        "monitor",
                    ]
                    .contains(&step.icon.as_str()),
                    "unknown icon {}",
                    step.icon
                );
            }
        }
        let _ = fs::remove_dir_all(root);
    }

    // ---- P5: tidy Downloads, move, rename, screenshot, display and undo ----

    #[test]
    fn tidy_plans_one_move_per_top_level_file_and_skips_partial_downloads() {
        let (planner, root, downloads, documents) = file_planner("tidy");
        fs::write(downloads.join("a.txt"), b"a").expect("a");
        fs::write(downloads.join("b.pdf"), b"b").expect("b");
        fs::write(downloads.join("c.part"), b"partial").expect("part");
        fs::write(downloads.join(".hidden"), b"hidden").expect("hidden");
        fs::write(downloads.join("d.crdownload"), b"chrome").expect("crdownload");
        fs::create_dir(downloads.join("folder")).expect("dir");
        fs::write(downloads.join("folder").join("inside.txt"), b"x").expect("inside");
        std::os::unix::fs::symlink(downloads.join("a.txt"), downloads.join("link.txt"))
            .expect("symlink");

        let plan = planner.plan("整理下载文件夹，按项目归档").expect("tidy");
        assert_eq!(plan.summary, "整理下载文件夹");
        assert_eq!(plan.steps.len(), 4, "the design shows four steps");
        assert!(
            plan.steps[0].label.contains('2'),
            "the scan step counts the two complete files: {}",
            plan.steps[0].label
        );
        let destination = documents.join("项目");
        assert_eq!(plan.actions.len(), 2, "one action per file");
        for action in &plan.actions {
            assert_eq!(
                action,
                &AiAction::MoveFiles {
                    items: vec![action_items(action)[0].clone()],
                    destination: destination.clone(),
                }
            );
        }
        assert_eq!(plan.writes.len(), 2);
        assert!(
            plan.writes
                .iter()
                .all(|path| path.starts_with(&destination))
        );
        let names: Vec<String> = plan
            .actions
            .iter()
            .flat_map(|action| action_items(action).to_vec())
            .map(|path| path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, vec!["a.txt", "b.pdf"]);
        assert!(
            plan.undo.is_some(),
            "the plan promises an undo point in its fourth step"
        );
        assert!(is_partial_download("x.PART"));
        assert!(is_partial_download("x.download"));
        assert!(is_partial_download("x.tmp"));
        assert!(!is_partial_download("x.txt"));
        let _ = fs::remove_dir_all(root);
    }

    fn action_items(action: &AiAction) -> &[PathBuf] {
        match action {
            AiAction::MoveFiles { items, .. } => items,
            other => panic!("not a move action: {other:?}"),
        }
    }

    #[test]
    fn tidy_is_recognized_in_every_chip_language_and_the_synonyms() {
        let (planner, root, downloads, _) = file_planner("tidy-locale");
        fs::write(downloads.join("a.txt"), b"a").expect("a");
        for language in Language::ALL {
            let label =
                aurora_i18n::common::text(language, aurora_i18n::common::Key::AiSuggestionArchive);
            assert!(
                planner.plan(&label).is_ok(),
                "{language:?} chip {label:?} was not recognized"
            );
        }
        for prompt in [
            "Tidy Downloads",
            "tidy downloads",
            "organize downloads",
            "整理下载",
        ] {
            assert!(
                planner.plan(prompt).is_ok(),
                "{prompt:?} was not recognized"
            );
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn tidy_writes_predict_an_existing_collision_name() {
        let (planner, root, downloads, documents) = file_planner("tidy-collision");
        fs::write(downloads.join("a.txt"), b"new").expect("download");
        let archive = documents.join("项目");
        fs::create_dir_all(&archive).expect("archive");
        fs::write(archive.join("a.txt"), b"old").expect("old");
        let plan = planner.plan("整理下载文件夹").expect("tidy");
        assert_eq!(plan.actions.len(), 1);
        assert_eq!(
            plan.writes,
            vec![archive.join("a 2.txt")],
            "the modal must show the name the move will take"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn tidy_with_nothing_to_do_is_an_error_not_an_empty_plan() {
        let (planner, root, downloads, _) = file_planner("tidy-empty");
        fs::write(downloads.join("x.part"), b"partial").expect("part");
        let error = planner.plan("整理下载文件夹").expect_err("empty");
        match error {
            AiError::Unsupported(message) => {
                assert_eq!(message, l10n::t(l10n::Key::AiTidyNothing));
            }
            other => panic!("unexpected error {other:?}"),
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn display_plans_a_typed_enable_second_action() {
        let (planner, root, _, _) = file_planner("display-plan");
        for prompt in [
            "连接第二块屏幕",
            "second display",
            "connect a second monitor",
            "双屏",
        ] {
            let plan = planner.plan(prompt).expect("display plan");
            assert_eq!(
                plan.actions,
                vec![AiAction::Display {
                    action: DisplayAction::EnableSecond
                }],
                "{prompt}"
            );
            assert!(plan.writes.is_empty());
            assert_eq!(plan.steps[0].icon, "monitor");
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_screenshot_plan_names_the_pictures_screenshots_folder() {
        let (planner, root, _, _) = file_planner("screenshot-plan");
        let plan = planner.plan("截屏").expect("screenshot");
        assert_eq!(
            plan.actions,
            vec![AiAction::Screenshot {
                mode: ScreenshotMode::Full,
                annotate: false
            }]
        );
        let expected = root.join("Pictures").join("Screenshots");
        assert_eq!(plan.writes.len(), 1);
        assert!(plan.writes[0].starts_with(&expected));
        assert_eq!(plan.writes[0].extension().unwrap(), "png");
        assert_eq!(plan.steps.len(), 1);

        let annotated = planner.plan("截屏并标注重点").expect("annotate");
        assert_eq!(
            annotated.actions,
            vec![AiAction::Screenshot {
                mode: ScreenshotMode::Full,
                annotate: true
            }]
        );
        assert_eq!(
            annotated.steps.len(),
            2,
            "the plan says annotation is not implemented"
        );
        assert_eq!(annotated.steps[1].icon, "info");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn rename_accepts_the_chinese_english_and_quoted_forms() {
        let (planner, root, downloads, _) = file_planner("rename");
        fs::write(downloads.join("report.txt"), b"x").expect("write");
        for prompt in [
            "把 report.txt 重命名为 summary.txt",
            "重命名 report.txt 为 summary.txt",
            "rename report.txt to summary.txt",
            "Rename “report.txt” to “summary.txt”",
        ] {
            let plan = planner.plan(prompt).expect(prompt);
            assert_eq!(
                plan.actions,
                vec![AiAction::RenameFile {
                    path: downloads.join("report.txt"),
                    name: "summary.txt".to_string()
                }],
                "{prompt}"
            );
            assert_eq!(plan.writes, vec![downloads.join("summary.txt")]);
        }
        let absolute = downloads.join("report.txt").display().to_string();
        let plan = planner
            .plan(&format!("rename {absolute} to absolute.txt"))
            .expect("absolute");
        assert_eq!(
            plan.actions,
            vec![AiAction::RenameFile {
                path: downloads.join("report.txt"),
                name: "absolute.txt".to_string()
            }]
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn rename_refuses_existing_invalid_and_outside_targets() {
        let (planner, root, downloads, _) = file_planner("rename-refuse");
        fs::write(downloads.join("a.txt"), b"a").expect("a");
        fs::write(downloads.join("b.txt"), b"b").expect("b");
        assert!(matches!(
            planner.plan("rename a.txt to b.txt"),
            Err(AiError::Rejected(_))
        ));
        for prompt in [
            "rename a.txt to ../escape.txt",
            "rename a.txt to new/inside.txt",
            "rename a.txt to .",
            "rename a.txt to ..",
        ] {
            assert!(
                matches!(planner.plan(prompt), Err(AiError::Rejected(_))),
                "{prompt} was accepted"
            );
        }
        assert!(matches!(
            planner.plan("rename missing.txt to x.txt"),
            Err(AiError::NoMatch(_))
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_general_move_requires_both_ends_inside_the_user_directories() {
        let (planner, root, downloads, documents) = file_planner("move");
        fs::write(downloads.join("a.txt"), b"a").expect("a");
        let plan = planner.plan("把 a.txt 移动到 项目").expect("move");
        assert_eq!(
            plan.actions,
            vec![AiAction::MoveFiles {
                items: vec![downloads.join("a.txt")],
                destination: documents.join("项目")
            }]
        );
        let english = planner.plan("move a.txt to Projects").expect("english");
        assert_eq!(
            english.actions,
            vec![AiAction::MoveFiles {
                items: vec![downloads.join("a.txt")],
                destination: documents.join("Projects")
            }]
        );
        assert!(matches!(
            planner.plan("把 /etc/passwd 移动到 项目"),
            Err(AiError::Rejected(_) | AiError::NoMatch(_))
        ));
        assert!(matches!(
            planner.plan("把 a.txt 移动到 /tmp"),
            Err(AiError::Rejected(_))
        ));
        assert!(matches!(
            planner.plan("把 ../outside.txt 移动到 项目"),
            Err(AiError::Rejected(_) | AiError::NoMatch(_))
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn file_names_containing_intent_words_are_still_files() {
        let (planner, root, downloads, documents) = file_planner("intent-words");
        fs::write(downloads.join("screenshot.png"), b"x").expect("screenshot file");
        fs::write(downloads.join("深色.png"), b"x").expect("dark file");
        let moved = planner
            .plan("move screenshot.png to Projects")
            .expect("move wins over screenshot");
        assert_eq!(
            moved.actions,
            vec![AiAction::MoveFiles {
                items: vec![downloads.join("screenshot.png")],
                destination: documents.join("Projects")
            }]
        );
        let renamed = planner
            .plan("rename screenshot.png to shot.png")
            .expect("rename wins over screenshot");
        assert!(matches!(
            renamed.actions.as_slice(),
            [AiAction::RenameFile { name, .. }] if name == "shot.png"
        ));
        let dark = planner
            .plan("把 深色.png 移动到 项目")
            .expect("move wins over the setting keyword");
        assert!(matches!(
            dark.actions.as_slice(),
            [AiAction::MoveFiles { .. }]
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_symlinked_source_or_parent_is_refused() {
        let (planner, root, downloads, _) = file_planner("symlink");
        let outside = root.join("outside.txt");
        fs::write(&outside, b"outside").expect("outside");
        std::os::unix::fs::symlink(&outside, downloads.join("link.txt")).expect("link");
        std::os::unix::fs::symlink(&root, downloads.join("linkdir")).expect("linkdir");
        let roots = vec![downloads.clone(), root.join("Documents")];
        assert!(matches!(
            safe_source(&roots, &downloads.join("link.txt")),
            Err(PathError::Symlink)
        ));
        assert!(matches!(
            safe_source(&roots, &downloads.join("linkdir").join("outside.txt")),
            Err(PathError::Symlink)
        ));
        assert!(matches!(
            planner.plan("rename link.txt to copied.txt"),
            Err(AiError::Rejected(_))
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_forged_out_of_bounds_plan_source_is_refused() {
        let root = temp_dir("forged");
        let downloads = root.join("Downloads");
        let documents = root.join("Documents");
        fs::create_dir_all(&downloads).expect("downloads");
        fs::create_dir_all(&documents).expect("documents");
        let roots = vec![downloads.clone(), documents.clone()];
        assert!(matches!(
            safe_source(&roots, Path::new("/etc/passwd")),
            Err(PathError::Outside)
        ));
        assert!(matches!(
            safe_source(&roots, &downloads.join("..").join("passwd")),
            Err(PathError::Outside)
        ));
        fs::write(root.join("outside.txt"), b"x").expect("outside");
        fs::write(downloads.join("dir"), b"not a dir").expect("file");
        assert!(matches!(
            safe_source(&roots, &downloads.join("dir").join("nested")),
            Err(PathError::NotRegular)
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_symlinked_destination_parent_is_refused_before_creating_anything() {
        let root = temp_dir("destination-symlink");
        let documents = root.join("Documents");
        let outside = root.join("outside");
        fs::create_dir_all(&documents).expect("documents");
        fs::create_dir_all(&outside).expect("outside");
        std::os::unix::fs::symlink(&outside, documents.join("link")).expect("symlink");
        assert!(matches!(
            ensure_directory(&documents, &documents.join("link").join("Projects")),
            Err(PathError::Symlink)
        ));
        assert!(
            !outside.join("Projects").exists(),
            "a refused destination must not be created through the link"
        );
        assert!(matches!(
            ensure_directory(&documents, &root.join("elsewhere")),
            Err(PathError::Outside)
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn move_destination_names_are_collision_safe() {
        let root = temp_dir("collision");
        let directory = root.join("out");
        fs::create_dir_all(&directory).expect("dir");
        fs::write(directory.join("a.txt"), b"one").expect("a");
        assert_eq!(
            unique_destination(&directory, "a.txt").expect("name"),
            directory.join("a 2.txt")
        );
        fs::write(directory.join("a 2.txt"), b"two").expect("a2");
        assert_eq!(
            unique_destination(&directory, "a.txt").expect("name"),
            directory.join("a 3.txt")
        );
        assert_eq!(
            unique_destination(&directory, "noext").expect("name"),
            directory.join("noext")
        );
        fs::write(directory.join("archive.tar.gz"), b"x").expect("tar");
        assert_eq!(
            unique_destination(&directory, "archive.tar.gz").expect("name"),
            directory.join("archive.tar 2.gz")
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn moving_and_undoing_round_trips_every_file() {
        let root = temp_dir("undo");
        let downloads = root.join("Downloads");
        let documents = root.join("Documents");
        fs::create_dir_all(&downloads).expect("downloads");
        fs::create_dir_all(&documents).expect("documents");
        let roots = vec![downloads.clone(), documents.clone()];
        let first = downloads.join("a.txt");
        let second = downloads.join("b.txt");
        fs::write(&first, b"a").expect("a");
        fs::write(&second, b"b").expect("b");
        let mut record = UndoRecord::default();
        for source in [&first, &second] {
            let safe = safe_source(&roots, source).expect("safe");
            let name = safe.file_name().unwrap().to_string_lossy();
            let target = unique_destination(&documents, &name).expect("target");
            move_path(&safe, &target).expect("move");
            record.push(UndoOp::Move {
                from: safe,
                to: target,
            });
        }
        assert!(!first.exists() && !second.exists());
        let outcome = rollback(&record);
        assert_eq!(outcome.restored, 2);
        assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
        assert_eq!(fs::read(&first).unwrap(), b"a");
        assert_eq!(fs::read(&second).unwrap(), b"b");
        assert!(fs::read_dir(&documents).unwrap().next().is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn undo_is_collision_safe_and_reports_a_missing_destination() {
        let root = temp_dir("undo-collision");
        let downloads = root.join("Downloads");
        let documents = root.join("Documents");
        fs::create_dir_all(&downloads).expect("downloads");
        fs::create_dir_all(&documents).expect("documents");
        let source = downloads.join("a.txt");
        fs::write(&source, b"original").expect("write");
        let target = documents.join("a.txt");
        move_path(&source, &target).expect("move");
        fs::write(&source, b"new file").expect("new");
        let record = UndoRecord {
            ops: vec![UndoOp::Move {
                from: source.clone(),
                to: target.clone(),
            }],
        };
        let outcome = rollback(&record);
        assert_eq!(outcome.restored, 1);
        assert_eq!(fs::read(&source).unwrap(), b"new file");
        assert_eq!(fs::read(downloads.join("a 2.txt")).unwrap(), b"original");
        assert!(!target.exists());

        let missing = UndoRecord {
            ops: vec![UndoOp::Move {
                from: source.clone(),
                to: downloads.join("gone.txt"),
            }],
        };
        let failed = rollback(&missing);
        assert_eq!(failed.restored, 0);
        assert_eq!(failed.failures.len(), 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_setting_undo_hands_the_old_value_back() {
        let record = UndoRecord {
            ops: vec![UndoOp::Setting {
                key: SettingKey::Dark,
                value: true,
            }],
        };
        let outcome = rollback(&record);
        assert_eq!(outcome.restored, 0);
        assert_eq!(outcome.settings, vec![(SettingKey::Dark, true)]);
    }

    #[test]
    fn the_session_keeps_a_bounded_undo_map_and_consumes_a_record_once() {
        let (planner, root) = planner(Settings::default());
        let plan = planner.plan("打开 Editor").expect("plan");
        let mut session = Session::new(History::default());
        for index in 0..(UNDO_CAP + 3) {
            let mut entry = plan.clone();
            entry.id = format!("undo-{index}");
            let mut record = UndoRecord::default();
            record.push(UndoOp::Setting {
                key: SettingKey::Dark,
                value: true,
            });
            session.remember_undo(&entry, record);
        }
        assert_eq!(session.undo.len(), UNDO_CAP);
        assert!(!session.has_undo("undo-0"), "the oldest record expires");
        assert!(session.has_undo(&format!("undo-{}", UNDO_CAP + 2)));
        let first = session.take_undo("undo-1");
        assert!(first.is_none(), "undo-1 was already evicted");
        let taken = session.take_undo(&format!("undo-{}", UNDO_CAP + 2));
        assert!(taken.is_some());
        assert!(!session.has_undo(&format!("undo-{}", UNDO_CAP + 2)));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn undo_replaces_the_history_row_for_the_plan() {
        let (planner, root) = planner(Settings::default());
        let plan = planner.plan("打开 Editor").expect("plan");
        let mut session = Session::new(History::default());
        session.register(plan.clone());
        session.finish(&plan.id, "done", "已打开");
        session.finish_undo(&plan, "已恢复 1 项操作");
        let entries = session.history(10);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].status, "undone");
        assert_eq!(entries[0].detail, "已恢复 1 项操作");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_screenshot_is_written_by_the_fake_control_service_and_verified() {
        use aurora_common::ipc::ControlResponse;

        let root = temp_dir("shot-control");
        let socket = root.join("control.sock");
        let listener = UnixListener::bind(&socket).expect("bind");
        let target = root.join("shot.png");
        let server_target = target.clone();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            reader.read_line(&mut line).expect("read");
            let request: ControlRequest = serde_json::from_str(line.trim()).expect("request");
            assert_eq!(request.kind, "screenshot");
            fs::write(&request.path, b"\x89PNG\r\n\x1a\nfake").expect("write capture");
            let response = ControlResponse {
                ok: true,
                error: String::new(),
                data: String::new(),
            };
            serde_json::to_writer(&stream, &response).expect("response");
            let mut writer = &stream;
            writer.write_all(b"\n").expect("newline");
        });
        request_screenshot(&socket, &server_target).expect("screenshot");
        server.join().expect("server");
        assert_eq!(fs::read(&target).unwrap(), b"\x89PNG\r\n\x1a\nfake");

        // A service that claims success but did not write the file is refused.
        let socket = root.join("control-missing.sock");
        let listener = UnixListener::bind(&socket).expect("bind");
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            reader.read_line(&mut line).expect("read");
            let response = aurora_common::ipc::ControlResponse {
                ok: true,
                error: String::new(),
                data: String::new(),
            };
            serde_json::to_writer(&stream, &response).expect("response");
            let mut writer = &stream;
            writer.write_all(b"\n").expect("newline");
        });
        let error = request_screenshot(&socket, &root.join("absent.png")).expect_err("missing");
        assert_eq!(error, l10n::t(l10n::Key::AiScreenshotMissing));
        server.join().expect("server");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_second_display_is_read_then_rescaled_at_its_current_scale() {
        use aurora_common::ipc::ControlResponse;

        let root = temp_dir("display-control");
        let socket = root.join("control.sock");
        let listener = UnixListener::bind(&socket).expect("bind");
        let outputs = vec![
            OutputInfo {
                name: "eDP-1".to_string(),
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
                mode_width: 1280,
                mode_height: 720,
                refresh_mhz: 60_000,
                scale: 1.0,
                available_modes: Vec::new(),
            },
            OutputInfo {
                name: "DP-2".to_string(),
                x: 1280,
                y: 0,
                width: 1280,
                height: 720,
                mode_width: 2560,
                mode_height: 1440,
                refresh_mhz: 60_000,
                scale: 2.0,
                available_modes: Vec::new(),
            },
        ];
        let data = serde_json::to_string(&outputs).expect("outputs");
        let server = std::thread::spawn(move || {
            for exchange in 0..2 {
                let (stream, _) = listener.accept().expect("accept");
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut line = String::new();
                reader.read_line(&mut line).expect("read");
                let request: ControlRequest = serde_json::from_str(line.trim()).expect("request");
                if exchange == 0 {
                    assert_eq!(request.kind, "display.list");
                    let response = ControlResponse {
                        ok: true,
                        error: String::new(),
                        data: data.clone(),
                    };
                    serde_json::to_writer(&stream, &response).expect("response");
                    let mut writer = &stream;
                    writer.write_all(b"\n").expect("newline");
                } else {
                    assert_eq!(request.kind, "display.scale");
                    assert_eq!(request.output, "DP-2");
                    assert_eq!(request.scale, Some(2.0));
                    let response = ControlResponse {
                        ok: true,
                        error: String::new(),
                        data: String::new(),
                    };
                    serde_json::to_writer(&stream, &response).expect("response");
                    let mut writer = &stream;
                    writer.write_all(b"\n").expect("newline");
                }
            }
        });
        let second = enable_second_display(&socket).expect("enable");
        assert_eq!(second.name, "DP-2");
        assert_eq!(second.mode_width, 2560);
        server.join().expect("server");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn one_display_is_a_localized_error_not_a_fake_success() {
        use aurora_common::ipc::ControlResponse;

        let root = temp_dir("display-one");
        let socket = root.join("control.sock");
        let listener = UnixListener::bind(&socket).expect("bind");
        let outputs = vec![OutputInfo {
            name: "eDP-1".to_string(),
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
            mode_width: 1280,
            mode_height: 720,
            refresh_mhz: 60_000,
            scale: 1.0,
            available_modes: Vec::new(),
        }];
        let data = serde_json::to_string(&outputs).expect("outputs");
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            reader.read_line(&mut line).expect("read");
            let response = ControlResponse {
                ok: true,
                error: String::new(),
                data,
            };
            serde_json::to_writer(&stream, &response).expect("response");
            let mut writer = &stream;
            writer.write_all(b"\n").expect("newline");
        });
        let error = enable_second_display(&socket).expect_err("one output");
        assert_eq!(error, l10n::t(l10n::Key::AiDisplayOne));
        server.join().expect("server");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_missing_control_socket_is_reported_as_unavailable() {
        let root = temp_dir("control-missing");
        let error = request_screenshot(&root.join("no.sock"), &root.join("shot.png"))
            .expect_err("unavailable");
        assert_eq!(error, l10n::t(l10n::Key::AiControlUnavailable));
        let _ = fs::remove_dir_all(root);
    }
}
