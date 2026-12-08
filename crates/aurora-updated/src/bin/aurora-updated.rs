//! The `org.aurora.Update1` service process.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use aurora_updated::{BusKind, SERVICE_NAME, start};

fn main() -> anyhow::Result<()> {
    let bus = BusKind::from_env();
    let (connection, _service) = async_io::block_on(start(bus))?;
    eprintln!(
        "aurora-updated ready: {SERVICE_NAME} on the {} bus",
        match bus {
            BusKind::System => "system",
            BusKind::Session => "session",
        }
    );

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
