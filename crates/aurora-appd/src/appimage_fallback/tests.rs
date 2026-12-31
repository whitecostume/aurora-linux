use super::*;

#[test]
fn forwards_split_fatal_and_ignores_recoverable_gpu_exits() {
    let mut log = vec![0xff; 8190];
    log.extend_from_slice(FATAL);
    let mut output = Vec::new();
    assert!(forward_stderr(log.as_slice(), &mut output));
    assert_eq!(output, log);
    assert!(!forward_stderr(
        &b"GPU process exited unexpectedly: exit_code=139"[..],
        io::sink()
    ));
}
