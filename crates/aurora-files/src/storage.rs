use std::{
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::mpsc::Sender,
};

use gio::{
    AskPasswordFlags, Cancellable, File, IOErrorEnum, Mount, MountMountFlags, MountOperation,
    MountOperationResult, MountUnmountFlags, PasswordSave, Volume, VolumeMonitor,
    glib::{Uri, UriFlags},
    prelude::*,
};

use super::files;

pub enum Event {
    Done(Result<Option<PathBuf>, String>),
    Credentials(Credentials),
}

pub struct Credentials {
    pub operation: MountOperation,
    pub default_user: String,
    pub default_domain: String,
    pub flags: AskPasswordFlags,
}

impl Credentials {
    pub fn complete(&self, username: Option<&str>, domain: Option<&str>, password: Option<&str>) {
        self.operation.set_username(username);
        self.operation.set_domain(domain);
        self.operation.set_password(password);
        self.operation.set_password_save(PasswordSave::Never);
        self.operation.reply(MountOperationResult::Handled);
    }
}

pub enum Device {
    Available(Volume),
    Mounted(Mount),
}

impl Device {
    pub fn name(&self) -> String {
        match self {
            Self::Available(volume) => volume.name().into(),
            Self::Mounted(mount) => mount.name().into(),
        }
    }
}

pub fn devices(monitor: &VolumeMonitor) -> Vec<Device> {
    let mut items: Vec<_> = monitor
        .volumes()
        .into_iter()
        .filter(|volume| volume.drive().is_some_and(|drive| drive.is_removable()))
        .filter_map(|volume| match volume.get_mount() {
            Some(mount) => Some(Device::Mounted(mount)),
            None if volume.can_mount() => Some(Device::Available(volume)),
            None => None,
        })
        .collect();
    items.sort_by_cached_key(|device| device.name().to_lowercase());
    items
}

pub fn shares(monitor: &VolumeMonitor) -> Vec<Mount> {
    monitor
        .mounts()
        .into_iter()
        .filter(|mount| {
            mount
                .root()
                .uri_scheme()
                .is_some_and(|scheme| matches!(scheme.as_str(), "smb" | "sftp"))
        })
        .collect()
}

pub fn address(input: &str) -> Option<Uri> {
    let uri = Uri::parse(input, UriFlags::NONE).ok()?;
    (matches!(uri.scheme().as_str(), "smb" | "sftp")
        && uri.host().is_some_and(|host| !host.is_empty())
        && uri.userinfo().is_none()
        && uri.query().is_none()
        && uri.fragment().is_none()
        && !input.chars().any(char::is_control)
        && (uri.scheme() != "smb"
            || uri
                .path()
                .trim_matches('/')
                .split('/')
                .next()
                .is_some_and(|name| !name.is_empty())))
    .then_some(uri)
}

pub fn mounted_path(file: &File) -> Result<PathBuf, String> {
    file.path()
        .ok_or_else(|| files::t(files::Key::StorageLocalPath).to_string())
}

pub fn mount_operation(emit: Rc<dyn Fn(Event)>) -> MountOperation {
    let operation = MountOperation::new();
    operation.connect_ask_password(move |operation, _message, user, domain, flags| {
        emit(Event::Credentials(Credentials {
            operation: operation.clone(),
            default_user: user.to_string(),
            default_domain: domain.to_string(),
            flags,
        }));
    });
    operation
}

pub fn mount_device(volume: Volume, cancel: &Cancellable, emit: Rc<dyn Fn(Event)>) {
    let operation = mount_operation(emit.clone());
    let mounted_volume = volume.clone();
    volume.mount(
        MountMountFlags::NONE,
        Some(&operation),
        Some(cancel),
        move |result| {
            let result = result
                .map_err(|error| error.to_string())
                .and_then(|()| {
                    mounted_volume
                        .get_mount()
                        .ok_or_else(|| files::t(files::Key::StorageLocalPath).to_string())
                })
                .and_then(|mount| mounted_path(&mount.root()));
            emit(Event::Done(result.map(Some)));
        },
    );
}

pub fn connect(uri: &Uri, cancel: &Cancellable, emit: Rc<dyn Fn(Event)>) {
    let file = File::for_uri(uri.to_str().as_str());
    let operation = mount_operation(emit.clone());
    let target = file.clone();
    file.mount_enclosing_volume(
        MountMountFlags::NONE,
        Some(&operation),
        Some(cancel),
        move |result| {
            if let Err(error) = result
                && !error.matches(IOErrorEnum::AlreadyMounted)
            {
                emit(Event::Done(Err(error.to_string())));
                return;
            }
            // The remote GIO file acquires a local path after GVfs FUSE publishes
            // the mount. Attribute lookup verifies the requested subdirectory.
            emit(Event::Done(mounted_path(&target).map(Some)));
        },
    );
}

pub fn disconnect(mount: &Mount, cancel: &Cancellable, emit: Rc<dyn Fn(Event)>) {
    let operation = mount_operation(emit.clone());
    mount.unmount_with_operation(
        MountUnmountFlags::NONE,
        Some(&operation),
        Some(cancel),
        move |result| {
            emit(Event::Done(
                result.map(|()| None).map_err(|error| error.to_string()),
            ));
        },
    );
}

pub fn archive_stem(name: &str) -> Option<&str> {
    const EXTENSIONS: [&str; 9] = [
        ".tar.gz", ".tar.xz", ".tar.bz2", ".tgz", ".txz", ".tbz2", ".tbz", ".tar", ".zip",
    ];
    let lower = name.to_ascii_lowercase();
    EXTENSIONS.iter().find_map(|extension| {
        lower
            .strip_suffix(extension)
            .filter(|stem| !matches!(*stem, "" | "." | ".."))
            .map(|stem| &name[..stem.len()])
    })
}

pub fn archive(
    action: &'static str,
    inputs: Vec<PathBuf>,
    target: PathBuf,
    emit: Sender<Result<Option<PathBuf>, String>>,
) {
    std::thread::spawn(move || {
        let result = Command::new("/usr/bin/python3")
            .args(["-I", "-c", include_str!("archive.py"), action])
            .arg(&target)
            .args(inputs)
            .output()
            .map_err(|error| error.to_string())
            .and_then(|output| {
                if output.status.success() {
                    Ok(Some(target))
                } else {
                    Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
                }
            });
        let _ = emit.send(result);
    });
}

pub fn directory_path(path: &Path) -> Result<PathBuf, String> {
    if path.is_dir() {
        Ok(path.to_path_buf())
    } else {
        Err(files::t(files::Key::StorageLocalPath).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_locations_accept_only_supported_schemes_without_inline_credentials() {
        for input in [
            "smb://server/share",
            "smb://server/share/some%20folder",
            "sftp://host:2222/home",
            "sftp://[2001:db8::1]/",
        ] {
            assert!(address(input).is_some(), "{input}");
        }
        for input in [
            "smb:///",
            "smb://server/",
            "smb://me:secret@server/share",
            "sftp://me@host/",
            "file:///tmp",
            "http://server/share",
            "smb://server/share?a=b",
        ] {
            assert!(address(input).is_none(), "{input}");
        }
    }

    #[test]
    fn archive_names_match_the_complete_suffix_case_insensitively() {
        assert_eq!(archive_stem("Notes.TAR.GZ"), Some("Notes"));
        assert_eq!(archive_stem("foo.zip"), Some("foo"));
        assert_eq!(archive_stem(".zip"), None);
        assert_eq!(archive_stem("zip.txt"), None);
    }
}
