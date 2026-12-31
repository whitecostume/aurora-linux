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
