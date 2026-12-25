//! Picker, local file drops and document persistence.

use super::tabs::EditorTab;
use super::{
    App, Document, DropPayload, Path, PathBuf, PromptKind, Result, Status, editor, env, mpsc,
};
use std::{thread, time::SystemTime};

impl App {
    /// The default directory for the open/save prompt.
    pub(super) fn default_directory(&self) -> PathBuf {
        if let Some(path) = self.tabs[self.active_tab].document.path()
            && let Some(parent) = path.parent()
        {
            return parent.to_path_buf();
        }
        env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    /// Spawn `aurora-picker` asynchronously for the visible menu "Open" button.
    /// Cancelling the picker leaves the active tab, cursor and unsaved edits
    /// completely untouched (UF2).
    pub(super) fn launch_file_picker(&mut self) {
        if self.picker_rx.is_some() {
            return;
        }
        let start = self.default_directory();
        let picker_bin = env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("aurora-picker")))
            .filter(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from("aurora-picker"));
        let (tx, rx) = mpsc::channel();
        self.picker_rx = Some(rx);
        thread::spawn(move || {
            let stamp = SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let out_path = env::temp_dir().join(format!(
                "aurora-editor-open-{}-{stamp}.txt",
                std::process::id()
            ));
            let _ = std::fs::remove_file(&out_path);
            let status = std::process::Command::new(&picker_bin)
                .arg("--start")
                .arg(&start)
                .arg("--out")
                .arg(&out_path)
                .status();
            let chosen = match status {
                Ok(s) if s.success() => std::fs::read_to_string(&out_path)
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from),
                _ => None,
            };
            let _ = std::fs::remove_file(&out_path);
            let _ = tx.send(chosen);
        });
    }

    pub(super) fn poll_picker(&mut self) {
        let Some(rx) = self.picker_rx.take() else {
            return;
        };
        match rx.try_recv() {
            Ok(Some(path)) => {
                // If already open in another tab, focus it; if the current tab is
                // non-empty or modified, open in a fresh tab to preserve unsaved work.
                if let Some(existing) = self.find_open_tab(&path) {
                    self.switch_to_tab(existing);
                } else {
                    let untouched_empty = self.tabs[self.active_tab].document.path().is_none()
                        && !self.tabs[self.active_tab].document.modified()
                        && self.tabs[self.active_tab].document.text().is_empty();
                    if !untouched_empty {
                        self.new_tab();
                    }
                    if let Err(err) = self.open_file(&path) {
                        eprintln!("picker open failed: {err}");
                    } else if let Some(parent) = path.parent() {
                        self.rail_root = parent.to_path_buf();
                    }
                }
                self.needs_redraw = true;
            }
            Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                // Picker cancelled: preserve active tab, cursor, and unsaved edits.
                self.needs_redraw = true;
            }
            Err(mpsc::TryRecvError::Empty) => {
                self.picker_rx = Some(rx);
            }
        }
    }

    pub(super) fn open_file(&mut self, path: &Path) -> Result<()> {
        match Document::open(path) {
            Ok(document) => {
                self.tabs[self.active_tab] = EditorTab::new(document);
                self.status = Some(Status::Opened(path.display().to_string()));
                self.refresh_title();
                Ok(())
            }
            Err(err) => {
                self.status = Some(Status::OpenFailed {
                    path: path.display().to_string(),
                    error: err.to_string(),
                });
                Err(err.into())
            }
        }
    }

    /// Open the first local file from a drop.
    pub(super) fn apply_drop(&mut self, payload: DropPayload) {
        let paths = if payload.uri_list {
            parse_uri_list(&payload.text)
        } else {
            payload
                .text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(PathBuf::from)
                .collect()
        };
        let Some(path) = paths.into_iter().find(|path| path.is_file()) else {
            return;
        };
        if self.tabs[self.active_tab]
            .document
            .path()
            .is_some_and(|open| open == path.as_path())
        {
            self.status = Some(Status::Opened(path.display().to_string()));
            self.drop_log("same", &path);
        } else {
            match self.open_file(&path) {
                Ok(()) => self.drop_log("open", &path),
                Err(err) => eprintln!("drop open failed: {err}"),
            }
        }
        self.needs_redraw = true;
    }

    /// Test-only: append a line to `$AURORA_EDITOR_DROP_LOG` from the code
    /// that actually opens the dropped file.
    fn drop_log(&self, action: &str, path: &Path) {
        let Some(log) = env::var_os("AURORA_EDITOR_DROP_LOG") else {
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

    pub(super) fn save(&mut self) -> bool {
        if self.tabs[self.active_tab].document.path().is_none() {
            let directory = self.default_directory();
            self.open_prompt(
                PromptKind::SaveAs,
                &format!(
                    "{}/{}",
                    directory.display(),
                    editor::t(editor::Key::UntitledFile)
                ),
            );
            return false;
        }
        match self.tabs[self.active_tab].document.save() {
            Ok(()) => {
                self.status = Some(Status::Saved(
                    self.tabs[self.active_tab]
                        .document
                        .path()
                        .map(|path| path.display().to_string())
                        .unwrap_or_default(),
                ));
                self.refresh_title();
                true
            }
            Err(err) => {
                self.status = Some(Status::SaveFailed(err.to_string()));
                false
            }
        }
    }

    pub(super) fn save_as(&mut self, path: &Path) {
        match self.tabs[self.active_tab].document.save_as(path) {
            Ok(()) => {
                self.status = Some(Status::Saved(path.display().to_string()));
                self.refresh_title();
            }
            Err(err) => {
                self.status = Some(Status::SaveAsFailed {
                    path: path.display().to_string(),
                    error: err.to_string(),
                });
            }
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
}
