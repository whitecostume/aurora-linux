//! UF3 system file picker model: XDG Portal `FileChooser` glob/MIME filters,
//! clickable parent path breadcrumbs, expandable directory tree, and responsive
//! small-window / narrow / high-scale layout geometry.

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path, PathBuf},
};

/// One XDG Desktop Portal `FileChooser` filter rule (`(u, s)`):
/// `kind == 0` is a glob pattern (`*.blend`), `kind == 1` is a MIME type (`image/png`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterRule {
    pub kind: u32,
    pub pattern: String,
}

/// One named filter entry (`(s, a(us))`) such as `Blender files (*.blend)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterSpec {
    pub label: String,
    pub rules: Vec<FilterRule>,
}

/// JSON payload exchanged between `aurora-portal` and `aurora-picker` via
/// `--filters-file`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterPayload {
    pub filters: Vec<FilterSpec>,
    pub current_filter: Option<usize>,
}

impl FilterSpec {
    pub fn all_files(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            rules: vec![FilterRule {
                kind: 0,
                pattern: "*".to_string(),
            }],
        }
    }

    pub fn is_catch_all(&self) -> bool {
        self.rules.iter().any(|rule| {
            (rule.kind == 0 && matches!(rule.pattern.trim(), "*" | "*.*"))
                || (rule.kind == 1 && rule.pattern.trim() == "*/*")
        })
    }

    /// Match a regular file name/path against this filter's glob and MIME rules.
    /// Directories are always navigable and handled before calling this.
    pub fn matches_file(&self, name: &str, path: &Path) -> bool {
        if self.rules.is_empty() || self.is_catch_all() {
            return true;
        }
        self.rules.iter().any(|rule| match rule.kind {
            0 => glob_matches(&rule.pattern, name),
            1 => mime_matches(&rule.pattern, name, path),
            _ => false,
        })
    }
}

/// Ensure a filter list always has a usable active index and an "All files"
/// catch-all choice when the caller supplied restrictive filters.
pub fn normalize_filters(
    mut payload: FilterPayload,
    all_files_label: &str,
    directory_mode: bool,
) -> (Vec<FilterSpec>, usize) {
    if directory_mode {
        return (Vec::new(), 0);
    }
    if payload.filters.is_empty() {
        return (vec![FilterSpec::all_files(all_files_label)], 0);
    }
    if !payload.filters.iter().any(FilterSpec::is_catch_all) {
        payload.filters.push(FilterSpec::all_files(all_files_label));
    }
    let active = payload
        .current_filter
        .filter(|&i| i < payload.filters.len())
        .unwrap_or(0);
    (payload.filters, active)
}

/// Case-insensitive glob matcher supporting `*`, `?`, and `[...]` classes
/// (matching XDG Portal `*.blend`, `*.[pP][nN][gG]`, etc.).
pub fn glob_matches(pattern: &str, text: &str) -> bool {
    let pat: Vec<char> = pattern.trim().chars().collect();
    let txt: Vec<char> = text.chars().collect();
    glob_match_slice(&pat, &txt, false) || glob_match_slice(&pat, &txt, true)
}

fn glob_match_slice(pat: &[char], txt: &[char], fold_case: bool) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;
    let eq = |a: char, b: char| {
        if fold_case {
            a.eq_ignore_ascii_case(&b)
        } else {
            a == b
        }
    };
    while ti < txt.len() {
        if pi < pat.len() && pat[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if pi < pat.len() && pat[pi] == '?' {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == '[' {
            if let Some((matched, next_pi)) = match_char_class(&pat[pi..], txt[ti], fold_case)
                && matched
            {
                pi += next_pi;
                ti += 1;
                continue;
            }
            if let Some(sp) = star_pi {
                pi = sp + 1;
                star_ti += 1;
                ti = star_ti;
            } else {
                return false;
            }
        } else if pi < pat.len() && eq(pat[pi], txt[ti]) {
            pi += 1;
            ti += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < pat.len() && pat[pi] == '*' {
        pi += 1;
    }
    pi == pat.len()
}

fn match_char_class(pat: &[char], ch: char, fold_case: bool) -> Option<(bool, usize)> {
    let mut i = 1;
    let negate = pat.get(i).is_some_and(|&c| c == '!' || c == '^');
    if negate {
        i += 1;
    }
    let mut matched = false;
    while i < pat.len() {
        if pat[i] == ']' {
            return Some((if negate { !matched } else { matched }, i + 1));
        }
        let c = pat[i];
        if i + 2 < pat.len() && pat[i + 1] == '-' && pat[i + 2] != ']' {
            let end = pat[i + 2];
            let (lo, hi, target) = if fold_case {
                (
                    c.to_ascii_lowercase(),
                    end.to_ascii_lowercase(),
                    ch.to_ascii_lowercase(),
                )
            } else {
                (c, end, ch)
            };
            if target >= lo && target <= hi {
                matched = true;
            }
            i += 3;
        } else {
            let hit = if fold_case {
                c.eq_ignore_ascii_case(&ch)
            } else {
                c == ch
            };
            if hit {
                matched = true;
            }
            i += 1;
        }
    }
    None
}

/// Match an XDG MIME pattern (exact `image/png` or wildcard `image/*` / `*/*`)
/// against a file's extension.
pub fn mime_matches(pattern: &str, name: &str, _path: &Path) -> bool {
    let pat = pattern.trim().to_ascii_lowercase();
    if pat == "*/*" {
        return true;
    }
    let Some(ext) = Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
    else {
        return false;
    };
    let mime = extension_to_mime(&ext);
    if let Some(prefix) = pat.strip_suffix("/*") {
        mime.split('/').next() == Some(prefix)
    } else {
        mime == pat
    }
}

fn extension_to_mime(ext: &str) -> &'static str {
    match ext {
        "blend" | "blend1" => "application/x-blender",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "pdf" => "application/pdf",
        "txt" | "log" | "md" | "markdown" | "rs" | "py" | "toml" | "yaml" | "yml" | "c" | "h"
        | "cpp" | "js" | "ts" | "css" | "html" | "xml" | "csv" => "text/plain",
        "json" => "application/json",
        "zip" => "application/zip",
        "tar" => "application/x-tar",
        "gz" => "application/gzip",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "ogg" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "ttf" | "otf" => "font/ttf",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "fbx" | "obj" | "gltf" | "glb" => "model/gltf-binary",
        _ => "application/octet-stream",
    }
}

/// One clickable ancestor segment in the Windows-style path bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Breadcrumb {
    pub label: String,
    pub path: PathBuf,
}

/// Split `dir` into clickable ancestor segments from root `/` down to `dir`.
pub fn breadcrumbs(dir: &Path) -> Vec<Breadcrumb> {
    let mut out = Vec::new();
    let mut acc = PathBuf::new();
    for comp in dir.components() {
        match comp {
            Component::RootDir => {
                acc.push("/");
                out.push(Breadcrumb {
                    label: "/".to_string(),
                    path: acc.clone(),
                });
            }
            Component::Normal(part) => {
                acc.push(part);
                out.push(Breadcrumb {
                    label: part.to_string_lossy().into_owned(),
                    path: acc.clone(),
                });
            }
            _ => {}
        }
    }
    if out.is_empty() {
        out.push(Breadcrumb {
            label: "/".to_string(),
            path: PathBuf::from("/"),
        });
    }
    out
}

/// One visible row in the expandable directory tree sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeRow {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub expanded: bool,
    pub has_children: bool,
}

/// Collect visible directory tree rows rooted at `root`, expanding every path
/// in `expanded` (capped to keep traversal fast on huge filesystems).
pub fn build_tree_rows(root: &Path, expanded: &BTreeSet<PathBuf>) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    push_tree_node(root, 0, expanded, &mut rows, 160);
    // Expansion priority decides which rows fit in the budget. Sort the
    // retained paths component by component so it never changes display order.
    rows.sort_by_cached_key(|row| {
        row.path
            .strip_prefix(root)
            .expect("tree row is under its root")
            .iter()
            .map(|name| (name.to_string_lossy().to_lowercase(), name.to_os_string()))
            .collect::<Vec<_>>()
    });
    rows
}

fn push_tree_node(
    dir: &Path,
    depth: usize,
    expanded: &BTreeSet<PathBuf>,
    out: &mut Vec<TreeRow>,
    limit: usize,
) {
    if out.len() >= limit || depth > 8 {
        return;
    }
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/".to_string());
    let subdirs = list_subdirs(dir);
    let has_children = !subdirs.is_empty();
    let is_expanded = expanded.contains(dir);
    out.push(TreeRow {
        path: dir.to_path_buf(),
        name,
        depth,
        expanded: is_expanded,
        has_children,
    });
    if is_expanded {
        // Ensure expanded branches (ancestors of the active directory) are
        // visited even when a parent like `/tmp` has hundreds of siblings.
        let mut prioritized: Vec<PathBuf> = Vec::with_capacity(subdirs.len());
        let mut rest: Vec<PathBuf> = Vec::new();
        for sub in subdirs {
            if expanded.contains(&sub) {
                prioritized.push(sub);
            } else {
                rest.push(sub);
            }
        }
        prioritized.extend(rest);
        for sub in prioritized {
            if out.len() >= limit {
                break;
            }
            push_tree_node(&sub, depth + 1, expanded, out, limit);
        }
    }
}

fn list_subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let path = e.path();
            path.is_dir().then_some(path)
        })
        .collect();
    dirs.sort_by(|a, b| {
        a.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase()
            .cmp(
                &b.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase(),
            )
            .then_with(|| a.cmp(b))
    });
    dirs
}

/// Auto-expand `dir` and every ancestor down from `root` so the active
/// directory is always visible and synchronized in the tree.
pub fn expand_ancestors(root: &Path, dir: &Path, expanded: &mut BTreeSet<PathBuf>) {
    expanded.insert(root.to_path_buf());
    if dir.starts_with(root) {
        expanded.insert(dir.to_path_buf());
    }
    let mut cur = dir;
    while cur.starts_with(root) {
        if let Some(parent) = cur.parent() {
            if parent.starts_with(root) {
                expanded.insert(parent.to_path_buf());
            }
            if parent == cur {
                break;
            }
            cur = parent;
        } else {
            break;
        }
    }
}

/// Responsive geometry for the UF3 picker so narrow, small, or high-scale
/// windows never overlap Open/Save, Cancel, and File Type controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoxRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl BoxRect {
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PickerLayout {
    pub up_btn: BoxRect,
    pub tree_toggle_btn: Option<BoxRect>,
    pub path_bar: BoxRect,
    pub copy_path_btn: BoxRect,
    pub tree_pane: Option<BoxRect>,
    pub list_pane: BoxRect,
    pub save_name_bar: Option<BoxRect>,
    pub filter_btn: Option<BoxRect>,
    pub cancel_btn: BoxRect,
    pub primary_btn: BoxRect,
}

#[allow(clippy::too_many_arguments)]
pub fn compute_picker_layout(
    width: i32,
    height: i32,
    inset: i32,
    gap: i32,
    heading_h: i32,
    control_h: i32,
    show_tree: bool,
    save_mode: bool,
    show_filter: bool,
    cancel_w: i32,
    primary_w: i32,
    filter_w: i32,
) -> PickerLayout {
    let area_w = (width - 2 * inset).max(120);
    let control_y = inset + heading_h + gap;
    let up_btn = BoxRect {
        x: inset,
        y: control_y,
        w: control_h,
        h: control_h,
    };
    let narrow = width < 560;
    let (tree_toggle_btn, path_x) = if narrow {
        let btn = BoxRect {
            x: up_btn.x + up_btn.w + 6,
            y: control_y,
            w: control_h,
            h: control_h,
        };
        (Some(btn), btn.x + btn.w + 6)
    } else {
        (None, up_btn.x + up_btn.w + 8)
    };
    let copy_path_btn = BoxRect {
        x: width - inset - control_h,
        y: control_y,
        w: control_h,
        h: control_h,
    };
    let path_bar = BoxRect {
        x: path_x,
        y: control_y,
        w: (copy_path_btn.x - 6 - path_x).max(80),
        h: control_h,
    };

    // Footer layout: put Cancel & Primary on the bottom right, and Filter on
    // the left of the same row when it fits cleanly without crowding; on very
    // narrow windows put Filter on its own row immediately above actions so
    // nothing EVER overlaps!
    let action_y = (height - inset - control_h).max(control_y + control_h + gap * 2);
    let min_btn_w = 72;
    let avail_actions = area_w;
    let sum_actions = cancel_w + primary_w + 8;
    let (cw, pw) = if sum_actions <= avail_actions {
        (cancel_w, primary_w)
    } else {
        let half = ((avail_actions - 8) / 2).max(min_btn_w.min(avail_actions / 2));
        (half, (avail_actions - 8 - half).max(40))
    };
    let primary_btn = BoxRect {
        x: width - inset - pw,
        y: action_y,
        w: pw,
        h: control_h,
    };
    let cancel_btn = BoxRect {
        x: primary_btn.x - 8 - cw,
        y: action_y,
        w: cw,
        h: control_h,
    };

    let (filter_btn, mut content_bottom) = if show_filter {
        let left_room = cancel_btn.x - inset - 8;
        if left_room >= 132 {
            let fw = filter_w.clamp(120, left_room);
            (
                Some(BoxRect {
                    x: inset,
                    y: action_y,
                    w: fw,
                    h: control_h,
                }),
                action_y - gap,
            )
        } else {
            let fy = (action_y - control_h - gap).max(control_y + control_h + gap);
            (
                Some(BoxRect {
                    x: inset,
                    y: fy,
                    w: area_w,
                    h: control_h,
                }),
                fy - gap,
            )
        }
    } else {
        (None, action_y - gap)
    };

    let save_name_bar = if save_mode {
        let sy = (content_bottom - control_h).max(control_y + control_h + gap);
        content_bottom = sy - gap;
        Some(BoxRect {
            x: inset,
            y: sy,
            w: area_w,
            h: control_h,
        })
    } else {
        None
    };

    let body_top = control_y + control_h + gap;
    let body_h = (content_bottom - body_top).max(60);

    let (tree_pane, list_pane) = if show_tree && (!narrow || area_w >= 340) {
        let tree_w = if narrow {
            (area_w / 3).clamp(110, 150)
        } else {
            (area_w / 4).clamp(148, 188)
        };
        let tree = BoxRect {
            x: inset,
            y: body_top,
            w: tree_w,
            h: body_h,
        };
        let list_x = tree.x + tree.w + gap;
        let list = BoxRect {
            x: list_x,
            y: body_top,
            w: (width - inset - list_x).max(120),
            h: body_h,
        };
        (Some(tree), list)
    } else {
        (
            None,
            BoxRect {
                x: inset,
                y: body_top,
                w: area_w,
                h: body_h,
            },
        )
    };

    PickerLayout {
        up_btn,
        tree_toggle_btn,
        path_bar,
        copy_path_btn,
        tree_pane,
        list_pane,
        save_name_bar,
        filter_btn,
        cancel_btn,
        primary_btn,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blender_glob_and_mime_filters_match_correctly_and_directory_mode_ignores_filters() {
        let blend = FilterSpec {
            label: "Blender files (*.blend)".into(),
            rules: vec![
                FilterRule {
                    kind: 0,
                    pattern: "*.blend".into(),
                },
                FilterRule {
                    kind: 1,
                    pattern: "application/x-blender".into(),
                },
            ],
        };
        let images = FilterSpec {
            label: "Images".into(),
            rules: vec![FilterRule {
                kind: 1,
                pattern: "image/*".into(),
            }],
        };
        assert!(blend.matches_file("scene.blend", Path::new("scene.blend")));
        assert!(blend.matches_file("SCENE.BLEND", Path::new("SCENE.BLEND")));
        assert!(!blend.matches_file("notes.txt", Path::new("notes.txt")));
        assert!(images.matches_file("render.png", Path::new("render.png")));
        assert!(images.matches_file("photo.JPG", Path::new("photo.JPG")));
        assert!(!images.matches_file("scene.blend", Path::new("scene.blend")));

        // Appending "All files" automatically and preserving caller's default index.
        let (list, active) = normalize_filters(
            FilterPayload {
                filters: vec![blend.clone(), images.clone()],
                current_filter: Some(0),
            },
            "All files",
            false,
        );
        assert_eq!(active, 0);
        assert_eq!(list.len(), 3);
        assert!(list[2].is_catch_all());

        // Directory mode ignores suffix filters completely.
        let (dir_list, _) = normalize_filters(
            FilterPayload {
                filters: vec![blend],
                current_filter: Some(0),
            },
            "All files",
            true,
        );
        assert!(dir_list.is_empty());
    }

    #[test]
    fn breadcrumbs_and_directory_tree_stay_synchronized() {
        let crumbs = breadcrumbs(Path::new("/home/aurora/Projects/Blender"));
        assert_eq!(crumbs.len(), 5);
        assert_eq!(crumbs[0].path, PathBuf::from("/"));
        assert_eq!(crumbs[2].label, "aurora");
        assert_eq!(crumbs[2].path, PathBuf::from("/home/aurora"));
        assert_eq!(
            crumbs[4].path,
            PathBuf::from("/home/aurora/Projects/Blender")
        );

        let tmp = tempfile::tempdir().unwrap();
        let nested = tmp.path().join("alpha").join("beta");
        fs::create_dir_all(&nested).unwrap();
        let mut expanded = BTreeSet::new();
        expand_ancestors(tmp.path(), &nested, &mut expanded);
        let rows = build_tree_rows(tmp.path(), &expanded);
        assert!(rows.iter().any(|r| r.path == nested && r.depth == 2));
    }

    #[test]
    fn navigating_keeps_siblings_in_name_order() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let alpha = root.join("alpha");
        let nested = root.join("Zulu/child");
        fs::create_dir(&alpha).unwrap();
        fs::create_dir_all(&nested).unwrap();
        let mut expanded = BTreeSet::new();
        expand_ancestors(root, &alpha, &mut expanded);
        let before = build_tree_rows(root, &expanded);

        expand_ancestors(root, &nested, &mut expanded);
        let after = build_tree_rows(root, &expanded);
        assert_eq!(
            &after[..before.len()],
            &[
                before[0].clone(),
                before[1].clone(),
                TreeRow {
                    expanded: true,
                    ..before[2].clone()
                },
            ]
        );
        assert_eq!(after[3].path, nested);

        for index in 0..160 {
            fs::create_dir(root.join(format!("folder-{index:03}"))).unwrap();
        }
        let capped = build_tree_rows(root, &expanded);
        assert_eq!(capped.len(), 160);
        assert_eq!(capped[1].path, alpha);
        assert_eq!(capped[158].path, root.join("Zulu"));
        assert_eq!(capped[159].path, nested);
    }

    #[test]
    fn small_and_narrow_windows_keep_actions_and_filter_non_overlapping() {
        for (w, h) in [(420, 320), (480, 360), (640, 480), (760, 520)] {
            for save in [false, true] {
                let lay =
                    compute_picker_layout(w, h, 16, 10, 26, 34, true, save, true, 96, 96, 180);
                // Primary and Cancel never overlap and stay inside window bounds.
                assert!(lay.cancel_btn.x >= 0);
                assert!(lay.cancel_btn.x + lay.cancel_btn.w <= lay.primary_btn.x);
                assert!(lay.primary_btn.x + lay.primary_btn.w <= w);
                assert!(lay.primary_btn.y + lay.primary_btn.h <= h);
                // Filter button never overlaps Cancel or Primary.
                let fb = lay.filter_btn.unwrap();
                let same_row = fb.y == lay.cancel_btn.y;
                if same_row {
                    assert!(fb.x + fb.w <= lay.cancel_btn.x);
                } else {
                    assert!(fb.y + fb.h <= lay.cancel_btn.y);
                }
                // List pane never overlaps filter, save bar, or actions.
                let top_footer = lay
                    .save_name_bar
                    .map(|r| r.y)
                    .unwrap_or_else(|| if same_row { lay.cancel_btn.y } else { fb.y });
                assert!(lay.list_pane.y + lay.list_pane.h <= top_footer);
                assert!(lay.list_pane.w >= 120 && lay.list_pane.h >= 60);
            }
        }
    }
}
