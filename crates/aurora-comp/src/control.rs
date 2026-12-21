//! Incremental framing for the single-request control protocol.
//! A client that has connected but not written its newline must never delay
//! input, rendering, another control client or the IME watchdog.
use super::*;

const MAX_CLIENTS: usize = 64;
const MAX_LINE: usize = 64 * 1024;
const ACCEPT_BUDGET: usize = 16;
const TIMEOUT: Duration = Duration::from_millis(100);

pub(super) struct Pending {
    stream: UnixStream,
    bytes: Vec<u8>,
    pub(super) expires: Instant,
}

impl Pending {
    fn read_line(&mut self) -> std::io::Result<Option<ControlRequest>> {
        use std::io::{Error, ErrorKind};
        let mut chunk = [0; 4096];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(n) => {
                    let end = chunk[..n].iter().position(|b| *b == b'\n');
                    let data = &chunk[..end.unwrap_or(n)];
                    if self.bytes.len() + data.len() > MAX_LINE {
                        return Err(ErrorKind::InvalidData.into());
                    }
                    self.bytes.extend_from_slice(data);
                    if end.is_some() {
                        return serde_json::from_slice(&self.bytes)
                            .map(Some)
                            .map_err(Error::other);
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(None),
                Err(e) => return Err(e),
            }
        }
    }
}

impl App {
    pub(super) fn poll_control(&mut self) {
        self.advance_barriers(false);
        self.poll_ime();
        self.live_perf
            .poll(&self.layout, self.locked, self.perf_osd.is_some());
        for _ in 0..ACCEPT_BUDGET {
            let (stream, _) = match self.control_listener.accept() {
                Ok(connection) => connection,
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(err) => {
                    warn!(%err, "control accept failed");
                    break;
                }
            };
            if self.control_pending.len() >= MAX_CLIENTS || stream.set_nonblocking(true).is_err() {
                continue;
            }
            if let Some(scope) = sandboxed_peer(&stream) {
                warn!(scope, "refusing a sandboxed client on the control socket");
                continue;
            }
            if let Some(peers) = &self.ipc_wake
                && peers.register(&stream).is_err()
            {
                continue;
            }
            self.control_pending.push(Pending {
                stream,
                bytes: Vec::new(),
                expires: Instant::now() + TIMEOUT,
            });
        }

        let now = Instant::now();
        let mut pending = std::mem::take(&mut self.control_pending);
        for mut peer in pending.drain(..) {
            match peer.read_line() {
                Ok(Some(request)) => self.handle_control_request(request, peer.stream),
                Ok(None) if now < peer.expires => self.control_pending.push(peer),
                Ok(None) => respond_control(&mut peer.stream, false, "request timed out"),
                Err(_) => respond_control(&mut peer.stream, false, "invalid request"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_line_does_not_block_and_only_the_first_request_is_used() {
        let (stream, mut writer) = UnixStream::pair().unwrap();
        stream.set_nonblocking(true).unwrap();
        let mut pending = Pending {
            stream,
            bytes: Vec::new(),
            expires: Instant::now() + TIMEOUT,
        };
        writer.write_all(br#"{"kind":"snap"#).unwrap();
        assert!(pending.read_line().unwrap().is_none());
        writer.write_all(b"shot\"}\ninvalid\n").unwrap();
        assert_eq!(pending.read_line().unwrap().unwrap().kind, "snapshot");
        pending.bytes.resize(MAX_LINE, b' ');
        writer.write_all(b"x").unwrap();
        assert!(pending.read_line().is_err());
    }
}
