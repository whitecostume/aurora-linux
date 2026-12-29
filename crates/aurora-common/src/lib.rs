//! Shared primitives for Aurora session components.
//!
//! Keep this crate dependency-light: it is linked by the compositor, the shell,
//! the sandbox launcher and the update service.

pub mod account_management;
pub mod accounts;
pub mod backlight;
pub mod calendar;
#[cfg(feature = "portal-filetransfer")]
pub mod filetransfer;
pub mod i18n;
pub mod ipc;
pub mod notifications;
pub mod pages;
pub mod power;
pub mod settings;
pub mod theme;
pub mod trust;
pub mod wake;
#[cfg(feature = "studio-wallpaper")]
pub mod wallpaper;

pub use theme::{ACCENTS, ACCENTS_LIGHT, METRICS, Metrics, Theme, on_accent};

pub const SESSION_NAME: &str = "aurora";
pub const SESSION_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEVELOPMENT_IMAGE: bool = cfg!(feature = "development-image");

/// Location shared by the font installer and the application sandbox.
pub fn installed_font_dir() -> Option<std::path::PathBuf> {
    use std::{env, path::PathBuf};

    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|home| home.join(".local/share"))
        })
        .map(|base| base.join("fonts/aurora"))
}

/// Transient scopes have no OOMScoreAdjust property. Set it in the app
/// before spawning workers so they inherit the same priority.
pub fn set_app_oom_score() {
    if let Err(err) = std::fs::write("/proc/self/oom_score_adj", "500") {
        eprintln!("could not set application OOM score: {err}");
    }
}

// Define the macros here so a workspace build can turn on every process
// through one Cargo feature. Normal images do not link the Tracy runtime.
#[cfg(feature = "profiling")]
#[doc(hidden)]
pub use tracy_client;

#[cfg(feature = "profiling")]
#[macro_export]
macro_rules! profile_scope {
    ($name:literal) => {
        let _zone = $crate::tracy_client::span!($name);
    };
}

#[cfg(not(feature = "profiling"))]
#[macro_export]
macro_rules! profile_scope {
    ($name:literal) => {};
}

#[inline]
pub fn profile_frame() {
    #[cfg(feature = "profiling")]
    tracy_client::frame_mark();
}

/// Initialize tracing once for a process.
///
/// `RUST_LOG` controls verbosity; the default keeps Aurora at debug level and
/// the (very chatty) Smithay protocol logs at info.
pub fn init_tracing() {
    let filter = std::env::var("RUST_LOG")
        .unwrap_or_else(|_| "aurora=debug,aurora_comp=debug,smithay=info".to_string());

    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .try_init();
}
