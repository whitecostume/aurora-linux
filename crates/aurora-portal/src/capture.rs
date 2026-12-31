//! Shared authorization for the desktop frontend and appd's filtered buses.
//! Only the authenticated caller determines which installation owns a grant.
use super::*;
use aurora_appd::screenshot_grants as grants;
use aurora_common::settings::Settings;
use std::sync::atomic::AtomicBool;
use zbus::zvariant::OwnedFd;

pub(super) struct Capture {
    pub backend: ScreenshotBackend,
}

use super::appimage_links::{Launch, identity};
impl Launch {
    fn authorized(&self) -> bool {
        grants::matches_installation(&Settings::load(), &self.id, &self.image, &self.generation)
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
        self.request(connection, header, false).await
    }

    async fn capture_selection(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<OwnedFd> {
        self.request(connection, header, true).await
    }
}

impl Capture {
    async fn request(
        &self,
        connection: &zbus::Connection,
        header: Header<'_>,
        selection: bool,
    ) -> fdo::Result<OwnedFd> {
        let denied = || fdo::Error::AccessDenied("No screenshot permission".into());
        let pid = caller_pid(&header, connection).await.ok_or_else(denied)?;
        let launch = identity(pid).ok_or_else(denied)?;
        let path = self
            .backend
            .capture_for(&launch, pid, connection, Source::Proxy(&header))
            .await?;
        let image = fs::File::open(&path);
        fs::remove_file(&path).map_err(|e| fdo::Error::Failed(e.to_string()))?;
        let image = image.map_err(|e| fdo::Error::Failed(e.to_string()))?;
        if selection && let Some(appd_pid) = launch.appd_pid {
            // Authorize placement only after a successful capture and recheck.
            let _ = control_call(
                &self.backend.control,
                &ControlRequest::SelectionWindow { appd_pid },
                Duration::from_millis(500),
            );
        }
        Ok(std::os::fd::OwnedFd::from(image).into())
    }
}

impl Launch {
    fn current(&self, pid: u32) -> bool {
        (self.appd_pid.is_none() || identity(pid).as_ref() == Some(self))
            && grants::generation(&self.image).is_ok_and(|g| g == self.generation)
    }
}

enum Source<'a> {
    Proxy(&'a Header<'a>),
    Desktop(&'a OwnedObjectPath),
}

// Preserve the wire name used by existing AppImages. Both protocols share the
// same pending guard, permission dialog, generation checks and audit stream.
impl ScreenshotBackend {
    async fn capture_for(
        &self,
        launch: &Launch,
        pid: u32,
        connection: &zbus::Connection,
        source: Source<'_>,
    ) -> fdo::Result<PathBuf> {
        let denied = || fdo::Error::AccessDenied("No screenshot permission".into());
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
        let current_pid = match source {
            Source::Desktop(handle) => appimage_links::request_pid(connection, handle).await.ok(),
            Source::Proxy(header) => caller_pid(header, connection).await,
        };
        if current_pid != Some(pid) || !launch.current(pid) {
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
            .capture()
            .map_err(|e| fdo::Error::Failed(e.to_string()))?;
        if !launch.current(pid) || ((saved || remember) && !launch.authorized()) {
            let _ = fs::remove_file(&path);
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
        Ok(path)
    }

    // The frontend supplies the verified Flatpak ID. For AppImages, only
    // appd's host proxy can supply the identity, never a desktop-file string.
    pub(super) async fn desktop_request(
        &self,
        conn: &zbus::Connection,
        handle: &OwnedObjectPath,
        app_id: &str,
    ) -> Result<String> {
        let pid = appimage_links::request_pid(conn, handle).await.ok();
        let proxy = pid.and_then(identity);
        let appimage = proxy.is_some();
        let launch = match proxy {
            Some(launch) => Some(launch),
            None => flatpak_launch(pid, app_id)?,
        };
        let Some(launch) = launch else {
            // Preserve the existing verified desktop frontend path for host clients.
            return Ok(format!("file://{}", self.capture()?.display()));
        };
        let path = self
            .capture_for(
                &launch,
                pid.context("missing screenshot caller")?,
                conn,
                Source::Desktop(handle),
            )
            .await?;
        if !appimage {
            return Ok(format!("file://{}", path.display()));
        }
        let id = launch.id.as_str();
        let name = match self.docs.as_ref().map(|d| d.binding(id)) {
            Some(docs::Binding::Current) => self.docs.as_ref().unwrap().share_readonly(id, &path),
            Some(docs::Binding::Stale) => Err(anyhow::anyhow!("stale AppImage document mount")),
            _ => copy_readonly_drop_into_appspace(&launch.id, &path),
        };
        fs::remove_file(path)?;
        Ok(format!(
            "file:///app/home/portal/{}",
            encode_uri_component(&name?)
        ))
    }
}

// Validate the deployment that is actually mounted for this caller. An older
// running instance must not inherit approval for the newly installed version.
fn flatpak_launch(pid: Option<u32>, app_id: &str) -> Result<Option<Launch>> {
    let Some(pid) = pid else {
        if AppId::parse(app_id)
            .ok()
            .and_then(|id| aurora_appd::capture_compat::installed(&id, Default::default()))
            .is_some()
        {
            bail!("missing Flatpak screenshot caller");
        }
        return Ok(None);
    };
    let info_path = format!("/proc/{pid}/root/.flatpak-info");
    let info = match fs::read_to_string(info_path) {
        Ok(info) => info,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let id = AppId::parse(app_id)?;
    let entries = aurora_apps::flatpak::parse_ini(&info);
    let value = |group: &str, key: &str| {
        entries
            .iter()
            .find(|(g, _)| g == group)?
            .1
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    if value("Application", "name") != Some(app_id) {
        bail!("mismatched Flatpak screenshot identity");
    }
    let app_path = Path::new(value("Instance", "app-path").context("missing Flatpak app path")?);
    let target = aurora_appd::FlatpakTarget {
        arch: value("Instance", "arch"),
        branch: value("Instance", "branch"),
        ..Default::default()
    };
    let image = [true, false]
        .into_iter()
        .find_map(|user| {
            let path = aurora_appd::capture_compat::installed(
                &id,
                aurora_appd::FlatpakTarget {
                    user,
                    system: !user,
                    ..target
                },
            )?;
            (path.parent()?.join("files").canonicalize().ok()? == app_path).then_some(path)
        })
        .context("screenshot caller deployment changed")?;
    let generation = grants::generation(&image)?;
    let scope = fs::read_to_string(format!("/proc/{pid}/cgroup"))
        .ok()
        .and_then(|text| {
            text.lines()
                .flat_map(|line| line.split('/'))
                .find(|v| parse_app_id_from_scope(v).is_some())
                .map(str::to_owned)
        })
        .unwrap_or_default();
    Ok(Some(Launch {
        id,
        scope,
        image,
        generation,
        appd_pid: None,
    }))
}
