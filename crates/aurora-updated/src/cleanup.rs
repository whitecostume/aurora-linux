//! OSTree finalization retains the booted deployment as the single rollback
//! (plus explicit pins). Only after reboot can bootc collect the old layers
//! that were still referenced when it staged the new deployment.
use super::{Inner, Phase, UpdateStatus, deployment_version, read_bootc_status};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::Command,
    sync::{Arc, atomic::Ordering},
    thread,
    time::Duration,
};

fn pair(host: &Value) -> Option<String> {
    let s = &host["status"];
    if s.get("staged")? != &Value::Null
        || s["rollbackQueued"] != false
        || host["spec"]["bootOrder"] != "default"
        || s["readOnly"] == true
    {
        return None;
    }
    let checksum = |slot: &str| {
        s[slot]["ostree"]["checksum"]
            .as_str()
            .filter(|v| !v.is_empty())
    };
    Some(format!("{} {}", checksum("booted")?, checksum("rollback")?))
}

// Persist before reconciliation clears the staged version. A restart or
// interrupted cleanup can then retry without interpreting idle as success.
pub(super) fn record_target(path: &Path, status: &UpdateStatus, host: &Value) {
    if matches!(status.phase, Phase::Staged | Phase::Rebooting)
        && let Some(target) = status.staged.as_ref()
        && deployment_version(&host["status"]["booted"]).as_ref() == Some(target)
        && let Some(key) = pair(host)
        && let Err(err) = fs::write(path.with_file_name("update-cleanup.pending"), key)
    {
        eprintln!("cannot record post-update cleanup: {err}");
    }
}

pub(super) fn schedule(inner: Arc<Inner>) {
    let pending = inner.state_path.with_file_name("update-cleanup.pending");
    let Ok(key) = fs::read_to_string(&pending) else {
        return;
    };
    thread::spawn(move || {
        // The D-Bus service itself is wanted by multi-user.target. Never
        // hold its startup or the update lock while waiting for that target.
        for _ in 0..120 {
            if Command::new("systemctl")
                .args(["is-active", "--quiet", "multi-user.target"])
                .status()
                .is_ok_and(|s| s.success())
                && inner.begin_system(true).is_ok()
            {
                let result = collect(&inner.bootc, &key);
                inner.busy.store(false, Ordering::SeqCst);
                inner.system_busy.store(false, Ordering::SeqCst);
                match result {
                    Ok(()) => {
                        if let Err(err) = fs::remove_file(&pending) {
                            eprintln!("cannot clear cleanup marker: {err}");
                        }
                    }
                    Err(err) => eprintln!("post-update cleanup deferred: {err:#}"),
                }
                return;
            }
            thread::sleep(Duration::from_secs(5));
        }
        eprintln!("post-update cleanup deferred until next service start");
    });
}

fn check_retention(host: &Value) -> Result<()> {
    let status = &host["status"];
    if let Some(others) = status["otherDeployments"].as_array() {
        let root = &status["booted"]["ostree"]["stateroot"];
        ensure!(
            !others
                .iter()
                .any(|entry| entry["pinned"] != true && entry["ostree"]["stateroot"] == *root),
            "OSTree retained an extra unpinned deployment in the current stateroot"
        );
    }
    Ok(())
}

fn collect(bootc: &Path, key: &str) -> Result<()> {
    let verify = || {
        let host = read_bootc_status(bootc).context("cannot read bootc status")?;
        ensure!(
            pair(&host).as_deref() == Some(key),
            "deployment changed or update pending"
        );
        Ok::<_, anyhow::Error>(host)
    };
    verify()?;
    // This internal command is specific to the image's pinned bootc.
    // Let bootc take the sysroot lock and trace all deployment references,
    // including pinned and bound images. Never undeploy by numeric index.
    let version = Command::new(bootc).arg("--version").output()?;
    ensure!(
        version.status.success()
            && String::from_utf8_lossy(&version.stdout).trim() == "bootc 1.17.6",
        "unsupported bootc cleanup version"
    );
    let before = free_bytes();
    let result = Command::new(bootc)
        .args(["internals", "cleanup"])
        .status()?;
    ensure!(result.success(), "bootc cleanup exited with {result}");
    check_retention(&verify()?)?;
    eprintln!(
        "post-update cleanup completed for {key}, sysroot available bytes: {before:?} -> {:?}",
        free_bytes()
    );
    Ok(())
}

fn free_bytes() -> Option<u64> {
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: the path is NUL terminated and a successful call fills stats.
    unsafe {
        if libc::statvfs(c"/sysroot".as_ptr(), stats.as_mut_ptr()) != 0 {
            return None;
        }
        let stats = stats.assume_init();
        stats.f_bavail.checked_mul(stats.f_frsize)
    }
}

#[cfg(test)]
mod tests;
