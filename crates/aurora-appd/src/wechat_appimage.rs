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

const MANIFEST: &str = "wechat-payload.sha256";
const ARCHIVE: &str = "wechat-payload.tar";

pub fn is_wechat(id: &str, name: &str) -> bool {
    // The official desktop entry can localize Name (for example to 微信).
    // Its stable install stem still identifies the package before inspection.
    let id = id.to_ascii_lowercase();
    name.eq_ignore_ascii_case("wechat")
        || id == "wechat"
        || id == "wechatlinux"
        || id.starts_with("wechatlinux_")
        || id.starts_with("wechatlinux-")
}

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
        &[MANIFEST, "install-apparmor.sh"],
        || false,
    )?;
    Ok([MANIFEST, "install-apparmor.sh"]
        .iter()
        .all(|name| fs::symlink_metadata(root.join(name)).is_ok_and(|metadata| metadata.is_file())))
}

/// Runs after bubblewrap mounts the single package and installs seccomp. Any
/// scratch files and processes belong to this launch's private namespace.
pub fn run(arguments: &[OsString]) -> Result<()> {
    let scratch = tempfile::tempdir_in("/tmp")?;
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
    let checksum = Command::new("sha256sum").arg(&archive).output()?;
    ensure!(
        checksum.status.success() && checksum.stdout.starts_with(digest.as_bytes()),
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

#[cfg(test)]
mod tests {
    use super::is_wechat;

    #[test]
    fn the_official_wechat_stem_works_with_a_localized_name() {
        assert!(is_wechat("wechatlinux_x86_64", "微信"));
        assert!(is_wechat("WeChatLinux-aarch64", "微信"));
        assert!(!is_wechat("wechatlinuxhelper", "Helper"));
    }
}
