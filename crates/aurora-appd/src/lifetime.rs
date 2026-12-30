//! One supervisor per sandbox payload. No proxies, network forwarders or
//! display servers may be started by this process: it waits for every child.

use std::{
    io,
    os::unix::process::ExitStatusExt,
    process::{Command, ExitStatus},
};

// This module also builds standalone for runtimes without the host libc ABI.
unsafe extern "C" {
    fn prctl(option: i32, ...) -> i32;
    fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
}

pub fn run(command: &mut Command) -> io::Result<ExitStatus> {
    const PR_SET_CHILD_SUBREAPER: i32 = 36;
    const ECHILD: i32 = 10;
    // SAFETY: Linux prctl takes four unsigned long arguments for this operation.
    if unsafe { prctl(PR_SET_CHILD_SUBREAPER, 1usize, 0usize, 0usize, 0usize) } < 0 {
        return Err(io::Error::last_os_error());
    }
    // Adopt double forks and setsid children before the launcher can exit.
    // Drain them even while the launcher is alive to avoid accumulating zombies.
    let launcher = command.spawn()?.id();
    let mut status = None;
    loop {
        let mut raw = 0;
        // SAFETY: raw is a writable int. This process exclusively owns the tree.
        let pid = unsafe { waitpid(-1, &mut raw, 0) };
        if pid > 0 {
            if pid as u32 == launcher && status.is_none() {
                status = Some(ExitStatus::from_raw(raw));
            }
            continue;
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ECHILD) {
            return status.ok_or(error);
        }
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

pub fn exit_code(status: ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or_default())
}
