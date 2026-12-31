use super::*;
use aurora_common::theme::Theme;

fn dark() -> Theme {
    Theme::from(&aurora_common::settings::Settings::default())
}

#[test]
fn the_card_is_five_percent_lighter_than_the_window() {
    let theme = dark();
    let [r, g, b, a] = theme.card();
    assert_eq!(a, 255, "a card is opaque on the page canvas");
    for (card, window) in [
        (r, theme.surface[0]),
        (g, theme.surface[1]),
        (b, theme.surface[2]),
    ] {
        assert!(card > window, "the card is lighter than the window");
        assert!(
            card < window.saturating_add(20),
            "5 % of the text colour is a subtle step, not a new surface"
        );
    }
}

#[test]
fn a_switch_hit_region_is_wider_than_the_switch() {
    // The design's switch is 28×16; a 16 px target is not aimable with a
    // mouse, so the clickable row area adds 8 px on each side.
    let region = Painter::switch_region(400, 100);
    assert_eq!(region.width, SWITCH_W + 16);
    assert!(region.height >= 24);
    assert_eq!(region.x + region.width, 400 + 8);
}

#[test]
fn a_button_is_at_least_72px_and_caps_at_120px() {
    let mut text = TextRenderer::new();
    let short = button_width(&mut text, "OK");
    assert!(short >= BUTTON_MIN_W, "short button is {short}px");
    let long = button_width(&mut text, "Nach Updates suchen und installieren");
    assert!(long <= BUTTON_MAX_W, "long button is {long}px");
    assert_eq!(long, BUTTON_MAX_W, "a long label uses the 120px maximum");
    // A label between the two bounds grows rather than ellipsizing.
    let medium = button_width(&mut text, "Herunterladen");
    assert!((BUTTON_MIN_W..=BUTTON_MAX_W).contains(&medium));
}
