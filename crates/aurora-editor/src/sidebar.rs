//! A fixed project root is independent of the active tab.
#[cfg(test)]
use super::Rect;
use super::{Path, PathBuf, editor};
#[cfg(test)]
const RAIL: i32 = super::view::metrics::RAIL as i32;
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RailRow {
    pub(super) path: PathBuf,
    pub(super) name: String,
    pub(super) is_dir: bool,
    pub(super) depth: i32,
    /// Whether this row's children are shown (always false for a file).
    pub(super) expanded: bool,
}

/// List `dir` for the rail: directories first, then files, each group
/// case-insensitively sorted. Unreadable entries are skipped rather than
/// producing a row nobody can open.
fn rail_entries(dir: &Path) -> Vec<(PathBuf, String, bool)> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<(PathBuf, String, bool)> = read
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            // Dotfiles are the user's business, not the editor's, and the
            // design's rail shows a curated project tree rather than a raw
            // directory listing.
            if name.starts_with('.') {
                return None;
            }
            let is_dir = entry.file_type().ok()?.is_dir();
            Some((path, name, is_dir))
        })
        .collect();
    entries.sort_by(|a, b| {
        // Directories first, then by name, case-insensitively.
        b.2.cmp(&a.2)
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });
    entries
}

/// The rail heading as painted: `.ed-rail-head { text-transform:uppercase }`.
///
/// CSS applies the transform to the translated label, so the draw site does
/// the same. CJK labels have no case and come back unchanged.
pub(super) fn rail_heading() -> String {
    editor::t(editor::Key::Explorer).to_uppercase()
}

#[cfg(test)]
fn rail_hover_at(hits: &[(Rect, RailRow)], x: f64, y: f64) -> Option<PathBuf> {
    if x >= f64::from(RAIL) {
        return None;
    }
    hits.iter()
        .find(|(rect, _)| rect.contains(x, y))
        .map(|(_, row)| row.path.clone())
}

pub fn rail_rows(root: &Path, expanded: &[PathBuf]) -> Vec<RailRow> {
    fn walk(rows: &mut Vec<RailRow>, path: &Path, depth: i32, expanded: &[PathBuf]) {
        for (path, name, is_dir) in rail_entries(path) {
            let open = is_dir && expanded.contains(&path);
            rows.push(RailRow {
                path: path.clone(),
                name,
                is_dir,
                depth,
                expanded: open,
            });
            if open {
                walk(rows, &path, depth + 1, expanded)
            }
        }
    }
    let mut rows = vec![];
    walk(&mut rows, root, 0, expanded);
    rows
}
pub fn project_files(root: PathBuf, tx: std::sync::mpsc::Sender<Vec<PathBuf>>) {
    let mut dirs = vec![root];
    let mut files = vec![];
    while let Some(dir) = dirs.pop() {
        for (p, _, is_dir) in rail_entries(&dir) {
            if is_dir {
                dirs.push(p)
            } else {
                files.push(p)
            }
            if files.len() >= 128 && tx.send(std::mem::take(&mut files)).is_err() {
                return;
            }
        }
    }
    let _ = tx.send(files);
}
#[cfg(test)]
mod tests;
