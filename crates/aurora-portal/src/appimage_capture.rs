//! One-shot capture for appd's filtered AppImage bus. The proxy, not the
//! client, supplies the launch identity. No host filename crosses the bus.
use super::*;
use std::sync::atomic::AtomicBool;
use zbus::zvariant::OwnedFd;

pub(super) struct Capture {
    pub picker: PathBuf,
    pub backend: ScreenshotBackend,
}

fn identity(pid: u32) -> Option<(String, String)> {
    let proc = PathBuf::from(format!("/proc/{pid}"));
    if fs::read_link(proc.join("exe")).ok()?
        != Path::new("/usr/bin/xdg-dbus-proxy").canonicalize().ok()?
    {
        return None;
    }
    let status = fs::read_to_string(proc.join("status")).ok()?;
    let parent = status
        .lines()
        .find_map(|line| line.strip_prefix("PPid:"))?
        .trim()
        .parse::<u32>()
        .ok()?;
    if fs::read_link(format!("/proc/{parent}/exe")).ok()?
        != env::current_exe()
            .ok()?
            .with_file_name("aurora-appd")
            .canonicalize()
            .ok()?
    {
        return None;
    }
    let vars = fs::read(proc.join("environ")).ok()?;
    let raw = vars
        .split(|&b| b == 0)
        .find_map(|v| v.strip_prefix(b"AURORA_CAPTURE_ID="))?;
    let id = AppId::parse(std::str::from_utf8(raw).ok()?).ok()?;
    let scope = aurora_appd::launch_scope(id.as_str(), parent);
    Some((id.as_str().to_owned(), scope))
}

static PENDING: AtomicBool = AtomicBool::new(false);
struct Pending;
impl Drop for Pending {
    fn drop(&mut self) {
        PENDING.store(false, Ordering::Release);
    }
}

#[zbus::interface(name = "org.aurora.AppImageScreenshot")]
impl Capture {
    async fn capture(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<OwnedFd> {
        let denied = || fdo::Error::AccessDenied("No screenshot permission".into());
        let pid = caller_pid(&header, connection).await.ok_or_else(denied)?;
        let (id, scope) = identity(pid).ok_or_else(denied)?;
        if PENDING.swap(true, Ordering::AcqRel) {
            return Err(denied());
        }
        let _pending = Pending;
        let mut prompt = Command::new(&self.picker)
            .arg("--confirm-screenshot")
            .arg(format!("--app={id}"))
            .env("AURORA_PERMISSION_SCOPE", &scope)
            .spawn()
            .map_err(|e| fdo::Error::Failed(e.to_string()))?;
        let start = std::time::Instant::now();
        loop {
            match prompt.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(None)
                    if start.elapsed() < Duration::from_secs(60)
                        && Path::new(&format!("/proc/{pid}")).exists() =>
                {
                    async_io::Timer::after(Duration::from_millis(50)).await;
                }
                _ => {
                    let _ = prompt.kill();
                    let _ = prompt.wait();
                    return Err(denied());
                }
            }
        }
        // Let the compositor process the picker disconnect before capturing.
        async_io::Timer::after(Duration::from_millis(100)).await;
        if caller_pid(&header, connection).await != Some(pid) || identity(pid) != Some((id, scope))
        {
            return Err(denied());
        }
        let path = self
            .backend
            .capture()
            .map_err(|e| fdo::Error::Failed(e.to_string()))?;
        let image = fs::File::open(&path);
        fs::remove_file(&path).map_err(|e| fdo::Error::Failed(e.to_string()))?;
        let image = image.map_err(|e| fdo::Error::Failed(e.to_string()))?;
        Ok(std::os::fd::OwnedFd::from(image).into())
    }
}
