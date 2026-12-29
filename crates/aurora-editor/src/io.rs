//! The asynchronous picker never owns the active buffer. Commit only after a
//! successful decode or a durable write, with the originating tab still modal.
use super::{
    App, Path, PathBuf, Tab,
    codec::Encoding,
    dialogs::Modal,
    document::Document,
    editor::{Key, one, t, two},
};
use anyhow::{Result, ensure};
use std::{
    fs,
    io::Write,
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
    sync::mpsc,
    thread,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp(u64, u64, u64, i64, i64);
impl From<fs::Metadata> for Stamp {
    fn from(m: fs::Metadata) -> Self {
        Self(m.dev(), m.ino(), m.len(), m.ctime(), m.ctime_nsec())
    }
}
fn stamp(p: &Path) -> Option<Stamp> {
    fs::metadata(p).ok().map(Stamp::from)
}
pub struct Picker {
    rx: mpsc::Receiver<Result<Option<PathBuf>>>,
    save: Option<Save>,
}
#[derive(Clone, Copy, Default)]
pub struct Save {
    pub close: Option<bool>,
    pub encoding: Option<Encoding>,
}
impl Tab {
    pub fn read(path: &Path, enc: Option<Encoding>) -> Result<Self> {
        let before = fs::metadata(path)?;
        ensure!(before.is_file(), "{}", t(Key::InvalidText));
        let stamp = Some(Stamp::from(before));
        let bytes = fs::read(path)?;
        ensure!(stamp == self::stamp(path), "{}", t(Key::External));
        let encoding = enc.unwrap_or_else(|| Encoding::detect(&bytes));
        let has_bom = bytes.starts_with(b"\xff\xfe") || bytes.starts_with(b"\xfe\xff");
        let text = encoding.decode(&bytes)?;
        // Mixed endings retain their individual CR characters on a normal save.
        let crlf = text.contains("\r\n")
            && text
                .match_indices('\n')
                .all(|(i, _)| i > 0 && text.as_bytes()[i - 1] == b'\r');
        let doc = if crlf {
            Document::from_text(&text.replace("\r\n", "\n"))
        } else {
            Document::from_text(&text)
        };
        let mut tab = Self {
            doc,
            encoding,
            utf16_without_bom: !has_bom && matches!(encoding, Encoding::Le | Encoding::Be),
            crlf,
            saved_crlf: crlf,
            path: Some(path.to_owned()),
            stamp,
            ..Self::blank()
        };
        tab.wrap = tab.lang() == "Markdown";
        tab.outline();
        Ok(tab)
    }
    pub fn write(
        &mut self,
        path: &Path,
        expected: Option<Stamp>,
        encoding: Encoding,
    ) -> Result<()> {
        let mut text = self.doc.body().to_string();
        if self.crlf {
            text = text.replace("\r\n", "\n").replace('\n', "\r\n")
        }
        let data = encoding.encode(&text)?;
        let omit_bom = self.utf16_without_bom && encoding == self.encoding;
        let data = if omit_bom { &data[2..] } else { &data[..] };
        let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        file.write_all(data)?;
        if expected.is_some() {
            ensure!(fs::metadata(path)?.is_file(), "{}", t(Key::InvalidText));
            let old = fs::OpenOptions::new().write(true).open(path)?;
            file.as_file()
                .set_permissions(old.metadata()?.permissions())?;
        }
        file.as_file().sync_all()?;
        ensure!(stamp(path) == expected, "{}", t(Key::External));
        if expected.is_some() {
            file.persist(path)?;
        } else {
            file.persist_noclobber(path)?;
        }
        fs::File::open(path.parent().unwrap_or(Path::new(".")))?.sync_all()?;
        self.path = Some(path.to_owned());
        self.stamp = stamp(path);
        self.encoding = encoding;
        self.utf16_without_bom = omit_bom;
        self.saved_crlf = self.crlf;
        self.doc.mark_saved();
        self.external = false;
        self.ignore_change = false;
        self.outline();
        Ok(())
    }
}
fn pick(start: PathBuf, name: Option<String>) -> Result<Option<PathBuf>> {
    let picker = std::env::current_exe()?.with_file_name("aurora-picker");
    let dest = tempfile::tempdir()?;
    let out = dest.path().join("choice");
    let mut cmd = std::process::Command::new(if picker.is_file() {
        picker
    } else {
        PathBuf::from("aurora-picker")
    });
    if let Some(name) = name {
        cmd.arg("--save").arg("--name").arg(name);
    }
    if !cmd
        .arg("--start")
        .arg(start)
        .arg("--out")
        .arg(&out)
        .status()?
        .success()
        || !out.is_file()
    {
        return Ok(None);
    }
    let path = PathBuf::from(std::ffi::OsString::from_vec(fs::read(out)?));
    Ok(path.is_absolute().then_some(path))
}
fn resolve(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_owned())
}
impl App {
    pub fn picker(&mut self, save: Option<Save>) {
        if self.pending.is_some() {
            return;
        }
        let start = self
            .tab()
            .path
            .as_deref()
            .and_then(Path::parent)
            .unwrap_or(&self.root)
            .to_owned();
        let name = save.map(|_| {
            if self.tab().path.is_some() {
                self.tab().name()
            } else {
                t(Key::UntitledFile)
            }
        });
        let (tx, rx) = mpsc::channel();
        self.pending = Some(Picker { rx, save });
        thread::spawn(move || {
            let _ = tx.send(pick(start, name));
        });
    }
    pub fn poll_picker(&mut self) -> bool {
        let Some(p) = self.pending.as_ref() else {
            return false;
        };
        let result = match p.rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => Ok(None),
            Ok(r) => r,
        };
        let save = p.save;
        self.pending = None;
        match result {
            Ok(Some(p)) => {
                self.modal = None;
                self.project = None;
                if let Some(save) = save {
                    self.save_to(resolve(&p), save)
                } else {
                    self.open(&p)
                }
            }
            Ok(None) => {}
            Err(e) => self.error = Some(one(Key::SaveFailed, e)),
        }
        true
    }
    pub fn open(&mut self, path: &Path) {
        let p = resolve(path);
        if let Some(i) = self
            .tabs
            .iter()
            .position(|tab| tab.path.as_ref() == Some(&p))
        {
            self.switch(i)
        } else {
            match Tab::read(&p, None) {
                Ok(tab) => self.add(tab),
                Err(e) => {
                    self.error = Some(two(Key::OpenFailed, p.display(), e));
                    return;
                }
            }
        }
        if self.width <= 940 {
            self.side = false
        }
        self.check_disk()
    }
    pub fn check_disk(&mut self) {
        if let Some(path) = &self.tab().path {
            let changed = stamp(path) != self.tab().stamp;
            self.tab_mut().external = changed;
            if !changed {
                self.tab_mut().ignore_change = false
            }
        }
    }
    pub fn reload(&mut self, enc: Option<Encoding>) {
        if let Some(p) = self.tab().path.clone() {
            match Tab::read(&p, enc) {
                Ok(tab) => {
                    self.tabs[self.active] = tab;
                    self.switch(self.active)
                }
                Err(e) => self.error = Some(two(Key::OpenFailed, p.display(), e)),
            }
        }
    }
    pub fn save(&mut self, save: Save) {
        if let Some(p) = self.tab().path.clone() {
            self.save_to(p, save)
        } else {
            self.picker(Some(save))
        }
    }
    fn save_to(&mut self, p: PathBuf, save: Save) {
        if self.tab().path.as_ref() == Some(&p) {
            self.check_disk();
            if self.tab().external {
                self.tab_mut().ignore_change = false;
                self.error = None;
                return;
            }
            self.commit(p, self.tab().stamp, save)
        } else if self.tabs.iter().any(|tab| tab.path.as_ref() == Some(&p)) {
            self.error = Some(t(Key::AlreadyOpen))
        } else if let Some(s) = stamp(&p) {
            self.modal = Some(Modal::Overwrite(p, s, save))
        } else {
            self.commit(p, None, save)
        }
    }
    pub fn commit(&mut self, p: PathBuf, stamp: Option<Stamp>, save: Save) {
        let enc = save.encoding.unwrap_or(self.tab().encoding);
        match self.tab_mut().write(&p, stamp, enc) {
            Ok(()) => {
                self.error = None;
                if let Some(window) = save.close {
                    self.finish_close(window)
                }
            }
            Err(e) => self.error = Some(two(Key::SaveAsFailed, p.display(), e)),
        }
    }
    pub fn apply_drop(&mut self, payload: aurora_ui::app::DropPayload) {
        let paths = if payload.uri_list {
            parse_uri_list(&payload.text)
        } else {
            payload.text.lines().map(PathBuf::from).collect()
        };
        for path in paths {
            if path.is_dir() {
                let root = resolve(&path);
                self.root = root.clone();
                self.expanded.clear();
                self.side = true;
                self.home = false;
                self.error = None;
                self.refresh_tree();
                self.drop_log("dir", &root);
            } else if path.is_file() {
                let same = self.tab().path.as_ref() == Some(&resolve(&path));
                self.open(&path);
                if self.error.is_none() {
                    self.drop_log(if same { "same" } else { "open" }, &path)
                }
            }
        }
    }
    /// Test-only: append a line to `$AURORA_EDITOR_DROP_LOG` from the code
    /// that actually opens the dropped file.
    fn drop_log(&self, action: &str, path: &Path) {
        let Some(log) = std::env::var_os("AURORA_EDITOR_DROP_LOG") else {
            return;
        };
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
        {
            let _ = writeln!(file, "{action} {}", path.display());
        }
    }
}
/// Parse a `text/uri-list` payload into local paths.
///
/// RFC 2483: one URI per line, lines starting with `#` are comments, and the
/// line ending may be CRLF. Only `file://` URIs with no remote host are
/// returned; the percent escapes are decoded so a name with a space or
/// non-ASCII character survives the round trip.
fn parse_uri_list(payload: &str) -> Vec<PathBuf> {
    payload
        .lines()
        .map(|line| line.trim_end_matches('\r').trim())
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(file_uri_to_path)
        .collect()
}

fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // `file://localhost/path` is local; any other host is a network share
    // this editor cannot open.
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let source = rest.as_bytes();
    let mut bytes = Vec::with_capacity(source.len());
    let mut index = 0;
    while index < source.len() {
        if source[index] == b'%' {
            let hex = source.get(index + 1..index + 3)?;
            let value = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
            bytes.push(value);
            index += 3;
        } else {
            bytes.push(source[index]);
            index += 1;
        }
    }
    String::from_utf8(bytes).ok().map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_roundtrip_and_failed_conversion_preserve_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.txt");
        for encoding in crate::codec::ENCODINGS {
            let text = if encoding == Encoding::Gb18030 {
                "中文🙂\r\nabc\r\n"
            } else {
                "中文\r\nabc\r\n"
            };
            let bytes = encoding.encode(text).unwrap();
            fs::write(&path, &bytes).unwrap();
            let mut tab = Tab::read(&path, None).unwrap();
            assert!(tab.crlf);
            assert_eq!(tab.encoding, encoding);
            tab.write(&path, tab.stamp, encoding).unwrap();
            assert_eq!(fs::read(&path).unwrap(), bytes);
            tab.doc.insert("🙂");
            let other = dir.path().join("other.txt");
            assert!(tab.write(&other, None, Encoding::Gbk).is_err());
            assert!(!other.exists() && tab.dirty());
            assert_eq!(tab.path.as_ref(), Some(&path));
            assert_eq!(fs::read(&path).unwrap(), bytes)
        }
    }
    #[test]
    fn shared_chinese_subset_round_trips_without_a_false_encoding_guarantee() {
        let bytes = Encoding::Gb18030.encode("中文").unwrap();
        assert_eq!(bytes, Encoding::Gbk.encode("中文").unwrap());
        let enc = Encoding::detect(&bytes);
        assert_eq!(enc.encode(&enc.decode(&bytes).unwrap()).unwrap(), bytes)
    }
    #[test]
    fn external_change_blocks_even_a_previously_confirmed_write() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("file");
        fs::write(&p, "old").unwrap();
        let mut tab = Tab::read(&p, None).unwrap();
        tab.doc.insert("change");
        fs::write(&p, "external").unwrap();
        assert!(tab.write(&p, tab.stamp, tab.encoding).is_err());
        assert!(tab.dirty());
        assert_eq!(fs::read_to_string(&p).unwrap(), "external");
    }
    #[test]
    fn uri_list_yields_only_local_paths() {
        let payload = "# a comment\r\nfile:///home/u/a%20b.txt\r\n\
                       file://localhost/home/u/c.txt\r\n\
                       file://server/share/d.txt\r\n\r\n";
        assert_eq!(
            parse_uri_list(payload),
            [
                PathBuf::from("/home/u/a b.txt"),
                PathBuf::from("/home/u/c.txt")
            ]
        );
    }

    #[test]
    fn a_malformed_escape_is_skipped_not_guessed() {
        assert_eq!(parse_uri_list("file:///home/u/%zz"), Vec::<PathBuf>::new());
        assert_eq!(
            parse_uri_list("file:///home/u/%E6%96%87.txt"),
            [PathBuf::from("/home/u/文.txt")]
        );
    }

    #[test]
    fn dropping_a_directory_switches_project_root_and_shows_sidebar() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("my-project");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("README.md"), "hello").unwrap();
        let mut app = App::new(&aurora_common::settings::Settings::default(), None);
        app.side = false;
        let uri = format!("file://{}\r\n", project.display());
        app.apply_drop(aurora_ui::app::DropPayload {
            uri_list: true,
            mime: "text/uri-list".into(),
            text: uri,
            action: aurora_ui::app::AppDndAction::Copy,
            x: 120.0,
            y: 120.0,
        });
        assert_eq!(app.root, resolve(&project));
        assert!(app.side);
        assert!(!app.home);
        assert!(app.tree.iter().any(|row| row.name == "README.md"));
    }
}
