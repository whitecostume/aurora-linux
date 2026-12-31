use super::*;
#[test]
fn original_sender_is_the_frontend_request_owner_not_the_token() {
    assert_eq!(
        request_sender("/org/freedesktop/portal/desktop/request/1_72/upload_1").as_deref(),
        Some(":1.72")
    );
    for suffix in ["1_7/", "one_2/id", "1_7/id/extra", "1_7_3/id", "1_7"] {
        assert!(
            request_sender(&format!("/org/freedesktop/portal/desktop/request/{suffix}")).is_none()
        );
    }
}
