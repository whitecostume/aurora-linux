//! The `org.aurora.Accounts1` local account service process.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use aurora_accountsd::{SERVICE_NAME, start};

fn main() -> anyhow::Result<()> {
    let (connection, _service) = async_io::block_on(start())?;
    eprintln!("aurora-accountsd ready: {SERVICE_NAME} on the system bus");

    static SHUTDOWN: AtomicBool = AtomicBool::new(false);
    extern "C" fn request_shutdown(_: libc::c_int) {
        SHUTDOWN.store(true, Ordering::SeqCst);
    }
    unsafe {
        let handler = request_shutdown as *const () as libc::sighandler_t;
        libc::signal(libc::SIGTERM, handler);
        libc::signal(libc::SIGINT, handler);
    }
    while !SHUTDOWN.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
    }
    drop(connection);
    Ok(())
}
