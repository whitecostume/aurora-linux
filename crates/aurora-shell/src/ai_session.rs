use super::*;

/// The shell's AI tab state and the socket client behind it.
pub(super) struct AiUi {
    pub(super) client: Option<ai_client::Client>,
    pub(super) input: TextInput,
    /// A plan waiting for the user's confirmation.
    pending: Option<AiPending>,
    /// The approved plan the service is executing, if any.
    pub(super) run: Option<AiRun>,
    /// The newest completed plan the service said can be reversed. The drawer
    /// turns that row's time into the design's undo control.
    pub(super) undo: Option<AiUndo>,
    /// The service's last error, shown in the tab instead of a fake success.
    pub(super) error: Option<String>,
    pub(super) history: Vec<AiHistoryEntry>,
    /// A history request is in flight; do not ask on every redraw.
    pub(super) history_requested: bool,
    /// The footer button toggles between the design's three rows and the
    /// fuller local history.
    pub(super) show_all_history: bool,
    /// The 520 px permission modal, when a plan is waiting.
    pub(super) modal: Option<AiModal>,
}

impl AiUi {
    pub(super) fn new() -> Self {
        Self {
            client: None,
            input: TextInput::new().with_max_chars(500),
            pending: None,
            run: None,
            undo: None,
            error: None,
            history: Vec::new(),
            history_requested: false,
            show_all_history: false,
            modal: None,
        }
    }
}

struct AiPending {
    plan: AiPlan,
    nonce: String,
}

/// One execution in flight.
///
/// The plan is kept after approval because the progress card needs the
/// summary and the next action's real path; `pending` is taken by
/// [`Shell::allow_ai`] and cannot serve that purpose.
pub(super) struct AiRun {
    pub(super) plan: AiPlan,
    /// The newest completed action details from the service, newest last.
    /// Two are kept so a burst between frames cannot lose the completed line;
    /// the card paints the newest one.
    recent: Vec<String>,
    pub(super) done: usize,
    pub(super) total: usize,
    /// 后台运行: the plan keeps going, but Progress must not resurrect the
    /// card on a later frame or a reopened tab.
    pub(super) background: bool,
}

impl AiRun {
    pub(super) fn new(plan: AiPlan) -> Self {
        let total = plan.actions.len();
        Self {
            plan,
            recent: Vec::new(),
            done: 0,
            total,
            background: false,
        }
    }

    /// The service returns one `MoveFiles` action per file for the tidy plan,
    /// so `done` / `total` are a file count. Other plans keep the generic
    /// "steps" line.
    pub(super) fn is_move_plan(&self) -> bool {
        !self.plan.actions.is_empty()
            && self
                .plan
                .actions
                .iter()
                .all(|action| matches!(action, AiAction::MoveFiles { .. }))
    }

    /// The last completed action's detail, exactly as the service sent it.
    pub(super) fn completed_detail(&self) -> Option<&str> {
        self.recent.last().map(String::as_str)
    }

    /// The action that is running now, derived from the approved plan.
    ///
    /// The service reports `Progress` after an action succeeds, so its newest
    /// detail is always a completed action; the next one is the one in flight.
    /// Reading the path from the plan is real data, not an invented filename.
    pub(super) fn current_detail(&self) -> Option<String> {
        let action = self.plan.actions.get(self.done)?;
        match action {
            AiAction::MoveFiles { items, .. } => {
                let name = items.first()?.file_name()?.to_string_lossy().to_string();
                Some(l10n::one(l10n::Key::AiMoving, name))
            }
            AiAction::RenameFile { path, .. } => {
                let name = path.file_name()?.to_string_lossy().to_string();
                Some(l10n::one(l10n::Key::AiRenaming, name))
            }
            // Other action kinds have no per-file line in the delivery; the
            // generic executing label is honest about not naming a target.
            _ => Some(l10n::t(l10n::Key::AiExecuting).to_string()),
        }
    }
}

/// A completed plan whose typed undo record the service still holds.
pub(super) struct AiUndo {
    pub(super) plan_id: String,
    /// Done arrived at this instant; the design only offers undo for the
    /// newest plan and the service's own record is session state.
    pub(super) at: Instant,
}

/// How long the history row keeps its undo control. The service keeps the
/// typed record until it is used or the session ends; five minutes is the
/// UI's own promise, matching the plan TTL.
const AI_UNDO_WINDOW: Duration = Duration::from_secs(300);

pub(super) struct AiModal {
    pub(super) acrylic: Option<OrgAuroraAcrylicV1>,
    pub(super) feedback: aurora_ui::Feedback,
    pub(super) surface: LayerSurface,
    pub(super) pool: SlotPool,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) plan: AiPlan,
    pub(super) regions: Vec<(Region, AiModalAction)>,
    /// The card rectangle; a click on the scrim outside it cancels.
    pub(super) card: Region,
    pub(super) focus: AiModalAction,
    pub(super) configured: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AiModalAction {
    Allow,
    Cancel,
    Close,
}

impl Shell {
    /// Ask the service for the history once per drawer visit.
    pub(super) fn request_ai_history(&mut self) {
        if self.ai.history_requested {
            return;
        }
        let Some(client) = self.ai.client.as_ref() else {
            return;
        };
        match client.send(&AiRequest::History { limit: 20 }) {
            Ok(()) => self.ai.history_requested = true,
            Err(error) => {
                self.ai.error = Some(aurora_i18n::error(
                    l10n::t(l10n::Key::AiHistoryReadFailed),
                    error,
                ))
            }
        }
    }

    /// Send a prompt to the planner. The reply arrives on the calloop channel.
    pub(super) fn submit_ai(&mut self, prompt: String) {
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        let Some(client) = self.ai.client.as_ref() else {
            self.ai.error = Some(l10n::t(l10n::Key::AiNotRunning).to_string());
            let _ = self.draw_drawer();
            return;
        };
        match client.send(&AiRequest::Plan { prompt }) {
            Ok(()) => {
                self.ai.error = None;
                self.ai.input.clear();
                eprintln!("ai plan requested");
            }
            Err(error) => {
                self.ai.error = Some(aurora_i18n::error(l10n::t(l10n::Key::AiPlanFailed), error))
            }
        }
        if let Err(error) = self.draw_drawer() {
            eprintln!("drawer draw failed: {error:?}");
        }
    }

    pub(super) fn handle_ai_event(&mut self, event: ai_client::Event, qh: &QueueHandle<Self>) {
        // Set when a `Progress` line changed the card; the draw below is what
        // makes the new count visible, so the scene test waits for the "drawn"
        // line rather than the state-only one.
        let mut drawn_progress = None;
        match event {
            ai_client::Event::Disconnected => {
                self.ai.client = None;
                self.ai.pending = None;
                self.ai.run = None;
                self.ai.undo = None;
                self.ai.history_requested = false;
                self.ai.error = Some(l10n::t(l10n::Key::AiDisconnected).to_string());
                self.close_ai_modal();
            }
            ai_client::Event::Response(response) => {
                match *response {
                    AiResponse::Plan { plan, nonce } => {
                        self.ai.error = None;
                        self.ai.pending = Some(AiPending {
                            plan: plan.clone(),
                            nonce: nonce.clone(),
                        });
                        if let Err(error) = self.open_ai_modal(plan, qh) {
                            self.ai.pending = None;
                            self.ai.error = Some(aurora_i18n::error(
                                l10n::t(l10n::Key::AiApprovalFailed),
                                error,
                            ));
                        }
                    }
                    AiResponse::Started { total, .. } => {
                        if let Some(run) = self.ai.run.as_mut() {
                            run.done = 0;
                            run.total = total;
                            eprintln!(
                                "ai progress: done=0 total={total} summary={:?}",
                                run.plan.summary
                            );
                        }
                    }
                    AiResponse::Progress {
                        plan_id,
                        done,
                        total,
                        detail,
                    } => {
                        // A plan can only belong to the run the shell approved;
                        // an old service event must not replace a newer plan's
                        // card.
                        if let Some(run) = self.ai.run.as_mut()
                            && run.plan.id == plan_id
                        {
                            run.done = done;
                            run.total = total;
                            run.recent.push(detail.clone());
                            if run.recent.len() > 2 {
                                run.recent.remove(0);
                            }
                            eprintln!(
                                "ai progress: done={done} total={total} detail={detail:?} background={}",
                                run.background
                            );
                            drawn_progress = Some(done);
                        }
                    }
                    AiResponse::Done {
                        plan_id,
                        summary,
                        undo,
                    } => {
                        let ours = self
                            .ai
                            .run
                            .as_ref()
                            .is_some_and(|run| run.plan.id == plan_id);
                        if ours || self.ai.run.is_none() {
                            self.ai.run = None;
                        }
                        self.ai.pending = None;
                        self.close_ai_modal();
                        // Only the newest completion may claim the undo row;
                        // an older offer is superseded by this one whether or
                        // not the service still holds it.
                        self.ai.undo = undo.map(|_| AiUndo {
                            plan_id: plan_id.clone(),
                            at: Instant::now(),
                        });
                        self.ai.history_requested = false;
                        self.request_ai_history();
                        eprintln!(
                            "ai done: plan={plan_id} summary={summary:?} undo={}",
                            self.ai.undo.is_some()
                        );
                        self.show_notification(
                            "Aurora AI".to_string(),
                            l10n::one(l10n::Key::AiCompleted, summary),
                            qh,
                        );
                    }
                    AiResponse::Cancelled { plan_id, detail } => {
                        if self
                            .ai
                            .run
                            .as_ref()
                            .is_some_and(|run| run.plan.id == plan_id)
                        {
                            self.ai.run = None;
                        }
                        self.ai.pending = None;
                        self.close_ai_modal();
                        eprintln!("ai cancelled: {detail}");
                        self.ai.history_requested = false;
                        self.request_ai_history();
                    }
                    AiResponse::Error { plan_id, message } => {
                        // An execution error closes the modal; a planning error
                        // has no modal yet and just appears in the tab.
                        if self.ai.pending.as_ref().is_some_and(|pending| {
                            plan_id.as_deref() == Some(pending.plan.id.as_str())
                        }) || plan_id.is_none()
                        {
                            self.ai.pending = None;
                            self.close_ai_modal();
                        }
                        if self
                            .ai
                            .run
                            .as_ref()
                            .is_some_and(|run| plan_id.as_deref() == Some(run.plan.id.as_str()))
                        {
                            self.ai.run = None;
                        }
                        // A failed undo leaves the offer in the service no
                        // longer usable; drop the control rather than repeat it.
                        if self
                            .ai
                            .undo
                            .as_ref()
                            .is_some_and(|undo| plan_id.as_deref() == Some(undo.plan_id.as_str()))
                        {
                            self.ai.undo = None;
                        }
                        self.ai.error = Some(message);
                        self.ai.history_requested = false;
                        self.request_ai_history();
                    }
                    AiResponse::History { entries } => {
                        self.ai.history = entries;
                        self.ai.history_requested = false;
                    }
                    AiResponse::Undone { plan_id, detail } => {
                        if self
                            .ai
                            .undo
                            .as_ref()
                            .is_some_and(|undo| undo.plan_id == plan_id)
                        {
                            self.ai.undo = None;
                        }
                        self.ai.error = None;
                        eprintln!("ai undone: {detail}");
                        self.ai.history_requested = false;
                        self.request_ai_history();
                        self.show_notification(
                            "Aurora AI".to_string(),
                            l10n::one(l10n::Key::AiUndoCompleted, detail),
                            qh,
                        );
                    }
                }
            }
        }
        if let Err(error) = self.draw_drawer() {
            eprintln!("drawer draw failed: {error:?}");
        } else if let Some(done) = drawn_progress {
            // Send the new drawer buffer before the test's control-socket
            // barrier; the calloop dispatch flushes after this callback, which
            // is too late for a screenshot taken in the same frame.
            let _ = self.wayland.flush();
            #[cfg(debug_assertions)]
            if std::env::var_os("AURORA_AI_TEST_SYNC").is_some() {
                debug_sync_drawer();
            }
            eprintln!("ai progress drawn: done={done}");
        }
        if self.ai.modal.is_some()
            && let Err(error) = self.draw_ai_modal()
        {
            eprintln!("AI modal draw failed: {error:?}");
        }
    }

    fn open_ai_modal(&mut self, plan: AiPlan, qh: &QueueHandle<Self>) -> Result<()> {
        if self.ai.modal.is_some() {
            self.close_ai_modal();
        }
        let (width, height) = self.screen_size;
        let surface = self.compositor_state.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("aurora-ai-modal"),
            None,
        );
        // The scrim must cover the whole output. An unanchored surface with an
        // explicit size can be composited as a centred rectangle (which is
        // what the first screenshot showed); all four anchors plus 0x0 asks
        // layer-shell for the output size itself.
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_size(0, 0);
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.commit();
        let pool = SlotPool::new((width as usize * height as usize * 4).max(1), &self.shm)
            .context("creating the AI modal pool")?;
        let card_height = 187 + 34 * plan.steps.len().max(1) as i32;
        let card = Region::new(
            (width as i32 - 520) / 2,
            (height as i32 - card_height) / 2,
            520,
            card_height,
        );
        // The .modal scrim supplies its own tint on top of the blurred drawer.
        let acrylic = self.create_acrylic(
            layer.wl_surface(),
            qh,
            0.,
            0.,
            f64::from(width),
            f64::from(height),
            0.,
        );
        if let Some(blur) = &acrylic {
            blur.set_tint(0., 0., 0., 0.);
        }
        self.ai.modal = Some(AiModal {
            acrylic,
            feedback: aurora_ui::Feedback::default(),
            surface: layer,
            pool,
            width,
            height,
            plan,
            regions: Vec::new(),
            card,
            focus: AiModalAction::Cancel,
            configured: false,
        });
        if let Some(drawer) = self.drawer.as_ref() {
            self.search_ime.disable_for(drawer.surface.wl_surface());
        }
        eprintln!("ai modal open");
        Ok(())
    }

    fn close_ai_modal(&mut self) {
        if let Some(modal) = self.ai.modal.take() {
            Self::destroy_overlay_acrylic(modal.acrylic);
            eprintln!("ai modal closed");
        }
        // Destroying the exclusive modal clears the compositor's layer focus.
        // Re-assert the drawer's exclusive interactivity so the prompt field
        // keeps receiving keys after a cancel or a completed plan.
        if let Some(drawer) = self.drawer.as_mut() {
            drawer
                .surface
                .set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            drawer.surface.commit();
        }
    }

    /// Cancel the pending plan both locally and in the service.
    pub(super) fn cancel_ai(&mut self) {
        if let Some(pending) = self.ai.pending.take()
            && let Some(client) = self.ai.client.as_ref()
            && let Err(error) = client.send(&AiRequest::Cancel {
                plan_id: pending.plan.id.clone(),
            })
        {
            eprintln!("ai cancel failed: {error}");
        }
        self.close_ai_modal();
        if let Err(error) = self.draw_drawer() {
            eprintln!("drawer draw failed: {error:?}");
        }
    }

    /// The progress card's 撤销: stop the running plan and let the service
    /// roll back what it already completed.
    pub(super) fn cancel_ai_run(&mut self) {
        let Some(run) = self.ai.run.take() else {
            return;
        };
        let plan_id = run.plan.id;
        match self.ai.client.as_ref() {
            Some(client) => match client.send(&AiRequest::Cancel {
                plan_id: plan_id.clone(),
            }) {
                Ok(()) => eprintln!("ai cancel requested: {plan_id}"),
                Err(error) => {
                    self.ai.error =
                        Some(aurora_i18n::error(l10n::t(l10n::Key::AiExecFailed), error));
                }
            },
            None => self.ai.error = Some(l10n::t(l10n::Key::AiDisconnected).to_string()),
        }
        // The service's Cancelled response refreshes the history with the
        // rolled-back entry; the card itself is gone immediately so a second
        // click cannot aim at a stale plan.
        self.ai.history_requested = false;
        self.request_ai_history();
        if let Err(error) = self.draw_drawer() {
            eprintln!("drawer draw failed: {error:?}");
        }
    }

    /// 后台运行: hide the card and let the plan finish. The run stays in
    /// `self.ai.run` so Progress can update the count and the completion toast
    /// still fires, but `background` keeps the card out of the pane.
    pub(super) fn background_ai_run(&mut self) {
        let Some(run) = self.ai.run.as_mut() else {
            return;
        };
        run.background = true;
        eprintln!("ai run backgrounded: {}", run.plan.id);
        if let Err(error) = self.draw_drawer() {
            eprintln!("drawer draw failed: {error:?}");
        }
    }

    /// Reverse the newest completed plan from its history row.
    pub(super) fn undo_ai(&mut self) {
        let Some(undo) = self.ai.undo.take() else {
            return;
        };
        match self.ai.client.as_ref() {
            Some(client) => match client.send(&AiRequest::Undo {
                plan_id: undo.plan_id.clone(),
            }) {
                Ok(()) => eprintln!("ai undo requested: {}", undo.plan_id),
                Err(error) => {
                    self.ai.error =
                        Some(aurora_i18n::error(l10n::t(l10n::Key::AiExecFailed), error));
                }
            },
            None => self.ai.error = Some(l10n::t(l10n::Key::AiDisconnected).to_string()),
        }
        if let Err(error) = self.draw_drawer() {
            eprintln!("drawer draw failed: {error:?}");
        }
    }

    /// The newest history row, when it is the plan the service offered to undo
    /// and the five-minute promise has not expired.
    pub(super) fn ai_undo_row(&self) -> Option<&AiHistoryEntry> {
        let undo = self.ai.undo.as_ref()?;
        if undo.at.elapsed() > AI_UNDO_WINDOW {
            return None;
        }
        self.ai
            .history
            .first()
            .filter(|entry| entry.plan_id == undo.plan_id && entry.status == "done")
    }

    pub(super) fn allow_ai(&mut self) {
        let Some(pending) = self.ai.pending.take() else {
            self.close_ai_modal();
            return;
        };
        if let Some(client) = self.ai.client.as_ref() {
            let request = AiRequest::Execute {
                plan_id: pending.plan.id.clone(),
                nonce: pending.nonce.clone(),
            };
            match client.send(&request) {
                Ok(()) => {
                    // Keep the plan: the card paints its summary and the next
                    // action's real path while the service works through it.
                    self.ai.run = Some(AiRun::new(pending.plan));
                    self.ai.error = None;
                    eprintln!("ai execute approved");
                }
                Err(error) => {
                    self.ai.error =
                        Some(aurora_i18n::error(l10n::t(l10n::Key::AiExecFailed), error))
                }
            }
        } else {
            self.ai.error = Some(l10n::t(l10n::Key::AiDisconnected).to_string());
        }
        self.close_ai_modal();
        if let Err(error) = self.draw_drawer() {
            eprintln!("drawer draw failed: {error:?}");
        }
    }
}
