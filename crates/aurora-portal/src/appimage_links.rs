//! Resolve the *original* client of the desktop portal. The frontend
//! itself runs outside appd and may report an empty application id.
use super::*;

fn request_sender(handle:&str)->Option<String>{
    let path=handle.strip_prefix("/org/freedesktop/portal/desktop/request/")?;
    let (encoded,token)=path.split_once('/')?;
    let (major,minor)=encoded.split_once('_')?;
    if token.is_empty() || token.contains('/') || [major,minor].iter().any(|s|s.is_empty()|| !s.bytes().all(|b|b.is_ascii_digit())) {return None;}
    Some(format!(":{major}.{minor}"))
}

pub(super) async fn chooser_launch(conn:&zbus::Connection, header:&Header<'_>,handle:&OwnedObjectPath)->Result<Option<appimage_capture::Launch>>{
    if !screenshot_frontend(conn,header).await {return Ok(None);}
    let sender=request_sender(handle.as_str()).context("invalid desktop request")?;
    let bus=fdo::DBusProxy::new(conn).await?;
    let pid=bus.get_connection_unix_process_id(BusName::try_from(sender.as_str())?).await?;
    Ok(appimage_capture::identity(pid))
}
