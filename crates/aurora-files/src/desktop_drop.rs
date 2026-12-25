//! Files owns every rename. A MIME string alone, a hover-time request,
//! or an ordinary URI-list consumer can never authorize a move.
use super::*;
use std::os::{
    fd::{AsRawFd, OwnedFd},
    unix::fs::MetadataExt,
};

#[derive(Default)]
pub(super) struct DesktopDrag {
    identities: Vec<(u64, u64)>,
    pub move_selected: bool,
    pub dropped: bool,
    pub sent: bool,
}

fn identity(path: &Path) -> Option<(u64, u64)> {
    let meta = path.symlink_metadata().ok()?;
    Some((meta.dev(), meta.ino()))
}

fn from_shell(fd: &OwnedFd) -> bool {
    let mut peer = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the descriptor stays alive and peer is a writable ucred.
    let result = unsafe {
        libc::getsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut peer as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    // An ordinary Wayland pipe has no peer. Only the socket pair created
    // by our sibling Shell can opt into the private desktop transfer.
    if result != 0
        || len as usize != size_of::<libc::ucred>()
        || peer.pid <= 1
        || peer.uid != unsafe { libc::geteuid() }
    {
        return false;
    }
    let Ok(exe) = env::current_exe() else {
        return false;
    };
    fs::read_link(format!("/proc/{}/exe", peer.pid))
        .is_ok_and(|actual| actual == exe.with_file_name("aurora-shell"))
}

impl DesktopDrag {
    pub fn snapshot(paths: &[PathBuf]) -> Self {
        Self {
            identities: paths.iter().filter_map(|p| identity(p)).collect(),
            ..Self::default()
        }
    }

    pub fn send(&mut self, fd: OwnedFd, paths: &[PathBuf]) {
        if self.sent
            || !self.dropped
            || self.identities.len() != paths.len()
            || paths.len() > 1024
            || ops::drop::uris(paths).len() as u64 > ops::drop::MAX_BYTES
        {
            return;
        }
        let dir = aurora_apps::desktop_dir().filter(|_| self.move_selected && from_shell(&fd));
        self.sent = true;
        let identities = std::mem::take(&mut self.identities);
        let paths = paths.to_vec();
        ops::drop::send(fd, move || {
            if !paths
                .iter()
                .map(|p| identity(p))
                .eq(identities.into_iter().map(Some))
            {
                return String::new();
            }
            let Some(dir) = dir.filter(|d| fs::create_dir_all(d).is_ok()) else {
                return ops::drop::uris(&paths);
            };
            let result: Vec<_> = paths
                .into_iter()
                .map(|p| ops::drop::move_or_defer(&p, &dir).unwrap_or(p))
                .collect();
            ops::drop::uris(&result)
        });
    }
}

impl App {
    /// Keep Files' private cut operation local. A foreign selection only
    /// authorizes copying, and its destination is captured at paste time.
    pub(super) fn paste_file_offer(&mut self) {
        use std::os::{fd::AsFd, unix::net::UnixStream};
        let Some(offer) = &self.file_offer else {
            return;
        };
        if self.pasting.is_some() || self.collection_label().is_some() {
            return;
        }
        let Ok((read, write)) = UnixStream::pair() else {
            self.error = files::t(files::Key::StorageFailed);
            return;
        };
        offer
            .inner()
            .receive(ops::drop::URI_LIST.into(), write.as_fd());
        let id = self.next_drop_id;
        self.next_drop_id += 1;
        self.pasting = Some(id);
        let destination = self.directory.clone();
        let sender = self.drop_sender.clone();
        let failed = files::t(files::Key::StorageFailed);
        std::thread::spawn(move || {
            let result = ops::drop::read_list(read)
                .map(|paths| copy_drop_sources(paths, &destination))
                .map_err(|_| failed);
            let _ = sender.send(DropOutcome {
                id,
                destination,
                result,
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Read, os::unix::net::UnixStream};
    #[test]
    fn desktop_drop_refuses_hover_and_foreign_receivers_cannot_move() {
        let paths = [env::current_exe().unwrap()];
        let mut drag = DesktopDrag::snapshot(&paths);
        drag.move_selected = true;
        let (mut read, write) = UnixStream::pair().unwrap();
        let fd = write.into();
        assert!(!from_shell(&fd));
        drag.send(fd, &paths);
        let mut data = String::new();
        read.read_to_string(&mut data).unwrap();
        assert!(data.is_empty() && !drag.sent);
    }
}
