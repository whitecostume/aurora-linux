//! Resolve the *original* client of the desktop portal. The frontend
//! itself runs outside appd and may report an empty application id.
use super::*;

#[derive(PartialEq, Eq)]
pub(super) struct Launch {
    pub id: AppId,
    pub scope: String,
    pub appd_pid: Option<u32>,
    pub image: PathBuf,
    pub generation: String,
}

pub(super) fn identity(pid: u32) -> Option<Launch> {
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
    let image = PathBuf::from(OsStr::from_bytes(
        vars.split(|&b| b == 0)
            .find_map(|v| v.strip_prefix(b"AURORA_CAPTURE_IMAGE="))?,
    ));
    let generation = std::str::from_utf8(
        vars.split(|&b| b == 0)
            .find_map(|v| v.strip_prefix(b"AURORA_CAPTURE_GENERATION="))?,
    )
    .ok()?
    .to_owned();
    Some(Launch {
        appd_pid: Some(parent),
        id,
        scope,
        image,
        generation,
    })
}

fn request_sender(handle: &str) -> Option<String> {
    let path = handle.strip_prefix("/org/freedesktop/portal/desktop/request/")?;
    let (encoded, token) = path.split_once('/')?;
    let (major, minor) = encoded.split_once('_')?;
    if token.is_empty()
        || token.contains('/')
        || [major, minor]
            .iter()
            .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(format!(":{major}.{minor}"))
}

pub(super) async fn request_launch(
    conn: &zbus::Connection,
    header: &Header<'_>,
    handle: &OwnedObjectPath,
) -> Result<Option<Launch>> {
    if !verified_frontend(conn, header).await {
        return Ok(None);
    }
    Ok(identity(request_pid(conn, handle).await?))
}

/// Called only after authenticating the desktop portal frontend.
pub(super) async fn request_pid(conn: &zbus::Connection, handle: &OwnedObjectPath) -> Result<u32> {
    let sender = request_sender(handle.as_str()).context("invalid desktop request")?;
    let bus = fdo::DBusProxy::new(conn).await?;
    let pid = bus
        .get_connection_unix_process_id(BusName::try_from(sender.as_str())?)
        .await?;
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_sender_is_the_frontend_request_owner_not_the_token() {
        assert_eq!(
            request_sender("/org/freedesktop/portal/desktop/request/1_72/upload_1").as_deref(),
            Some(":1.72")
        );
        for suffix in ["1_7/", "one_2/id", "1_7/id/extra", "1_7_3/id", "1_7"] {
            assert!(
                request_sender(&format!("/org/freedesktop/portal/desktop/request/{suffix}"))
                    .is_none()
            );
        }
    }
}
