//! Per-installation capture for appd's filtered AppImage bus. The proxy, not the
//! client, supplies the launch identity. No host filename crosses the bus.
use super::*;
use aurora_appd::screenshot_grants as grants;
use aurora_common::settings::Settings;
use std::sync::atomic::AtomicBool;
use zbus::zvariant::OwnedFd;

pub(super) struct Capture {
    pub picker: PathBuf,
    pub backend: ScreenshotBackend,
}

use super::appimage_links::{Launch, identity};
impl Launch {
    fn authorized(&self) -> bool {
        grants::matches(&Settings::load(), &self.id, &self.generation)
            && grants::generation(&self.image).is_ok_and(|generation| generation == self.generation)
    }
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
        let launch = identity(pid).ok_or_else(denied)?;
        let id = &launch.id;
        if PENDING.swap(true, Ordering::AcqRel) {
            return Err(denied());
        }
        let _pending = Pending;
        let saved = launch.authorized();
        let remember = if saved {
            false
        } else {
            let mut prompt = Command::new(&self.picker)
                .arg("--confirm-screenshot")
                .arg(format!("--app={id}"))
                .env("AURORA_PERMISSION_SCOPE", &launch.scope)
                .spawn()
                .map_err(|e| fdo::Error::Failed(e.to_string()))?;
            let start = std::time::Instant::now();
            let always = loop {
                match prompt.try_wait() {
                    Ok(Some(status)) if status.success() => break false,
                    Ok(Some(status)) if status.code() == Some(10) => break true,
                    Ok(None)
                        if start.elapsed() < Duration::from_secs(60)
                            && Path::new(&format!("/proc/{pid}")).exists() =>
                    {
                        async_io::Timer::after(Duration::from_millis(50)).await;
                    }
                    _ => {
                        let _ = prompt.kill();
                        let _ = prompt.wait();
                        grants::audit(id, "deny");
                        return Err(denied());
                    }
                }
            };
            // Let the compositor process the picker disconnect before capturing.
            async_io::Timer::after(Duration::from_millis(100)).await;
            always
        };
        if caller_pid(&header, connection).await != Some(pid)
            || identity(pid).as_ref() != Some(&launch)
        {
            return Err(denied());
        }
        if remember {
            grants::set(id, &launch.image, &launch.generation, true)
                .map_err(|e| fdo::Error::Failed(e.to_string()))?;
        }
        if saved && !launch.authorized() {
            return Err(denied());
        }
        let path = self
            .backend
            .capture()
            .map_err(|e| fdo::Error::Failed(e.to_string()))?;
        let image = fs::File::open(&path);
        fs::remove_file(&path).map_err(|e| fdo::Error::Failed(e.to_string()))?;
        let image = image.map_err(|e| fdo::Error::Failed(e.to_string()))?;
        // A revocation during capture must also discard the in-flight image.
        if (saved || remember) && !launch.authorized() {
            return Err(denied());
        }
        grants::audit(
            id,
            if saved || remember {
                "capture"
            } else {
                "capture_once"
            },
        );
        Ok(std::os::fd::OwnedFd::from(image).into())
    }
}
