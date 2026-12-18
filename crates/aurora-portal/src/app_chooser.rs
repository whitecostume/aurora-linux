//! The portal frontend owns handler resolution and launches the chosen app.
//! This backend returns only an ID from the frontend's candidate list.
use std::{
    collections::HashMap,
    io::Read,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use zbus::{
    Connection, fdo,
    message::Header,
    names::{BusName, OwnedUniqueName},
    zvariant::{OwnedObjectPath, OwnedValue, Str},
};

use crate::access::AccessRequest;

type Choices = Arc<Mutex<Vec<String>>>;

pub struct AppChooser {
    pub files: PathBuf,
    pub requests: Mutex<HashMap<OwnedObjectPath, Choices>>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.AppChooser")]
impl AppChooser {
    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }

    #[allow(clippy::too_many_arguments)]
    async fn choose_application(
        &self,
        handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        choices: Vec<String>,
        options: HashMap<String, OwnedValue>,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<(u32, HashMap<String, OwnedValue>)> {
        let frontend = frontend_owner(connection, &header).await?;
        let choices = Arc::new(Mutex::new(valid_choices(choices)));
        let closed = Arc::new(AtomicBool::new(false));
        let server = connection.object_server();
        if !server
            .at(
                &handle,
                AccessRequest {
                    closed: closed.clone(),
                    frontend,
                },
            )
            .await?
        {
            return Err(fdo::Error::Failed(
                "App choice request already exists".into(),
            ));
        }
        self.requests
            .lock()
            .unwrap()
            .insert(handle.clone(), choices.clone());
        let picked = self.pick(&choices, &options, &closed).await;
        self.requests.lock().unwrap().remove(&handle);
        server.remove::<AccessRequest, _>(&handle).await?;
        Ok(match picked? {
            Some(choice) => (
                0,
                HashMap::from([("choice".into(), OwnedValue::from(Str::from(choice)))]),
            ),
            None => (1, HashMap::new()),
        })
    }

    async fn update_choices(
        &self,
        handle: OwnedObjectPath,
        choices: Vec<String>,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        frontend_owner(connection, &header).await?;
        if let Some(current) = self.requests.lock().unwrap().get(&handle) {
            *current.lock().unwrap() = valid_choices(choices);
        }
        Ok(())
    }
}

pub(super) async fn frontend_owner(
    connection: &Connection,
    header: &Header<'_>,
) -> fdo::Result<OwnedUniqueName> {
    let frontend = fdo::DBusProxy::new(connection)
        .await?
        .get_name_owner(
            BusName::from_static_str("org.freedesktop.portal.Desktop").expect("portal bus name"),
        )
        .await?;
    if header.sender() != Some(&*frontend) {
        return Err(fdo::Error::AccessDenied(
            "Expected the portal frontend".into(),
        ));
    }
    Ok(frontend)
}

fn valid_choices(choices: Vec<String>) -> Vec<String> {
    choices
        .into_iter()
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 255
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        })
        .take(256)
        .collect()
}

impl AppChooser {
    async fn pick(
        &self,
        choices: &Choices,
        options: &HashMap<String, OwnedValue>,
        closed: &AtomicBool,
    ) -> fdo::Result<Option<String>> {
        let option = |name| {
            options
                .get(name)
                .and_then(|value| <&str>::try_from(value).ok())
                .unwrap_or_default()
        };
        while !closed.load(Ordering::Acquire) {
            let offered = choices.lock().unwrap().clone();
            if offered.is_empty() {
                return Ok(None);
            }
            let mut prompt = Prompt(
                Command::new(&self.files)
                    .args([
                        "--choose-app",
                        option("filename"),
                        option("content_type"),
                        option("last_choice"),
                    ])
                    .args(&offered)
                    .stdout(Stdio::piped())
                    .spawn()
                    .map_err(|error| {
                        fdo::Error::Failed(format!("Cannot open application chooser: {error}"))
                    })?,
            );
            while !closed.load(Ordering::Acquire) && *choices.lock().unwrap() == offered {
                if let Some(status) = prompt
                    .0
                    .try_wait()
                    .map_err(|error| fdo::Error::Failed(error.to_string()))?
                {
                    let mut output = String::new();
                    if status.success()
                        && let Some(pipe) = prompt.0.stdout.take()
                    {
                        pipe.take(1024)
                            .read_to_string(&mut output)
                            .map_err(|error| fdo::Error::Failed(error.to_string()))?;
                    }
                    let output = output.trim();
                    return Ok(choices
                        .lock()
                        .unwrap()
                        .iter()
                        .find(|id| id.as_str() == output)
                        .cloned());
                }
                async_io::Timer::after(Duration::from_millis(70)).await;
            }
        }
        Ok(None)
    }
}

struct Prompt(Child);

impl Drop for Prompt {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
