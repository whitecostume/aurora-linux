use super::*;

/// A focusable control in the calendar flyout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CalendarControl {
    Previous,
    Next,
    Day(u32),
    Events,
    Open,
}

/// The calendar flyout under the ribbon's clock.
///
/// The design (`prototype.html`'s `.cal`) is a 324 px popover, not a drawer
/// page: it has its own surface so it floats over whatever is beneath it. It
/// shows one month at a time and the events of the selected day; the events
/// come from the same agenda as the standalone calendar.
pub(super) struct CalendarFlyout {
    pub(super) acrylic: Option<OrgAuroraAcrylicV1>,
    pub(super) feedback: aurora_ui::Feedback,
    pub(super) surface: LayerSurface,
    pub(super) pool: SlotPool,
    pub(super) width: u32,
    pub(super) height: u32,
    /// The month on screen, 1..=12.
    pub(super) year: i32,
    pub(super) month: u32,
    /// The day whose events are listed, even when viewing another month.
    pub(super) selected: u32,
    /// Day cells and the two month arrows, in surface-local coordinates.
    pub(super) days: Vec<(Region, Option<u32>)>,
    pub(super) previous: Region,
    pub(super) next: Region,
    pub(super) open_app: Region,
    pub(super) events: Region,
    pub(super) event_scroll: i32,
    pub(super) event_scroll_max: i32,
    pub(super) focus: Option<CalendarControl>,
    pub(super) anim: Option<OrgAuroraSurfaceAnimV1>,
    pub(super) appear: Spring,
    /// Horizontal month-switch slide offset (`SNAPPY`, `±28 -> 0 px`).
    pub(super) month_slide: Spring,
    pub(super) closing: bool,
    pub(super) configured: bool,
}

/// The calendar flyout's shadow ring. Larger than a toast's because the
/// design's `.cal` uses the panel shadow (`0 20px 60px`), not the card one.
pub(super) const CALENDAR_SHADOW: i32 = 12;

/// `localization.md` §5: English, Japanese and Brazilian Portuguese start the
/// week on Sunday; every other interface language starts on Monday.
///
/// Known design inconsistency: the same paragraph says Settings can override
/// the week start, but settings.html has no such row and `Settings` has no
/// field. Until the design delivers the control, the calendar follows the
/// interface language only; this is a recorded deviation, not an invented
/// Settings row.
pub(super) fn week_starts_sunday(language: i18n::Language) -> bool {
    matches!(
        language,
        i18n::Language::En | i18n::Language::Ja | i18n::Language::PtBr
    )
}

/// The month grid in the language's week order.
///
/// `calendar::month_grid` builds a Monday-first grid (its `weekday` is
/// documented as 0 = Monday). For the Sunday-first languages the leading
/// blanks move: a Friday/Saturday beginning gains one blank at the front, and
/// a Sunday first moves six blanks from the front to the back. The total
/// length stays a multiple of seven, so the rows and panel height are
/// unchanged.
pub(super) fn calendar_month_grid(
    year: i32,
    month: u32,
    today: Option<(i32, u32, u32)>,
    events: &[u32],
) -> calendar::Month {
    if !week_starts_sunday(i18n::language()) {
        return calendar::month_grid(year, month, today, events);
    }
    // Rebuild rather than rotate the Monday-first grid: a 28-day February
    // that starts on Monday has no trailing blank to borrow, so shifting the
    // vector would drop a day. Sunday-first leading blanks are
    // `(Monday_index + 1) % 7`.
    let leading = (calendar::weekday(year, month, 1) as usize + 1) % 7;
    let count = calendar::days_in_month(year, month);
    let blank = calendar::Day {
        day: None,
        today: false,
        has_event: false,
    };
    let mut days = Vec::with_capacity((leading + count as usize).div_ceil(7) * 7);
    for _ in 0..leading {
        days.push(blank);
    }
    for day in 1..=count {
        days.push(calendar::Day {
            day: Some(day),
            today: today == Some((year, month, day)),
            has_event: events.contains(&day),
        });
    }
    while days.len() % 7 != 0 {
        days.push(blank);
    }
    calendar::Month { year, month, days }
}

impl Drop for CalendarFlyout {
    fn drop(&mut self) {
        Shell::destroy_overlay_acrylic(self.acrylic.take());
        Shell::destroy_surface_anim(self.anim.take());
    }
}

impl Shell {
    /// Open the calendar under the ribbon's clock.
    ///
    /// The design says "opening the calendar closes the other popups", so this
    /// closes the launcher and the drawer: a 324 px popover under a full-height
    /// drawer would be painting on a surface it cannot reach.
    pub(super) fn open_calendar(&mut self, qh: &QueueHandle<Self>) -> Result<()> {
        if self.clip_locked || self.showing_app_crash() {
            return Ok(());
        }
        self.close_app_menu();
        self.close_session_menu();
        self.close_launcher();
        self.close_clipboard();
        if self.drawer.is_some() {
            self.close_drawer();
        }
        if let Some(existing) = self.calendar.as_mut() {
            existing.closing = false;
            if let Some(anim) = existing.anim.as_ref() {
                anim.animate_transform(0.0, 0.0, 1.0, 1.0, 0.5, 0.0, AnimCurve::SpringSnappy, 0);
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
            return self.draw_calendar();
        }
        let now = chrono::Local::now();
        let (year, month, today) = (now.year(), now.month(), now.day());
        // A 12 px ring for the design's `--shadow-panel`.
        let shadow = CALENDAR_SHADOW;
        let surface_height = 1 + shadow * 2;
        let screen_w = self.screen_size.0 as i32;
        let (x, top) = calendar::panel_origin(screen_w);

        let surface = self.compositor_state.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("aurora-calendar"),
            None,
        );
        layer.set_anchor(Anchor::TOP | Anchor::RIGHT);
        layer.set_size((calendar::WIDTH + shadow * 2) as u32, surface_height as u32);
        // The margin is measured from the output's right edge, while the panel
        // origin is computed from the left: convert once here rather than
        // keeping two spellings of the same position.
        let right_margin = (screen_w - x - calendar::WIDTH - shadow).max(8);
        layer.set_margin((top - shadow).max(0), right_margin, 0, 0);
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.commit();

        let pool_size = ((calendar::WIDTH + shadow * 2) * surface_height * 4) as usize;
        let pool = SlotPool::new(pool_size, &self.shm).context("creating the calendar pool")?;
        let anim = self.create_surface_anim(layer.wl_surface(), AnimTarget::Calendar, qh);
        if let Some(anim) = anim.as_ref() {
            anim.set_from_transform(0.0, -6.0, 0.94, 0.94, 0.5, 0.0);
            anim.set_from_opacity(0.0);
            anim.animate_transform(0.0, 0.0, 1.0, 1.0, 0.5, 0.0, AnimCurve::SpringSnappy, 0);
            anim.animate_opacity(1.0, AnimCurve::EaseStandard, 120);
            if anim.version() >= 2 {
                anim.set_from_blur_strength(0.0);
                anim.animate_blur_strength(1.0, AnimCurve::EaseStandard, 120);
            }
        }
        let mut appear = Spring::new(SpringConfig::SNAPPY, 0.0);
        appear.set_target(1.0);
        if self.settings.reduce_motion || anim.is_some() {
            appear.snap_to(1.0);
        }
        // The first draw supplies the real month height before attaching a buffer.
        let acrylic = self.create_acrylic(
            layer.wl_surface(),
            qh,
            shadow.into(),
            shadow.into(),
            calendar::WIDTH.into(),
            1.,
            calendar::RADIUS.into(),
        );
        self.calendar = Some(CalendarFlyout {
            acrylic,
            feedback: aurora_ui::Feedback::default(),
            surface: layer,
            pool,
            width: (calendar::WIDTH + shadow * 2) as u32,
            height: surface_height as u32,
            year,
            month,
            selected: today,
            days: Vec::new(),
            previous: Region::new(0, 0, 0, 0),
            next: Region::new(0, 0, 0, 0),
            open_app: Region::new(0, 0, 0, 0),
            events: Region::new(0, 0, 0, 0),
            event_scroll: 0,
            event_scroll_max: 0,
            focus: None,
            anim,
            appear,
            month_slide: Spring::new(SpringConfig::SNAPPY, 0.0),
            closing: false,
            configured: false,
        });
        eprintln!("calendar open {year}-{month:02} today={today}");
        Ok(())
    }

    pub(super) fn activate_calendar(&mut self, control: CalendarControl, keyboard: bool) {
        if control == CalendarControl::Open {
            self.close_calendar();
            self.launch_app_id(aurora_common::calendar::APP_ID);
            return;
        }
        let Some(panel) = self.calendar.as_mut().filter(|panel| !panel.closing) else {
            return;
        };
        panel.focus = keyboard.then_some(control);
        match control {
            CalendarControl::Previous | CalendarControl::Next => {
                let delta = if control == CalendarControl::Previous {
                    -1
                } else {
                    1
                };
                let (year, month) = calendar::step(panel.year, panel.month, delta);
                let today = chrono::Local::now().date_naive();
                let day = if (year, month) == (today.year(), today.month()) {
                    today.day()
                } else {
                    1
                };
                Self::select_calendar_date(panel, year, month, day);
            }
            CalendarControl::Day(day) => {
                Self::select_calendar_date(panel, panel.year, panel.month, day)
            }
            CalendarControl::Events | CalendarControl::Open => {}
        }
        if let Err(err) = self.draw_calendar() {
            eprintln!("calendar draw failed: {err:?}");
        }
    }

    fn select_calendar_date(panel: &mut CalendarFlyout, year: i32, month: u32, day: u32) {
        let old_key = panel.year * 12 + panel.month as i32;
        let new_key = year * 12 + month as i32;
        if old_key != new_key {
            eprintln!("calendar month {year}-{month:02}");
            let dir = if new_key > old_key { 1.0 } else { -1.0 };
            panel.month_slide.snap_to(dir * 28.0);
            panel.month_slide.set_target(0.0);
        }
        eprintln!("calendar selected day {day}");
        panel.year = year;
        panel.month = month;
        panel.selected = day;
        panel.event_scroll = 0;
    }

    pub(super) fn scroll_calendar_events(&mut self, delta: i32) {
        if let Some(panel) = self.calendar.as_mut() {
            panel.event_scroll = panel
                .event_scroll
                .saturating_add(delta)
                .clamp(0, panel.event_scroll_max);
        }
        if let Err(err) = self.draw_calendar() {
            eprintln!("calendar draw failed: {err:?}");
        }
    }

    pub(super) fn calendar_key(&mut self, key: Keysym) {
        let Some(panel) = self.calendar.as_ref().filter(|panel| !panel.closing) else {
            return;
        };
        let focus = panel.focus;
        match key {
            Keysym::Escape => self.close_calendar(),
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                if let Some(control) = focus {
                    self.activate_calendar(control, true);
                }
            }
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                let reverse = self.modifiers.shift || key == Keysym::ISO_Left_Tab;
                let controls = [
                    CalendarControl::Previous,
                    CalendarControl::Next,
                    CalendarControl::Day(panel.selected),
                    CalendarControl::Events,
                    CalendarControl::Open,
                ];
                let controls: Vec<_> = controls
                    .into_iter()
                    .filter(|control| {
                        *control != CalendarControl::Events || panel.event_scroll_max > 0
                    })
                    .collect();
                let index =
                    focus.and_then(|control| controls.iter().position(|item| *item == control));
                let len = controls.len();
                let next = match (index, reverse) {
                    (Some(index), true) => (index + len - 1) % len,
                    (Some(index), false) => (index + 1) % len,
                    (None, true) => len - 1,
                    (None, false) => 0,
                };
                if let Some(panel) = self.calendar.as_mut() {
                    panel.focus = Some(controls[next]);
                }
                if let Err(err) = self.draw_calendar() {
                    eprintln!("calendar draw failed: {err:?}");
                }
            }
            _ if focus == Some(CalendarControl::Events) => {
                let delta = match key {
                    Keysym::Up => -24,
                    Keysym::Down => 24,
                    Keysym::Page_Up => -(panel.events.height as i32),
                    Keysym::Page_Down => panel.events.height as i32,
                    Keysym::Home => -panel.event_scroll_max,
                    Keysym::End => panel.event_scroll_max,
                    _ => return,
                };
                self.scroll_calendar_events(delta);
            }
            _ if matches!(focus, Some(CalendarControl::Day(_))) => {
                let delta = match key {
                    Keysym::Left => -1,
                    Keysym::Right => 1,
                    Keysym::Up => -7,
                    Keysym::Down => 7,
                    _ => return,
                };
                if let Some(date) =
                    chrono::NaiveDate::from_ymd_opt(panel.year, panel.month, panel.selected)
                        .and_then(|date| date.checked_add_signed(chrono::TimeDelta::days(delta)))
                    && let Some(panel) = self.calendar.as_mut()
                {
                    Self::select_calendar_date(panel, date.year(), date.month(), date.day());
                    panel.focus = Some(CalendarControl::Day(date.day()));
                    if let Err(err) = self.draw_calendar() {
                        eprintln!("calendar draw failed: {err:?}");
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn close_calendar(&mut self) {
        let Some(calendar) = self.calendar.as_mut().filter(|panel| !panel.closing) else {
            return;
        };
        if self.settings.reduce_motion {
            self.calendar = None;
            eprintln!("calendar closed");
            return;
        }
        calendar.closing = true;
        if let Some(anim) = calendar.anim.as_ref() {
            anim.animate_transform(0.0, -6.0, 0.94, 0.94, 0.5, 0.0, AnimCurve::SpringSnappy, 0);
            anim.animate_opacity(0.0, AnimCurve::EaseStandard, 120);
            if anim.version() >= 2 {
                anim.animate_blur_strength(0.0, AnimCurve::EaseStandard, 120);
            }
        } else {
            calendar.appear.set_target(0.0);
        }
        // A closing frame must not take focus back from the next overlay.
        calendar
            .surface
            .set_keyboard_interactivity(KeyboardInteractivity::None);
        calendar.surface.commit();
    }

    /// Step the flyout's springs and drop it once a close has finished.
    pub(super) fn tick_calendar(&mut self, dt: f32) {
        let reduce = self.settings.reduce_motion;
        let Some(calendar) = self.calendar.as_mut() else {
            return;
        };
        if !calendar.month_slide.is_settled() {
            if reduce {
                calendar.month_slide.snap_to(0.0);
            } else {
                calendar.month_slide.step(dt);
            }
        }
        if calendar.anim.is_some() {
            return;
        }
        calendar.appear.step(dt);
        if calendar.closing && calendar.appear.is_settled() {
            self.calendar = None;
            eprintln!("calendar closed");
        }
    }

    /// Whether the flyout's open/close or month-slide animation is still running.
    pub(super) fn calendar_animating(&self) -> bool {
        self.calendar.as_ref().is_some_and(|calendar| {
            (calendar.anim.is_none() && !calendar.appear.is_settled())
                || (!self.settings.reduce_motion && !calendar.month_slide.is_settled())
        })
    }

    // --- smart centre -----------------------------------------------------
}
