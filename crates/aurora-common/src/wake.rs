//! Linux readiness sources shared by the desktop processes.
use rustix::{event::epoll, fs::inotify, io};
use std::{
    os::fd::{AsFd, OwnedFd},
    path::Path,
};

/// Track the original open file descriptions. Closing a peer removes its
/// registration automatically, even when the fd number is reused.
pub struct Peers(OwnedFd);

impl Peers {
    pub fn new() -> io::Result<Self> {
        epoll::create(epoll::CreateFlags::CLOEXEC).map(Self)
    }
    pub fn register(&self, stream: impl AsFd) -> io::Result<()> {
        epoll::add(
            &self.0,
            stream,
            epoll::EventData::new_u64(0),
            epoll::EventFlags::IN | epoll::EventFlags::ET,
        )
    }
    pub fn source(&self) -> std::io::Result<OwnedFd> {
        self.0.as_fd().try_clone_to_owned()
    }
    pub fn drain(&self) -> io::Result<()> {
        let mut events = [std::mem::MaybeUninit::uninit(); 64];
        // One batch is enough: the outer loop drains every socket.
        epoll::wait(&self.0, &mut events[..], Some(&Default::default()))?;
        Ok(())
    }
}

/// Watch directories, so renaming a new settings file into place and
/// atomically installing a .desktop entry both wake the consumer.
pub fn directories(paths: impl IntoIterator<Item = impl AsRef<Path>>) -> io::Result<OwnedFd> {
    use inotify::{CreateFlags, WatchFlags as W};
    let fd = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
    let mut watched = false;
    for path in paths {
        if let Some(parent) = path.as_ref().ancestors().find(|p| p.is_dir()) {
            inotify::add_watch(
                &fd,
                parent,
                W::CLOSE_WRITE
                    | W::MOVED_TO
                    | W::MOVED_FROM
                    | W::CREATE
                    | W::DELETE
                    | W::DELETE_SELF
                    | W::MOVE_SELF
                    | W::ATTRIB,
            )?;
            watched = true;
        }
    }
    if !watched {
        return Err(io::Errno::NOENT);
    }
    Ok(fd)
}

pub fn settings() -> io::Result<OwnedFd> {
    let path = crate::settings::Settings::path().ok_or(io::Errno::NOENT)?;
    let parent = path.parent().ok_or(io::Errno::NOENT)?;
    std::fs::create_dir_all(parent).map_err(|_| io::Errno::ACCESS)?;
    directories([parent])
}

pub fn drain_changes(fd: impl AsFd) -> io::Result<bool> {
    let mut changed = false;
    let mut buf = [0; 8192];
    loop {
        match io::read(&fd, &mut buf) {
            Ok(0) | Err(io::Errno::AGAIN) => return Ok(changed),
            Ok(_) => changed = true,
            Err(io::Errno::INTR) => (),
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{Read, Write},
        os::unix::net::UnixStream,
    };

    #[test]
    fn atomic_replacement_and_removal_wake_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("settings.json");
        let stage = dir.path().join(".new");
        fs::write(&stage, b"{}").unwrap();
        let watch = directories([dir.path()]).unwrap();
        assert!(!drain_changes(&watch).unwrap());
        fs::rename(&stage, &live).unwrap();
        assert!(drain_changes(&watch).unwrap());
        assert!(!drain_changes(&watch).unwrap());
        fs::remove_file(live).unwrap();
        assert!(drain_changes(&watch).unwrap());
    }

    #[test]
    fn readiness_does_not_consume_the_request_or_hold_the_stream_open() {
        let peers = Peers::new().unwrap();
        let (mut client, mut server) = UnixStream::pair().unwrap();
        peers.register(&server).unwrap();
        let source = peers.source().unwrap();
        let mut events = [std::mem::MaybeUninit::uninit(); 1];
        let mut ready = || {
            epoll::wait(&source, &mut events[..], Some(&Default::default()))
                .unwrap()
                .0
                .len()
        };
        assert_eq!(ready(), 0);
        client.write_all(b"a").unwrap();
        assert_eq!(ready(), 1);
        let mut buf = [0];
        server.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"a");
        client.write_all(b"b").unwrap();
        peers.drain().unwrap();
        assert_eq!(ready(), 0);
        server.read_exact(&mut buf).unwrap();
        drop(server);
        client.set_nonblocking(true).unwrap();
        assert_eq!(client.read(&mut buf).unwrap(), 0);
    }
}
