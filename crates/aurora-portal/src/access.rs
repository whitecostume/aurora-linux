//! Camera access is granted by xdg-desktop-portal, which owns the permission
//! store and hands the approved caller a restricted PipeWire connection.

use std::{
    collections::HashMap,
    path::PathBuf,
    process::{Child, Command},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use aurora_appd::AppId;
use zbus::{
    Connection, fdo,
    message::Header,
    names::{BusName, OwnedUniqueName},
    zvariant::{OwnedObjectPath, OwnedValue},
};

pub struct AccessBackend {
    pub picker: PathBuf,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Access")]
impl AccessBackend {
    #[allow(clippy::too_many_arguments)]
    async fn access_dialog(
        &self,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        subtitle: String,
        body: String,
        options: HashMap<String, OwnedValue>,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<(u32, HashMap<String, OwnedValue>)> {
        // Only the frontend may supply an app identity or a request handle.
        let frontend = fdo::DBusProxy::new(connection)
            .await?
            .get_name_owner(
                BusName::from_static_str("org.freedesktop.portal.Desktop")
                    .expect("valid portal bus name"),
            )
            .await?;
        if header.sender() != Some(&*frontend) {
            return Err(fdo::Error::AccessDenied(
                "Expected the portal frontend".into(),
            ));
        }
        let _ = (parent_window, title, subtitle, body);
        if options
            .get("icon")
            .and_then(|value| <&str>::try_from(value).ok())
            != Some("camera-web-symbolic")
        {
            return Err(fdo::Error::NotSupported(
                "Unsupported access request".into(),
            ));
        }
        let app = AppId::parse(&app_id)
            .map_err(|_| fdo::Error::AccessDenied("Camera request has no app identity".into()))?;
        let closed = Arc::new(AtomicBool::new(false));
        let server = connection.object_server();
        let request = AccessRequest {
            closed: closed.clone(),
            frontend,
        };
        if !server.at(&handle, request).await? {
            return Err(fdo::Error::Failed("Camera request already exists".into()));
        }
        let result = self.camera(app.as_str(), &closed).await;
        server.remove::<AccessRequest, _>(&handle).await?;
        result.map(|response| (response, HashMap::new()))
    }
}

impl AccessBackend {
    async fn camera(&self, app: &str, closed: &AtomicBool) -> fdo::Result<u32> {
        let mut picker = Picker(
            Command::new(&self.picker)
                .args(["--confirm-camera", "--app", app])
                .spawn()
                .map_err(|error| {
                    fdo::Error::Failed(format!("Cannot open camera prompt: {error}"))
                })?,
        );
        while !closed.load(Ordering::Acquire) {
            match picker.0.try_wait() {
                Ok(Some(status)) => {
                    return match status.code() {
                        Some(0) => Ok(0),
                        Some(11) => Ok(1),
                        // The Camera portal remembers an explicit answer.
                        // A transport error leaves an unanswered request unset.
                        _ => Err(fdo::Error::Failed("Camera prompt dismissed".into())),
                    };
                }
                Ok(None) => async_io::Timer::after(Duration::from_millis(70)).await,
                Err(error) => return Err(fdo::Error::Failed(error.to_string())),
            };
        }
        Err(fdo::Error::Failed("Camera request closed".into()))
    }
}

pub(super) struct AccessRequest {
    pub(super) closed: Arc<AtomicBool>,
    pub(super) frontend: OwnedUniqueName,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl AccessRequest {
    fn close(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        if header.sender() != Some(&*self.frontend) {
            return Err(fdo::Error::AccessDenied(
                "Expected the portal frontend".into(),
            ));
        }
        self.closed.store(true, Ordering::Release);
        Ok(())
    }
}

struct Picker(Child);

impl Drop for Picker {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
