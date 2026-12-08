//! The `aurora-ai` user service.
//!
//! It owns the approval state machine, the audit chain and the only process
//! that is allowed to carry out a plan. The shell never executes an AI action
//! itself: it sends a prompt, shows the returned plan, and sends the nonce back
//! only after the user clicks "允许并执行".
//!
//! The socket is `$XDG_RUNTIME_DIR/aurora-ai.sock`, mode 0600, and every
//! connection is checked against `SO_PEERCRED`: another local user cannot plan
//! or execute anything. Each connection runs on its own thread so a `Cancel`
//! can arrive while a long move is in progress; the executor checks it between
//! actions and rolls the completed ones back.
//!
//! A malformed request produces an error response, never a panic.

use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileTypeExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use aurora_ai::{
    AiAction, AiError, AiPlan, AiRequest, AiResponse, DisplayAction, History, MAX_REQUEST_BYTES,
    PathError, Planner, SOCKET_NAME, ScreenshotMode, Session, SettingKey, UndoOp, UndoOutcome,
    UndoRecord, audit_path, control_socket_path, enable_second_display, ensure_directory,
    launch_app, move_path, record_execution, record_execution_start, record_plan, record_undo,
    request_screenshot, rollback, safe_source, unique_destination,
};
use aurora_apps::Registry;
use aurora_common::i18n::{self, TextKey};
use aurora_common::settings::Settings;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("aurora-ai: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let socket = socket_path()?;
    let listener = bind_socket(&socket)?;
    let audit = Arc::new(Audit::new(
        audit_path().context("no audit path: XDG_STATE_HOME and HOME are unset")?,
    ));
    let session = Arc::new(Mutex::new(Session::new(History::load())));
    eprintln!(
        "aurora-ai ready socket={} audit={}",
        socket.display(),
        audit.path().display()
    );
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let session = Arc::clone(&session);
                let audit = Arc::clone(&audit);
                std::thread::spawn(move || {
                    if let Err(error) = handle_connection(stream, session, audit) {
                        eprintln!("aurora-ai connection ended: {error:#}");
                    }
                });
            }
            Err(error) => eprintln!("aurora-ai accept failed: {error}"),
        }
    }
    Ok(())
}

fn socket_path() -> Result<PathBuf> {
    let mut arguments = env::args().skip(1);
    if let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--socket" => {
                let path = arguments.next().context("--socket needs a path")?;
                if let Some(extra) = arguments.next() {
                    bail!("unexpected argument {extra}");
                }
                return Ok(PathBuf::from(path));
            }
            "--help" | "-h" => {
                println!("usage: aurora-ai [--socket <path>]");
                std::process::exit(0);
            }
            other => bail!("unknown argument {other}"),
        }
    }
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .context("XDG_RUNTIME_DIR is not set")?;
    Ok(runtime.join(SOCKET_NAME))
}

fn bind_socket(path: &Path) -> Result<UnixListener> {
    if path.exists() {
        // A live service already owns the socket. Replacing it would leave the
        // old process running with no client it can reach.
        if UnixStream::connect(path).is_ok() {
            bail!("aurora-ai is already running at {}", path.display());
        }
        let metadata =
            fs::symlink_metadata(path).with_context(|| format!("reading {}", path.display()))?;
        if !metadata.file_type().is_socket() {
            bail!("refusing to replace {}: it is not a socket", path.display());
        }
        fs::remove_file(path).with_context(|| format!("removing {}", path.display()))?;
    }
    let listener =
        UnixListener::bind(path).with_context(|| format!("binding {}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("securing {}", path.display()))?;
    Ok(listener)
}

fn lock_session(session: &Mutex<Session>) -> MutexGuard<'_, Session> {
    session
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn lock_writer(writer: &Mutex<UnixStream>) -> MutexGuard<'_, UnixStream> {
    writer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn handle_connection(
    stream: UnixStream,
    session: Arc<Mutex<Session>>,
    audit: Arc<Audit>,
) -> Result<()> {
    let uid = peer_uid(&stream)?;
    let self_uid = unsafe { libc::geteuid() };
    if uid != self_uid {
        // Do not write a response: a different local user has no business
        // learning anything about the plans, not even an error string.
        bail!("refusing uid {uid}; the AI socket is for uid {self_uid}");
    }
    let writer = Arc::new(Mutex::new(
        stream.try_clone().context("cloning the AI stream")?,
    ));
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader
            .by_ref()
            .take(MAX_REQUEST_BYTES)
            .read_line(&mut line)
            .context("reading an AI request")?;
        if read == 0 {
            return Ok(());
        }
        if !line.ends_with('\n') {
            send(
                &writer,
                &AiResponse::Error {
                    plan_id: None,
                    message: i18n::t(TextKey::AiRequestTooLong).to_string(),
                },
            )?;
            return Ok(());
        }
        let request: AiRequest = match serde_json::from_str(line.trim()) {
            Ok(request) => request,
            Err(error) => {
                send(
                    &writer,
                    &AiResponse::Error {
                        plan_id: None,
                        message: i18n::error(TextKey::AiParseFailed, error),
                    },
                )?;
                continue;
            }
        };
        // Plan and progress text is generated here, so the service follows
        // the same settings file the shell reads. Refresh after the request
        // arrives: reading it before `read_line` would use the language from
        // before the user's switch.
        i18n::set_language(Settings::load().language);
        match request {
            AiRequest::Plan { prompt } => {
                let planner = Planner::load();
                match planner.plan(&prompt) {
                    Ok(plan) => {
                        if let Err(error) = audit.plan(&plan) {
                            send(
                                &writer,
                                &AiResponse::Error {
                                    plan_id: None,
                                    message: i18n::error(TextKey::AiAuditFailed, error),
                                },
                            )?;
                            continue;
                        }
                        let nonce = lock_session(&session).register(plan.clone());
                        send(&writer, &AiResponse::Plan { plan, nonce })?;
                    }
                    Err(error) => {
                        send(
                            &writer,
                            &AiResponse::Error {
                                plan_id: None,
                                message: error.to_string(),
                            },
                        )?;
                    }
                }
            }
            AiRequest::Execute { plan_id, nonce } => {
                let approved = lock_session(&session).approve(&plan_id, &nonce);
                match approved {
                    Ok(plan) => {
                        // Keep reading this connection while the plan runs, so
                        // `Cancel` can arrive mid-plan. Each response holds the
                        // writer lock for one complete JSON line.
                        let session = Arc::clone(&session);
                        let audit = Arc::clone(&audit);
                        let writer = Arc::clone(&writer);
                        std::thread::spawn(move || {
                            if let Err(error) = execute(&writer, &session, &audit, &plan) {
                                eprintln!("aurora-ai execute ended: {error:#}");
                            }
                        });
                    }
                    Err(error) => {
                        send(
                            &writer,
                            &AiResponse::Error {
                                plan_id: Some(plan_id),
                                message: error.to_string(),
                            },
                        )?;
                    }
                }
            }
            AiRequest::Undo { plan_id } => undo(&writer, &session, &audit, &plan_id)?,
            AiRequest::Cancel { plan_id } => match lock_session(&session).cancel(&plan_id) {
                Ok(()) => send(
                    &writer,
                    &AiResponse::Cancelled {
                        plan_id,
                        detail: i18n::t(TextKey::AiCancelRequested).to_string(),
                    },
                )?,
                Err(error) => {
                    send(
                        &writer,
                        &AiResponse::Error {
                            plan_id: Some(plan_id),
                            message: error.to_string(),
                        },
                    )?;
                }
            },
            AiRequest::History { limit } => {
                let entries = lock_session(&session).history(limit.min(100));
                send(&writer, &AiResponse::History { entries })?;
            }
        }
    }
}

fn execute(
    writer: &Mutex<UnixStream>,
    session: &Mutex<Session>,
    audit: &Audit,
    plan: &AiPlan,
) -> Result<()> {
    let total = plan.actions.len();
    if let Err(error) = audit.execution_start(plan) {
        let message = i18n::error(TextKey::AiAuditFailed, error);
        finish(session, plan, "error", &message);
        send(
            writer,
            &AiResponse::Error {
                plan_id: Some(plan.id.clone()),
                message,
            },
        )?;
        return Ok(());
    }
    send(
        writer,
        &AiResponse::Started {
            plan_id: plan.id.clone(),
            total,
        },
    )?;

    let mut details = Vec::with_capacity(total);
    let mut undo = UndoRecord::default();
    for (index, action) in plan.actions.iter().enumerate() {
        #[cfg(debug_assertions)]
        if index == 1 {
            wait_for_test_resume();
        }
        // The scene test needs a real window to send `Cancel` while the plan
        // runs; production leaves the variable unset. The sleep is before the
        // cancellation check so the test can cancel between any two actions.
        if let Some(delay) = test_step_delay() {
            std::thread::sleep(delay);
        }
        if lock_session(session).is_cancelled(&plan.id) {
            let detail = cancel_execution(session, audit, plan, &undo);
            send(
                writer,
                &AiResponse::Cancelled {
                    plan_id: plan.id.clone(),
                    detail,
                },
            )?;
            return Ok(());
        }
        match execute_action(action, &mut undo) {
            Ok(detail) => {
                details.push(detail.clone());
                send(
                    writer,
                    &AiResponse::Progress {
                        plan_id: plan.id.clone(),
                        done: index + 1,
                        total,
                        detail,
                    },
                )?;
            }
            Err(error) => {
                if lock_session(session).is_cancelled(&plan.id) {
                    let detail = cancel_execution(session, audit, plan, &undo);
                    send(
                        writer,
                        &AiResponse::Cancelled {
                            plan_id: plan.id.clone(),
                            detail,
                        },
                    )?;
                    return Ok(());
                }
                // Keep what already succeeded: the accumulated record is
                // remembered before the error response, so the UI can offer
                // undo for the completed part.
                let message = error.to_string();
                let detail = if undo.is_empty() {
                    message.clone()
                } else {
                    format!("{} · {}", message, i18n::t(TextKey::AiUndoHint))
                };
                let _ = audit.execution(plan, "error", &detail);
                {
                    let mut session = lock_session(session);
                    session.finish(&plan.id, "error", &detail);
                    session.remember_undo(plan, undo);
                    save_history(&mut session);
                }
                send(
                    writer,
                    &AiResponse::Error {
                        plan_id: Some(plan.id.clone()),
                        message: detail,
                    },
                )?;
                return Ok(());
            }
        }
    }
    let detail = tidy_done_summary(plan, &undo)
        .unwrap_or_else(|| details.join(i18n::t(TextKey::AiListSeparator)));
    // A cancel can arrive while the last action runs. Decide under the session
    // lock so a completed plan is not reported as cancelled, or vice versa.
    let cancelled = {
        let mut session = lock_session(session);
        if session.is_cancelled(&plan.id) {
            true
        } else {
            session.finish(&plan.id, "done", &detail);
            session.remember_undo(plan, undo.clone());
            save_history(&mut session);
            false
        }
    };
    if cancelled {
        let detail = cancel_execution(session, audit, plan, &undo);
        send(
            writer,
            &AiResponse::Cancelled {
                plan_id: plan.id.clone(),
                detail,
            },
        )?;
        return Ok(());
    }
    let _ = audit.execution(plan, "done", &detail);
    let undo_hint = if undo.is_empty() {
        None
    } else {
        Some(i18n::t(TextKey::AiUndoHint).to_string())
    };
    send(
        writer,
        &AiResponse::Done {
            plan_id: plan.id.clone(),
            summary: detail,
            undo: undo_hint,
        },
    )?;
    Ok(())
}

/// A test-only pause between actions (`AURORA_AI_TEST_STEP_MS`).
///
/// `scripts/test-ai-protocol.sh` uses it to send `Cancel` after the first
/// progress line without racing a three-file plan that finishes in
/// microseconds. An unset or unparsable value means no delay.
fn test_step_delay() -> Option<Duration> {
    env::var("AURORA_AI_TEST_STEP_MS")
        .ok()?
        .parse::<u64>()
        .ok()
        .map(Duration::from_millis)
}

/// Hold after the first progress event so the UI test can capture the card or
/// send `Cancel` before the next action. The connection can still read requests
/// while the executor waits. The test owns the resume file and service lifetime.
#[cfg(debug_assertions)]
fn wait_for_test_resume() {
    if let Some(path) = env::var_os("AURORA_AI_TEST_RESUME_FILE").filter(|path| !path.is_empty()) {
        while !Path::new(&path).exists() {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// The design's completion line for the four-step tidy: "已移动 12 个文件到
/// 「文稿/项目」". Any other plan keeps its per-action details.
fn tidy_done_summary(plan: &AiPlan, undo: &UndoRecord) -> Option<String> {
    if plan.steps.len() != 4
        || plan.actions.is_empty()
        || !plan
            .actions
            .iter()
            .all(|action| matches!(action, AiAction::MoveFiles { .. }))
    {
        return None;
    }
    let mut destination: Option<PathBuf> = None;
    let mut count = 0;
    for op in &undo.ops {
        let UndoOp::Move { to, .. } = op else {
            return None;
        };
        let parent = to.parent()?.to_path_buf();
        if let Some(existing) = &destination
            && existing != &parent
        {
            return None;
        }
        destination = Some(parent);
        count += 1;
    }
    let destination = destination?;
    Some(i18n::two(
        TextKey::AiTidyDetail,
        count,
        aurora_search::shorten_home(&destination),
    ))
}

/// Roll back the actions a cancelled plan completed, then report honestly.
fn cancel_execution(
    session: &Mutex<Session>,
    audit: &Audit,
    plan: &AiPlan,
    undo: &UndoRecord,
) -> String {
    let outcome = apply_undo_record(undo);
    let detail = rollback_detail(
        &outcome,
        TextKey::AiCancelRestored,
        TextKey::AiRollbackFailed,
    );
    let _ = audit.execution(plan, "cancelled", &detail);
    {
        let mut session = lock_session(session);
        session.finish(&plan.id, "cancelled", &detail);
        save_history(&mut session);
    }
    detail
}

fn undo(
    writer: &Mutex<UnixStream>,
    session: &Mutex<Session>,
    audit: &Audit,
    plan_id: &str,
) -> Result<()> {
    let entry = lock_session(session).take_undo(plan_id);
    let Some((plan, record)) = entry else {
        send(
            writer,
            &AiResponse::Error {
                plan_id: Some(plan_id.to_string()),
                message: i18n::t(TextKey::AiUndoUnavailable).to_string(),
            },
        )?;
        return Ok(());
    };
    let outcome = apply_undo_record(&record);
    let detail = rollback_detail(&outcome, TextKey::AiUndoRestored, TextKey::AiUndoPartial);
    let result = if outcome.failures.is_empty() {
        "done"
    } else {
        "partial"
    };
    let _ = audit.undo(&plan, result, &detail);
    {
        let mut session = lock_session(session);
        session.finish_undo(&plan, &detail);
        save_history(&mut session);
    }
    if outcome.failures.is_empty() {
        send(
            writer,
            &AiResponse::Undone {
                plan_id: plan_id.to_string(),
                detail,
            },
        )?;
    } else {
        send(
            writer,
            &AiResponse::Error {
                plan_id: Some(plan_id.to_string()),
                message: detail,
            },
        )?;
    }
    Ok(())
}

/// Apply a typed record in reverse order, including the old setting values.
fn apply_undo_record(record: &UndoRecord) -> UndoOutcome {
    let mut outcome = rollback(record);
    if !outcome.settings.is_empty() {
        let mut settings = Settings::load();
        for (key, value) in &outcome.settings {
            apply_setting(&mut settings, *key, *value);
        }
        match save_settings(&settings) {
            Ok(()) => outcome.restored += outcome.settings.len(),
            Err(error) => outcome.failures.push(format!("{error:#}")),
        }
    }
    outcome
}

fn rollback_detail(outcome: &UndoOutcome, success: TextKey, partial: TextKey) -> String {
    let restored = i18n::one(success, outcome.restored);
    if outcome.failures.is_empty() {
        restored
    } else {
        format!(
            "{restored} · {}",
            i18n::one(
                partial,
                outcome.failures.join(i18n::t(TextKey::AiListSeparator))
            )
        )
    }
}

fn finish(session: &Mutex<Session>, plan: &AiPlan, status: &str, detail: &str) {
    let mut session = lock_session(session);
    session.finish(&plan.id, status, detail);
    save_history(&mut session);
}

fn execute_action(action: &AiAction, undo: &mut UndoRecord) -> Result<String> {
    match action {
        AiAction::OpenApp { id } => {
            let registry = Registry::load();
            let entry = registry
                .get(id)
                .with_context(|| i18n::one(TextKey::AiAppGone, id))?;
            let pid = launch_app(entry)?;
            // The launcher's "常用" ordering is a shared setting; record the
            // launch here too so an AI launch counts like a manual one.
            let mut settings = Settings::load();
            *settings.launches.entry(id.clone()).or_default() += 1;
            if let Err(error) = save_settings(&settings) {
                eprintln!("aurora-ai: could not save launch count: {error:#}");
            }
            Ok(i18n::two(TextKey::AiLaunched, &entry.name, pid))
        }
        AiAction::SearchFiles { query, roots } => {
            let index = aurora_search::FileIndex::from_roots(roots);
            let needle = query.to_lowercase();
            let matches: Vec<String> = index
                .entries()
                .iter()
                .filter(|entry| entry.name.to_lowercase().contains(&needle))
                .map(|entry| entry.path.display().to_string())
                .take(20)
                .collect();
            if matches.is_empty() {
                Ok(i18n::one(TextKey::AiNoFilesFound, query))
            } else {
                let mut sample = matches
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(i18n::t(TextKey::AiListSeparator));
                if matches.len() > 3 {
                    sample.push(' ');
                    sample.push_str(i18n::t(TextKey::AiListMore));
                }
                Ok(i18n::two(TextKey::AiFilesFound, matches.len(), sample))
            }
        }
        AiAction::ToggleSetting { key, value } => {
            let mut settings = Settings::load();
            let old = old_setting(&settings, *key);
            apply_setting(&mut settings, *key, *value);
            save_settings(&settings)?;
            undo.push(UndoOp::Setting {
                key: *key,
                value: old,
            });
            let detail = if *value {
                i18n::one(TextKey::AiToggleOnDetail, key.label())
            } else {
                i18n::one(TextKey::AiToggleOffDetail, key.label())
            };
            Ok(detail)
        }
        AiAction::MoveFiles { items, destination } => {
            let dirs = UserDirs::load();
            let Some(documents) = dirs.documents.clone() else {
                return Err(
                    AiError::Unsupported(i18n::t(TextKey::AiNoSearchDirs).to_string()).into(),
                );
            };
            ensure_directory(&documents, destination)
                .map_err(|error| destination_error(error, destination))?;
            let roots = dirs.source_roots();
            let mut details = Vec::with_capacity(items.len());
            for item in items {
                let source =
                    safe_source(&roots, item).map_err(|error| source_error(error, item, item))?;
                let name = source
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .ok_or_else(|| {
                        AiError::Rejected(i18n::t(TextKey::AiPathOutside).to_string())
                    })?;
                let target = unique_destination(destination, &name)
                    .map_err(|error| move_error(&name, error))?;
                move_path(&source, &target)
                    .map_err(|error| move_error(&name, PathError::Io(error)))?;
                undo.push(UndoOp::Move {
                    from: source.clone(),
                    to: target.clone(),
                });
                // The design's progress card shows the file arrow destination
                // ("设计笔记.md → 文稿/项目"), not a full sentence; `done` in
                // the response supplies the "N of M" count.
                details.push(i18n::two(
                    TextKey::AiMoveProgress,
                    &name,
                    aurora_search::shorten_home(destination),
                ));
            }
            Ok(details.join(i18n::t(TextKey::AiListSeparator)))
        }
        AiAction::RenameFile { path, name } => {
            if !valid_new_name(name) {
                return Err(
                    AiError::Rejected(i18n::t(TextKey::AiRenameInvalid).to_string()).into(),
                );
            }
            let dirs = UserDirs::load();
            let roots = dirs.source_roots();
            let source =
                safe_source(&roots, path).map_err(|error| source_error(error, path, path))?;
            let Some(parent) = source.parent() else {
                return Err(AiError::Rejected(i18n::t(TextKey::AiPathOutside).to_string()).into());
            };
            let target = parent.join(name);
            if fs::symlink_metadata(&target).is_ok() {
                return Err(AiError::Rejected(i18n::one(TextKey::AiRenameExists, name)).into());
            }
            move_path(&source, &target).map_err(|error| move_error(name, PathError::Io(error)))?;
            undo.push(UndoOp::Rename {
                from: source,
                to: target,
            });
            Ok(i18n::one(TextKey::AiRenamedDetail, name))
        }
        AiAction::Screenshot { mode, annotate } => {
            if *mode != ScreenshotMode::Full {
                bail!(i18n::t(TextKey::AiActionNotWired));
            }
            let dirs = UserDirs::load();
            let Some(pictures) = dirs.pictures.clone() else {
                return Err(
                    AiError::Unsupported(i18n::t(TextKey::AiNoSearchDirs).to_string()).into(),
                );
            };
            let directory = pictures.join("Screenshots");
            ensure_directory(&pictures, &directory)
                .map_err(|error| destination_error(error, &directory))?;
            let path =
                unique_destination(&directory, &format!("aurora-ai-{}.png", aurora_ai::now()))
                    .map_err(|error| destination_error(error, &directory))?;
            let socket = control_socket_path().ok_or_else(|| {
                AiError::Execution(i18n::t(TextKey::AiControlUnavailable).to_string())
            })?;
            request_screenshot(&socket, &path).map_err(AiError::Execution)?;
            let mut detail = i18n::one(
                TextKey::AiScreenshotDetail,
                aurora_search::shorten_home(&path),
            );
            if *annotate {
                // There is no image editor in the executor. Say so in the
                // same detail the toast/history shows; never claim annotation.
                detail.push_str(" · ");
                detail.push_str(i18n::t(TextKey::AiScreenshotAnnotateNote));
            }
            Ok(detail)
        }
        AiAction::Display { action } => match action {
            DisplayAction::EnableSecond => {
                let socket = control_socket_path().ok_or_else(|| {
                    AiError::Execution(i18n::t(TextKey::AiControlUnavailable).to_string())
                })?;
                let second = enable_second_display(&socket).map_err(AiError::Execution)?;
                Ok(i18n::three(
                    TextKey::AiDisplayDetail,
                    &second.name,
                    second.mode_width,
                    second.mode_height,
                ))
            }
            // The planner never emits these yet; a future model would need a
            // dedicated plan that names the output and the new value.
            DisplayAction::Scale { .. } | DisplayAction::Mode { .. } => {
                bail!(i18n::t(TextKey::AiActionNotWired))
            }
        },
    }
}

fn valid_new_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.contains('\0')
}

fn source_error(error: PathError, label: &Path, path: &Path) -> AiError {
    match error {
        PathError::Missing => AiError::NoMatch(i18n::one(
            TextKey::AiNoSuchFile,
            label
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy(),
        )),
        PathError::Outside | PathError::Symlink | PathError::NotRegular => {
            AiError::Rejected(i18n::t(TextKey::AiPathOutside).to_string())
        }
        PathError::Io(error) => AiError::Execution(format!("{}: {error}", path.display())),
    }
}

fn destination_error(error: PathError, path: &Path) -> AiError {
    match error {
        PathError::Outside | PathError::Symlink | PathError::NotRegular => {
            AiError::Rejected(i18n::t(TextKey::AiPathOutside).to_string())
        }
        PathError::Missing | PathError::Io(_) => {
            AiError::Execution(format!("{}: {error}", path.display()))
        }
    }
}

fn move_error(name: &str, error: PathError) -> AiError {
    match error {
        PathError::Outside | PathError::Symlink | PathError::NotRegular => {
            AiError::Rejected(i18n::t(TextKey::AiPathOutside).to_string())
        }
        other => AiError::Execution(i18n::two(TextKey::AiMoveFailed, name, other)),
    }
}

fn old_setting(settings: &Settings, key: SettingKey) -> bool {
    match key {
        SettingKey::Dark => settings.dark,
        SettingKey::ReduceMotion => settings.reduce_motion,
        SettingKey::ReduceTransparency => settings.reduce_transparency,
    }
}

fn apply_setting(settings: &mut Settings, key: SettingKey, value: bool) {
    match key {
        SettingKey::Dark => settings.dark = value,
        SettingKey::ReduceMotion => settings.reduce_motion = value,
        SettingKey::ReduceTransparency => settings.reduce_transparency = value,
    }
}

/// The XDG user directories this executor is allowed to touch.
struct UserDirs {
    downloads: Option<PathBuf>,
    documents: Option<PathBuf>,
    pictures: Option<PathBuf>,
}

impl UserDirs {
    fn load() -> Self {
        Self {
            downloads: aurora_search::user_dir("XDG_DOWNLOAD_DIR"),
            documents: aurora_search::user_dir("XDG_DOCUMENTS_DIR"),
            pictures: aurora_search::user_dir("XDG_PICTURES_DIR"),
        }
    }

    fn source_roots(&self) -> Vec<PathBuf> {
        [self.downloads.clone(), self.documents.clone()]
            .into_iter()
            .flatten()
            .collect()
    }
}

/// Serialize the append-only audit chain across connection threads.
struct Audit {
    path: PathBuf,
    lock: Mutex<()>,
}

impl Audit {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            lock: Mutex::new(()),
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn plan(&self, plan: &AiPlan) -> Result<()> {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        record_plan(&self.path, plan)
    }

    fn execution_start(&self, plan: &AiPlan) -> Result<()> {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        record_execution_start(&self.path, plan)
    }

    fn execution(&self, plan: &AiPlan, result: &str, detail: &str) -> Result<()> {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        record_execution(&self.path, plan, result, detail)
    }

    fn undo(&self, plan: &AiPlan, result: &str, detail: &str) -> Result<()> {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        record_undo(&self.path, plan, result, detail)
    }
}

/// Write the shared settings file and report failure.
///
/// `Settings::save` is deliberately fire-and-forget for the UI hot path; an
/// AI action that claimed success must know whether the write happened.
fn save_settings(settings: &Settings) -> Result<()> {
    let path = Settings::path().context("no settings path: XDG_CONFIG_HOME and HOME are unset")?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(settings).context("serializing settings")?;
    fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

fn save_history(session: &mut Session) {
    if let Err(error) = session.history_mut().save() {
        eprintln!("aurora-ai: could not save history: {error:#}");
    }
}

fn send(writer: &Mutex<UnixStream>, response: &AiResponse) -> Result<()> {
    let mut writer = lock_writer(writer);
    serde_json::to_writer(&mut *writer, response).context("serializing an AI response")?;
    writer
        .write_all(b"\n")
        .context("terminating an AI response")?;
    writer.flush().context("flushing an AI response")
}

fn peer_uid(stream: &UnixStream) -> Result<u32> {
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut credentials as *mut libc::ucred as *mut libc::c_void,
            &mut length,
        )
    };
    if result != 0 {
        bail!("SO_PEERCRED failed: {}", std::io::Error::last_os_error());
    }
    Ok(credentials.uid)
}
