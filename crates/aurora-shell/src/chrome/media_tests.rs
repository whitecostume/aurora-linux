use super::*;

#[test]
fn the_media_card_matches_the_design_metrics() {
    // The quick-settings pane at 1440×900: 402 px drawer, 16 px padding.
    let media = Region::new(16, 331, 370, MEDIA_H);
    assert_eq!(MEDIA_H, 54);
    assert_eq!(MEDIA_PAD, 9);
    assert_eq!(MEDIA_ALBUM, 34);
    let album = media_album(media);
    assert_eq!(album.x, media.x + 10.0, "1 px border + 9 px padding");
    assert_eq!(album.y, media.y + 10.0);
    assert_eq!(album.width, 34.0);
}

#[test]
fn the_empty_card_is_the_shell_states_strip() {
    let media = Region::new(16, 331, 370, MEDIA_EMPTY_H);
    assert_eq!(MEDIA_EMPTY_H, 52);
    assert_eq!(MEDIA_EMPTY_RADIUS, 10.0);
    let icon = media_empty_icon(media);
    assert_eq!(icon.x, media.x + 11.0, "1 px border + 10 px padding");
    assert_eq!(icon.y, media.y + 13.0);
    assert_eq!(icon.width, 26.0);
    assert_eq!(MEDIA_EMPTY_TEXT_X, 45, "11 + 26 + 8");
}

#[test]
fn the_transport_strip_ends_at_the_card_padding() {
    let media = Region::new(16, 331, 370, MEDIA_H);
    let [previous, play, next] = media_controls(media, 1.0);
    // 23 + 1 + 25 + 1 + 23 = 73 px wide, ending at border + padding.
    assert_eq!(next.x + next.width, media.x + media.width - 10.0);
    assert_eq!(play.x + play.width + 1.0, next.x);
    assert_eq!(previous.x + previous.width + 1.0, play.x);
    // The 25 px circle is vertically centred in the 54 px card.
    assert_eq!(play.y, media.y + (54.0 - 25.0) * 0.5);
    assert_eq!(play.height, 25.0);
    assert_eq!(previous.height, 23.0);
}
