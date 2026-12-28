//! Controller1 must not give the IME access to the desktop session bus.
//! No activation directories, inherited session configuration or TCP listeners.
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
};

pub struct Bus {
    pub socket: PathBuf,
    child: Child,
    _lock: File,
}

impl Bus {
    pub fn start() -> Result<Self> {
        let socket = aurora_appd::ime_bus_path()?;
        let runtime = socket.parent().context("missing IME runtime directory")?;
        let lock = File::create(runtime.join("aurora-ime.lock"))?;
        lock.try_lock().context("IME bus already running")?;
        // A prior SIGKILL or SIGTERM (which skips Drop) can leave a dead socket
        // file behind; dbus-daemon refuses to bind an existing Unix path.
        let _ = fs::remove_file(&socket);
        let mut config = tempfile::NamedTempFile::new_in(runtime)?;
        write!(
            config,
            r#"<busconfig>
          <listen>unix:path={}</listen><type>session</type><auth>EXTERNAL</auth>
          <policy context="default">
            <allow user="*"/>
            <allow own="org.fcitx.Fcitx5"/>
            <allow own_prefix="org.fcitx.Fcitx5"/>
            <allow own="org.kde.impanel"/>
            <allow send_destination="org.freedesktop.DBus"/>
            <allow send_interface="org.fcitx.Fcitx.Controller1"/>
            <allow send_interface="org.kde.impanel"/>
            <allow send_interface="org.kde.impanel2"/>
            <allow send_interface="org.kde.kimpanel.inputmethod"/>
            <allow send_requested_reply="true"/>
            <allow receive_sender="*"/>
          </policy>
        </busconfig>"#,
            socket.display()
        )?;
        let mut cmd = Command::new("/usr/bin/dbus-daemon");
        cmd.arg("--nofork")
            .arg("--print-address=1")
            .arg(format!("--config-file={}", config.path().display()))
            .stdout(Stdio::piped());
        crate::network_consent::child_lifetime(&mut cmd);
        let mut bus = Self {
            child: cmd.spawn()?,
            socket,
            _lock: lock,
        };
        let mut address = String::new();
        BufReader::new(bus.child.stdout.take().unwrap()).read_line(&mut address)?;
        ensure!(
            address.starts_with("unix:") && bus.socket.exists(),
            "IME bus failed to start"
        );
        Ok(bus)
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.socket);
    }
}
