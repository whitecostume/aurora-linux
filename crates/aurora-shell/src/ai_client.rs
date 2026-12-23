//! The shell's side of `aurora-ai.sock`.
//!
//! The service is a separate process: it owns the approval nonce, the audit
//! chain and the executor. The shell only sends a prompt, shows the returned
//! plan in the 520 px permission modal, and sends the nonce back after the user
//! clicks 允许并执行.
//!
//! Reading is a background thread so a slow planner or file search cannot
//! freeze the panel. Writes are one short JSON line from the main loop; the
//! socket buffer is far larger than any request the shell emits.

use std::{
    env,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use aurora_ai_proto::{AiRequest, AiResponse, SOCKET_NAME};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

/// What the reader thread reports to the shell.
pub enum Event {
    /// Boxed because a plan is much larger than the disconnect marker and the
    /// channel carries it between threads.
    Response(Box<AiResponse>),
    /// The service exited or closed the connection. The AI tab says so
    /// instead of silently dropping a prompt.
    Disconnected,
}

/// The request half of the connection.
pub struct Client {
    stream: Arc<Mutex<UnixStream>>,
}

impl Client {
    /// Connect, spawning the sibling `aurora-ai` if it is not running.
    ///
    /// Systemd starts the service in a real session; the spawn path is for a
    /// nested development session and for the headless tests, where there is
    /// no user manager.
    pub fn connect(report: Sender<Event>) -> Result<Self> {
        let path = socket_path()?;
        let stream = connect_or_spawn(&path)?;
        let reader = stream.try_clone().context("cloning the AI socket")?;
        thread::Builder::new()
            .name("aurora-ai-client".to_string())
            .spawn(move || {
                let reader = BufReader::new(reader);
                for line in reader.lines() {
                    match line {
                        Ok(line) if !line.trim().is_empty() => {
                            match serde_json::from_str::<AiResponse>(&line) {
                                Ok(response) => {
                                    if report.send(Event::Response(Box::new(response))).is_err() {
                                        return;
                                    }
                                }
                                Err(error) => eprintln!("aurora-ai: bad response: {error}"),
                            }
                        }
                        Ok(_) => {}
                        Err(error) => {
                            eprintln!("aurora-ai read failed: {error}");
                            break;
                        }
                    }
                }
                let _ = report.send(Event::Disconnected);
            })
            .context("starting the AI reader thread")?;
        Ok(Self {
            stream: Arc::new(Mutex::new(stream)),
        })
    }

    pub fn send(&self, request: &AiRequest) -> Result<()> {
        let mut stream = self
            .stream
            .lock()
            .map_err(|_| anyhow::anyhow!("AI socket lock poisoned"))?;
        serde_json::to_writer(&mut *stream, request).context("serializing an AI request")?;
        stream
            .write_all(b"\n")
            .context("terminating an AI request")?;
        stream.flush().context("flushing an AI request")
    }
}

fn socket_path() -> Result<PathBuf> {
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .context("XDG_RUNTIME_DIR is not set")?;
    Ok(runtime.join(SOCKET_NAME))
}

fn connect_or_spawn(path: &std::path::Path) -> Result<UnixStream> {
    if let Ok(stream) = UnixStream::connect(path) {
        return Ok(stream);
    }
    let program = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|directory| directory.join("aurora-ai")))
        .filter(|candidate| candidate.is_file())
        .unwrap_or_else(|| PathBuf::from("aurora-ai"));
    match Command::new(&program)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(_) => {}
        Err(error) => bail!(
            "AI service is not running and {} could not be started: {error}",
            program.display()
        ),
    }
    for _ in 0..100 {
        if let Ok(stream) = UnixStream::connect(path) {
            return Ok(stream);
        }
        thread::sleep(Duration::from_millis(20));
    }
    bail!("AI service did not create {}", path.display())
}
