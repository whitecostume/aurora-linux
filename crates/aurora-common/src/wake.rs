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
        let mut events = Vec::with_capacity(64);
        // One batch is enough: the outer loop drains every socket.
        epoll::wait(
            &self.0,
            rustix::buffer::spare_capacity(&mut events),
            Some(&Default::default()),
        )?;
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
