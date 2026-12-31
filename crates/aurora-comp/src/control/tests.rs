use super::*;
use aurora_common::ipc::CONTROL_PROTOCOL_VERSION;

#[test]
fn partial_line_does_not_block_and_preserves_pipelined_request() {
    let (stream, mut writer) = UnixStream::pair().unwrap();
    stream.set_nonblocking(true).unwrap();
    let mut pending = Pending::new(stream, Instant::now() + TIMEOUT);

    writer
        .write_all(br#"{"kind":"hello","min_version":2,"max_"#)
        .unwrap();
    assert!(matches!(pending.read_line(), LineStatus::Incomplete));

    writer
        .write_all(
            format!("version\":{CONTROL_PROTOCOL_VERSION}}}\n{{\"kind\":\"snapshot\"}}\n")
                .as_bytes(),
        )
        .unwrap();
    let LineStatus::Line(first) = pending.read_line() else {
        panic!("expected hello line");
    };
    assert_eq!(
        parse_control_request(&first).unwrap(),
        ControlRequest::Hello {
            min_version: 2,
            max_version: CONTROL_PROTOCOL_VERSION,
        }
    );

    let LineStatus::Line(second) = pending.read_line() else {
        panic!("expected pipelined request line");
    };
    assert_eq!(
        parse_control_request(&second).unwrap(),
        ControlRequest::Snapshot
    );

    pending.bytes.resize(MAX_LINE, b' ');
    writer.write_all(b"x").unwrap();
    assert!(matches!(pending.read_line(), LineStatus::TooLong));
}
