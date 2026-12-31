use super::*;
#[test]
fn round_trip() {
    for enc in ENCODINGS {
        let text = if enc == Encoding::Gbk {
            "中文\r\n"
        } else {
            "中文🙂\r\n"
        };
        let bytes = enc.encode(text).unwrap();
        assert_eq!(Encoding::detect(&bytes), enc);
        assert_eq!(enc.decode(&bytes).unwrap(), text)
    }
}
#[test]
fn rejects_loss() {
    assert!(Encoding::Gbk.encode("🙂").is_err());
    assert!(Encoding::Le.decode(&[0, 216]).is_err());
    assert!(Encoding::Utf8.decode(&[0xff]).is_err())
}
