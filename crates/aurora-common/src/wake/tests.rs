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
