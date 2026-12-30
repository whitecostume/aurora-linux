//! GTK 3 aborts if even its missing-image icon cannot be decoded. Inside
//! appd we cannot create Glycin's nested mount namespace. Keep the outer
//! sandbox, restrict the decoder with Landlock and stack its own BPF filter.
use std::{ffi::OsString, fs::File, io::Read, os::unix::process::CommandExt, process::Command};

use anyhow::{Context, Result, ensure};
use landlock::{
    ABI, Access, AccessFs, PathBeneath, PathFd, Ruleset, RulesetAttr, RulesetCreatedAttr,
    RulesetStatus,
};
use seccompiler::{BpfProgram, sock_filter};

fn decoder(args: &[OsString]) -> Option<(&str, i32, i32)> {
    let [.., flag, filter, binary, dbus, socket] = args else {
        return None;
    };
    let binary = binary.to_str()?;
    let name = binary.strip_prefix("/usr/libexec/glycin-loaders/2+/")?;
    if flag != "--seccomp"
        || dbus != "--dbus-fd"
        || !matches!(
            name,
            "glycin-svg" | "glycin-image-rs" | "glycin-jxl" | "glycin-heif"
        )
    {
        return None;
    }
    let filter = filter.to_str()?.parse().ok()?;
    let socket = socket.to_str()?.parse().ok()?;
    (filter >= 3 && socket >= 3 && filter != socket).then_some((binary, filter, socket))
}

fn restrict_files() -> Result<()> {
    let abi = ABI::V3;
    let mut rules = Ruleset::default()
        .handle_access(AccessFs::from_all(abi))?
        .create()?
        .add_rule(PathBeneath::new(
            PathFd::new("/usr")?,
            AccessFs::from_read(abi),
        ))?;
    if let Ok(fonts) = PathFd::new("/etc/fonts") {
        rules = rules.add_rule(PathBeneath::new(
            fonts,
            AccessFs::ReadFile | AccessFs::ReadDir,
        ))?;
    }
    ensure!(
        rules.restrict_self()?.ruleset == RulesetStatus::FullyEnforced,
        "decoder requires Landlock ABI 3"
    );
    Ok(())
}

fn filter_program(fd: i32) -> Result<BpfProgram> {
    // Linux accepts up to 4096 classic BPF instructions of eight bytes each.
    let mut bytes = Vec::new();
    File::open(format!("/proc/self/fd/{fd}"))?
        .take(4096 * 8 + 1)
        .read_to_end(&mut bytes)?;
    let (instructions, remainder) = bytes.as_chunks::<8>();
    ensure!(
        !instructions.is_empty() && remainder.is_empty(),
        "invalid Glycin filter"
    );
    Ok(instructions
        .iter()
        .map(|b| sock_filter {
            code: u16::from_ne_bytes([b[0], b[1]]),
            jt: b[2],
            jf: b[3],
            k: u32::from_ne_bytes([b[4], b[5], b[6], b[7]]),
        })
        .collect())
}

pub(super) fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let Some((binary, filter, socket)) = decoder(&args) else {
        return Err(Command::new("/usr/bin/bwrap").args(args).exec().into());
    };
    let program = filter_program(filter)?;
    std::env::set_current_dir("/")?;
    let mut command = Command::new(binary);
    command
        .env_clear()
        .env("HOME", "/nonexistent")
        .arg("--dbus-fd")
        .arg(socket.to_string());
    // Only the preconnected decoder socket may survive exec. Never pass
    // app documents, display connections or the app's session bus through.
    // SAFETY: scalar-only Linux calls in this single-threaded helper.
    unsafe {
        ensure!(
            libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC
            ) == 0,
            "marking inherited descriptors"
        );
        ensure!(
            libc::fcntl(socket, libc::F_SETFD, 0) == 0,
            "invalid decoder socket"
        );
        ensure!(
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == 0,
            "setting parent death signal"
        );
    }
    restrict_decoder()?;
    seccompiler::apply_filter(&program).context("applying Glycin seccomp filter")?;
    Err(command.exec().into())
}

fn restrict_decoder() -> Result<()> {
    restrict_files()?;
    // The decoder needs only the inherited socket, even in an online app.
    let deny = [
        libc::SYS_socket,
        libc::SYS_connect,
        libc::SYS_bind,
        libc::SYS_kill,
        libc::SYS_tgkill,
    ];
    let filter = seccompiler::SeccompFilter::new(
        deny.into_iter().map(|nr| (nr, Vec::new())).collect(),
        seccompiler::SeccompAction::Allow,
        seccompiler::SeccompAction::Errno(libc::EPERM as u32),
        std::env::consts::ARCH.try_into()?,
    )?;
    let isolation: BpfProgram = filter.try_into()?;
    seccompiler::apply_filter(&isolation)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoder_cannot_read_app_files_or_open_sockets() {
        // Both restrictions are irreversible. Use a fresh test process.
        const CHILD: &str = "AURORA_TEST_GLYCIN_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let file = tempfile::NamedTempFile::new().unwrap();
            assert!(
                Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "glycin::tests::decoder_cannot_read_app_files_or_open_sockets"
                    ])
                    .env(CHILD, file.path())
                    .status()
                    .unwrap()
                    .success()
            );
            return;
        }
        let path = std::env::var_os(CHILD).unwrap();
        File::open(&path).unwrap();
        restrict_decoder().unwrap();
        File::open("/usr").unwrap();
        assert_eq!(
            File::open(path).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            std::net::UdpSocket::bind("127.0.0.1:0")
                .unwrap_err()
                .raw_os_error(),
            Some(libc::EPERM)
        );
    }

    #[test]
    fn only_system_decoders_with_separate_descriptors() {
        let mut args = [
            "--unshare-all",
            "--seccomp",
            "361",
            "/usr/libexec/glycin-loaders/2+/glycin-svg",
            "--dbus-fd",
            "360",
        ]
        .map(OsString::from);
        assert!(decoder(&args).is_some());
        args[5] = "361".into();
        assert!(decoder(&args).is_none());
        args[5] = "360".into();
        args[3] = "/usr/libexec/glycin-loaders/2+/glycin-../../program".into();
        assert!(decoder(&args).is_none());
    }
}
