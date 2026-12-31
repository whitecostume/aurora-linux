use super::{DESKTOP_TRANSFER_MIME, clamp_floating_size, pick_drop_mime_from_list};

#[test]
fn pick_drop_mime_gates_desktop_transfer_to_opt_in_apps() {
    let desktop_offer = vec![
        "text/uri-list".to_string(),
        "text/plain".to_string(),
        DESKTOP_TRANSFER_MIME.to_string(),
    ];
    assert_eq!(
        pick_drop_mime_from_list(&desktop_offer, false),
        Some("text/uri-list")
    );
    assert_eq!(
        pick_drop_mime_from_list(&desktop_offer, true),
        Some(DESKTOP_TRANSFER_MIME)
    );
}

#[test]
fn clamp_floating_size_enforces_min_and_max_bounds() {
    assert_eq!(
        clamp_floating_size((448, 194), Some((420, 320)), Some((640, 480))),
        (448, 320)
    );
    assert_eq!(
        clamp_floating_size((300, 150), Some((420, 320)), Some((640, 480))),
        (420, 320)
    );
    assert_eq!(
        clamp_floating_size((800, 520), Some((420, 320)), Some((640, 480))),
        (640, 480)
    );
    assert_eq!(
        clamp_floating_size((300, 150), Some((420, 320)), None),
        (420, 320)
    );
    assert_eq!(
        clamp_floating_size((500, 400), Some((500, 400)), Some((300, 200))),
        (500, 400)
    );
}
