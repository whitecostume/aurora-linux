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
mod tests {
    use super::*;
    use std::env;

    /// A temporary directory with a fixed shape: two folders and two files.
    fn project(tag: &str) -> PathBuf {
        let root = env::temp_dir().join(format!("aurora-editor-rail-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("项目")).unwrap();
        std::fs::create_dir_all(root.join("参考")).unwrap();
        std::fs::write(root.join("笔记.md"), "x\n").unwrap();
        std::fs::write(root.join("a.txt"), "y\n").unwrap();
        root
    }

    #[test]
    fn the_rail_puts_directories_first_then_files() {
        let root = project("order");
        let rows = rail_rows(&root, &[]);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["参考", "项目", "a.txt", "笔记.md"]);
        assert!(rows[0].is_dir && rows[1].is_dir, "folders come first");
        assert!(!rows[2].is_dir && !rows[3].is_dir);
        // Nothing is expanded, so every row is at depth 0.
        assert!(rows.iter().all(|row| row.depth == 0));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn expanding_a_folder_inserts_its_children_under_it() {
        let root = project("expand");
        let folder = root.join("项目");
        std::fs::write(folder.join("子.md"), "z\n").unwrap();
        let rows = rail_rows(&root, std::slice::from_ref(&folder));
        let open = rows
            .iter()
            .position(|row| row.path == folder)
            .expect("the expanded folder is listed");
        assert!(rows[open].expanded);
        let child = rows
            .get(open + 1)
            .expect("the expanded folder's child follows it");
        assert_eq!(child.name, "子.md");
        assert_eq!(child.depth, 1, "a child is one level in");
        assert!(!child.expanded);
        // The collapsed folder is still a plain row with no children under it.
        let other = rows
            .iter()
            .position(|row| row.name == "参考")
            .expect("the other folder is listed");
        assert!(!rows[other].expanded);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_missing_root_lists_nothing_instead_of_failing() {
        // A document opened from a path whose directory was deleted must not
        // take the window down: the rail shows its empty state.
        let rows = rail_rows(Path::new("/definitely/not/a/real/dir"), &[]);
        assert!(rows.is_empty());
    }

    #[test]
    fn dotfiles_stay_out_of_the_rail() {
        let root = project("dot");
        std::fs::write(root.join(".hidden"), "h\n").unwrap();
        let rows = rail_rows(&root, &[]);
        assert!(
            !rows.iter().any(|row| row.name == ".hidden"),
            "a dotfile is the user's business, not the editor's"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_hit_region_is_half_open() {
        // The rail's rows are adjacent, so the bottom edge must not belong to
        // the row above it or two rows would both claim a click.
        let rect = Rect {
            x: 10,
            y: 20,
            width: 100,
            height: 30,
        };
        assert!(rect.contains(10.0, 20.0));
        assert!(rect.contains(109.9, 49.9));
        assert!(!rect.contains(110.0, 30.0), "the right edge is exclusive");
        assert!(!rect.contains(50.0, 50.0), "the bottom edge is exclusive");
    }

    #[test]
    fn a_pointer_over_a_rail_row_reports_that_row() {
        let row = RailRow {
            path: PathBuf::from("/project/notes.txt"),
            name: "notes.txt".to_string(),
            is_dir: false,
            depth: 0,
            expanded: false,
        };
        let hits = vec![
            (
                Rect {
                    x: 6,
                    y: 70,
                    width: 166,
                    height: 27,
                },
                row.clone(),
            ),
            (
                Rect {
                    x: 6,
                    y: 97,
                    width: 166,
                    height: 27,
                },
                RailRow {
                    path: PathBuf::from("/project/docs"),
                    name: "docs".to_string(),
                    is_dir: true,
                    depth: 0,
                    expanded: false,
                },
            ),
        ];
        assert_eq!(
            rail_hover_at(&hits, 10.0, 75.0),
            Some(row.path.clone()),
            "a point inside the first row selects it"
        );
        assert_eq!(
            rail_hover_at(&hits, 10.0, 100.0),
            Some(PathBuf::from("/project/docs")),
            "the row under the pointer wins, not the first row"
        );
        assert_eq!(
            rail_hover_at(&hits, f64::from(RAIL), 75.0),
            None,
            "the rail's right edge is exclusive"
        );
        assert_eq!(
            rail_hover_at(&hits, 10.0, 200.0),
            None,
            "empty rail space has no hover row"
        );
    }
}
