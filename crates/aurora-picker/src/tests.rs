use super::*;

#[test]
fn distinct_dialog_modes_do_not_share_file_picker_app_id() {
    let picker = app_id_for_mode(false, None);
    assert_eq!(picker, "org.aurora.Picker");
    assert_ne!(app_id_for_mode(false, Some(ConfirmMode::Network)), picker);
    assert_ne!(app_id_for_mode(false, Some(ConfirmMode::Camera)), picker);
    assert_ne!(app_id_for_mode(false, Some(ConfirmMode::Remote)), picker);
    assert_ne!(
        app_id_for_mode(false, Some(ConfirmMode::ScreenCast)),
        picker
    );
    assert_eq!(app_id_for_mode(true, None), "org.aurora.FontInstaller");
}
