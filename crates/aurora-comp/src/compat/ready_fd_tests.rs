use super::signal_ready_fd_to;
use std::{io::Read, os::fd::FromRawFd};

#[test]
fn ready_fd_writes_ready_line_and_closes() {
    let mut fds = [0 as libc::c_int; 2];
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    signal_ready_fd_to(fds[1]);
    let mut reader = unsafe { std::fs::File::from_raw_fd(fds[0]) };
    let mut out = String::new();
    reader.read_to_string(&mut out).unwrap();
    assert_eq!(out, "READY=1\n");
}
