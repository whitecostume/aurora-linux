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
mod tests {
    use super::*;

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let wants = root.join(SYSTEM).join("graphical.target.wants");
        fs::create_dir_all(&wants).unwrap();
        fs::create_dir(root.join("run")).unwrap();
        symlink(LEGACY, wants.join("aurora-session@alex.service")).unwrap();
        for file in PREREQUISITES
            .iter()
            .map(|s| s.to_string())
            .chain((1..=5).map(|i| format!("etc/greetd/aurora-tty{i}.toml")))
        {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "fixture").unwrap();
        }
        dir
    }

    #[test]
    fn keeps_rescue_terminal_and_reports_pending_until_reboot() {
        let fixture = fixture();
        let root = fixture.path();
        let units = root.join(SYSTEM);
        let recovery = units.join("autovt@tty6.service");
        symlink("getty@.service", &recovery).unwrap();
        assert_eq!(status(root).unwrap(), (true, false));
        enable(root).unwrap();
        assert_eq!(status(root).unwrap(), (false, true));
        for vt in 2..=5 {
            assert_eq!(
                fs::read_link(units.join(format!("autovt@tty{vt}.service"))).unwrap(),
                Path::new(LOGIN)
            );
        }
        assert_eq!(
            fs::read_link(units.join("graphical.target.wants/aurora-login@tty1.service")).unwrap(),
            Path::new(LOGIN)
        );
        assert_eq!(
            fs::read_link(recovery).unwrap(),
            Path::new("getty@.service")
        );
        fs::remove_file(root.join(PENDING)).unwrap();
        assert_eq!(status(root).unwrap(), (false, false));
        assert!(enable(root).is_err());
    }

    #[test]
    fn a_local_override_rolls_back_only_links_created_by_this_call() {
        let fixture = fixture();
        let root = fixture.path();
        let units = root.join(SYSTEM);
        symlink(LOGIN, units.join("autovt@tty2.service")).unwrap();
        symlink("/dev/null", units.join("autovt@tty5.service")).unwrap();
        assert!(enable(root).is_err());
        assert_eq!(status(root).unwrap(), (true, false));
        assert!(units.join("autovt@tty2.service").is_symlink());
        assert!(!units.join("autovt@tty3.service").is_symlink());
        assert_eq!(
            fs::read_link(units.join("autovt@tty5.service")).unwrap(),
            Path::new("/dev/null")
        );
    }

    #[test]
    fn missing_login_configuration_keeps_the_legacy_boot_path() {
        let fixture = fixture();
        let root = fixture.path();
        fs::remove_file(root.join("etc/greetd/aurora-tty1.toml")).unwrap();
        assert!(enable(root).is_err());
        assert_eq!(status(root).unwrap(), (true, false));
    }
}
