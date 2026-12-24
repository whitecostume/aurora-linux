//! Data-only checks shared by the installer and the sandbox supervisor.
use std::{ffi::CString, fs::File, io, os::unix::fs::FileExt, path::Path};

#[derive(Debug, PartialEq, Eq)]
pub enum Issue {
    Architecture(String),
    Damaged,
    Space,
}

pub const HOST: &str = std::env::consts::ARCH;

/// Match all three fields. A matching machine number alone does not establish
/// that the kernel can load the ABI (e.g. x32 or big-endian AArch64).
pub fn elf_issue(file: &File) -> Option<Issue> {
    let mut h = [0; 20];
    if file.read_exact_at(&mut h, 0).is_err() || &h[..4] != b"\x7fELF" || h[6] != 1 {
        return Some(Issue::Damaged);
    }
    let machine = match h[5] {
        1 => u16::from_le_bytes([h[18], h[19]]),
        2 => u16::from_be_bytes([h[18], h[19]]),
        _ => return Some(Issue::Damaged),
    };
    let arch = match (h[4], h[5], machine) {
        (2, 1, 62) => "x86_64",
        (2, 1, 183) => "aarch64",
        (1, 1, 3) => "i386",
        (1, 1, 40) => "arm",
        (2, 1, 243) => "riscv64",
        (2, 1, 258) => "loongarch64",
        (2, 2, 22) => "s390x",
        (2, 1, 21) => "ppc64le",
        (2, 2, 21) => "ppc64",
        (1 | 2, _, 1..) => {
            return Some(Issue::Architecture(format!(
                "ELF{}/{}/{}",
                32 * h[4],
                if h[5] == 1 { "LE" } else { "BE" },
                machine
            )));
        }
        _ => return Some(Issue::Damaged),
    };
    architecture_issue(arch)
}

pub fn architecture_issue(arch: &str) -> Option<Issue> {
    let native = match HOST {
        "x86" => "i386",
        "powerpc64" if cfg!(target_endian = "little") => "ppc64le",
        "powerpc64" => "ppc64",
        other => other,
    };
    (arch != native).then(|| Issue::Architecture(arch.to_owned()))
}

/// Desktop launches often supply only an ID. Inspect the selected deployments
/// without executing the application or interpreting the exported Exec line.
pub fn flatpak_issue(id: &str, user: bool, system: bool, branch: Option<&str>) -> Option<Issue> {
    use std::{env, path::PathBuf};
    if !crate::flatpak::valid_id(id) {
        return None;
    }
    let account = env::var_os("FLATPAK_USER_DIR")
        .map(PathBuf::from)
        .or_else(|| crate::user_data_dir().map(|d| d.join("flatpak")));
    let global = env::var_os("FLATPAK_SYSTEM_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/var/lib/flatpak"));
    let roots = account
        .into_iter()
        .filter(|_| !system)
        .chain((!user).then_some(global));
    deployment_issue(roots.map(|root| root.join("app").join(id)), branch)
}

fn deployment_issue(
    dirs: impl Iterator<Item = std::path::PathBuf>,
    branch: Option<&str>,
) -> Option<Issue> {
    let mut issue = None;
    for dir in dirs {
        let Ok(link) = std::fs::read_link(dir.join("current")) else {
            continue;
        };
        let Some((arch, channel)) = link.to_str().and_then(|s| s.split_once('/')) else {
            continue;
        };
        if arch.is_empty()
            || !arch.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || matches!(channel, "" | "." | "..")
            || channel.contains('/')
            || branch.is_some_and(|wanted| wanted != channel)
            || !dir.join(&link).join("active").is_dir()
        {
            continue;
        }
        // Leave selection to Flatpak if either installation has a native ref.
        let mismatch = architecture_issue(arch)?;
        issue.get_or_insert(mismatch);
    }
    issue
}

/// A first installation may not have created any of the target directories.
pub fn filesystem(path: &Path) -> io::Result<(u64, bool)> {
    for parent in path.ancestors() {
        let name = CString::new(parent.as_os_str().as_encoded_bytes())?;
        let mut stat = std::mem::MaybeUninit::uninit();
        // SAFETY: name is terminated and the output is read only on success.
        if unsafe { libc::statvfs(name.as_ptr(), stat.as_mut_ptr()) } == 0 {
            let stat = unsafe { stat.assume_init() };
            return Ok((
                stat.f_bavail.saturating_mul(stat.f_frsize),
                stat.f_flag & libc::ST_NOEXEC == 0,
            ));
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::NotFound {
            return Err(err);
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

pub fn check_space(issues: &mut Vec<Issue>, path: &Path, bytes: u64) -> io::Result<()> {
    if filesystem(path)?.0 < bytes.max(1) {
        issues.push(Issue::Space);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_current_flatpak_deployments_without_overriding_native_refs() {
        let root = tempfile::tempdir().unwrap();
        let deploy = |name: &str, arch: &str| {
            let dir = root.path().join(name);
            let target = format!("{arch}/stable");
            std::fs::create_dir_all(dir.join(&target).join("active")).unwrap();
            std::os::unix::fs::symlink(target, dir.join("current")).unwrap();
            dir
        };
        let foreign = deploy("user", "foreign");
        let dirs = || std::iter::once(foreign.clone());
        assert_eq!(
            deployment_issue(dirs(), None),
            architecture_issue("foreign")
        );
        assert_eq!(deployment_issue(dirs(), Some("beta")), None);
        let native = deploy("system", HOST);
        assert_eq!(deployment_issue(dirs().chain([native]), None), None);
        std::fs::remove_file(foreign.join("current")).unwrap();
        std::os::unix::fs::symlink("../system", foreign.join("current")).unwrap();
        assert_eq!(deployment_issue(dirs(), None), None);
    }

    #[test]
    fn checks_abi_and_collects_independent_failures() {
        let file = tempfile::tempfile().unwrap();
        assert_eq!(elf_issue(&file), Some(Issue::Damaged));
        let mut h = *b"\x7fELF\x02\x01\x01\0AI\x02\0\0\0\0\0\0\0\x3e\0";
        file.write_all_at(&h, 0).unwrap();
        assert_eq!(elf_issue(&file), architecture_issue("x86_64"));
        h[18] = 183;
        file.write_all_at(&h, 0).unwrap();
        assert_eq!(elf_issue(&file), architecture_issue("aarch64"));
        for (class, data) in [(1, 1), (2, 2)] {
            h[4] = class;
            h[5] = data;
            file.write_all_at(&h, 0).unwrap();
            assert!(matches!(elf_issue(&file), Some(Issue::Architecture(_))));
        }
        let mut issues = vec![elf_issue(&file).unwrap(), Issue::Damaged];
        check_space(&mut issues, Path::new("/tmp"), u64::MAX).unwrap();
        assert_eq!(issues.len(), 3);
    }
}
