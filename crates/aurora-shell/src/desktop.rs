//! A single copy of the user's files on the primary output, below windows.
//! No timer: directory changes, input and output configuration drive frames.
mod grid;
mod interaction;
pub(super) mod menu;
mod model;
mod touch;
pub(super) mod transfer;
mod view;

use super::*;
use aurora_common::{Theme, settings::data::DesktopLayout, wake};
use aurora_scene::{Image, Rect, scale::ScaleGlobals};
use aurora_ui::scene::{PresentBackend, SceneSurface};
use grid::{Cell, Grid};
use model::Entry;
use smithay_client_toolkit::reexports::calloop::channel;
use std::{collections::BTreeSet, os::fd::OwnedFd};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

pub(super) struct Desktop {
    pub scene: SceneSurface,
    pub layer: LayerSurface,
    pub size: (i32, i32),
    pub dirty: bool,
    pub focused: bool,
    pub popup: Option<menu::Popup>,
    output: wl_output::WlOutput,
    scales: ScaleGlobals,
    pub reflow: bool,
    dir: PathBuf,
    watch: Option<OwnedFd>,
    files: Vec<Entry>,
    layout: DesktopLayout,
    grid: Grid,
    cells: BTreeMap<usize, Cell>,
    selected: BTreeSet<usize>,
    hover: Option<usize>,
    focus: Option<usize>,
    press: Option<interaction::Press>,
    clicked: Option<(usize, u32)>,
    drop_at: Option<(i32, i32)>,
    touch_id: Option<i32>,
    outside: bool,
    thumbs: BTreeMap<usize, Image>,
    requests: std::sync::mpsc::Sender<Preview>,
    generation: u64,
}

pub(super) struct Preview {
    generation: u64,
    index: usize,
    path: PathBuf,
}

pub(super) fn wallpapers(
    events: &EventLoop<Shell>,
    qh: &QueueHandle<Shell>,
) -> Result<std::sync::mpsc::SyncSender<PathBuf>> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<PathBuf>(1);
    let (error, failures) = channel::channel::<()>();
    let qh = qh.clone();
    events
        .handle()
        .insert_source(failures, move |event, _, shell| {
            if matches!(event, channel::Event::Msg(())) {
                use l10n::{Key, t};
                shell.show_notification(t(Key::AiDesktop), t(Key::DesktopWallpaperError), &qh);
            }
        })
        .map_err(|_| anyhow::anyhow!("wallpaper error channel"))?;
    std::thread::Builder::new()
        .name("desktop-wallpaper".into())
        .spawn(move || {
            for path in rx {
                if aurora_common::wallpaper::set_from_file(&path).is_err() {
                    let _ = error.send(());
                }
            }
        })?;
    Ok(tx)
}

pub(super) fn previews(event_loop: &EventLoop<Shell>) -> Result<std::sync::mpsc::Sender<Preview>> {
    let (requests, work) = std::sync::mpsc::channel::<Preview>();
    let (tx, rx) = channel::channel();
    event_loop
        .handle()
        .insert_source(rx, |event, _, shell| {
            if let channel::Event::Msg((generation, index, image)) = event
                && let Some(d) = &mut shell.desktop
                && generation == d.generation
            {
                d.thumbs.insert(index, image);
                d.dirty = true;
            }
        })
        .map_err(|e| anyhow::anyhow!("desktop thumbnail source: {e}"))?;
    std::thread::Builder::new()
        .name("desktop-previews".into())
        .spawn(move || {
            let mut cache = aurora_files_core::thumb::ThumbnailCache::cover(108, 84);
            while let Ok(req) = work.recv() {
                if !req.path.symlink_metadata().is_ok_and(|m| m.is_file()) {
                    continue;
                }
                if let Some(t) = cache.get(&req.path) {
                    let image = Image::Rgba {
                        width: t.width,
                        height: t.height,
                        pixels: t.pixels.as_slice().into(),
                    };
                    if tx.send((req.generation, req.index, image)).is_err() {
                        break;
                    }
                }
            }
        })?;
    Ok(requests)
}

impl Shell {
    pub(super) fn ensure_desktop(
        &mut self,
        output: &wl_output::WlOutput,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        if self.desktop.is_some() {
            return Ok(());
        }
        let Some(dir) = aurora_apps::desktop_dir() else {
            return Ok(());
        };
        let surface = self.compositor_state.create_surface(qh);
        let scales = ScaleGlobals::bind(&self.globals, qh);
        let scene = SceneSurface::from_scale_globals(&scales, qh, &self.shm, &surface, 4096)?
            .with_backend(self.wayland.clone(), PresentBackend::Auto);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Bottom,
            Some("aurora-desktop"),
            Some(output),
        );
        layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::BOTTOM | Anchor::RIGHT);
        layer.set_size(0, 0);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
        layer.commit();
        let mut d = Desktop {
            scene,
            layer,
            size: (0, 0),
            dirty: true,
            focused: false,
            popup: None,
            output: output.clone(),
            scales,
            reflow: true,
            watch: None,
            dir,
            files: Vec::new(),
            layout: DesktopLayout::snapshot(),
            grid: Grid::default(),
            cells: BTreeMap::new(),
            selected: BTreeSet::new(),
            hover: None,
            focus: None,
            press: None,
            clicked: None,
            drop_at: None,
            touch_id: None,
            outside: false,
            generation: 0,
            thumbs: BTreeMap::new(),
            requests: self.desktop_previews.clone(),
        };
        d.refresh(&self.pacing.peers);
        self.desktop = Some(d);
        Ok(())
    }

    pub(super) fn dismiss_desktop(&mut self) {
        if let Some(d) = &mut self.desktop {
            if let Some(p) = d.popup.take() {
                self.search_ime.disable_for(p.layer.wl_surface());
            }
            d.cancel();
        }
    }

    pub(super) fn update_desktop(&mut self) {
        let Some(d) = self.desktop.as_mut() else {
            return;
        };
        let prev_popup_surface = d.popup.as_ref().map(|p| p.layer.wl_surface().clone());
        if d.watch
            .as_ref()
            .is_some_and(|fd| wake::drain_changes(fd).unwrap_or(true))
        {
            d.refresh(&self.pacing.peers);
        }
        if let Some(mut p) = d.popup.take() {
            if p.ready
                && p.dirty
                && let Err(err) = p.draw(
                    d,
                    &self.settings,
                    self.ribbon_text.engine(),
                    &self.search_ime,
                )
            {
                self.search_ime.disable_for(p.layer.wl_surface());
                d.dirty = true;
                eprintln!("desktop popup failed: {err:#}");
            } else {
                if p.ready {
                    self.search_ime.sync_desktop(&p);
                }
                d.popup = Some(p);
            }
        } else if let Some(surface) = prev_popup_surface {
            self.search_ime.disable_for(&surface);
        }
        if !d.dirty || d.size.0 <= 0 || d.size.1 <= 0 {
            return;
        }
        d.dirty = false;
        let icons = ["files", "editor", "photos", "music"].map(|name| {
            (
                name,
                self.dock_icon(name, 112).map(|icon| dock::rgba_icon(&icon)),
            )
        });
        let d = self.desktop.as_mut().unwrap();
        if let Err(error) = d.draw(&self.settings, self.ribbon_text.engine(), &icons) {
            eprintln!("desktop frame failed: {error:#}");
        }
    }
}

impl Desktop {
    fn refresh(&mut self, peers: &wake::Peers) {
        // Re-arm before enumeration so a concurrent rename queues another pass.
        // A missing desktop watches its closest existing ancestor.
        match wake::directories([&self.dir]).and_then(|fd| {
            peers.register(&fd)?;
            Ok(fd)
        }) {
            Ok(fd) => self.watch = Some(fd),
            Err(error) => eprintln!("desktop watch failed: {error}"),
        }
        match model::scan(&self.dir, self.layout.sort) {
            Ok(entries) if entries != self.files => {
                self.popup = None;
                let before = self.layout.clone();
                model::reconcile(&mut self.layout, &self.files, &entries);
                if before != self.layout {
                    self.persist();
                }
                let selected: BTreeSet<_> = self
                    .selected
                    .iter()
                    .map(|&i| (&self.files[i].key, self.files[i].identity))
                    .collect();
                self.selected = entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| selected.contains(&(&e.key, e.identity)))
                    .map(|(i, _)| i)
                    .collect();
                self.files = entries;
                self.hover = None;
                self.focus = None;
                self.press = None;
                self.clicked = None;
                self.thumbs.clear();
                self.generation += 1;
                self.dirty = true;
                self.cells.clear();
                self.reflow = true;
            }
            Ok(_) => (),
            Err(error) => eprintln!("desktop scan failed: {error}"),
        }
    }
    fn persist(&self) {
        if let Err(error) = self.layout.save() {
            eprintln!("desktop layout save failed: {error}");
        }
    }
}

impl Dispatch<WpFractionalScaleV1, ()> for Shell {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && let Some(d) = &mut state.desktop
        {
            // Both surfaces are pinned to the same output.
            d.dirty |= d.scene.set_preferred_scale(scale);
            if let Some(p) = &mut d.popup {
                p.dirty |= p.scene.set_preferred_scale(scale);
            }
        }
    }
}
wayland_client::delegate_noop!(Shell: ignore WpFractionalScaleManagerV1);
wayland_client::delegate_noop!(Shell: ignore WpViewporter);
wayland_client::delegate_noop!(Shell: ignore WpViewport);
