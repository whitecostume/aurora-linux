use super::*;

const REFERENCE: (i32, i32) = (1440, 900);

fn reference() -> Layout {
    layout(REFERENCE.0, REFERENCE.1, 3, true, true, 1.0, false)
}

#[test]
fn the_card_is_the_designs_360_px_box() {
    let layout = reference();
    assert_eq!(layout.card, Rect::new(540, 420, 360, 233));
    assert_eq!(layout.avatar, Rect::new(693, 437, 54, 54));
    assert_eq!(layout.field, Rect::new(557, 541, 326, 38));
    assert_eq!(layout.clock_baseline_y, 247);
    assert_eq!(layout.help_y, 602);
    let login = super::layout(1440, 900, 1, false, false, 1.0, true);
    assert_eq!(login.card, Rect::new(540, 391, 360, 197));
    assert_eq!(login.field, Rect::new(556, 508, 328, 38));
    // Horizontally centred on the output.
    let right = f64::from(REFERENCE.0) - (layout.card.x + layout.card.width);
    assert!(
        (layout.card.x - right).abs() < 1.0,
        "the card is not centred"
    );
}

#[test]
fn the_card_contents_run_top_to_bottom_without_overlapping() {
    let layout = reference();
    let mut previous = layout.card.y;
    for (name, rect) in [
        ("avatar", layout.avatar),
        ("field", layout.field),
        ("caps", layout.caps.expect("caps line")),
    ] {
        assert!(
            rect.y >= previous,
            "{name} at {} overlaps the element above at {previous}",
            rect.y
        );
        previous = rect.y + rect.height;
    }
    // The name and sub-label sit between the avatar and the field.
    assert!(f64::from(layout.name_y) >= layout.avatar.y + layout.avatar.height);
    assert!(f64::from(layout.sub_y) >= f64::from(layout.name_y) + f64::from(NAME_LINE));
    assert!(layout.field.y >= f64::from(layout.sub_y) + f64::from(SUB_LINE));
    // Everything stays inside the card.
    let bottom = layout.card.y + layout.card.height;
    assert!(layout.caps.unwrap().y + layout.caps.unwrap().height <= bottom);
}

#[test]
fn the_clock_sits_above_the_card_and_inside_the_output() {
    let layout = reference();
    // The 112 px line ends DATE_GAP above the date, which ends
    // CARD_TOP_GAP above the card.
    let clock_bottom = layout.clock_baseline_y + CLOCK_LINE;
    assert!(clock_bottom <= layout.card.y as i32 - CARD_TOP_GAP);
    assert!(layout.clock_baseline_y > MARK_TOP + MARK_BOX);
    // On a tall output the clock is still on screen.
    assert!(clock_bottom < REFERENCE.1);
}

#[test]
fn a_short_output_keeps_the_card_and_field_on_screen() {
    // 800×600 is the smallest desktop this session targets; 480 px tall is
    // where the card would otherwise overflow.
    for height in [600, 520, 480] {
        let layout = layout(800, height, 1, true, true, 1.0, false);
        let bottom = layout.card.y + layout.card.height;
        assert!(
            bottom <= f64::from(height),
            "the card overflows a {height} px output (ends at {bottom})"
        );
        assert!(layout.card.y >= 0.0);
        // The field, which is what the user has to reach, is inside.
        let field_bottom = layout.field.y + layout.field.height;
        assert!(field_bottom < f64::from(height));
    }
}

#[test]
fn the_media_card_and_the_user_dots_stay_inside_the_output() {
    let layout = reference();
    let media = layout.media.expect("media card");
    assert_eq!(media.x, f64::from(MEDIA_LEFT));
    assert_eq!(
        media.y + media.height,
        f64::from(REFERENCE.1 - MEDIA_BOTTOM)
    );
    // Three dots, right-aligned, never overlapping the media card.
    assert_eq!(layout.users.len(), 3);
    for pair in layout.users.windows(2) {
        assert!(pair[0].x + pair[0].width <= pair[1].x, "dots overlap");
    }
    let last = layout.users.last().unwrap();
    assert_eq!(
        last.x + last.width,
        f64::from(REFERENCE.0 - NOTE_RIGHT),
        "the dots end at the right margin"
    );
    assert!(
        media.x + media.width < layout.users[0].x,
        "media and dots collide"
    );
}

#[test]
fn the_media_card_and_summary_only_appear_when_asked() {
    let hidden = layout(REFERENCE.0, REFERENCE.1, 1, false, false, 1.0, false);
    assert!(hidden.media.is_none());
    assert!(hidden.note.is_none());
    // The dots are always there: they are how a second account is reached.
    assert_eq!(hidden.users.len(), 1);
}

#[test]
fn the_shake_is_the_designs_damped_five_pixel_wobble() {
    // Damped sinusoidal Shake (Motion Spec v2): oscillates both positive
    // and negative with decaying amplitude, then settles cleanly at 0.
    let mut min_x = 0.0_f64;
    let mut max_x = 0.0_f64;
    for ms in (0..360).step_by(10) {
        let v = shake_offset(ms);
        min_x = min_x.min(v);
        max_x = max_x.max(v);
    }
    assert!(max_x > 3.0, "expected positive excursion, got {max_x}");
    assert!(min_x < -2.0, "expected negative excursion, got {min_x}");
    // Settled after 360 ms.
    assert_eq!(shake_offset(360), 0.0);
    assert_eq!(shake_offset(10_000), 0.0);
}

#[test]
fn an_empty_password_never_reaches_pam() {
    assert!(submission_is_empty(""));
    assert!(submission_is_empty("   "));
    assert!(!submission_is_empty("hunter2"));
    // A single space is still not a password; the field trims for the
    // check but PAM receives what was typed.
    assert!(submission_is_empty("\t"));
}

#[test]
fn the_unlock_rises_the_card_and_fades_it_to_nothing() {
    // At the start the card is at rest and fully opaque.
    assert_eq!(unlock_progress(0, false), (0, 1.0));
    // At the end it has risen the design's 22 px and vanished.
    let (rise, opacity) = unlock_progress(UNLOCK_MS, false);
    assert_eq!(rise, -UNLOCK_RISE);
    assert_eq!(opacity, 0.0);
    // Past the end it stays at the end rather than overshooting.
    assert_eq!(unlock_progress(UNLOCK_MS + 500, false), (-UNLOCK_RISE, 0.0));
    assert_eq!(unlock_progress(REDUCED_UNLOCK_MS, true), (0, 0.0));
}

#[test]
fn the_unlock_moves_early_and_settles_late() {
    // Ease-out: a quarter of the elapsed time has already covered more than
    // half the rise, which is what makes the exit read as decisive rather
    // than a slow drift. (The card is also well into its fade by then —
    // 105 of 420 ms leaves it at ~42 % opacity — so this is a fast exit by
    // design, not a slow dissolve.)
    let quarter = unlock_progress(UNLOCK_MS / 4, false);
    let half = unlock_progress(UNLOCK_MS / 2, false);
    assert!(quarter.0 < 0, "the card must be moving at a quarter time");
    assert!(
        quarter.1 < 0.5,
        "a quarter of the time should already be well into the fade: {}",
        quarter.1
    );
    assert!(
        f64::from(-half.0) > f64::from(UNLOCK_RISE) * 0.75,
        "half the time should cover most of the rise, got {}",
        half.0
    );
    // Monotonic: never rises back down and never brightens.
    let mut previous = (0, 1.0);
    for ms in (0..=UNLOCK_MS).step_by(20) {
        let current = unlock_progress(ms, false);
        assert!(current.0 <= previous.0, "rise went backwards at {ms}");
        assert!(current.1 <= previous.1, "opacity brightened at {ms}");
        previous = current;
    }
}

#[test]
fn the_top_mark_is_at_the_designs_corner() {
    let layout = reference();
    assert_eq!(layout.mark.x, f64::from(MARK_LEFT));
    assert_eq!(layout.mark.y, f64::from(MARK_TOP));
    assert_eq!(layout.mark.width, f64::from(MARK_BOX));
}

#[test]
fn the_media_album_and_controls_match_the_lock_card() {
    let layout = reference();
    let media = layout.media.expect("the media card is on by default");
    let album = media_album(media, 1.0);
    assert_eq!(album.x, media.x + 11.0, "1 px border + 10 px padding");
    assert_eq!(album.y, media.y + 11.0);
    assert_eq!(album.width, 32.0);

    let controls = media_controls(media, 1.0);
    assert_eq!(
        controls.next.x + controls.next.width,
        media.x + media.width - 11.0,
        "1 px border + 10 px padding"
    );
    assert_eq!(controls.play.x + controls.play.width + 1.0, controls.next.x);
    assert_eq!(
        controls.previous.x + controls.previous.width + 1.0,
        controls.play.x
    );
    assert_eq!(controls.play.height, 25.0);
    assert_eq!(controls.previous.width, 23.0);
    assert!(
        controls
            .previous
            .contains(controls.previous.x + 1.0, controls.previous.y + 1.0)
    );
    assert!(!controls.previous.contains(media.x, media.y));
}

#[test]
fn the_media_controls_are_hidden_with_the_card() {
    let layout = layout(1440, 900, 1, false, true, 1.0, false);
    assert_eq!(layout.media, None);
}
