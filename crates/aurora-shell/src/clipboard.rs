use super::*;

/// The clipboard row's kind word, in the current language.
pub(super) fn clip_kind_label(kind: aurora_clipboard::Kind) -> String {
    match kind {
        aurora_clipboard::Kind::Text => l10n::t(l10n::Key::ClipText),
        aurora_clipboard::Kind::Link => l10n::t(l10n::Key::ClipLink),
        aurora_clipboard::Kind::Command => l10n::t(l10n::Key::ClipCommand),
        aurora_clipboard::Kind::Path => l10n::t(l10n::Key::ClipPath),
        aurora_clipboard::Kind::Image => l10n::t(l10n::Key::ClipImage),
    }
}

/// The clipboard history popover.
///
/// The design's `.clip` is a 460 px centred card: a head with an orb, a title
/// and 清空, one row per entry, and a note that the contents never leave the
/// machine. It is its own surface because it has to sit over whatever is
/// beneath it and take the keyboard (Escape closes, arrow keys move, Return
/// puts an entry back on the clipboard).
pub(super) struct ClipPopover {
    pub(super) feedback: aurora_ui::Feedback,
    pub(super) surface: LayerSurface,
    pub(super) acrylic: Option<OrgAuroraAcrylicV1>,
    pub(super) anim: Option<OrgAuroraSurfaceAnimV1>,
    pub(super) pool: SlotPool,
    pub(super) width: u32,
    pub(super) height: u32,
    /// Row hit rectangles, built by `draw_clipboard`.
    pub(super) rows: Vec<Region>,
    pub(super) clear: Region,
    pub(super) enable: Region,
    pub(super) disable: Region,
    pub(super) card: Region,
    pub(super) first: usize,
    pub(super) visible: usize,
    pub(super) focus: Option<ClipAction>,
    pub(super) hover: Option<ClipAction>,
    pub(super) appear: Spring,
    pub(super) closing: bool,
    /// No buffer may be attached before the first configure.
    pub(super) configured: bool,
}

impl Drop for ClipPopover {
    fn drop(&mut self) {
        Shell::destroy_overlay_acrylic(self.acrylic.take());
        Shell::destroy_surface_anim(self.anim.take());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ClipAction {
    Entry(usize),
    Enable,
    Disable,
    Clear,
}

impl ClipPopover {
    pub(super) fn action_at(&self, x: f64, y: f64) -> Option<ClipAction> {
        if self.enable.contains(x, y) {
            Some(ClipAction::Enable)
        } else if self.disable.contains(x, y) {
            Some(ClipAction::Disable)
        } else if self.clear.contains(x, y) {
            Some(ClipAction::Clear)
        } else {
            self.rows
                .iter()
                .position(|row| row.contains(x, y))
                .map(|index| ClipAction::Entry(index + self.first))
        }
    }
}

pub(super) fn clip_disabled(color: TextColor) -> TextColor {
    let [red, green, blue, _] = color.as_rgba();
    TextColor::rgba(red, green, blue, 107)
}

// The clipboard popover, from the design's `.clip`: a 460 px centred card, a
// 52 px row per entry, 16 px padding.
pub(super) const CLIP_W: i32 = 460;
pub(super) const CLIP_PAD: i32 = 16;
pub(super) const CLIP_RADIUS: f32 = 18.0;
pub(super) const CLIP_ROW: i32 = 52;
pub(super) const CLIP_HEAD: i32 = 40; // `.clip-head`: 30 px plus 10 px margin.
pub(super) const CLIP_FOOT: i32 = 21; // `.clip .set-note`: 13 px line plus 8 px margin.
/// At most this many rows are drawn; the rest are scrolled out. 50 entries at
/// 52 px would be 2.6 screens tall.
pub(super) const CLIP_VISIBLE: usize = 4;

impl Shell {
    /// Open the clipboard history, or close it when it is already open.
    ///
    /// The design says a popover closes the other popups: the launcher, the
    /// drawer and the calendar all occupy the centre of the screen.
    pub(super) fn toggle_clipboard(&mut self, qh: &QueueHandle<Self>) -> Result<()> {
        if self.clip_locked {
            return Ok(());
        }
        if self
            .clip_popover
            .as_ref()
            .is_some_and(|popover| !popover.closing)
        {
            self.close_clipboard();
            return Ok(());
        }
        self.close_launcher();
        self.close_drawer();
        self.close_session_menu();
        if self.calendar.is_some() {
            self.close_calendar();
        }
        self.clipboard.prune(aurora_clipboard::now());
        if self.clip_status != Some(l10n::Key::ClipboardCopying) {
            self.clip_status = self
                .clip_restore
                .is_none()
                .then_some(l10n::Key::ClipboardUnavailable);
        }
        if let Some(existing) = self.clip_popover.as_mut() {
            existing.closing = false;
            if let Some(anim) = existing.anim.as_ref() {
                anim.animate_transform(0.0, 0.0, 1.0, 1.0, 0.5, 0.5, AnimCurve::SpringSnappy, 0);
                anim.animate_opacity(1.0, AnimCurve::EaseStandard, 120);
                if anim.version() >= 2 {
                    anim.animate_blur_strength(1.0, AnimCurve::EaseStandard, 120);
                }
            } else {
                existing.appear.set_target(1.0);
            }
            existing
                .surface
                .set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            return self.draw_clipboard();
        }
        let layer = self.create_layer_surface(qh, Layer::Overlay, Some("aurora-clipboard"), None);
        // The layer spans the output so clicks outside the centered `.clip`
        // dismiss it without reaching the underlying application.
        layer.set_anchor(Anchor::LEFT | Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM);
        layer.set_size(0, 0);
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.set_input_region(None);
        layer.commit();
        let pool_size = (self.screen_size.0 as usize * self.screen_size.1 as usize * 4).max(1);
        let pool = SlotPool::new(pool_size, &self.shm).context("creating clipboard pool")?;
        let anim = (!self.settings.reduce_motion)
            .then(|| self.create_surface_anim(layer.wl_surface(), AnimTarget::Clipboard, qh))
            .flatten();
        if let Some(a) = anim.as_ref() {
            a.set_from_transform(0.0, 8.0, 0.94, 0.94, 0.5, 0.5);
            a.set_from_opacity(0.0);
            a.animate_transform(0.0, 0.0, 1.0, 1.0, 0.5, 0.5, AnimCurve::SpringSnappy, 0);
            a.animate_opacity(1.0, AnimCurve::EaseStandard, 120);
            if a.version() >= 2 {
                a.set_from_blur_strength(0.0);
                a.animate_blur_strength(1.0, AnimCurve::EaseStandard, 120);
            }
        }
        let mut appear = Spring::new(SpringConfig::SNAPPY, 0.0);
        appear.set_target(1.0);
        if self.settings.reduce_motion || anim.is_some() {
            appear.snap_to(1.0);
        }
        self.clip_popover = Some(ClipPopover {
            feedback: aurora_ui::Feedback::default(),
            acrylic: self.create_acrylic(
                layer.wl_surface(),
                qh,
                0.0,
                0.0,
                self.screen_size.0.into(),
                self.screen_size.1.into(),
                0.0,
            ),
            anim,
            surface: layer,
            pool,
            width: self.screen_size.0,
            height: self.screen_size.1,
            rows: Vec::new(),
            clear: Region::new(0, 0, 0, 0),
            enable: Region::new(0, 0, 0, 0),
            disable: Region::new(0, 0, 0, 0),
            card: Region::new(0, 0, 0, 0),
            first: 0,
            visible: CLIP_VISIBLE,
            focus: None,
            hover: None,
            appear,
            closing: false,
            configured: false,
        });
        eprintln!("clipboard open entries={}", self.clipboard.len());
        Ok(())
    }

    pub(super) fn close_clipboard(&mut self) {
        let reduce_motion = self.settings.reduce_motion;
        if let Some(popover) = self.clip_popover.as_mut() {
            if popover.closing {
                return;
            }
            popover.closing = true;
            if reduce_motion {
                popover.appear.snap_to(0.0);
            } else {
                popover
                    .surface
                    .set_keyboard_interactivity(KeyboardInteractivity::None);
                if let Some(a) = popover.anim.as_ref() {
                    a.animate_transform(0.0, 8.0, 0.94, 0.94, 0.5, 0.5, AnimCurve::SpringSnappy, 0);
                    a.animate_opacity(0.0, AnimCurve::EaseStandard, 120);
                    if a.version() >= 2 {
                        a.animate_blur_strength(0.0, AnimCurve::EaseStandard, 120);
                    }
                } else {
                    popover.appear.set_target(0.0);
                }
                popover.surface.commit();
            }
        }
        if reduce_motion {
            self.clip_popover = None;
            eprintln!("clipboard closed");
        }
    }

    pub(super) fn clipboard_animating(&self) -> bool {
        self.clip_popover
            .as_ref()
            .is_some_and(|popover| popover.anim.is_none() && !popover.appear.is_settled())
    }

    pub(super) fn tick_clipboard(&mut self, dt: f32) {
        let Some(popover) = self.clip_popover.as_mut() else {
            return;
        };
        if popover.anim.is_some() {
            return;
        }
        popover.appear.step(dt);
        if popover.closing && popover.appear.is_settled() {
            self.clip_popover = None;
            eprintln!("clipboard closed");
        }
    }

    pub(super) fn use_clipboard_entry(&mut self, index: usize) {
        if !self.settings.clipboard_history
            || self.clip_locked
            || self.clip_status == Some(l10n::Key::ClipboardCopying)
        {
            return;
        }
        let Some(entry) = self.clipboard.get(index) else {
            return;
        };
        let sent = self.clip_restore.as_ref().is_some_and(|restore| {
            restore
                .send(clipboard_watch::Command::Restore(entry.content().into()))
                .is_ok()
        });
        self.clip_status = Some(if sent {
            l10n::Key::ClipboardCopying
        } else {
            l10n::Key::ClipboardUnavailable
        });
        if let Err(err) = self.draw_clipboard() {
            eprintln!("clipboard draw failed: {err:?}");
        }
    }

    pub(super) fn clipboard_event(
        &mut self,
        event: clipboard_watch::Event,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            clipboard_watch::Event::Selection {
                content,
                generation,
            } => {
                if generation == self.clip_generation
                    && self.settings.clipboard_history
                    && !self.clip_locked
                    && self
                        .clipboard
                        .push_content(content, aurora_clipboard::now())
                {
                    let _ = self.clipboard.save();
                }
            }
            clipboard_watch::Event::Restored {
                content,
                applied: true,
            } => {
                self.clip_status = None;
                if self.settings.clipboard_history && !self.clip_locked {
                    self.clipboard
                        .push_content((*content).clone(), aurora_clipboard::now());
                    let _ = self.clipboard.save();
                }
                if self
                    .clip_popover
                    .as_ref()
                    .is_some_and(|panel| !panel.closing)
                {
                    self.close_clipboard();
                    self.show_notification(
                        l10n::t(l10n::Key::ClipboardCopied).to_owned(),
                        String::new(),
                        qh,
                    );
                }
                eprintln!("clipboard selection restored");
            }
            clipboard_watch::Event::Restored { applied: false, .. } => {
                self.clip_status = Some(l10n::Key::ClipboardCopyFailed);
            }
            clipboard_watch::Event::Unavailable => {
                self.clip_restore = None;
                self.clip_status = Some(l10n::Key::ClipboardUnavailable);
            }
        }
        if let Err(err) = self.draw_clipboard() {
            eprintln!("clipboard draw failed: {err:?}");
        }
    }

    pub(super) fn update_clipboard_capture(&mut self) {
        // A delivery already queued when the history was cleared or the
        // screen locked belongs to the previous capture interval.
        self.clip_generation = self.clip_generation.wrapping_add(1);
        if let Some(sender) = &self.clip_restore {
            let _ = sender.send(clipboard_watch::Command::Capture {
                enabled: self.settings.clipboard_history && !self.clip_locked,
                generation: self.clip_generation,
            });
        }
    }

    pub(super) fn clipboard_action(&mut self, action: ClipAction) {
        if self.clip_status == Some(l10n::Key::ClipboardCopying) {
            return;
        }
        match action {
            ClipAction::Entry(index) => {
                self.play_sound(aurora_common::ipc::SoundEvent::ButtonClick, None);
                self.use_clipboard_entry(index);
                return;
            }
            ClipAction::Enable | ClipAction::Disable => {
                let enabled = action == ClipAction::Enable;
                if enabled && self.clip_restore.is_none() {
                    return;
                }
                if let Err(err) = Settings::set_clipboard_history(enabled) {
                    eprintln!("could not save clipboard history setting: {err}");
                    return;
                }
                self.settings.clipboard_history = enabled;
                self.clipboard.clear();
                self.play_sound(
                    if enabled {
                        aurora_common::ipc::SoundEvent::ToggleOn
                    } else {
                        aurora_common::ipc::SoundEvent::ToggleOff
                    },
                    None,
                );
            }
            ClipAction::Clear => {
                self.play_sound(aurora_common::ipc::SoundEvent::ButtonClick, None);
                self.clipboard.clear();
            }
        }
        self.update_clipboard_capture();
        if let Err(err) = self.clipboard.save() {
            eprintln!("could not save clipboard history: {err}");
        }
        if let Some(panel) = self.clip_popover.as_mut() {
            panel.first = 0;
            panel.focus = None;
            panel.hover = None;
        }
        let _ = self.draw_clipboard();
    }

    pub(super) fn move_clipboard_focus(&mut self, direction: isize) {
        if self.clip_status == Some(l10n::Key::ClipboardCopying) {
            return;
        }
        let Some(panel) = self.clip_popover.as_mut() else {
            return;
        };
        let mut actions = Vec::new();
        if self.settings.clipboard_history {
            actions.push(ClipAction::Disable);
            if !self.clipboard.is_empty() {
                actions.push(ClipAction::Clear);
            }
            if self.clip_restore.is_some() {
                actions.extend((0..self.clipboard.len()).map(ClipAction::Entry));
            }
        } else if self.clip_restore.is_some() {
            actions.push(ClipAction::Enable);
        }
        if actions.is_empty() {
            return;
        }
        let current = actions
            .iter()
            .position(|action| Some(*action) == panel.focus);
        let next = current.map_or(if direction > 0 { 0 } else { actions.len() - 1 }, |index| {
            (index as isize + direction).rem_euclid(actions.len() as isize) as usize
        });
        panel.focus = Some(actions[next]);
        let _ = self.draw_clipboard();
    }

    // --- calendar flyout ---------------------------------------------------
}
