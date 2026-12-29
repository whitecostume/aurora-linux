use super::*;

/// One notification toast.
///
/// Toasts stack bottom-up from the bottom-right corner: each is its own layer
/// surface because the acrylic backdrop is one rounded region per surface, so
/// a single stack surface would blur the gaps between the cards too. The stack
/// position is a bottom margin, which layer-shell applies on every commit —
/// that is also what lets the open animation move the whole card.
pub(super) struct Toast {
    pub(super) feedback: aurora_ui::Feedback,
    pub(super) surface: LayerSurface,
    pub(super) pool: SlotPool,
    pub(super) width: u32,
    pub(super) height: u32,
    /// Height of the card, excluding the shadow padding around it.
    pub(super) card_height: i32,
    pub(super) title: String,
    pub(super) body: String,
    pub(super) app_id: String,
    pub(super) icon: String,
    pub(super) notification_id: String,
    pub(super) actions: Vec<aurora_common::ipc::NotificationAction>,
    pub(super) action_regions: Vec<(Region, String)>,
    /// Optional 64×44 cover thumbnail for screenshot completion toasts (UF46).
    pub(super) thumbnail: Option<aurora_scene::Image>,
    pub(super) acrylic: Option<OrgAuroraAcrylicV1>,
    /// Geometric pop-in spring (`Motion Spec v2` §4.2: `BOUNCY`).
    pub(super) appear_geo: Spring,
    /// Opacity spring (`SNAPPY`, critically damped — zero overshoot per Criterion 2).
    pub(super) appear: Spring,
    /// Stack vertical slot spring (`SNAPPY`) for smooth queue repacking when cards join/leave.
    pub(super) slot_bottom: Spring,
    pub(super) closing: bool,
    /// When the toast is due to leave. While `paused` this is stale and
    /// `held` is what remains.
    pub(super) expires: Instant,
    /// The pointer is over this toast, so the countdown is frozen.
    paused: bool,
    /// Time left when the pointer entered.
    held: Duration,
    /// Last painted step of the countdown bar, so the bar only repaints when
    /// a whole step elapsed instead of every frame.
    pub(super) life_step: i32,
    /// The close button, in surface-local coordinates.
    pub(super) close: Region,
    /// No buffer may be attached before the first configure.
    pub(super) configured: bool,
}

/// Transient on-screen display for volume/brightness/mute. It is centred near
/// the bottom of the output, above the panel.
pub(super) struct Osd {
    pub(super) surface: LayerSurface,
    pub(super) pool: SlotPool,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) kind: String,
    pub(super) value: u8,
    pub(super) acrylic: Option<OrgAuroraAcrylicV1>,
    pub(super) appear: Spring,
    /// Smoothly interpolated level bar (`SNAPPY`) across repeated key presses.
    pub(super) display_value: Spring,
    pub(super) closing: bool,
    pub(super) expires: Instant,
}

/// How long a toast stays up. The design's 4.2 s: long enough to read two
/// lines, short enough that a burst of notifications does not pile up.
const TOAST_LIFETIME: Duration = Duration::from_millis(4200);
/// The design caps the stack at three; a fourth evicts the oldest.
const TOAST_STACK_MAX: usize = 3;
/// Resolution of the countdown bar. The bar repaints only when its step
/// changes, which is what keeps a quiet stack off the frame budget.
pub(super) const TOAST_LIFE_STEPS: i32 = 24;
/// Transparent padding around the card where the soft shadow is painted. The
/// layer surface has to be larger than the card for the shadow to exist at
/// all, and the acrylic backdrop is inset by exactly this much.
pub(super) const TOAST_SHADOW: i32 = 6;
pub(super) const TOAST_TITLE_FONT: f32 = 10.0;
pub(super) const TOAST_TITLE_LINE: f32 = 13.0;
pub(super) const TOAST_BODY_FONT: f32 = 8.5;
pub(super) const TOAST_BODY_LINE: f32 = 12.0;

impl Shell {
    /// Show a notification toast, evicting the oldest once the stack is full.
    ///
    /// Each toast is its own layer surface: the compositor's acrylic backdrop
    /// is one rounded region per surface, so a single stack surface could only
    /// blur one card (`set_region` is per acrylic object). The cards therefore
    /// have to be positioned individually anyway — layer-shell margins give
    /// each one its own slot in the stack.
    pub(super) fn show_notification(
        &mut self,
        title: String,
        body: String,
        qh: &QueueHandle<Self>,
    ) {
        self.show_rich_notification(
            title,
            body,
            String::new(),
            String::new(),
            String::new(),
            Vec::new(),
            qh,
        );
    }

    pub(super) fn show_capture_notification(
        &mut self,
        title: String,
        body: String,
        thumbnail: Option<aurora_scene::Image>,
        actions: Vec<aurora_common::ipc::NotificationAction>,
        qh: &QueueHandle<Self>,
    ) {
        self.show_rich_notification_inner(
            title,
            body,
            "org.aurora.Capture".to_string(),
            "screenshot".to_string(),
            String::new(),
            actions,
            thumbnail,
            qh,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn show_rich_notification(
        &mut self,
        title: String,
        body: String,
        app_id: String,
        icon: String,
        notification_id: String,
        actions: Vec<aurora_common::ipc::NotificationAction>,
        qh: &QueueHandle<Self>,
    ) {
        self.show_rich_notification_inner(
            title,
            body,
            app_id,
            icon,
            notification_id,
            actions,
            None,
            qh,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn show_rich_notification_inner(
        &mut self,
        title: String,
        body: String,
        app_id: String,
        icon: String,
        notification_id: String,
        actions: Vec<aurora_common::ipc::NotificationAction>,
        thumbnail: Option<aurora_scene::Image>,
        qh: &QueueHandle<Self>,
    ) {
        // One line per toast so a scene test can prove the completion and undo
        // notifications fired without reading the private body from a log.
        eprintln!("toast: {title}");
        // The design: at most three, newest at the bottom. A fourth evicts the
        // oldest *immediately* — fading it while the new one slides in would
        // leave four cards on screen, which is what the cap is there to stop.
        while self.toasts.len() >= TOAST_STACK_MAX {
            let oldest = self.toasts.remove(0);
            Shell::destroy_overlay_acrylic(oldest.acrylic);
            eprintln!(
                "notification evicted (stack {}/{})",
                self.toasts.len(),
                TOAST_STACK_MAX
            );
        }

        let reduce_motion = self.settings.reduce_motion;
        let lines = if body.is_empty() {
            1
        } else {
            self.toast_body_lines(&body)
        };
        let has_actions = !actions.is_empty();
        let has_thumb = thumbnail.is_some();
        let card_height = chrome::toast_height(lines).max(if has_thumb { 76 } else { 0 })
            + if has_actions { 26 } else { 0 };
        let surface_height = card_height + TOAST_SHADOW * 2;

        let layer = self.create_layer_surface(qh, Layer::Overlay, Some("aurora-toast"), None);
        layer.set_anchor(Anchor::BOTTOM | Anchor::RIGHT);
        layer.set_size(
            (chrome::TOAST_W + TOAST_SHADOW * 2) as u32,
            surface_height as u32,
        );
        // Place it in the stack. The bottom margin is recomputed for the whole
        // stack whenever one is added or removed, which is what keeps the cards
        // from overlapping as their heights differ.
        let bottom = self.toast_stack_bottom_for_next(card_height);
        layer.set_margin(
            0,
            chrome::TOAST_MARGIN - TOAST_SHADOW,
            (bottom - TOAST_SHADOW).max(0),
            0,
        );
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        // Only the card is interactive. The 6 px shadow ring around it is
        // transparent, so leaving it in the input region would let a toast
        // swallow clicks over the window behind it — the same defect the Dock's
        // tooltip strip had. If the region cannot be created the surface stays
        // fully interactive, which is the pre-existing behaviour; a toast is
        // transient, so this is not worth failing the notification over.
        match smithay_client_toolkit::compositor::Region::new(&self.compositor_state) {
            Ok(region) => {
                region.add(TOAST_SHADOW, TOAST_SHADOW, chrome::TOAST_W, card_height);
                layer
                    .wl_surface()
                    .set_input_region(Some(region.wl_region()));
            }
            Err(err) => eprintln!("could not restrict the toast input region: {err:?}"),
        }
        layer.commit();

        let pool_size = ((chrome::TOAST_W + TOAST_SHADOW * 2) * surface_height * 4) as usize;
        let pool = match SlotPool::new(pool_size, &self.shm) {
            Ok(pool) => pool,
            Err(err) => {
                eprintln!("could not create toast pool: {err:?}");
                return;
            }
        };

        let mut appear_geo = Spring::new(SpringConfig::BOUNCY, 0.0);
        appear_geo.set_target(1.0);
        let mut appear = Spring::new(SpringConfig::SNAPPY, 0.0);
        appear.set_target(1.0);
        if reduce_motion {
            appear_geo.snap_to(1.0);
            appear.snap_to(1.0);
        }
        let slot_bottom = Spring::new(SpringConfig::SNAPPY, bottom as f32);

        // The × button, already in *surface* coordinates: pointer events are
        // surface-local, and the card sits TOAST_SHADOW in from the surface
        // edge, so storing card coordinates here would put the hit area 6 px
        // up and left of where the glyph is painted.
        let close = Region::from_floats(
            (TOAST_SHADOW + chrome::TOAST_W - chrome::TOAST_PAD - chrome::TOAST_CLOSE) as f64,
            (TOAST_SHADOW + chrome::TOAST_PAD) as f64,
            chrome::TOAST_CLOSE as f64,
            chrome::TOAST_CLOSE as f64,
        );

        let mut action_regions = Vec::new();
        if has_actions {
            let btn_y = (TOAST_SHADOW + card_height - chrome::TOAST_LIFE_H - 24) as f64;
            let lead = if has_thumb { 0 } else { chrome::TOAST_ICON + 9 };
            let mut bx = (TOAST_SHADOW + chrome::TOAST_PAD + lead) as f64;
            for act in actions.iter().take(2) {
                let bw = (act.label.chars().count().clamp(4, 16) as f64 * 8.0 + 18.0).min(130.0);
                action_regions.push((Region::from_floats(bx, btn_y, bw, 20.0), act.id.clone()));
                bx += bw + 6.0;
            }
        }

        self.toasts.push(Toast {
            feedback: aurora_ui::Feedback::default(),
            surface: layer,
            pool,
            width: (chrome::TOAST_W + TOAST_SHADOW * 2) as u32,
            height: surface_height as u32,
            card_height,
            title,
            body,
            app_id,
            icon,
            notification_id,
            actions,
            action_regions,
            thumbnail,
            acrylic: None,
            appear_geo,
            appear,
            slot_bottom,
            closing: false,
            expires: Instant::now() + TOAST_LIFETIME,
            paused: false,
            held: TOAST_LIFETIME,
            life_step: TOAST_LIFE_STEPS,
            close,
            configured: false,
        });
        self.reflow_toasts();
        eprintln!(
            "notification shown (stack {}/{})",
            self.toasts.len(),
            TOAST_STACK_MAX
        );
    }

    /// How many lines the body needs at the card's text width, capped.
    fn toast_body_lines(&mut self, body: &str) -> i32 {
        // Title and body share the same text column: 336 − 2×11 padding −
        // 30 icon − 9 gap − 18 close − 6 gap between body and close.
        let width = (chrome::TOAST_W - 2 * chrome::TOAST_PAD - chrome::TOAST_ICON - 9 - 25) as f32;
        let lines = self.ribbon_text.engine_mut().wrap_lines(
            body,
            TOAST_BODY_FONT,
            TOAST_BODY_LINE,
            "Inter",
            width,
            2,
        );
        lines as i32
    }

    /// The bottom margin a new toast would get, before it joins the stack.
    fn toast_stack_bottom_for_next(&self, card_height: i32) -> i32 {
        let heights: Vec<i32> = self
            .toasts
            .iter()
            .map(|toast| toast.card_height)
            .chain(std::iter::once(card_height))
            .collect();
        chrome::toast_stack(&heights)
            .last()
            .copied()
            .unwrap_or(chrome::TOAST_MARGIN)
    }

    /// Recompute every toast's slot in the stack.
    ///
    /// Called whenever a card joins or leaves. The margin is the only thing
    /// that moves — the card's own surface never changes size — so this costs
    /// one commit per toast and no repainting.
    ///
    /// `chrome::toast_stack` works in *card* offsets: the distance from the
    /// output's bottom edge to the card's bottom edge. A layer surface is
    /// `TOAST_SHADOW` px taller than its card on each side, so the margin
    /// layer-shell wants — the gap between the output edge and the surface —
    /// is the card offset minus that padding.
    pub(super) fn reflow_toasts(&mut self) {
        let reduce = self.settings.reduce_motion;
        let heights: Vec<i32> = self.toasts.iter().map(|toast| toast.card_height).collect();
        let offsets = chrome::toast_stack(&heights);
        for (toast, target_bottom) in self.toasts.iter_mut().zip(offsets) {
            let target_f = target_bottom as f32;
            if reduce {
                toast.slot_bottom.snap_to(target_f);
            } else if (toast.slot_bottom.target() - target_f).abs() > 0.1 {
                toast.slot_bottom.set_target(target_f);
            }
            // The enter animation is a 16 px BOUNCY rise into the card's
            // smoothly-repacked slot.
            let rise = ((1.0 - toast.appear_geo.position()) * 16.0).round() as i32;
            let bottom = toast.slot_bottom.position().round() as i32;
            toast.surface.set_margin(
                0,
                chrome::TOAST_MARGIN - TOAST_SHADOW,
                (bottom - TOAST_SHADOW - rise).max(0),
                0,
            );
            toast.surface.commit();
        }
    }

    /// Advance every toast's spring, countdown and expiry.
    ///
    /// Returns the indices that need repainting, because a settled stack must
    /// not redraw on every frame: the countdown bar is the only thing that
    /// changes while a toast is merely sitting there, and it only changes when
    /// a whole 1/24th of its lifespan has passed.
    pub(super) fn tick_toasts(&mut self, dt: f32, reduce_motion: bool) -> Vec<usize> {
        let now = Instant::now();
        // Flags rather than indices: finished cards are removed below, and an
        // index recorded against the old layout would point at a different
        // card afterwards.
        let mut redraw = vec![false; self.toasts.len()];
        let mut expired = Vec::new();
        // A card's enter/leave rise lives in its layer margin, so any frame in
        // which a spring actually moved has to re-place the stack.
        let mut moved = false;

        for (index, toast) in self.toasts.iter_mut().enumerate() {
            redraw[index] |= toast.feedback.animating();
            if !toast.appear.is_settled() {
                if reduce_motion {
                    let t = toast.appear.target();
                    toast.appear.snap_to(t);
                } else {
                    toast.appear.step(dt);
                }
                redraw[index] = true;
                moved = true;
            }
            if !toast.appear_geo.is_settled() {
                if reduce_motion {
                    let t = toast.appear_geo.target();
                    toast.appear_geo.snap_to(t);
                } else {
                    toast.appear_geo.step(dt);
                }
                moved = true;
            }
            if !toast.slot_bottom.is_settled() {
                if reduce_motion {
                    let t = toast.slot_bottom.target();
                    toast.slot_bottom.snap_to(t);
                } else {
                    toast.slot_bottom.step(dt);
                }
                moved = true;
            }
            if toast.closing {
                if toast.appear.is_settled() {
                    expired.push(index);
                }
                continue;
            }
            let remaining = if toast.paused {
                // Hovering freezes the countdown. `held` is what was left when
                // the pointer arrived, so leaving resumes from exactly there
                // instead of granting a fresh 4.2 s.
                toast.held
            } else {
                toast.expires.saturating_duration_since(now)
            };
            if remaining.is_zero() {
                toast.closing = true;
                toast.appear.set_target(0.0);
                toast.appear_geo.set_target(0.0);
                if reduce_motion {
                    toast.appear.snap_to(0.0);
                    toast.appear_geo.snap_to(0.0);
                }
                redraw[index] = true;
                continue;
            }
            // The bar is a 24-step countdown; repaint only when the step
            // changes, so a stack that is merely counting down costs a handful
            // of frames per second rather than one per refresh.
            let step = (remaining.as_secs_f32() / TOAST_LIFETIME.as_secs_f32()
                * TOAST_LIFE_STEPS as f32)
                .ceil() as i32;
            if step != toast.life_step {
                toast.life_step = step;
                redraw[index] = true;
            }
        }

        // Remove finished cards back-to-front so the indices stay valid, and
        // drop their redraw flags with them. The survivors keep their order, so
        // the remaining flags still line up.
        let mut removed = false;
        for index in expired.into_iter().rev() {
            let toast = self.toasts.remove(index);
            redraw.remove(index);
            Shell::destroy_overlay_acrylic(toast.acrylic);
            removed = true;
            eprintln!(
                "notification hidden (stack {}/{})",
                self.toasts.len(),
                TOAST_STACK_MAX
            );
        }
        if removed || moved {
            self.reflow_toasts();
        }
        redraw
            .into_iter()
            .enumerate()
            .filter_map(|(index, wanted)| wanted.then_some(index))
            .collect()
    }

    /// Drop the whole stack without animating (lock, drawer, exit).
    pub(super) fn clear_toasts(&mut self) {
        for toast in self.toasts.drain(..) {
            Shell::destroy_overlay_acrylic(toast.acrylic);
        }
    }

    /// Freeze or resume one toast's countdown.
    ///
    /// Entering remembers exactly how long was left; leaving restarts the
    /// deadline from that remainder. Recomputing the remainder from `expires`
    /// on exit would have let a hover *extend* the toast by however long the
    /// pointer rested on it, which is the bug this pair of fields exists to
    /// avoid.
    pub(super) fn set_toast_hover(&mut self, index: usize, hovered: bool) {
        let now = Instant::now();
        let Some(toast) = self.toasts.get_mut(index) else {
            return;
        };
        if toast.closing || toast.paused == hovered {
            return;
        }
        toast.paused = hovered;
        if hovered {
            toast.held = toast.expires.saturating_duration_since(now);
            eprintln!("toast paused with {:?} left", toast.held);
        } else {
            toast.expires = now + toast.held;
            eprintln!("toast resumed");
        }
    }

    /// Begin fading one toast out, the way its deadline would.
    pub(super) fn start_toast_close(&mut self, index: usize) {
        let reduce_motion = self.settings.reduce_motion;
        let Some(toast) = self.toasts.get_mut(index) else {
            return;
        };
        if toast.closing {
            return;
        }
        toast.closing = true;
        toast.appear.set_target(0.0);
        toast.appear_geo.set_target(0.0);
        if reduce_motion {
            toast.appear.snap_to(0.0);
            toast.appear_geo.snap_to(0.0);
        }
        eprintln!("notification dismissed");
    }

    /// Paint toast `index` and its acrylic backdrop.
    ///
    /// The card's fields are copied out first: painting needs `&mut self` for
    pub(super) fn show_osd(&mut self, kind: String, value: u8, qh: &QueueHandle<Self>) {
        let reduce_motion = self.settings.reduce_motion;
        if let Some(osd) = self.osd.as_mut() {
            let kind_changed = osd.kind != kind;
            osd.kind = kind;
            osd.value = value;
            osd.expires = Instant::now() + Duration::from_millis(4000);
            osd.closing = false;
            osd.appear.set_target(1.0);
            if reduce_motion || kind_changed {
                osd.display_value.snap_to(f32::from(value.min(100)));
            } else {
                osd.display_value.set_target(f32::from(value.min(100)));
            }
            if reduce_motion {
                osd.appear.snap_to(1.0);
            }
            if let Err(err) = self.draw_osd() {
                eprintln!("osd redraw failed: {err:?}");
            }
            return;
        }

        let layer = self.create_layer_surface(qh, Layer::Overlay, Some("aurora-osd"), None);
        layer.set_anchor(Anchor::BOTTOM);
        layer.set_size(320, 76);
        layer.set_margin(0, 0, 96, 0);
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();

        let pool = match SlotPool::new((320 * 76 * 4) as usize, &self.shm) {
            Ok(pool) => pool,
            Err(err) => {
                eprintln!("could not create osd pool: {err:?}");
                return;
            }
        };
        let mut appear = Spring::new(SpringConfig::SNAPPY, 0.0);
        appear.set_target(1.0);
        if reduce_motion {
            appear.snap_to(1.0);
        }
        let display_value = Spring::new(SpringConfig::SNAPPY, f32::from(value.min(100)));
        let acrylic = self.create_acrylic(layer.wl_surface(), qh, 6.0, 6.0, 308.0, 64.0, 18.0);
        self.osd = Some(Osd {
            surface: layer,
            pool,
            width: 320,
            height: 76,
            kind,
            value,
            acrylic,
            appear,
            display_value,
            closing: false,
            expires: Instant::now() + Duration::from_millis(4000),
        });
        eprintln!("osd shown");
    }
}
