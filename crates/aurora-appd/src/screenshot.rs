//! Minimal full-screen PNG subset of grim for sandboxed AppImages.
//! Only this process interprets the destination, inside the app mount namespace.
use anyhow::{Context, Result, bail};
use gio::prelude::UnixFDListExtManual;
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io,
    os::unix::fs::OpenOptionsExt,
};

fn destination(args: &[OsString]) -> Result<&std::ffi::OsStr> {
    let path = match args {
        [file] => file,
        [flag, format, file] if flag == "-t" && format == "png" => file,
        _ => bail!("expected grim [-t png] FILE"),
    };
    if path.is_empty() || (path != "-" && path.as_encoded_bytes().starts_with(b"-")) {
        bail!("unsupported screenshot option");
    }
    Ok(path)
}

pub(super) fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let path = destination(&args)?;
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    let (reply, fds) = bus.call_with_unix_fd_list_sync(
        Some("org.freedesktop.impl.portal.desktop.aurora"),
        "/org/freedesktop/portal/desktop",
        "org.aurora.AppImageScreenshot",
        "Capture",
        None,
        Some(gio::glib::VariantTy::new("(h)")?),
        gio::DBusCallFlags::NONE,
        70000,
        None::<&gio::UnixFDList>,
        gio::Cancellable::NONE,
    )?;
    let (handle,) = reply
        .get::<(gio::glib::variant::Handle,)>()
        .context("missing screenshot handle")?;
    let mut image = File::from(
        fds.context("missing screenshot descriptor")?
            .get(handle.0)?,
    );
    if path == "-" {
        io::copy(&mut image, &mut io::stdout().lock())?;
    } else {
        let mut out = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        io::copy(&mut image, &mut out)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_full_screen_png() {
        assert_eq!(
            destination(&["-t", "png", "-"].map(Into::into)).unwrap(),
            "-"
        );
        assert!(destination(&["-g", "100x100", "out"].map(Into::into)).is_err());
        assert!(destination(&["--help".into()]).is_err());
    }
}
