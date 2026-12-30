//! Retry a failed Chromium startup inside the original AppImage sandbox.

use std::{
    ffi::{OsStr, OsString},
    io::{self, Read, Write},
    process::ExitStatus,
    time::{Duration, Instant},
};

use anyhow::Result;
use aurora_appd::APPIMAGE_PAYLOAD;

use crate::{appimage_x11::payload_command, lifetime};

const STARTUP: Duration = Duration::from_secs(30);
const FATAL: &[u8] = b"GPU process isn't usable. Goodbye.";

pub fn supervise(program: &OsStr, args: &[OsString]) -> Result<ExitStatus> {
    let mut payload = payload_command(program, args)?;
    // Only replay plain desktop launches. Files, URLs and explicit platform
    // choices may have side effects or intentionally select a different path.
    if program != APPIMAGE_PAYLOAD
        || args
            .first()
            .is_none_or(|arg| arg != "--appimage-extract-and-run")
        || !args[1..].iter().all(|arg| arg == "--no-sandbox")
        || std::env::var_os("DISPLAY").as_deref() != Some(OsStr::new("unix/:0"))
    {
        return Ok(lifetime::run(&mut payload)?);
    }

    let (reader, writer) = io::pipe()?;
    payload.stderr(writer);
    let start = Instant::now();
    let monitor =
        std::thread::Builder::new().spawn(move || forward_stderr(reader, io::stderr()))?;
    let status = lifetime::run(&mut payload);
    drop(payload);
    let status = status?;
    let fatal = monitor.join().unwrap_or(false);
    if status.success() || !fatal || start.elapsed() > STARTUP {
        return Ok(status);
    }

    eprintln!("aurora-appd: GPU startup failed, retrying once on private XWayland");
    let mut retry = args.to_vec();
    retry.extend([
        "--ozone-platform=x11".into(),
        "--disable-gpu".into(),
        "--disable-accelerated-video-decode".into(),
        "--disable-accelerated-video-encode".into(),
    ]);
    Ok(lifetime::run(&mut payload_command(program, &retry)?)?)
}

// Bound memory even for binary or unterminated output. Preserve the overlap
// across reads so a split diagnostic is recognized without recording logs.
fn forward_stderr(mut reader: impl Read, mut output: impl Write) -> bool {
    let mut buffer = [0u8; 8192];
    let mut kept = 0;
    let mut fatal = false;
    loop {
        let count = match reader.read(&mut buffer[kept..]) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let end = kept + count;
        let _ = output.write_all(&buffer[kept..end]);
        if !fatal {
            fatal = buffer[..end].windows(FATAL.len()).any(|part| part == FATAL);
        }
        kept = end.min(FATAL.len() - 1);
        buffer.copy_within(end - kept..end, 0);
    }
    fatal
}

#[cfg(test)]
mod tests {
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
}
