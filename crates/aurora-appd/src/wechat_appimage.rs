//! Some WeChat packages wrap a tar payload in a host installer. Aurora
//! runs the payload in the app space instead of running that installer.

use std::{
    ffi::OsString,
    fs::{self, OpenOptions},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    process::{Command, exit},
};

use anyhow::{Context, Result, ensure};
use aurora_appd::APPIMAGE_PAYLOAD;
use aurora_apps::appimage;
use aurora_common::trust::sha256_file;

const MANIFEST: &str = "wechat-payload.sha256";
const ARCHIVE: &str = "wechat-payload.tar";

pub fn has_system_wrapper(path: &Path) -> Result<bool> {
    let mut image = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    ensure!(
        image.metadata()?.is_file(),
        "AppImage is not a regular file"
    );
    let payload = appimage::payload_location(&mut image)?;
    let scratch = tempfile::tempdir()?;
    let root = scratch.path().join("metadata");
    appimage::extract(
        &image,
        payload,
        &root,
        &appimage::SYSTEM_WRAPPER_FILES,
        || false,
    )?;
    Ok(appimage::has_system_wrapper(&root))
}

/// Runs after bubblewrap mounts the single package and installs seccomp. Any
/// scratch files and processes belong to this launch's private namespace.
pub fn run(arguments: &[OsString]) -> Result<()> {
    // Appd sets TMPDIR to the app's disk-backed runtime. The archive and its
    // unpacked tree can otherwise exhaust the sandbox's private tmpfs.
    let scratch = tempfile::tempdir().context("creating WeChat scratch in the app runtime")?;
    let status = Command::new(APPIMAGE_PAYLOAD)
        .args(["--appimage-extract", "wechat-payload.*"])
        .current_dir(scratch.path())
        .status()
        .context("extracting the WeChat package")?;
    ensure!(
        status.success(),
        "WeChat package extraction failed: {status}"
    );
    let outer = scratch.path().join("squashfs-root");
    let archive = outer.join(ARCHIVE);
    let manifest = fs::read_to_string(outer.join(MANIFEST))?;
    let digest = manifest.trim();
    ensure!(
        digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "WeChat payload checksum has an invalid format"
    );
    let checksum = sha256_file(&archive).context("reading the extracted WeChat payload")?;
    ensure!(
        checksum.eq_ignore_ascii_case(digest),
        "WeChat payload checksum does not match"
    );

    let app = scratch.path().join("app");
    fs::create_dir(&app)?;
    let status = Command::new("tar")
        .args([
            "--extract",
            "--no-same-owner",
            "--no-same-permissions",
            "--file",
        ])
        .arg(archive)
        .current_dir(&app)
        .status()
        .context("unpacking the WeChat payload")?;
    ensure!(
        status.success(),
        "WeChat payload extraction failed: {status}"
    );

    let status = Command::new(app.join("wechat"))
        .args(arguments)
        .env("APPDIR", &app)
        .env("PATH", format!("{}:/usr/bin:/bin", app.display()))
        .status()
        .context("running the WeChat payload")?;
    scratch.close()?;
    exit(status.code().unwrap_or(1));
}
