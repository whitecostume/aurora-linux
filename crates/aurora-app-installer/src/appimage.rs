//! Install an AppImage into the user's application list.
//!
//! An AppImage is a single executable, but a desktop needs a name, an icon and
//! a launcher entry. This command does the three steps a person would
//! otherwise do by hand:
//!
//! 1. inspect Type 2 data with the system SquashFS reader, without executing
//!    the downloaded runtime, then read the desktop entry and PNG it ships;
//! 2. copy the image into `~/.local/share/aurora/appimages/` under a clean
//!    name and write `<stem>.json` beside it with the metadata;
//! 3. let the registry pick it up — no separate registration file is needed,
//!    because `aurora-apps` already scans that directory.
//!
//! ```text
//! aurora-appimage install ~/Downloads/Fancy-1.2-x86_64.AppImage
//! aurora-appimage list
//! aurora-appimage remove fancy-1.2
//! ```
//!
//! `--dry-run` prints the destination and the metadata it read without
//! touching the filesystem, which is what the tests use.

pub(crate) mod install;

use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use aurora_apps::{AppImageManifest, appimage_dir, appimage_manifest_path};

pub fn main() -> Result<()> {
    let raw: Vec<_> = env::args_os().skip(1).collect();
    if raw
        .first()
        .is_some_and(|argument| argument == "--help" || argument == "-h")
    {
        print_help();
        return Ok(());
    }
    if raw.first().is_some_and(|arg| {
        Path::new(arg)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("appimage"))
    }) {
        return crate::open(PathBuf::from(&raw[0]));
    }
    let mut arguments = env::args().skip(1);
    let command = arguments.next().unwrap_or_else(|| "install".to_string());
    let mut dry_run = false;
    let mut target: Option<PathBuf> = None;
    for argument in arguments {
        match argument.as_str() {
            "--dry-run" => dry_run = true,
            "-h" | "--help" => {
                print_help();
                return Ok(());
            }
            _ if argument.starts_with('-') => bail!("unknown argument {argument:?}"),
            _ => target = Some(PathBuf::from(argument)),
        }
    }

    match command.as_str() {
        "install" => {
            let Some(image) = target else {
                bail!("install needs the path of a .AppImage");
            };
            install(&image, dry_run)
        }
        "list" => list(),
        "remove" | "uninstall" => {
            let Some(id) = target else {
                bail!("remove needs an application id (see `aurora-appimage list`)");
            };
            remove(&id.as_os_str().to_string_lossy(), dry_run)
        }
        "help" => {
            print_help();
            Ok(())
        }
        other => bail!("unknown command {other:?}; expected install, list or remove"),
    }
}

fn print_help() {
    println!(
        "aurora-appimage <command> [args]\n\
         \n\
         <file.AppImage>           open the graphical installer\n\
         install <file.AppImage>   copy it into the application list\n\
         list                      show installed AppImages\n\
         remove <id>               delete an installed AppImage\n\
         \n\
         Pass --dry-run to print what would happen without changing anything."
    );
}

fn install(image: &Path, dry_run: bool) -> Result<()> {
    let source = install::Source::open(image)?;
    let directory = appimage_dir().context("no user install directory")?;
    if dry_run {
        return install::describe(&source, &directory);
    }
    // The explicit CLI install command authorises replacement. The GUI asks
    // separately and passes false unless the user saw the replacement state.
    let installed = install::install(
        &source,
        &directory,
        true,
        &install::Control::default(),
        |_| {},
    )?;
    println!(
        "id:          {}\nname:        {}\ninstalled {}",
        installed.id,
        installed.name,
        installed.path.display()
    );
    Ok(())
}

fn list() -> Result<()> {
    let Some(directory) = appimage_dir() else {
        return Ok(());
    };
    let Ok(entries) = fs::read_dir(&directory) else {
        return Ok(());
    };
    let mut images: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().and_then(|extension| extension.to_str()) == Some("AppImage")
        })
        .collect();
    images.sort();
    for image in images {
        let metadata = aurora_apps::read_appimage_manifest(&image);
        let name = metadata
            .as_ref()
            .and_then(|metadata| metadata.name.clone())
            .or_else(|| {
                image
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "AppImage".to_string());
        println!(
            "{}\t{}\t{}",
            image
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("appimage"),
            name,
            image.display()
        );
    }
    Ok(())
}

fn remove(id: &str, dry_run: bool) -> Result<()> {
    let reference = format!("appimage/{id}");
    if aurora_apps::store::appimage_stem(&reference).is_none() {
        bail!("invalid installed AppImage name");
    }
    let Some(directory) = appimage_dir() else {
        bail!("no AppImage directory");
    };
    let image = directory.join(format!("{id}.AppImage"));
    let _lock = if dry_run {
        None
    } else {
        Some(install::lock_registry(&directory)?)
    };
    if !image
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_file())
    {
        bail!("no installed AppImage with id {id:?} (see `aurora-appimage list`)");
    }
    println!("remove:      {}", image.display());
    println!("manifest:    {}", appimage_manifest_path(&image).display());
    if dry_run {
        return Ok(());
    }
    let staging = tempfile::tempdir_in(&directory)?;
    let mut moved = Vec::new();
    for path in [
        directory.join(format!("{id}.png")),
        directory.join(format!("{id}.svg")),
        appimage_manifest_path(&image),
        image,
    ] {
        if path
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_dir())
        {
            continue;
        }
        let backup = staging
            .path()
            .join(path.file_name().context("invalid AppImage path")?);
        match fs::rename(&path, &backup) {
            Ok(()) => moved.push((path, backup)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                for (original, backup) in moved.into_iter().rev() {
                    fs::rename(backup, original).context("rolling back AppImage removal")?;
                }
                return Err(error).with_context(|| format!("removing {}", path.display()));
            }
        }
    }
    println!("removed {id}");
    Ok(())
}

/// What the installer learned from an AppImage's payload.
#[derive(Debug, Default)]
struct PayloadMetadata {
    manifest: AppImageManifest,
    /// The extracted icon, inside the extraction tree. The caller must copy it
    /// before removing the scratch directory.
    icon_source: Option<PathBuf>,
}

/// Read `*.desktop` and the icon from an extracted AppImage root.
fn read_extracted(root: &Path) -> Result<PayloadMetadata> {
    let (desktop_id, text) = aurora_apps::appimage::read_desktop_with_id(root)?;
    let entry = DesktopFields::parse(&text);
    let icon_source = entry
        .icon
        .as_deref()
        .and_then(|name| locate_icon(root, name))
        .or_else(|| dir_icon(root));
    Ok(PayloadMetadata {
        manifest: AppImageManifest {
            name: entry.name,
            comment: entry.comment,
            icon: icon_source
                .as_ref()
                .and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned()),
            categories: entry.categories,
            mime_types: entry.mime_types,
            desktop_id,
            version: entry.version,
            startup_wm_class: entry.startup_wm_class,
            app_run_no_sandbox: Some(aurora_apps::appimage::app_run_no_sandbox(&text)),
            has_system_wrapper: Some(aurora_apps::appimage::has_system_wrapper(root)),
        },
        icon_source,
    })
}

fn dir_icon(root: &Path) -> Option<PathBuf> {
    aurora_apps::appimage::inside_payload(root, &root.join(".DirIcon"))
}

fn is_supported_icon_ext(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("png" | "svg")
    )
}

/// Detect `"png"` or `"svg"` from the icon path's extension or leading bytes
/// (needed when `.DirIcon` is a plain file without an extension).
pub(crate) fn detect_icon_extension(path: &Path) -> Option<&'static str> {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("png") => return Some("png"),
        Some("svg") => return Some("svg"),
        _ => {}
    }
    let bytes = fs::read(path).ok()?;
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("png");
    }
    let head = std::str::from_utf8(&bytes[..bytes.len().min(512)]).ok()?;
    if head.contains("<svg") || head.trim_start().starts_with("<?xml") {
        return Some("svg");
    }
    None
}

/// Find an icon by name inside an extracted AppImage and return its path.
/// Prefers raster PNG over SVG when both exist.
fn locate_icon(root: &Path, name: &str) -> Option<PathBuf> {
    // An absolute Icon= is already a path inside the extracted tree.
    if name.starts_with('/') {
        let path = root.join(name.trim_start_matches('/'));
        return aurora_apps::appimage::inside_payload(root, &path)
            .filter(|path| is_supported_icon_ext(path));
    }
    let direct = root.join(name);
    for candidate in [
        direct.clone(),
        direct.with_extension("png"),
        direct.with_extension("svg"),
    ] {
        if let Some(path) = aurora_apps::appimage::inside_payload(root, &candidate)
            && is_supported_icon_ext(&path)
        {
            return Some(path);
        }
    }
    // Theme & pixmap directories: `<root>/**/icons/**/<name>.{png,svg}`.
    // Prefer PNG over SVG when both are present.
    let mut stack = vec![root.to_path_buf()];
    let mut svg_fallback: Option<PathBuf> = None;
    while let Some(directory) = stack.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                stack.push(path);
                continue;
            }
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("");
            if stem == name
                && let Some(path) = aurora_apps::appimage::inside_payload(root, &path)
            {
                match path.extension().and_then(|ext| ext.to_str()) {
                    Some("png") => return Some(path),
                    Some("svg") if svg_fallback.is_none() => svg_fallback = Some(path),
                    _ => {}
                }
            }
        }
    }
    svg_fallback
}

/// The `[Desktop Entry]` keys the installer needs, with localized names
/// resolved the same way the registry does.
#[derive(Default)]
struct DesktopFields {
    name: Option<String>,
    comment: Option<String>,
    icon: Option<String>,
    version: Option<String>,
    startup_wm_class: Option<String>,
    categories: Vec<String>,
    mime_types: Vec<String>,
}

impl DesktopFields {
    fn parse(text: &str) -> Self {
        let mut fields = Self::default();
        let mut in_entry = false;
        let mut localized: HashMap<String, String> = HashMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_entry = line == "[Desktop Entry]";
                continue;
            }
            if !in_entry {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            match key {
                "Name" => fields.name = Some(value.to_string()),
                "Comment" => fields.comment = Some(value.to_string()),
                "Icon" => fields.icon = Some(value.to_string()),
                "Version" => fields.version = Some(value.to_string()),
                "StartupWMClass" if !value.is_empty() => {
                    fields.startup_wm_class = Some(value.to_string())
                }
                "Categories" => fields.categories = split_list(value),
                "MimeType" => fields.mime_types = split_list(value),
                _ => {
                    if let Some(base) = key.strip_prefix("Name[") {
                        let locale = base.trim_end_matches(']');
                        if locale.starts_with("zh") || locale.starts_with("en") {
                            localized.insert(locale.to_string(), value.to_string());
                        }
                    }
                }
            }
            // A localized name for the session's own language wins.
            if let Some(locale) = env::var("LC_MESSAGES")
                .or_else(|_| env::var("LANG"))
                .ok()
                .map(|locale| locale.split(['.', '@']).next().unwrap_or("").to_string())
                && let Some(name) = localized.get(&locale)
            {
                fields.name = Some(name.clone());
            }
        }
        fields
    }
}

fn split_list(value: &str) -> Vec<String> {
    value
        .split(';')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> PathBuf {
        let path = env::temp_dir().join(format!(
            "aurora-appimage-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn desktop_fields_are_read_from_an_extracted_root() {
        let root = tempdir("fields");
        fs::create_dir_all(root.join("usr/share/applications")).unwrap();
        fs::write(
            root.join("usr/share/applications/fancy.desktop"),
            "[Desktop Entry]
             Type=Application
             Name=Fancy Tool
             Comment=Does fancy things
             Icon=fancy
             Version=1.2
             Categories=Utility;Graphics;
             MimeType=image/png;
",
        )
        .unwrap();
        let metadata = read_extracted(&root).unwrap();
        let manifest = metadata.manifest;
        assert_eq!(manifest.name.as_deref(), Some("Fancy Tool"));
        assert_eq!(manifest.comment.as_deref(), Some("Does fancy things"));
        assert_eq!(manifest.version.as_deref(), Some("1.2"));
        assert_eq!(manifest.categories, vec!["Utility", "Graphics"]);
        assert_eq!(manifest.mime_types, vec!["image/png"]);
        // The icon is not present, so none is recorded.
        assert_eq!(manifest.icon, None);
        assert!(metadata.icon_source.is_none());
    }

    #[test]
    fn an_icon_is_found_beside_the_desktop_file_or_in_a_theme_directory() {
        let root = tempdir("icon");
        fs::create_dir_all(root.join("usr/share/applications")).unwrap();
        fs::create_dir_all(root.join("usr/share/icons/hicolor/256x256/apps")).unwrap();
        fs::write(
            root.join("usr/share/applications/fancy.desktop"),
            "[Desktop Entry]
Type=Application
Name=Fancy
Icon=fancy
",
        )
        .unwrap();
        fs::write(
            root.join("usr/share/icons/hicolor/256x256/apps/fancy.png"),
            b"png",
        )
        .unwrap();
        let metadata = read_extracted(&root).unwrap();
        assert_eq!(metadata.manifest.icon.as_deref(), Some("fancy.png"));
        assert_eq!(
            metadata.icon_source.as_deref(),
            Some(
                root.join("usr/share/icons/hicolor/256x256/apps/fancy.png")
                    .as_path()
            )
        );

        // An absolute Icon= inside the tree also resolves.
        let root2 = tempdir("icon-abs");
        fs::create_dir_all(root2.join("usr/share/applications")).unwrap();
        fs::create_dir_all(root2.join("opt/fancy")).unwrap();
        fs::write(
            root2.join("usr/share/applications/fancy.desktop"),
            "[Desktop Entry]
Type=Application
Name=Fancy
Icon=/opt/fancy/logo.png
",
        )
        .unwrap();
        fs::write(root2.join("opt/fancy/logo.png"), b"png").unwrap();
        let metadata = read_extracted(&root2).unwrap();
        assert_eq!(metadata.manifest.icon.as_deref(), Some("logo.png"));
        assert_eq!(
            metadata.icon_source.as_deref(),
            Some(root2.join("opt/fancy/logo.png").as_path())
        );
    }

    #[test]
    fn an_appimage_without_a_desktop_file_reports_why() {
        let root = tempdir("no-desktop");
        fs::create_dir_all(root.join("usr/bin")).unwrap();
        let err = read_extracted(&root).unwrap_err().to_string();
        assert!(err.contains("no .desktop"), "{err}");
    }

    #[test]
    fn installing_rejects_a_renamed_shell_script() {
        let root = tempdir("invalid-install");
        let source = root.join("fake.AppImage");
        fs::write(&source, b"#!/bin/sh\nexit 0\n").unwrap();
        assert!(install(&source, false).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn metadata_symlinks_and_icon_traversal_cannot_read_host_files() {
        use std::os::unix::fs::symlink;
        let root = tempdir("host-paths");
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret.png");
        fs::write(&secret, b"host marker").unwrap();
        symlink(&secret, root.join("icon.png")).unwrap();
        assert!(locate_icon(&root, "icon").is_none());
        assert!(
            locate_icon(
                &root,
                &format!(
                    "../{}/secret.png",
                    outside.path().file_name().unwrap().to_string_lossy()
                )
            )
            .is_none()
        );
        symlink(&secret, root.join("bad.desktop")).unwrap();
        assert!(read_extracted(&root).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn svg_icons_and_desktop_id_are_extracted_with_png_preferred() {
        let root = tempdir("svg-icon");
        fs::create_dir_all(root.join("usr/share/applications")).unwrap();
        fs::create_dir_all(root.join("usr/share/icons/hicolor/scalable/apps")).unwrap();
        fs::write(
            root.join("usr/share/applications/org.kde.kdenlive.desktop"),
            "[Desktop Entry]\nType=Application\nName=Kdenlive\nIcon=org.kde.kdenlive\n",
        )
        .unwrap();
        fs::write(
            root.join("usr/share/icons/hicolor/scalable/apps/org.kde.kdenlive.svg"),
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        )
        .unwrap();
        let metadata = read_extracted(&root).unwrap();
        assert_eq!(
            metadata.manifest.desktop_id.as_deref(),
            Some("org.kde.kdenlive")
        );
        assert_eq!(
            metadata.manifest.icon.as_deref(),
            Some("org.kde.kdenlive.svg")
        );
        assert_eq!(
            detect_icon_extension(metadata.icon_source.as_deref().unwrap()),
            Some("svg")
        );
        fs::remove_dir_all(root).unwrap();
    }
}
