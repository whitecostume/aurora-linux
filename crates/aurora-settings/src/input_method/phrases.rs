//! Only plain, single-line custom phrases cross the sandbox. Fcitx owns
//! user.dict and history. Neither is a portable text dictionary.
use anyhow::{Context, Result, ensure};
use aurora_appd::{AppId, AppSpace};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::Path,
};
use tempfile::NamedTempFile;

const LIMIT: u64 = 1024 * 1024;
fn read(path: &Path) -> Result<String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    ensure!(file.metadata()?.is_file(), "expected a regular file");
    let mut text = String::new();
    file.take(LIMIT + 1).read_to_string(&mut text)?;
    ensure!(text.len() <= LIMIT as usize, "dictionary too large");
    Ok(text)
}
fn merge(old: &str, extra: &str) -> Result<String> {
    let mut known: std::collections::HashSet<_> = old.lines().collect();
    let mut result = old.to_owned();
    if !result.is_empty() && !result.ends_with('\n') {
        result.push('\n');
    }
    let mut found = false;
    for line in extra
        .lines()
        .filter(|s| !s.is_empty() && !s.starts_with(';'))
    {
        let (prefix, text) = line.split_once('=').context("missing phrase")?;
        let (key, rank) = prefix.split_once(',').context("missing order")?;
        ensure!(
            !key.is_empty()
                && key.len() <= 64
                && key.bytes().all(|b| b.is_ascii_alphabetic())
                && rank.bytes().all(|b| b.is_ascii_digit())
                && rank.parse::<i32>()? > 0
                && !text.is_empty()
                && !text.starts_with(['#', '"'])
                && !text.chars().any(char::is_control),
            "invalid custom phrase"
        );
        found = true;
        if known.insert(line) {
            result.push_str(line);
            result.push('\n');
        }
    }
    ensure!(
        found && result.len() <= LIMIT as usize,
        "empty or oversized dictionary"
    );
    Ok(result)
}
fn write(dir: &Path, text: &str) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(dir)?;
    file.write_all(text.as_bytes())?;
    file.as_file().sync_all()?;
    Ok(file)
}
fn directory(path: &Path) -> Result<File> {
    match fs::create_dir(path) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
        _ => {}
    }
    Ok(OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?)
}
fn pinned(dir: &File) -> std::path::PathBuf {
    format!("/proc/self/fd/{}", dir.as_raw_fd()).into()
}
pub(super) fn transfer(
    import: bool,
    path: &Path,
    reload: impl FnOnce() -> Result<()>,
) -> Result<()> {
    ensure!(path.is_absolute(), "expected absolute path");
    // Pin each sandbox-writable parent before accessing its child. Resolving a
    // symlink here from the host would give it the settings process's access.
    let data = AppSpace::for_current_user(&AppId::parse("org.freedesktop.fcitx5")?)?.data();
    let root = directory(&data)?;
    let fc = directory(&pinned(&root).join("fcitx5"))?;
    let folder = directory(&pinned(&fc).join("pinyin"))?;
    folder.lock()?;
    let dir = pinned(&folder);
    let target = dir.join("customphrase");
    if !import {
        let contents = read(&target)?;
        write(path.parent().context("missing directory")?, &contents)?.persist_noclobber(path)?;
        return Ok(());
    }
    let old = match read(&target) {
        Ok(text) => Some(text),
        Err(e)
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == ErrorKind::NotFound) =>
        {
            None
        }
        Err(e) => return Err(e),
    };
    let text = merge(old.as_deref().unwrap_or_default(), &read(path)?)?;
    write(&dir, &text)?.persist(&target)?;
    if let Err(e) = reload() {
        if let Some(old) = old {
            write(&dir, &old)?.persist(&target)?;
        } else {
            fs::remove_file(&target)?;
        }
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_phrases_only() {
        assert_eq!(
            merge("ab,1=One", "ab,1=One\r\ncd,2=Two").unwrap(),
            "ab,1=One\ncd,2=Two\n"
        );
        for bad in [
            "",
            "a,1=#command",
            "a,1=\"escaped\"",
            "a,0=zero",
            "abc,1=",
            "invalid",
            "a,1=ok\nother",
        ] {
            assert!(merge("", bad).is_err());
        }
    }
}
