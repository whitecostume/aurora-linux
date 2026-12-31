//! Private X11 support for the AppImage mount and network namespaces.

use std::{
    ffi::{CString, OsStr, OsString},
    fs, io,
    os::{
        fd::AsRawFd,
        unix::{fs::DirBuilderExt, net::UnixListener, process::CommandExt},
    },
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    time::Duration,
};

use anyhow::{Context, Result};
use tempfile::TempDir;

const SATELLITE: &str = "/usr/bin/xwayland-satellite";
const XWAYLAND: &str = "/usr/bin/Xwayland";
const SOCKET_DIR: &str = "/tmp/.X11-unix";
// Every AppImage launch has a fresh /tmp and a separate network namespace.
// The same number is safe even when several applications run concurrently.
const SOCKET_PATH: &str = "/tmp/.X11-unix/X0";
const CHECK_INTERVAL: Duration = Duration::from_millis(50);

pub fn payload_command(program: &OsStr, args: &[OsString]) -> Result<Command> {
    let mut payload = Command::new(program);
    payload.args(args);
    if program == aurora_appd::APPIMAGE_PAYLOAD {
        // execvp may interpret an invalid ELF as a shell script on ENOEXEC.
        // Use the known absolute mount path directly and keep spawn's error pipe.
        let words = std::iter::once(program)
            .chain(args.iter().map(OsString::as_os_str))
            .map(|arg| CString::new(arg.as_encoded_bytes()))
            .collect::<Result<Vec<_>, _>>()?;
        let mut argv = vec![0usize; words.len() + 1];
        // SAFETY: no allocations or locks after fork. The captured C strings
        // live through execv and the final pointer-sized slot stays null.
        unsafe {
            payload.pre_exec(move || {
                for (slot, word) in argv.iter_mut().zip(&words) {
                    *slot = word.as_ptr() as usize;
                }
                libc::execv(words[0].as_ptr(), argv.as_ptr().cast());
                Err(io::Error::last_os_error())
            });
        }
    }
    Ok(payload)
}

pub fn run(command: &[OsString]) -> Result<ExitStatus> {
    let (program, arguments) = command.split_first().context("no AppImage command")?;
    let mut payload = payload_command(program, arguments)?;

    if !Path::new(SATELLITE).is_file() || !Path::new(XWAYLAND).is_file() {
        return payload.status().context("starting the AppImage payload");
    }

    let (listener, mut server) = match PrivateX11::listen() {
        Ok(server) => server,
        Err(error) => {
            eprintln!("aurora-appd: private X11 unavailable: {error:#}");
            return payload.status().context("starting the AppImage payload");
        }
    };
    // Try only Unix sockets. In particular libxcb must not fall back to TCP
    // when the private X server has yet to start.
    payload.env("DISPLAY", "unix/:0");
    // Only the payload using this private X server needs Xlib compatibility.
    // The satellite, Xwayland and the outer sandbox supervisor stay untouched.
    if Path::new("/run/aurora-capture/x11-capture.so").is_file() {
        payload
            .env("LD_PRELOAD", "/run/aurora-capture/x11-capture.so")
            .env("AURORA_CAPTURE_IO", "/run/aurora-capture/capture-io.so");
    }
    let mut payload = payload.spawn().context("starting the AppImage payload")?;
    server.wait(listener, &mut payload)
}

struct PrivateX11 {
    satellite: Option<Child>,
    runtime: TempDir,
}

impl PrivateX11 {
    fn listen() -> Result<(UnixListener, Self)> {
        // Bind before launching the payload so even its first synchronous
        // X11 connection can wait in the kernel until Xwayland is ready.
        fs::DirBuilder::new()
            .mode(0o700)
            .create(SOCKET_DIR)
            .context("creating the private X11 socket directory")?;
        let runtime = tempfile::Builder::new()
            .prefix("aurora-x11-")
            .tempdir_in("/tmp")
            .context("creating the bridge's runtime directory")?;
        let listener = UnixListener::bind(SOCKET_PATH).context("binding the private X11 socket")?;
        Ok((
            listener,
            Self {
                satellite: None,
                runtime,
            },
        ))
    }

    fn wait(&mut self, listener: UnixListener, payload: &mut Child) -> Result<ExitStatus> {
        let mut descriptor = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            if let Some(status) = payload.try_wait()? {
                return Ok(status);
            }
            // SAFETY: `descriptor` points to one initialized pollfd and
            // its listener remains open until we leave this loop.
            let result =
                unsafe { libc::poll(&mut descriptor, 1, CHECK_INTERVAL.as_millis() as i32) };
            if result < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                eprintln!("aurora-appd: private X11 polling failed: {error}");
                break;
            }
            if result > 0 {
                match self.start(&listener) {
                    Ok(satellite) => self.satellite = Some(satellite),
                    Err(error) => eprintln!("aurora-appd: private X11 failed to start: {error:#}"),
                }
                break;
            }
        }
        // Only Xwayland should keep the listening socket once it starts. If
        // the helper failed, closing this copy also unblocks any queued peer.
        drop(listener);
        payload.wait().context("waiting for the AppImage payload")
    }

    fn start(&self, listener: &UnixListener) -> Result<Child> {
        let fd = listener.as_raw_fd();
        let mut command = Command::new(SATELLITE);
        command
            .args([":0", "-listenfd", &fd.to_string(), "-nolisten", "tcp"])
            // No GPU device is required for an X11 application to display
            // its window under the default AppImage policy.
            .args(["-glamor", "none"])
            .env("WAYLAND_DISPLAY", "/run/app/wayland-0")
            .env("XDG_RUNTIME_DIR", self.runtime.path())
            .env("PATH", "/usr/bin")
            .stdin(Stdio::null());
        // SAFETY: the hook runs only the async-signal-safe fcntl on the
        // descriptor we own and keep alive through spawn.
        unsafe {
            command.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        command.spawn().context("starting xwayland-satellite")
    }
}

impl Drop for PrivateX11 {
    fn drop(&mut self) {
        if let Some(child) = &mut self.satellite {
            let _ = child.kill();
            let _ = child.wait();
        }
        // Bubblewrap also reaps the X server and any remaining descendants
        // when the payload supervisor exits the launch's PID namespace.
    }
}
