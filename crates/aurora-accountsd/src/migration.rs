//! Switch the installer's old graphical.target wants to greetd at next boot.
//! Do not reload systemd or stop a live session under the user's desktop.
use std::{
    fs, io,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

const SYSTEM: &str = "etc/systemd/system";
const LOGIN: &str = "/usr/lib/systemd/system/aurora-login@.service";
const LEGACY: &str = "/usr/lib/systemd/system/aurora-session@.service";
const PENDING: &str = "run/aurora-login-next-boot";
const PREREQUISITES: &[&str] = &[
    "usr/lib/systemd/system/aurora-login@.service",
    "usr/bin/greetd",
    "usr/bin/aurora-greeter",
    "usr/bin/aurora-session",
    "etc/pam.d/greetd",
];

fn old_links(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut links = Vec::new();
    let wants = root.join(SYSTEM).join("graphical.target.wants");
    if !wants.try_exists()? {
        return Ok(links);
    }
    for entry in fs::read_dir(wants)? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.starts_with("aurora-session@") && name.ends_with(".service") {
            links.push(path);
        }
    }
    Ok(links)
}

pub fn status(root: &Path) -> io::Result<(bool, bool)> {
    Ok((
        !old_links(root)?.is_empty(),
        root.join(PENDING).try_exists()?,
    ))
}

fn mismatch() -> io::Error {
    io::Error::other("unsupported local login configuration")
}

pub fn enable(root: &Path) -> io::Result<()> {
    let links = old_links(root)?;
    let [legacy] = links.as_slice() else {
        return Err(mismatch());
    };
    if fs::read_link(legacy)? != Path::new(LEGACY)
        || PREREQUISITES.iter().any(|path| !root.join(path).is_file())
        || (1..=5).any(|vt| {
            !root
                .join(format!("etc/greetd/aurora-tty{vt}.toml"))
                .is_file()
        })
    {
        return Err(mismatch());
    }
    let units = root.join(SYSTEM);
    let mut destinations: Vec<_> = (2..=5)
        .map(|vt| units.join(format!("autovt@tty{vt}.service")))
        .collect();
    destinations.push(units.join("graphical.target.wants/aurora-login@tty1.service"));
    let mut created = Vec::new();
    let pending = root.join(PENDING);
    let result = (|| {
        for path in &destinations {
            match fs::read_link(path) {
                Ok(target) if target == Path::new(LOGIN) => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                _ => return Err(mismatch()),
            }
            symlink(LOGIN, path)?;
            created.push(path);
        }
        // /run is cleared on reboot. A service restart must retain the notice.
        fs::File::create_new(&pending)?;
        created.push(&pending);
        fs::remove_file(legacy)
    })();
    if result.is_err() {
        for path in created.into_iter().rev() {
            if let Err(error) = fs::remove_file(path) {
                eprintln!("login migration rollback: {error}");
            }
        }
    }
    result
}

#[cfg(test)]
mod tests;
