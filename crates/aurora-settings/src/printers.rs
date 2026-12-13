use std::process::Command;

use anyhow::{Context, Result, ensure};

pub struct Queue {
    pub name: String,
    pub description: String,
    pub default: bool,
}

fn cups_command(program: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .with_context(|| format!("running {program}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    // CUPS uses this exit status for both an empty queue list and a
    // transport error. Keep an unavailable server distinct from an empty list.
    ensure!(
        output.status.success()
            || (program == "lpstat" && stderr.trim() == "lpstat: No destinations added."),
        "{}",
        stderr.trim()
    );
    Ok(stdout.into_owned())
}

pub fn read() -> Result<Vec<Queue>> {
    let queues = cups_command("lpstat", &["-p", "-d"])?;
    let default = queues
        .lines()
        .find_map(|line| line.strip_prefix("system default destination: "));
    Ok(queues
        .lines()
        .filter_map(|line| line.strip_prefix("printer ")?.split_once(' '))
        .map(|(name, description)| Queue {
            name: name.to_string(),
            description: description.to_string(),
            default: Some(name) == default,
        })
        .collect())
}

fn valid_queue(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 127
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

fn valid_ipp(uri: &str) -> bool {
    let Some(rest) = uri
        .strip_prefix("ipp://")
        .or_else(|| uri.strip_prefix("ipps://"))
    else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or_default();
    !host.is_empty()
        && uri.len() <= 1023
        && !uri.bytes().any(|byte| {
            byte.is_ascii_control() || byte.is_ascii_whitespace() || b"@?#".contains(&byte)
        })
}

fn authorize<B>(method: &str, body: &B) -> Result<()>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let connection = zbus::blocking::Connection::system()?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        "org.opensuse.CupsPkHelper.Mechanism",
        "/",
        "org.opensuse.CupsPkHelper.Mechanism",
    )?;
    use zbus::proxy::MethodFlags;
    let error: Option<String> =
        proxy.call_with_flags(method, MethodFlags::AllowInteractiveAuth.into(), body)?;
    ensure!(
        error.as_deref() == Some(""),
        "{}",
        error.as_deref().unwrap_or("CUPS helper did not reply")
    );
    Ok(())
}

fn require_queue(name: &str) -> Result<()> {
    ensure!(valid_queue(name), "invalid printer queue name");
    ensure!(
        read()?.iter().any(|queue| queue.name == name),
        "printer queue disappeared"
    );
    Ok(())
}

pub fn add(name: &str, uri: &str) -> Result<()> {
    ensure!(valid_queue(name), "invalid printer queue name");
    ensure!(
        valid_ipp(uri),
        "enter an ipp:// or ipps:// printer address without credentials"
    );
    ensure!(
        !read()?.iter().any(|queue| queue.name == name),
        "printer queue already exists"
    );
    authorize("PrinterAdd", &(name, uri, "everywhere", name, ""))?;
    let configure = || {
        // The helper creates a disabled queue that rejects jobs. Make it
        // local first, then enable it for use by the desktop.
        authorize("PrinterSetShared", &(name, false))?;
        authorize("PrinterSetEnabled", &(name, true))?;
        authorize("PrinterSetAcceptJobs", &(name, true, ""))?;
        require_queue(name)
    };
    if let Err(error) = configure() {
        if let Err(cleanup) = authorize("PrinterDelete", &(name,)) {
            anyhow::bail!(
                "initializing printer: {error:#}; removing the partially configured queue: {cleanup:#}"
            );
        }
        return Err(error);
    }
    Ok(())
}

pub fn remove(name: &str) -> Result<()> {
    require_queue(name)?;
    authorize("PrinterDelete", &(name,))
}

pub fn make_default(name: &str) -> Result<()> {
    require_queue(name)?;
    cups_command("lpoptions", &["-d", name])?;
    Ok(())
}

pub fn test_page(name: &str) -> Result<()> {
    require_queue(name)?;
    cups_command(
        "lp",
        &[
            "-d",
            name,
            "-t",
            "Aurora Test Page",
            "/usr/share/cups/data/testprint",
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_accepts_ipp_only_and_rejects_credentials() {
        assert!(valid_ipp("ipp://printer.local:631/ipp/print"));
        assert!(valid_ipp("ipps://[::1]:631/ipp/print"));
        for address in [
            "file:///tmp/foo",
            "ipp:///path",
            "ipp://user@host/ipp/print",
            "ipp://bad host/x",
        ] {
            assert!(!valid_ipp(address), "{address}");
        }
        assert!(valid_queue("Office-1"));
        assert!(!valid_queue("-d"));
        assert!(!valid_queue("a/b"));
    }
}
