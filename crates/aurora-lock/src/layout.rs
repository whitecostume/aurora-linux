//! The lock screen's geometry.
//!
//! The design (`prototype.html`, `.lock`): a full-bleed wallpaper with a
//! 22 %→58 % gradient veil, the AURORA STUDIO mark at the top left, a 112 px
//! clock and its date centred, a 360 px account card under them, a media card
//! at the bottom left, a notification summary and the user dots at the bottom
//! right, and a Caps Lock banner inside the card. A wrong password shakes the
//! card 5 px for 350 ms and turns its border red.
//!
//! Pure arithmetic, so the card, the banner and the shake can be tested without
//! a Wayland session or a font stack. Everything here is in surface-local
//! logical pixels; the lock surface is the whole output.

/// The design's card, its radius and padding.
pub const CARD_W: i32 = 360;
pub const CARD_RADIUS: f32 = 18.0;
pub const CARD_PAD: i32 = 16;
/// The avatar, the two name lines and the password field.
pub const AVATAR: i32 = 54;
pub const AVATAR_GAP: i32 = 7;
pub const NAME_LINE: i32 = 16;
pub const SUB_LINE: i32 = 12;
pub const FIELD_H: i32 = 38;
pub const FIELD_RADIUS: f32 = 9.0;
pub const FIELD_GAP: i32 = 12;
/// `.lock-input` has 10 px of inline padding and its `.sic svg` is 13 px.
pub const FIELD_PAD: i32 = 10;
pub const FIELD_ICON: i32 = 13;
const SUBMIT_SIZE: i32 = 24; // prototype.html .lock[data-text-size] #lockGo
/// The error line, the help line and the Caps Lock banner.
pub const ERROR_LINE: i32 = 14;
pub const CAPS_LINE: i32 = 12;
/// Distance from the card's top to the clock's baseline block.
pub const CARD_TOP_GAP: i32 = 34;
/// The clock: the design's 112 px at weight 250 with -0.04 em tracking.
pub const CLOCK_FONT: f32 = 112.0;
pub const CLOCK_LINE: i32 = 112;
pub const DATE_FONT: f32 = 13.0;
pub const DATE_LINE: i32 = 18;
pub const DATE_GAP: i32 = 8;
/// The top-left mark.
pub const MARK_TOP: i32 = 22;
pub const MARK_LEFT: i32 = 24;
pub const MARK_BOX: i32 = 22;
/// The media card and the bottom-right summary.
pub const MEDIA_W: i32 = 280;
pub const MEDIA_H: i32 = 54;
pub const MEDIA_LEFT: i32 = 26;
pub const MEDIA_BOTTOM: i32 = 24;
/// `.lock-media`: `border:1px` + `padding:0 10px` with `box-sizing:border-box`,
/// and its `.album` is 32×32 (the quick settings card's is 34).
pub const MEDIA_BORDER: i32 = 1;
pub const MEDIA_PAD: i32 = 10;
pub const MEDIA_ALBUM: i32 = 32;
pub const MEDIA_ALBUM_RADIUS: f32 = 7.0;
pub const MEDIA_RADIUS: f32 = 12.0;
/// `.mctrl` is shared with the quick-settings card: 1 px gaps, 23 px regular
/// buttons and a 25 px play circle.
pub const MEDIA_BUTTON: i32 = 23;
pub const MEDIA_PLAY: i32 = 25;
pub const MEDIA_CONTROL_GAP: i32 = 1;
pub const NOTE_RIGHT: i32 = 26;
pub const NOTE_BOTTOM: i32 = 28;
/// A user dot.
pub const USER_DOT: i32 = 20;
pub const USER_GAP: i32 = 5;

/// A rectangle in surface-local coordinates.
pub use aurora_ui::Region as Rect;

pub fn scaled(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}

pub fn submit_button(field: Rect, scale: f32) -> Rect {
    if scale > 1.0 {
        let side = f64::from(scaled(SUBMIT_SIZE, scale));
        return Rect {
            x: field.x + field.width - f64::from(scaled(FIELD_PAD, scale)) - side,
            y: field.y + (field.height - side) / 2.0,
            width: side,
            height: side,
        };
    }
    Rect {
        x: field.x + field.width - f64::from(FIELD_PAD + FIELD_ICON),
        y: field.y,
        width: f64::from(FIELD_ICON),
        height: field.height,
    }
}

/// Everything the lock screen paints, positioned.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub mark: Rect,
    pub clock_baseline_y: i32,
    pub clock_line: i32,
    pub card: Rect,
    pub avatar: Rect,
    pub name_y: i32,
    pub sub_y: i32,
    pub field: Rect,
    pub error_y: i32,
    pub help_y: i32,
    pub caps: Option<Rect>,
    pub media: Option<Rect>,
    pub note: Option<Rect>,
    pub users: Vec<Rect>,
}

/// Lay the lock screen out for `width` × `height`.
///
/// `users` is the number of local accounts; `show_media` and `show_note` come
/// from the settings, because the design lets a user turn the media card and
/// the notification summary off.
pub fn layout(
    width: i32,
    height: i32,
    users: usize,
    show_media: bool,
    show_note: bool,
    scale: f32,
    greeter: bool,
) -> Layout {
    let width = width.max(1);
    let height = height.max(1);
    let center_x = width / 2;

    // The card first: everything else is placed around it, because the card is
    // the one element that must never be cut off.
    let px = |value| scaled(value, scale);
    let large = scale > 1.0;
    // `.lock-card`: keep the account controls above the media card. Round the
    // outer extent independently so that fractional type sizes do not drift.
    // prototype.html .lock centres the entire stack. Only greeter.css
    // and .lock[data-text-size] use an explicitly positioned 197px card.
    let centered = !large && !greeter;
    let inset = px(CARD_PAD) + i32::from(centered); // .lock-card border
    let date_line = if centered { 19 } else { px(DATE_LINE) };
    let card_h = if centered {
        // .lock-card in screens/lock.png includes the hidden error and caps
        // slots as well as a separate .lock-help line.
        233
    } else {
        px(CARD_PAD * 2
            + AVATAR
            + AVATAR_GAP
            + NAME_LINE
            + SUB_LINE
            + FIELD_GAP
            + FIELD_H
            + ERROR_LINE
            + CAPS_LINE)
    };
    let card_w = (CARD_W + px(80) - 80).min((width - 32).max(1));
    let card_x = (width - card_w) / 2;
    // A short output (a 480 px-tall phone-shaped vertical screen, or a split
    // viewport in a test) shrinks the gap above the card rather than pushing
    // the field off the bottom.
    let bottom = if large {
        MEDIA_BOTTOM + px(MEDIA_H) + 12
    } else {
        16
    };
    let preferred_y = if centered {
        (height + CLOCK_LINE + DATE_GAP + date_line + CARD_TOP_GAP - card_h) / 2
    } else {
        (height - card_h) / 2 + 40
    };
    let card_y = preferred_y.min(height - card_h - bottom).max(16);
    let card = Rect::new(card_x, card_y, card_w, card_h);

    // `.lock-time` gives up height before the date or password field.
    let card_gap = if large && height < 700 {
        20
    } else {
        CARD_TOP_GAP
    };
    let clock_bottom = card_y - card_gap - date_line - DATE_GAP;
    let clock_line = if large {
        (clock_bottom - 66).clamp(42, px(CLOCK_LINE))
    } else {
        CLOCK_LINE
    };
    let clock_baseline_y =
        (clock_bottom - clock_line).max(if large { 8 } else { MARK_TOP + MARK_BOX + 12 });

    let avatar = Rect::new(
        center_x - px(AVATAR) / 2,
        card_y + inset,
        px(AVATAR),
        px(AVATAR),
    );
    let name_y = card_y + inset + px(AVATAR + AVATAR_GAP);
    // .lock-name has a 17px line box, .lock-sub adds a 2px margin.
    let sub_y = card_y + inset + px(AVATAR + AVATAR_GAP + NAME_LINE) + if centered { 3 } else { 0 };
    let field = Rect::new(
        card_x + inset,
        if centered {
            sub_y + SUB_LINE + FIELD_GAP
        } else {
            card_y + px(CARD_PAD + AVATAR + AVATAR_GAP + NAME_LINE + SUB_LINE + FIELD_GAP)
        },
        (card_w - inset * 2).max(1),
        px(FIELD_H),
    );
    let error_y = (field.y + field.height) as i32 + 5;
    let help_y = if centered {
        error_y + ERROR_LINE + 4
    } else {
        error_y
    };
    let caps = Some(Rect::new(
        card_x + inset,
        if centered {
            help_y + 12 + 7
        } else {
            error_y + px(ERROR_LINE)
        },
        field.width as i32,
        px(CAPS_LINE),
    ));

    let media = show_media.then(|| {
        Rect::new(
            MEDIA_LEFT,
            height - MEDIA_BOTTOM - px(MEDIA_H),
            (MEDIA_W + px(100) - 100).min(width - MEDIA_LEFT * 2),
            px(MEDIA_H),
        )
    });
    // The bottom-right block: the summary text, then the user dots under it.
    let users_h = USER_DOT;
    let note = show_note.then(|| {
        Rect::new(
            (width - NOTE_RIGHT - 200).max(0),
            height - NOTE_BOTTOM - users_h - 6 - px(14),
            200,
            px(14),
        )
    });
    let dots_y = height - NOTE_BOTTOM - USER_DOT;
    let total = users as i32 * USER_DOT + (users.saturating_sub(1)) as i32 * USER_GAP;
    let dots_x = (width - NOTE_RIGHT - total).max(0);
    let user_rects = (0..users)
        .map(|index| {
            Rect::new(
                dots_x + index as i32 * (USER_DOT + USER_GAP),
                dots_y,
                USER_DOT,
                USER_DOT,
            )
        })
        .collect();

    Layout {
        mark: Rect::new(MARK_LEFT, MARK_TOP, MARK_BOX, MARK_BOX),
        clock_baseline_y,
        clock_line,
        card,
        avatar,
        name_y,
        sub_y,
        field,
        error_y,
        help_y,
        caps,
        media,
        note,
        users: user_rects,
    }
}

/// The media card's three transport hit regions.
///
/// `.lock-media` shares `.mctrl` with the quick-settings card, but its own
/// `padding:0 10px` moves the strip one pixel further in. The values come from
/// `prototype.html`; keeping them in one function is what makes the painted
/// circle and the clickable circle the same circle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaControls {
    pub previous: Rect,
    pub play: Rect,
    pub next: Rect,
}

/// The 32 px album tile at `.lock-media`'s `border + padding` inset.
pub fn media_album(media: Rect, scale: f32) -> Rect {
    let side = f64::from(scaled(MEDIA_ALBUM, scale));
    Rect {
        x: media.x + f64::from(MEDIA_BORDER + MEDIA_PAD),
        y: media.y + (media.height - side) * 0.5,
        width: side,
        height: side,
    }
}

/// The transport strip, flush with the card's `border + padding` right inset.
pub fn media_controls(media: Rect, scale: f32) -> MediaControls {
    let side = f64::from(scaled(MEDIA_BUTTON, scale));
    let play_side = f64::from(scaled(MEDIA_PLAY, scale));
    let right = media.x + media.width - f64::from(MEDIA_BORDER + MEDIA_PAD);
    let next = Rect {
        x: right - side,
        y: media.y + (media.height - side) * 0.5,
        width: side,
        height: side,
    };
    let play = Rect {
        x: next.x - f64::from(MEDIA_CONTROL_GAP) - play_side,
        y: media.y + (media.height - play_side) * 0.5,
        width: play_side,
        height: play_side,
    };
    let previous = Rect {
        x: play.x - f64::from(MEDIA_CONTROL_GAP) - side,
        y: next.y,
        width: side,
        height: side,
    };
    MediaControls {
        previous,
        play,
        next,
    }
}

/// The card's horizontal offset while a wrong-password shake runs.
///
/// Uses `aurora_motion::Shake` (`Motion Spec v2` §3 / §4.3: 8 px damped
/// sinusoidal oscillation, 3 cycles over 360 ms). `elapsed_ms` past the shake's
/// start; anything at or beyond 360 ms is settled at zero.
pub fn shake_offset(elapsed_ms: u32) -> f64 {
    if elapsed_ms >= 360 {
        return 0.0;
    }
    let mut shake = aurora_ui::anim::Shake::default();
    shake.trigger();
    if elapsed_ms > 0 {
        shake.step(elapsed_ms as f32 / 1000.0, false);
    }
    f64::from(shake.offset())
}

/// Whether a password attempt should be rejected for being empty.
///
/// The design keeps the field's own "输入密码" placeholder, and an empty
/// submission must not call PAM: a blank password is a valid PAM prompt for
/// some accounts, so it has to be a UI-level refusal.
pub fn submission_is_empty(password: &str) -> bool {
    password.trim().is_empty()
}

/// How long the unlock exit animation runs. The design says 420–500 ms; the
/// shorter end is used because the card is the only thing moving.
pub const UNLOCK_MS: u32 = 420;
const REDUCED_UNLOCK_MS: u32 = 80;
/// How far the card rises as it leaves.
pub const UNLOCK_RISE: i32 = 22;

/// The card's rise and opacity part-way through the unlock.
///
/// Returns `(rise_px, opacity)`. The card moves *up* (a negative offset) and
/// fades to zero, so the desktop appears to come back underneath it. The easing
/// is an ease-out cubic — fast at first, settling at the end — which is what
/// the design's `cubic-bezier(.16, 1, .3, 1)` approximates.
pub fn unlock_duration(reduce_motion: bool) -> u32 {
    if reduce_motion {
        REDUCED_UNLOCK_MS
    } else {
        UNLOCK_MS
    }
}

pub fn unlock_progress(elapsed_ms: u32, reduce_motion: bool) -> (i32, f32) {
    let t = (elapsed_ms as f32 / unlock_duration(reduce_motion) as f32).clamp(0.0, 1.0);
    let eased = aurora_ui::anim::CubicBezier::EASE_OUT.ease(t);
    let rise = if reduce_motion {
        0
    } else {
        -(eased * UNLOCK_RISE as f32).round() as i32
    };
    (rise, (1.0 - eased).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests;
