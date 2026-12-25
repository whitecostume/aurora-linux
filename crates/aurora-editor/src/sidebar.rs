//! Directory listing, expansion, hit testing and rail painting.

use super::view::{RAIL, RAIL_HEAD, RAIL_ROW, TOOLBAR};
use super::{App, Path, PathBuf, Rect, editor};
use aurora_text::{RasterSurface, TextWeight, WEIGHT_BODY, WEIGHT_TITLE};

/// One visible row in the editor's resource rail.
///
/// The rail is a two-level tree: the directory holding the open document, its
/// subdirectories, and the files directly inside it (plus the contents of any
/// expanded subdirectory). Deeper nesting is reachable by reopening the rail's
/// root — the design's `.ed-rail` is 178 px, which cannot hold a deep tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RailRow {
    pub(super) path: PathBuf,
    pub(super) name: String,
    pub(super) is_dir: bool,
    /// 0 for the root's own entries, 1 for an expanded folder's children.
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

/// The rail row under a pointer position, if the pointer is inside the rail.
///
/// Separate from `App` so the hover hit-test can be unit tested without a
/// Wayland connection; the rectangles come from the last painted frame.
fn rail_hover_at(hits: &[(Rect, RailRow)], x: f64, y: f64) -> Option<PathBuf> {
    if x >= f64::from(RAIL) {
        return None;
    }
    hits.iter()
        .find(|(rect, _)| rect.contains(x, y))
        .map(|(_, row)| row.path.clone())
}

/// Build the rail's visible rows for `root` with `expanded` open.
fn rail_rows(root: &Path, expanded: &[PathBuf]) -> Vec<RailRow> {
    let mut rows = Vec::new();
    for (path, name, is_dir) in rail_entries(root) {
        let open = is_dir && expanded.contains(&path);
        rows.push(RailRow {
            path: path.clone(),
            name,
            is_dir,
            depth: 0,
            expanded: open,
        });
        if open {
            for (child, child_name, child_dir) in rail_entries(&path) {
                rows.push(RailRow {
                    path: child,
                    name: child_name,
                    is_dir: child_dir,
                    depth: 1,
                    expanded: false,
                });
            }
        }
    }
    rows
}

impl App {
    /// Track the rail row under the pointer for the design's `.ed-item:hover`.
    ///
    /// Motion arrives even when no button is down, so the row gets the `card`
    /// background before a click; opening a prompt clears it because the card
    /// covers the rail.
    pub(super) fn hover_rail(&mut self, x: f64, y: f64) {
        let hovered = if self.prompt.is_some() {
            None
        } else {
            rail_hover_at(&self.rail_hits, x, y)
        };
        if hovered != self.hovered_rail {
            self.hovered_rail = hovered;
            self.needs_redraw = true;
        }
    }

    /// Draw the design's `.ed-rail`: a headed tree of the current
    /// directory, with the open document highlighted.
    pub(super) fn draw_rail(
        &mut self,
        canvas: &mut RasterSurface,
        height: i32,
        feedback: &mut aurora_ui::Feedback,
    ) {
        feedback.sample(self.palette.tokens.reduce_motion);
        let palette = self.palette;
        let toolbar = self.chrome_px(TOOLBAR);
        let head = self.chrome_px(RAIL_HEAD);
        let row_height = self.chrome_px(RAIL_ROW);
        let rail = Rect {
            x: 0,
            y: toolbar,
            width: RAIL,
            height: height - toolbar,
        };
        canvas.fill_rect(rail.x, rail.y, rail.width, rail.height, palette.gutter);
        canvas.fill_rect(
            rail.x + rail.width - 1,
            rail.y,
            1,
            rail.height,
            palette.card,
        );

        // The heading is `.ed-rail-head`: text left, the design's `more` icon
        // right. The root name used to sit in that right slot at 8 px, below
        // the localization minimum, so it is gone rather than shrunk further.
        canvas.fill_rect(rail.x, rail.y, rail.width, head, palette.gutter);
        canvas.fill_rect(rail.x, rail.y + head, rail.width, 1, palette.card);
        let heading_style = self
            .chrome_style(8.5, 12.0, "Inter")
            .weight(WEIGHT_TITLE)
            .tracking(0.12);
        self.text.draw_styled(
            canvas,
            &rail_heading(),
            rail.x + 15,
            rail.y + 9,
            (rail.width - 30) as f32,
            heading_style,
            palette.gutter_text,
        );
        // `.sic[data-icon=more]`: three solid 2 px dots, right-aligned with
        // the heading's 15 px inset. Square pixels keep the text-3 weight; a
        // rounded 2 px block anti-aliases down to roughly a third of it and
        // disappears against the rail.
        for dot in 0..3 {
            canvas.fill_rect(
                rail.x + rail.width - 25 + dot * 4,
                rail.y + 13,
                2,
                2,
                palette.gutter_text,
            );
        }

        let rows = rail_rows(&self.rail_root, &self.rail_expanded);
        self.rail_hits.clear();
        let capacity = ((rail.height - head - 4) / row_height).max(0) as usize;
        let current = self.tabs[self.active_tab]
            .document
            .path()
            .map(Path::to_path_buf);
        self.rail_scroll = self.rail_scroll.min(rows.len().saturating_sub(capacity));
        for (index, row) in rows
            .iter()
            .skip(self.rail_scroll)
            .take(capacity)
            .enumerate()
        {
            let y = rail.y + head + 4 + index as i32 * row_height;
            let rect = Rect {
                x: rail.x + 6,
                y,
                width: rail.width - 12,
                height: row_height,
            };
            let is_current = !row.is_dir && current.as_deref() == Some(row.path.as_path());
            let is_hovered = self.hovered_rail.as_deref() == Some(row.path.as_path());
            // `.ed-item:hover` paints `--card`; `.ed-item.on` paints the 14 %
            // `--accent-soft`. Hover follows the delivery's later rule, so it
            // wins when the pointer is over the current row.
            let amount = feedback.hover_amount(rect.into(), is_hovered);
            if is_current {
                canvas.fill_rounded_rect(
                    rect.x as f32,
                    rect.y as f32,
                    rect.width as f32,
                    rect.height as f32,
                    6.0,
                    palette.accent_soft,
                );
            }
            if amount > 0. {
                canvas.fill_rounded_rect(
                    rect.x as f32,
                    rect.y as f32,
                    rect.width as f32,
                    rect.height as f32,
                    6.0,
                    aurora_ui::fade_color(palette.card, amount),
                );
            }
            let inset = 4 + row.depth * 14;
            if row.is_dir {
                // An amber folder block and a chevron that turns when open.
                canvas.fill_rounded_rect(
                    (rect.x + inset) as f32,
                    (rect.y + 9) as f32,
                    10.0,
                    8.0,
                    2.0,
                    palette.find_current,
                );
                canvas.fill_rounded_rect(
                    (rect.x + inset) as f32,
                    (rect.y + 8) as f32,
                    5.0,
                    3.0,
                    1.0,
                    palette.find_current,
                );
            } else {
                canvas.fill_rounded_rect(
                    (rect.x + inset) as f32,
                    (rect.y + 8) as f32,
                    8.0,
                    10.0,
                    2.0,
                    palette.gutter_text,
                );
            }
            let row_style = self.chrome_style(10.0, 14.0, "Inter").weight(WEIGHT_BODY);
            let row_width = (rect.width - inset - 22) as f32;
            // `.ed-item` is nowrap: a long translated folder name ellipsizes
            // instead of wrapping into the next row's 27 px band.
            let label = self.fit_line(&row.name, row_style, row_width);
            self.text.draw_styled(
                canvas,
                &label,
                rect.x + inset + 16,
                rect.y + 7,
                row_width,
                row_style,
                if is_current {
                    palette.accent
                } else {
                    // `.ed-item { color: var(--text-2) }`, not the body text
                    // token; the file and folder rows are secondary chrome.
                    palette.secondary
                },
            );
            self.rail_hits.push((rect, row.clone()));
        }

        // An empty root says so rather than showing a blank panel.
        if rows.is_empty() {
            self.text.draw(
                canvas,
                &editor::t(editor::Key::EmptyFolder),
                rail.x + 15,
                rail.y + head + 12,
                (rail.width - 30) as f32,
                9.0,
                13.0,
                "Inter",
                TextWeight::NORMAL,
                palette.gutter_text,
            );
        }
    }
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
