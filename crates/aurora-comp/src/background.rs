//! Keep decoding off the presenter thread. Only the newest request can
//! replace the texture, and every upload invalidates all backdrop caches.
use super::*;
use aurora_common::wake;
use std::thread::JoinHandle;

#[derive(PartialEq, Eq, Clone)]
struct Request {
    selection: wallpaper::Selection,
    size: Size<i32, Physical>,
    dark: bool,
    accent: usize,
    checker: bool,
    revision: u64,
}

#[derive(Default)]
pub(super) struct Background {
    current: Option<Request>,
    job: Option<(Request, JoinHandle<Option<wallpaper::Decoded>>)>,
    watch: Option<OwnedFd>,
    revision: u64,
    uploaded_size: Option<Size<i32, Physical>>,
}

impl App {
    pub(super) fn decoding_wallpaper(&self) -> bool {
        self.background.job.is_some()
    }

    pub(super) fn poll_wallpaper(&mut self) {
        let bg = &mut self.background;
        let changed = bg
            .watch
            .as_ref()
            .is_some_and(|fd| wake::drain_changes(fd).unwrap_or(true));
        if changed {
            bg.revision = bg.revision.wrapping_add(1);
            bg.watch = None;
        }
        if !self.locked
            && !self.display_blanked
            && (changed || bg.job.as_ref().is_some_and(|(_, job)| job.is_finished()))
        {
            self.note_scene_change();
        }
    }

    pub(super) fn ensure_wallpaper(
        &mut self,
        renderer: &mut GlesRenderer,
        size: Size<i32, Physical>,
        dark: bool,
    ) -> Result<()> {
        let key = Request {
            selection: wallpaper::Selection::new(&self.settings, false),
            size,
            dark,
            accent: self.settings.accent,
            checker: test_hooks::mica_checker(self),
            revision: self.background.revision,
        };
        let bg = &mut self.background;
        let ready = if bg.job.as_ref().is_some_and(|(_, job)| job.is_finished()) {
            let (requested, job) = bg.job.take().unwrap();
            (key == requested).then(|| job.join().ok().flatten())
        } else {
            None
        };
        if bg.current.as_ref() == Some(&key) {
            return Ok(());
        }
        if key.selection.custom.is_none() {
            bg.watch = None;
        } else if bg.watch.is_none()
            && let Some(dir) = aurora_common::settings::data::directory()
        {
            bg.watch = wake::directories([dir.join("wallpapers")]).ok();
            if let (Some(peers), Some(fd)) = (&self.ipc_wake, &bg.watch) {
                let _ = peers.register(fd);
            }
        }
        let fallback = || wallpaper_pixels(size.w, size.h, dark, self.settings.accent_rgb(dark));
        let pixels = if key.checker {
            bg.current = Some(key);
            checkerboard_pixels(size.w, size.h, dark)
        } else if let Some(result) = ready {
            bg.current = Some(key);
            if let Some(decoded) = result {
                debug!(path = ?decoded.source, "wallpaper loaded");
                decoded.pixels
            } else {
                fallback()
            }
        } else {
            if bg.job.is_none() {
                let selection = key.selection.clone();
                match std::thread::Builder::new()
                    .name("wallpaper".into())
                    .spawn(move || selection.render(size.w, size.h, 1.))
                {
                    Ok(job) => bg.job = Some((key, job)),
                    Err(_) => bg.current = Some(key),
                }
            }
            if bg.uploaded_size == Some(size) && bg.job.is_some() {
                return Ok(());
            }
            if bg.job.is_some() {
                bg.current = None;
            }
            fallback()
        };
        bg.uploaded_size = Some(size);
        let buffer_size: Size<i32, BufferCoord> =
            size.to_logical(1).to_buffer(1, Transform::Normal);
        let texture = renderer
            .import_memory(&pixels, DrmFourcc::Abgr8888, buffer_size, false)
            .map_err(|err| anyhow::anyhow!("uploading wallpaper: {err:?}"))?;
        // Check once per upload. Do not infer opacity from the file format:
        // a user wallpaper can have transparent pixels.
        self.wallpaper_opaque = pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
        self.wallpaper = Some(texture);
        self.wallpaper_key = Some(self.wallpaper_key.unwrap_or_default().wrapping_add(1));
        Ok(())
    }
}
