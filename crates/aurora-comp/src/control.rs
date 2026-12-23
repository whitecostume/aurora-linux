//! Incremental framing, version negotiation and dispatch for `aurora-control.sock`.
//!
//! A client that has connected but not written its newline must never delay
//! input, rendering, another control client or the IME watchdog. Each
//! connection negotiates the protocol version via `hello` before submitting
//! one typed [`ControlRequest`].
use aurora_common::ipc::{
    ControlErrorCode, ControlRequest, ControlResponse, negotiate_control_version,
    parse_control_request,
};

use super::*;

const MAX_CLIENTS: usize = 64;
const MAX_LINE: usize = 64 * 1024;
const ACCEPT_BUDGET: usize = 16;
const TIMEOUT: Duration = Duration::from_millis(100);

pub(super) struct Pending {
    stream: UnixStream,
    bytes: Vec<u8>,
    negotiated_version: Option<u32>,
    pub(super) expires: Instant,
}

enum LineStatus {
    Incomplete,
    Line(Vec<u8>),
    Closed,
    TooLong,
    Io,
}

impl Pending {
    fn new(stream: UnixStream, expires: Instant) -> Self {
        Self {
            stream,
            bytes: Vec::new(),
            negotiated_version: None,
            expires,
        }
    }

    fn take_buffered_line(&mut self) -> Option<Vec<u8>> {
        let end = self.bytes.iter().position(|b| *b == b'\n')?;
        let line = self.bytes[..end].to_vec();
        self.bytes.drain(..=end);
        Some(line)
    }

    fn read_line(&mut self) -> LineStatus {
        use std::io::ErrorKind;
        if let Some(line) = self.take_buffered_line() {
            return LineStatus::Line(line);
        }
        let mut chunk = [0; 4096];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => return LineStatus::Closed,
                Ok(n) => {
                    let existing = self.bytes.len();
                    let end = chunk[..n].iter().position(|b| *b == b'\n');
                    let line_len = existing + end.unwrap_or(n);
                    if line_len > MAX_LINE {
                        return LineStatus::TooLong;
                    }
                    self.bytes.extend_from_slice(&chunk[..n]);
                    if let Some(line) = self.take_buffered_line() {
                        return LineStatus::Line(line);
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => return LineStatus::Incomplete,
                Err(_) => return LineStatus::Io,
            }
        }
    }
}

pub(super) fn write_control_response(stream: &mut UnixStream, response: &ControlResponse) {
    if let Ok(mut bytes) = serde_json::to_vec(response) {
        bytes.push(b'\n');
        let _ = stream.write_all(&bytes);
        let _ = stream.flush();
    }
}

pub(super) fn respond_control_ok(stream: &mut UnixStream) {
    write_control_response(stream, &ControlResponse::ok());
}

pub(super) fn respond_control_data(stream: &mut UnixStream, data: &str) {
    write_control_response(stream, &ControlResponse::ok_data(data));
}

pub(super) fn respond_control_err(stream: &mut UnixStream, code: ControlErrorCode, error: &str) {
    write_control_response(stream, &ControlResponse::err(code, error));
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
            self.control_pending
                .push(Pending::new(stream, Instant::now() + TIMEOUT));
        }

        let now = Instant::now();
        let mut pending = std::mem::take(&mut self.control_pending);
        for mut peer in pending.drain(..) {
            self.drive_control_peer(&mut peer, now);
        }
    }

    fn drive_control_peer(&mut self, peer: &mut Pending, now: Instant) {
        loop {
            match peer.read_line() {
                LineStatus::Line(line) => {
                    let request = match parse_control_request(&line) {
                        Ok(request) => request,
                        Err((code, message)) => {
                            respond_control_err(&mut peer.stream, code, &message);
                            return;
                        }
                    };
                    if peer.negotiated_version.is_none() {
                        match request {
                            ControlRequest::Hello {
                                min_version,
                                max_version,
                            } => match negotiate_control_version(min_version, max_version) {
                                Ok(version) => {
                                    write_control_response(
                                        &mut peer.stream,
                                        &ControlResponse::ok_hello(version),
                                    );
                                    peer.negotiated_version = Some(version);
                                    peer.expires = Instant::now() + TIMEOUT;
                                    // Continue the loop so a client that
                                    // pipelined `hello\nrequest\n` is served
                                    // without waiting for another poll tick.
                                    continue;
                                }
                                Err(message) => {
                                    respond_control_err(
                                        &mut peer.stream,
                                        ControlErrorCode::IncompatibleVersion,
                                        &message,
                                    );
                                    return;
                                }
                            },
                            _ => {
                                respond_control_err(
                                    &mut peer.stream,
                                    ControlErrorCode::HandshakeRequired,
                                    "version negotiation required: send hello first",
                                );
                                return;
                            }
                        }
                    }

                    if matches!(request, ControlRequest::Hello { .. }) {
                        respond_control_err(
                            &mut peer.stream,
                            ControlErrorCode::MalformedRequest,
                            "handshake already completed",
                        );
                        return;
                    }

                    let stream = match peer.stream.try_clone() {
                        Ok(stream) => stream,
                        Err(_) => return,
                    };
                    self.handle_control_request(request, stream);
                    return;
                }
                LineStatus::Incomplete => {
                    if now < peer.expires {
                        if let Ok(stream) = peer.stream.try_clone() {
                            self.control_pending.push(Pending {
                                stream,
                                bytes: std::mem::take(&mut peer.bytes),
                                negotiated_version: peer.negotiated_version,
                                expires: peer.expires,
                            });
                        }
                    } else {
                        respond_control_err(
                            &mut peer.stream,
                            ControlErrorCode::Timeout,
                            "request timed out",
                        );
                    }
                    return;
                }
                LineStatus::TooLong => {
                    respond_control_err(
                        &mut peer.stream,
                        ControlErrorCode::MalformedRequest,
                        "request exceeds maximum line length",
                    );
                    return;
                }
                LineStatus::Closed | LineStatus::Io => return,
            }
        }
    }

    /// Dispatch one typed control request after version negotiation.
    ///
    /// The socket is 0600 and lives in the session runtime dir, so it carries
    /// the same trust as the compositor's own configuration: display changes,
    /// screenshots and their errors.
    fn handle_control_request(&mut self, request: ControlRequest, mut stream: UnixStream) {
        // Synthetic input is only for the portal. The socket path itself is
        // not a capability: any same-user process can guess it.
        if request.is_input() && !control_input_allowed(&stream) {
            warn!(
                kind = request.kind(),
                "refusing input injection from an untrusted control client"
            );
            respond_control_err(
                &mut stream,
                ControlErrorCode::PermissionDenied,
                "permission denied",
            );
            return;
        }
        if request.is_input() && self.locked {
            // Synthetic input must not be able to type into the lock screen.
            respond_control_err(
                &mut stream,
                ControlErrorCode::SessionLocked,
                "session locked",
            );
            return;
        }
        // A sample must not wake an idle desktop or create its own first frame.
        if let ControlRequest::PerfSample { duration_ms } = request {
            self.live_perf.start(
                stream,
                duration_ms,
                self.locked,
                self.window_texture_cache.stats,
            );
            return;
        }
        self.note_scene_change();
        match request {
            ControlRequest::Hello { .. } | ControlRequest::PerfSample { .. } => unreachable!(),
            // The compositor's view of the desktop, for the shell and for
            // tests that need to assert what the taskbar will show.
            ControlRequest::Snapshot => {
                let data = serde_json::to_string(&self.shell_snapshot()).unwrap_or_default();
                respond_control_data(&mut stream, &data);
            }
            ControlRequest::Screenshot { path } => {
                if path.is_empty() {
                    respond_control_err(
                        &mut stream,
                        ControlErrorCode::InvalidArgument,
                        "missing path",
                    );
                    return;
                }
                if self.locked {
                    // A locked session must not be captured, not even through
                    // the trusted control socket.
                    respond_control_err(
                        &mut stream,
                        ControlErrorCode::SessionLocked,
                        "session locked",
                    );
                    return;
                }
                if !control_screenshot_allowed(&stream) {
                    respond_control_err(
                        &mut stream,
                        ControlErrorCode::PermissionDenied,
                        "permission denied",
                    );
                    return;
                }
                if self.pending_screenshot.is_some() {
                    respond_control_err(&mut stream, ControlErrorCode::Busy, "busy");
                    return;
                }
                info!(path = %path, "screenshot requested");
                self.pending_screenshot = Some((PathBuf::from(path), stream));
            }
            ControlRequest::DisplayList => {
                let outputs = self.output_infos();
                match serde_json::to_string(&outputs) {
                    Ok(data) => respond_control_data(&mut stream, &data),
                    Err(err) => respond_control_err(
                        &mut stream,
                        ControlErrorCode::Internal,
                        &format!("{err}"),
                    ),
                }
            }
            ControlRequest::DisplayScale { output, scale } => {
                match self.apply_output_scale(&output, scale) {
                    Ok(()) => respond_control_ok(&mut stream),
                    Err(err) => respond_control_err(
                        &mut stream,
                        ControlErrorCode::InvalidArgument,
                        &format!("{err:#}"),
                    ),
                }
            }
            ControlRequest::DisplayMode {
                output,
                width,
                height,
            } => match self.apply_output_mode(&output, width, height) {
                Ok(()) => respond_control_ok(&mut stream),
                Err(err) => respond_control_err(
                    &mut stream,
                    ControlErrorCode::InvalidArgument,
                    &format!("{err:#}"),
                ),
            },
            ControlRequest::DisplayAttach { spec } => {
                // Runtime attach, used by DRM hotplug and by tests that need a
                // second output without restarting.
                let Some(parts) = output::parse_output_spec(&spec) else {
                    respond_control_err(
                        &mut stream,
                        ControlErrorCode::InvalidArgument,
                        "spec must be WxH[+X+Y][@SCALE][~HZ]",
                    );
                    return;
                };
                let name = (self.layout.outputs.len()..)
                    .map(|index| format!("Aurora-virtual-{index}"))
                    .find(|name| {
                        self.layout
                            .outputs
                            .iter()
                            .all(|output| output.name != *name)
                    })
                    .expect("available virtual output name");
                let spec = OutputSpec {
                    name,
                    size: parts.size,
                    mode_size: parts.size.to_physical_precise_round(parts.scale),
                    position: parts.position,
                    scale: parts.scale,
                    refresh_mhz: parts.refresh_mhz.unwrap_or(60_000),
                    physical_mm: Size::from((344, 194)),
                    make: "Aurora".to_string(),
                    model: "Aurora Virtual Output".to_string(),
                    subpixel: Subpixel::Unknown,
                };
                match self.attach_output(&spec, true) {
                    Ok(index) => {
                        respond_control_data(&mut stream, &format!("{{\"index\":{index}}}"))
                    }
                    Err(err) => respond_control_err(
                        &mut stream,
                        ControlErrorCode::Internal,
                        &format!("{err:#}"),
                    ),
                }
            }
            ControlRequest::DisplayDetach { output } => match self.detach_output(&output) {
                Ok(()) => respond_control_ok(&mut stream),
                Err(err) => respond_control_err(
                    &mut stream,
                    ControlErrorCode::InvalidArgument,
                    &format!("{err:#}"),
                ),
            },
            ControlRequest::DisplayPosition { output, x, y } => {
                match self.apply_output_position(&output, x, y) {
                    Ok(()) => respond_control_ok(&mut stream),
                    Err(err) => respond_control_err(
                        &mut stream,
                        ControlErrorCode::InvalidArgument,
                        &format!("{err:#}"),
                    ),
                }
            }
            ControlRequest::InputKey { keycode, pressed } => {
                // RemoteDesktop carries evdev codes; the XKB keycode is +8.
                let keycode = Keycode::from(keycode.saturating_add(8));
                let state = if pressed {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                };
                let raw: u32 = keycode.into();
                info!(keycode = raw, pressed, "injecting remote key");
                self.handle_key_event(keycode, state);
                respond_control_ok(&mut stream);
            }
            ControlRequest::InputPointerMotion { delta_x, delta_y } => {
                let mut location = self.pointer_location;
                location.x = (location.x + delta_x).clamp(0.0, self.output_size().w as f64);
                location.y = (location.y + delta_y).clamp(0.0, self.output_size().h as f64);
                let time = self.now_ms();
                self.on_pointer_motion(location, time);
                respond_control_ok(&mut stream);
            }
            ControlRequest::InputPointerButton { button, pressed } => {
                let state = if pressed {
                    ButtonState::Pressed
                } else {
                    ButtonState::Released
                };
                let time = self.now_ms();
                self.on_pointer_button(button, state, time);
                respond_control_ok(&mut stream);
            }
            ControlRequest::InputPointerAxis { delta_x, delta_y } => {
                let time = self.now_ms();
                self.inject_pointer_axis(delta_x, delta_y, time);
                respond_control_ok(&mut stream);
            }
            ControlRequest::PointerApply {
                speed,
                acceleration,
            } => {
                // The settings window applies the slider through this instead
                // of waiting for its file to be read, so a drag is felt on the
                // next motion. Only the fields present are changed, which
                // lets "speed only" keep the current profile.
                if let Some(speed) = speed {
                    self.settings.pointer.speed = speed;
                }
                if let Some(acceleration) = acceleration {
                    self.settings.pointer.acceleration = acceleration;
                }
                self.apply_pointer_settings();
                let devices = self
                    .drm
                    .borrow()
                    .as_ref()
                    .map(|runtime| runtime.pointer_device_names().len())
                    .unwrap_or(0);
                respond_control_data(
                    &mut stream,
                    &format!(
                        "{{\"speed\":{},\"acceleration\":{},\"devices\":{devices}}}",
                        self.settings.pointer.clamped_speed(),
                        self.settings.pointer.acceleration
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
}
