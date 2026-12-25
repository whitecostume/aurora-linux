//! Crash recovery is opt-in. A directory lock keeps live windows out of
//! each other's recovery list, including after a process ID is reused.
use super::{App, PathBuf, Tab};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub struct Session {
    dir: PathBuf,
    _lock: fs::File,
    last: Vec<(u64, bool)>,
}
impl Session {
    fn create(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let dir = tempfile::tempdir_in(root)?;
        let lock = fs::File::open(dir.path())?;
        lock.lock()?;
        Ok(Self {
            dir: dir.keep(),
            _lock: lock,
            last: vec![],
        })
    }
    fn available(&self) -> Option<PathBuf> {
        for entry in fs::read_dir(self.dir.parent()?).ok()?.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let dir = entry.path();
            let Ok(file) = fs::File::open(&dir) else {
                continue;
            };
            if file.try_lock().is_err() {
                continue;
            }
            if let Ok(mut files) = fs::read_dir(&dir)
                && files.any(|e| e.is_ok_and(|e| e.path().extension().is_some_and(|x| x == "txt")))
            {
                return Some(dir);
            }
        }
        None
    }
    fn snapshot(&mut self, tabs: &[Tab]) -> io::Result<()> {
        let next: Vec<_> = tabs.iter().map(|t| (t.doc.revision(), t.dirty())).collect();
        if self.last == next {
            return Ok(());
        }
        for i in 0..self.last.len().max(next.len()) {
            let path = self.dir.join(format!("{i}.txt"));
            if let Some(tab) = tabs.get(i).filter(|t| t.dirty()) {
                let mut f = tempfile::NamedTempFile::new_in(&self.dir)?;
                for chunk in tab.doc.body().chunks() {
                    f.write_all(chunk.as_bytes())?
                }
                f.as_file().sync_all()?;
                f.persist(path)?;
            } else if path.try_exists()? {
                fs::remove_file(path)?
            }
        }
        self.last = next;
        Ok(())
    }
}
impl App {
    pub fn drafts_start(&mut self) {
        if std::env::var_os("AURORA_EDITOR_DRAFTS").as_deref() != Some(std::ffi::OsStr::new("1")) {
            return;
        }
        if let Some(root) = aurora_common::settings::data::directory()
            && let Ok(session) = Session::create(&root.join("editor-drafts"))
        {
            self.draft = session.available();
            self.drafts = Some(session)
        }
    }
    pub fn save_draft(&mut self) {
        if let Some(session) = self.drafts.as_mut()
            && let Err(e) = session.snapshot(&self.tabs)
        {
            eprintln!("draft: {e}")
        }
    }
    pub fn restore(&mut self) {
        let Some(dir) = self.draft.take() else { return };
        let Ok(lock) = fs::File::open(&dir) else {
            return;
        };
        if lock.try_lock().is_err() {
            return;
        }
        let mut restored = vec![];
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_file())
                && path.extension().is_some_and(|x| x == "txt")
                && let Ok(text) = fs::read_to_string(&path)
            {
                let mut tab = Tab::blank();
                tab.doc.insert(&text);
                self.add(tab);
                restored.push(path)
            }
        }
        // Only retire the recovered session after the new one is on disk.
        if let Some(s) = self.drafts.as_mut()
            && s.snapshot(&self.tabs).is_ok()
        {
            for path in restored {
                let _ = fs::remove_file(path);
            }
            let _ = fs::remove_dir(&dir);
            self.draft = s.available()
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        for i in 0..self.last.len() {
            let _ = fs::remove_file(self.dir.join(format!("{i}.txt")));
        }
        let _ = fs::remove_dir(&self.dir);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_sessions_are_isolated() {
        let temp = tempfile::tempdir().unwrap();
        let mut a = Session::create(temp.path()).unwrap();
        let b = Session::create(temp.path()).unwrap();
        let mut tab = Tab::blank();
        tab.doc.insert("draft");
        a.snapshot(&[tab]).unwrap();
        assert!(b.available().is_none());
        assert_eq!(fs::read_to_string(a.dir.join("0.txt")).unwrap(), "draft");
        a._lock.unlock().unwrap();
        assert_eq!(b.available(), Some(a.dir.clone()));
        drop(a);
        assert!(b.available().is_none());
    }
}
