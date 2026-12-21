//! Account selection is local to the greeter. An existing desktop offers only
//! a handoff button, never a second account in its PAM conversation.
use super::*;
use aurora_common::accounts::{LocalLoginAccount, local_login_accounts};
use layout::Rect;
use login::Action;
use zeroize::Zeroizing;

const PAGE: usize = 5;

pub(super) fn avatar_colors(index: u8) -> Option<(TextColor, TextColor)> {
    let rgb = *aurora_common::theme::ACCENTS.get(usize::from(index.checked_sub(1)?))?;
    let [r, g, b] = rgb;
    // greeter.css [data-avatar="amber"] has its own warm foreground.
    let [ir, ig, ib, _] = if index == 4 {
        [0x17, 0x10, 0x06, 255]
    } else {
        aurora_common::theme::on_accent(rgb)
    };
    Some((TextColor::rgb(r, g, b), TextColor::rgb(ir, ig, ib)))
}

pub struct Chooser {
    pub greeter: bool,
    pub switch: bool,
    pub interacted: bool,
    pub back: bool,
    locked: Vec<u32>,
    pub accounts: Vec<LocalLoginAccount>,
    pub selected: usize,
    page: usize,
    active: bool,
    pub status: String,
    pub pending: Option<Handoff>,
    pub started: bool,
    #[cfg(debug_assertions)]
    pub fixture: bool,
}

pub struct Handoff {
    signing_in: bool,
    thread: std::thread::JoinHandle<Result<login::Outcome>>,
}

impl Chooser {
    pub fn new(settings: &Settings) -> Self {
        let greeter = env::args().any(|arg| arg == "--greeter");
        let accounts = local_login_accounts().unwrap_or_default();
        let switch = !greeter
            && settings.lock.users
            && accounts.len() > 1
            && env::var("AURORA_MULTI_USER").as_deref() == Ok("1");
        let locked = if greeter {
            login::locked_users()
        } else {
            Vec::new()
        };
        let back = !locked.is_empty();
        let selected = accounts
            .iter()
            .position(|account| !locked.contains(&account.uid))
            .unwrap_or(0);
        let chooser = Self {
            greeter,
            switch,
            interacted: false,
            back,
            locked,
            accounts,
            selected,
            page: selected / PAGE,
            active: true,
            status: String::new(),
            pending: None,
            started: false,
            #[cfg(debug_assertions)]
            fixture: false,
        };
        #[cfg(debug_assertions)]
        if let Ok(mode) = env::var("AURORA_TEST_GREETER") {
            let mut chooser = chooser;
            chooser.fixture = true;
            chooser.greeter = mode != "lock";
            chooser.switch = mode == "lock";
            chooser.back = mode == "switch";
            chooser.selected = usize::from(chooser.back);
            let count = match mode.as_str() {
                "empty" => 0,
                "overflow" => 7,
                "single" => 1,
                _ => 3,
            };
            chooser.accounts = [
                ("陈屿", "chenyu"),
                ("林澈", "linche"),
                ("Mira", "mira"),
                ("Jun", "jun"),
                ("Yun", "yun"),
                ("Sora", "sora"),
                ("Anna", "anna"),
            ]
            .into_iter()
            .take(count)
            .enumerate()
            .map(|(i, (name, user))| LocalLoginAccount {
                username: user.into(),
                display_name: name.into(),
                uid: 1000 + i as u32,
                avatar: if mode == "avatar" { (i + 1) as u8 } else { 0 },
            })
            .collect();
            return chooser;
        }
        chooser
    }

    fn reset_selection(&mut self) {
        self.selected = self
            .accounts
            .iter()
            .position(|a| !self.locked.contains(&a.uid))
            .unwrap_or(0);
        self.page = self.selected / PAGE;
    }

    // Keep a pending selection bound to the original account when passwd
    // changes. On removal, choose an available account and discard its input.
    fn update_inventory(&mut self, inventory: login::Inventory) -> bool {
        let selected = self.current().map(|a| (a.uid, &a.username));
        let new_index = selected.and_then(|(uid, name)| {
            inventory
                .accounts
                .iter()
                .position(|a| a.uid == uid && &a.username == name)
        });
        let previous_locked = selected.is_some_and(|(uid, _)| self.locked.contains(&uid));
        let same_account = new_index.is_some_and(|index| {
            previous_locked == inventory.locked.contains(&inventory.accounts[index].uid)
        });
        let accounts_changed = self.accounts != inventory.accounts;
        self.accounts = inventory.accounts;
        self.locked = inventory.locked;
        self.back = !self.locked.is_empty();
        self.active = inventory.active;
        if let Some(index) = new_index {
            self.selected = index;
            if accounts_changed {
                self.page = index / PAGE;
            }
        } else {
            self.reset_selection();
        }
        same_account
    }

    pub fn empty(&self) -> bool {
        self.greeter && self.accounts.is_empty()
    }
    pub fn current(&self) -> Option<&LocalLoginAccount> {
        if self.greeter {
            self.accounts.get(self.selected)
        } else if self.switch {
            #[cfg(debug_assertions)]
            if self.fixture {
                return self.accounts.first();
            }
            self.accounts.iter().find(|a| a.username == username())
        } else {
            None
        }
    }
    pub fn order(&self) -> Vec<Focus> {
        let mut order = Vec::new();
        if !self.empty() {
            order.extend([Focus::Password, Focus::Submit]);
        }
        if self.greeter && self.accounts.len() > 1 {
            if self.page > 0 {
                order.push(Focus::Previous);
            }
            order.push(Focus::Account(if self.selected / PAGE == self.page {
                self.selected
            } else {
                self.page * PAGE
            }));
            if (self.page + 1) * PAGE < self.accounts.len() {
                order.push(Focus::Next);
            }
        }
        if self.back || self.switch {
            order.push(Focus::Handoff);
        }
        order
    }

    // greeter.css .greeter-accounts, .greeter-page, .greeter-switch and
    // .greeter-cancel. Use the same hit targets for rendering and pointer input.
    pub fn controls(
        &self,
        width: i32,
        height: i32,
        scale: f32,
        text: &mut TextRenderer,
    ) -> Vec<(Focus, Rect)> {
        let mut result = Vec::new();
        let count = self.accounts.len();
        if self.greeter && count > 1 {
            let start = self.page * PAGE;
            let end = (start + PAGE).min(count);
            let pages = count > PAGE;
            let mut x = width - 26 - (end - start) as i32 * 45 + 5 - if pages { 39 } else { 0 };
            if pages {
                result.push((Focus::Previous, Rect::new(x - 39, height - 55, 34, 34)));
            }
            for i in start..end {
                result.push((Focus::Account(i), Rect::new(x, height - 58, 40, 40)));
                x += 45;
            }
            if pages {
                result.push((Focus::Next, Rect::new(x, height - 55, 34, 34)));
            }
        }
        if self.switch || self.back {
            let style = TextStyle::new(11. * scale, 16. * scale, "Inter").weight(WEIGHT_LABEL);
            let label = self.label();
            let w = layout::scaled(110, scale).max(
                text.measure_styled(&label, style).ceil() as i32
                    + layout::scaled(20, scale)
                    + 2,
            );
            let h = layout::scaled(34, scale);
            result.push((
                Focus::Handoff,
                Rect::new(
                    if self.back { 26 } else { width - 26 - w },
                    height - 18 - h,
                    w,
                    h,
                ),
            ));
        }
        result
    }

    fn label(&self) -> String {
        l10n::t(if self.switch {
            l10n::Key::LockSwitchUser
        } else {
            l10n::Key::LockBack
        })
    }
    pub fn navigate(&self, i: usize, key: Keysym) -> usize {
        let first = self.page * PAGE;
        let last = ((self.page + 1) * PAGE).min(self.accounts.len()) - 1;
        match key {
            Keysym::Home => first,
            Keysym::End => last,
            Keysym::Right => {
                if i == last {
                    first
                } else {
                    i + 1
                }
            }
            _ => {
                if i == first {
                    last
                } else {
                    i - 1
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &self,
        canvas: &mut Canvas,
        text: &mut TextRenderer,
        controls: &[(Focus, Rect)],
        focus: Focus,
        scale: f32,
        theme: Theme,
        opaque: bool,
    ) {
        let color = |[r, g, b, a]: [u8; 4]| TextColor::rgba(r, g, b, a);
        let fg = color(theme.text);
        for &(key, r) in controls {
            let (x, y, w, h) = (r.x as f32, r.y as f32, r.width as f32, r.height as f32);
            let (label, size, line) = match key {
                Focus::Account(i) => {
                    dump_rect(&format!("greeter.account.{i}"), r);
                    let selected = i == self.selected;
                    let palette = avatar_colors(self.accounts[i].avatar);
                    if selected || palette.is_some() {
                        canvas.fill_rounded_rect_with(x + 10., y + 10., 20., 20., 10., |cx, cy| {
                            let t = ((cx - x - 10.) + (cy - y - 10.)) / 40.;
                            let mix = |a: u8, b: u8| {
                                (f32::from(a) + (f32::from(b) - f32::from(a)) * t) as u8
                            };
                            palette.map_or_else(
                                || TextColor::rgb(mix(74, 34), mix(123, 197), mix(255, 138)),
                                |(fill, _)| fill,
                            )
                        });
                    } else {
                        canvas.fill_rounded_rect(
                            x + 10.,
                            y + 10.,
                            20.,
                            20.,
                            10.,
                            color(theme.glass_border),
                        );
                        canvas.stroke_rounded_rect(
                            x + 10.,
                            y + 10.,
                            20.,
                            20.,
                            10.,
                            color(theme.glass_border),
                        );
                    }
                    let initial = self.accounts[i]
                        .display_name
                        .chars()
                        .next()
                        .unwrap_or(' ')
                        .to_uppercase()
                        .to_string();
                    draw_centered(
                        text,
                        canvas,
                        &initial,
                        (x + 20.) as i32,
                        (y + 15.) as i32,
                        TextStyle::new(10., 10., "Inter").weight(WEIGHT_LABEL),
                        if selected || palette.is_some() {
                            palette.map_or(TextColor::rgb(255, 255, 255), |(_, ink)| ink)
                        } else {
                            fg
                        },
                        20.,
                    );
                    if focus == key {
                        paint_focus(canvas, r, 20., color(theme.focus));
                    }
                    continue;
                }
                Focus::Handoff => {
                    dump_rect(
                        if self.back {
                            "greeter.cancel"
                        } else {
                            "greeter.switch"
                        },
                        r,
                    );
                    (self.label(), 11. * scale, 16. * scale)
                }
                Focus::Previous => {
                    dump_rect("greeter.previous", r);
                    ("‹".to_string(), 13., 16.)
                }
                Focus::Next => {
                    dump_rect("greeter.next", r);
                    ("›".to_string(), 13., 16.)
                }
                _ => continue,
            };
            let mut bg = theme.surface;
            if !opaque {
                bg[3] = 242;
            }
            canvas.fill_rounded_rect(x, y, w, h, 9., color(bg));
            canvas.stroke_rounded_rect(x, y, w, h, 9., color(theme.glass_border));
            draw_centered(
                text,
                canvas,
                &label,
                (x + w / 2.) as i32,
                (y + (h - line) / 2.) as i32,
                TextStyle::new(size, line, "Inter").weight(WEIGHT_LABEL),
                fg,
                w - 12.,
            );
            if focus == key {
                paint_focus(canvas, r, 9., color(theme.focus));
            }
        }
    }
}

impl Lock {
    pub fn update_greeter(&mut self, inventory: login::Inventory) {
        if self.chooser.pending.is_some()
            || (self.chooser.accounts == inventory.accounts
                && self.chooser.locked == inventory.locked
                && self.chooser.active == inventory.active)
        {
            return;
        }
        let accounts_changed = self.chooser.accounts != inventory.accounts;
        if !self.chooser.update_inventory(inventory) || !self.chooser.active {
            self.password.zeroize();
            self.error.clear();
            self.shake_at = None;
            self.chooser.interacted = false;
            self.focus(Focus::Password);
        } else if (accounts_changed && matches!(self.focus, Focus::Account(_)))
            || (!matches!(self.focus, Focus::Account(_))
                && !self.focus_order().contains(&self.focus))
        {
            self.focus(Focus::Password);
        }
        if aurora_text::LayoutDump::from_env().enabled() {
            eprintln!(
                "greeter inventory accounts={} selected={} back={}",
                self.chooser.accounts.len(),
                self.chooser.selected,
                self.chooser.back,
            );
        }
        let _ = self.redraw_all();
    }

    pub fn handoff(&mut self, action: Action) {
        if self.chooser.pending.is_some() {
            return;
        }
        self.password.zeroize();
        self.chooser.interacted = false;
        self.error.clear();
        self.shake_at = None;
        let signing_in = matches!(action, Action::Login(..));
        self.chooser.status = l10n::t(if signing_in {
            l10n::Key::LockSigningIn
        } else {
            l10n::Key::LockSwitching
        });
        #[cfg(debug_assertions)]
        let fixture = self.chooser.fixture;
        let thread = std::thread::spawn(move || {
            #[cfg(debug_assertions)]
            if fixture {
                return Ok(login::Outcome::Rejected);
            }
            login::run(action)
        });
        self.chooser.pending = Some(Handoff { signing_in, thread });
    }

    pub fn poll_handoff(&mut self) -> Result<()> {
        if !self
            .chooser
            .pending
            .as_ref()
            .is_some_and(|handoff| handoff.thread.is_finished())
        {
            return Ok(());
        }
        let Some(handoff) = self.chooser.pending.take() else {
            return Ok(());
        };
        self.chooser.status.clear();
        match handoff.thread.join() {
            Ok(Ok(login::Outcome::Started)) => {
                // The greeter compositor must exit still locked. Only greetd
                // may open the new PAM session on this VT.
                self.chooser.started = true;
                self.exit = true;
                return Ok(());
            }
            Ok(Ok(login::Outcome::Switched)) => {
                // A parked chooser is reused by logind. Do not leave an
                // obsolete account selection behind for the next visitor.
                if self.chooser.greeter {
                    self.chooser.reset_selection();
                }
                self.focus(if self.chooser.switch {
                    Focus::Handoff
                } else {
                    Focus::Password
                });
            }
            _ => {
                if aurora_text::LayoutDump::from_env().enabled() {
                    eprintln!("greeter rejected {}", self.chooser.selected);
                }
                self.error = l10n::t(if handoff.signing_in {
                    l10n::Key::LockLoginFailed
                } else {
                    l10n::Key::LockSwitchFailed
                });
                self.shake_at = (!self.settings.reduce_motion).then(Instant::now);
                self.focus(Focus::Password);
            }
        }
        self.redraw_all()
    }

    pub fn choose(&mut self, focus: Focus) {
        match focus {
            Focus::Account(i) if i < self.chooser.accounts.len() => {
                self.password.zeroize();
                self.error.clear();
                self.shake_at = None;
                self.chooser.selected = i;
                // Return to the owner's lock without collecting that
                // account's password here. Re-check logind at handoff.
                let uid = self.chooser.accounts[i].uid;
                if self.chooser.locked.contains(&uid) {
                    self.handoff(Action::Resume(uid));
                    return;
                }
                if aurora_text::LayoutDump::from_env().enabled() {
                    eprintln!("greeter selected {i}");
                }
                self.focus(Focus::Password);
            }
            Focus::Next | Focus::Previous if self.chooser.order().contains(&focus) => {
                self.chooser.page = if focus == Focus::Next {
                    self.chooser.page + 1
                } else {
                    self.chooser.page - 1
                };
                self.focus(Focus::Account(self.chooser.page * PAGE));
            }
            Focus::Handoff if self.chooser.switch => self.handoff(Action::Switch),
            Focus::Handoff if self.chooser.back => self.handoff(Action::Back),
            _ => {}
        }
    }

    pub fn login(&mut self) {
        let Some(account) = self.chooser.current() else {
            return;
        };
        if self.chooser.locked.contains(&account.uid) {
            self.handoff(Action::Resume(account.uid));
            return;
        }
        let action = Action::Login(
            account.uid,
            account.username.clone(),
            Zeroizing::new(std::mem::take(&mut self.password)),
        );
        self.handoff(action);
    }
}
