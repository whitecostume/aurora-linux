//! Studio desktop-v2.js gallery. An import survives navigation and the
//! thumbnails never decode on the Wayland dispatch thread.
use crate::{
    Action, Settings,
    tr::{Key, t},
};
use aurora_common::{
    settings::{Wallpaper, WallpaperFit},
    wallpaper::{self, Selection, Studio},
};
use aurora_scene::Image;
use std::{env, fs, io, path::PathBuf, thread::JoinHandle};

mod view;
pub(super) use view::{dialog, page};

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Control {
    Add,
    Fit(WallpaperFit),
    Sync,
    Builtin(Wallpaper),
    Pick(PathBuf),
    Remove(PathBuf),
    Cancel,
    Confirm,
}

#[derive(Default)]
pub(crate) struct Gallery {
    watch: Option<std::os::fd::OwnedFd>,
    thumbnails: Vec<(Control, Image)>,
    current: Option<Image>,
    requested: Option<Selection>,
    loading: Option<JoinHandle<Loaded>>,
    importing: Option<JoinHandle<io::Result<Option<PathBuf>>>>,
    pub confirm: Option<PathBuf>,
    pub hover: Option<Control>,
    note: Option<Key>,
}

struct Loaded {
    requested: Selection,
    current: Option<Image>,
    images: Vec<(Control, Image)>,
    missing: bool,
}

fn pick() -> io::Result<Option<PathBuf>> {
    let picker = env::current_exe()?.with_file_name("aurora-picker");
    let dir = tempfile::tempdir()?;
    let out = dir.path().join("selection");
    let home = PathBuf::from(env::var_os("HOME").ok_or_else(|| io::Error::other("no home"))?);
    let start = home.join("Pictures");
    let status = std::process::Command::new(picker)
        .arg("--start")
        .arg(if start.is_dir() { start } else { home })
        .arg("--out")
        .arg(&out)
        .status()?;
    if !status.success() {
        return Ok(None);
    }
    let path = fs::read_to_string(out)?;
    let path = std::path::Path::new(path.trim_end_matches(['\r', '\n']));
    if !path.is_absolute() {
        return Err(io::Error::other("invalid picker response"));
    }
    wallpaper::import(path).map(Some)
}

fn thumbnail(selection: &Selection, auto: bool) -> Option<Image> {
    let decoded = selection.preview(514, 192)?;
    let mut pixels = decoded.pixels;
    if auto {
        // desktop-v2.js: the follow-theme tile has a 118 degree split.
        for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let dx = (i % 514) as f32 - 257. + ((i / 514) as f32 - 96.) * 0.532;
            if dx >= 0. {
                p.copy_from_slice(&[230, 246, 235, 255]);
            }
            if dx.abs() < 1. {
                p.copy_from_slice(&[255; 4]);
            }
        }
    }
    Some(Image::Rgba {
        width: 514,
        height: 192,
        pixels: pixels.into(),
    })
}

impl Gallery {
    pub fn request(&mut self, settings: &Settings) {
        let requested = Selection::new(settings, false);
        if self.requested.as_ref() == Some(&requested) || self.loading.is_some() {
            return;
        }
        if self.watch.is_none()
            && let Some(dir) = aurora_common::settings::data::directory()
        {
            self.watch = aurora_common::wake::directories([dir.join("wallpapers")]).ok();
        }
        let refresh = self.requested.is_none();
        let mut images = self.thumbnails.clone();
        if refresh {
            images.retain(|(c, _)| matches!(c, Control::Builtin(_)));
        }
        self.requested = Some(requested.clone());
        self.loading = Some(std::thread::spawn(move || {
            for choice in Wallpaper::CHOICES {
                if images.iter().any(|(c, _)| *c == Control::Builtin(choice)) {
                    continue;
                }
                let s = Selection {
                    studio: if choice == Wallpaper::Light {
                        Studio::Light
                    } else {
                        Studio::Dark
                    },
                    custom: None,
                    fit: WallpaperFit::Fill,
                };
                if let Some(image) = thumbnail(&s, choice == Wallpaper::Auto) {
                    images.push((Control::Builtin(choice), image));
                }
            }
            let current = requested.preview(512, 320).map(|d| Image::Rgba {
                width: 512,
                height: 320,
                pixels: d.pixels.into(),
            });
            let names = if refresh {
                wallpaper::gallery().unwrap_or_default()
            } else {
                vec![]
            };
            for name in names {
                let s = Selection {
                    custom: Some(name.clone()),
                    fit: WallpaperFit::Fill,
                    ..requested.clone()
                };
                if let Some(image) = thumbnail(&s, false) {
                    images.push((Control::Pick(name), image));
                }
            }
            let missing = requested.custom.is_some() && current.is_none();
            Loaded {
                requested,
                current,
                images,
                missing,
            }
        }));
    }

    pub fn poll(&mut self, settings: &mut Settings) -> bool {
        let mut changed = false;
        if self
            .watch
            .as_ref()
            .is_some_and(|fd| aurora_common::wake::drain_changes(fd).unwrap_or(true))
        {
            self.watch = None;
            self.requested = None;
            changed = true;
        }
        if self.importing.as_ref().is_some_and(|h| h.is_finished()) {
            self.note = None;
            match self.importing.take().unwrap().join() {
                Ok(Ok(Some(name))) => {
                    if Settings::edit(|s| {
                        s.custom_wallpaper = Some(name.clone());
                        Ok(())
                    })
                    .is_ok()
                    {
                        settings.custom_wallpaper = Some(name);
                        self.requested = None;
                    } else {
                        self.note = Some(Key::PaperError);
                    }
                }
                Ok(Ok(None)) => {}
                _ => self.note = Some(Key::PaperError),
            }
            changed = true;
        }
        if self.loading.as_ref().is_some_and(|h| h.is_finished()) {
            if let Ok(loaded) = self.loading.take().unwrap().join()
                && self.requested.as_ref() == Some(&loaded.requested)
                && loaded.requested == Selection::new(settings, false)
            {
                if cfg!(debug_assertions) && env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                    eprintln!(
                        "paper ready thumbnails={} missing={}",
                        loaded.images.len(),
                        loaded.missing
                    );
                }
                self.current = loaded.current;
                self.thumbnails = loaded.images;
                if loaded.missing {
                    self.note = Some(Key::PaperMissing);
                    let _ = Settings::edit(|s| {
                        if s.custom_wallpaper == settings.custom_wallpaper {
                            s.custom_wallpaper = None;
                            s.wallpaper = Wallpaper::Auto;
                        }
                        Ok(())
                    });
                    settings.custom_wallpaper = None;
                    settings.wallpaper = Wallpaper::Auto;
                }
            } else {
                self.requested = None;
            }
            changed = true;
        }
        changed
    }

    pub fn act(&mut self, control: Control, settings: &mut Settings, focus: &mut Option<Action>) {
        self.note = None;
        match control {
            Control::Add => {
                if self.importing.is_none() {
                    self.importing = Some(std::thread::spawn(pick));
                }
            }
            Control::Fit(mode) => settings.wallpaper_fit = mode,
            Control::Sync => settings.lock_wallpaper_sync = !settings.lock_wallpaper_sync,
            Control::Builtin(w) => {
                settings.wallpaper = w;
                settings.custom_wallpaper = None;
            }
            Control::Pick(name) => settings.custom_wallpaper = Some(name),
            Control::Remove(name) => {
                self.confirm = Some(name);
                *focus = Some(Action::Paper(Control::Cancel));
            }
            Control::Cancel | Control::Confirm => {
                if let Some(name) = self.confirm.take() {
                    *focus = Some(Action::Paper(Control::Add));
                    if control == Control::Confirm {
                        if wallpaper::remove(&name).is_err() {
                            self.note = Some(Key::PaperMissing);
                        } else {
                            if settings.custom_wallpaper.as_ref() == Some(&name) {
                                settings.custom_wallpaper = None;
                                settings.wallpaper = Wallpaper::Auto;
                            }
                            self.requested = None;
                        }
                    }
                }
            }
        }
    }
}
