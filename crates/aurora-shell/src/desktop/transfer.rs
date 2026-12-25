//! Desktop drag offers belong to the Shell seat. Never read paths or change
//! files on hover. The source and the destination can be the same surface.
use super::*;
use aurora_files_core::ops::drop::{self as files, MAX_BYTES, URI_LIST};
use smithay_client_toolkit::{
    data_device_manager::{
        DataDeviceManagerState, WritePipe,
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{DataSourceHandler, DragSource},
    },
    delegate_data_device,
};
use std::os::fd::AsFd;
use wayland_client::{
    globals::GlobalList,
    protocol::{
        wl_data_device::WlDataDevice, wl_data_device_manager::DndAction,
        wl_data_source::WlDataSource, wl_surface::WlSurface, wl_touch::WlTouch,
    },
};

struct Source {
    drag: DragSource,
    uris: String,
    plain: String,
    icon: Option<DragIcon>,
    dropped: bool,
}

struct DragIcon {
    surface: WlSurface,
    scene: SceneSurface,
    image: Image,
    photo: bool,
}

impl Drop for DragIcon {
    fn drop(&mut self) {
        self.surface.destroy();
    }
}

impl DragIcon {
    fn show(&mut self, visible: bool, settings: &Settings) {
        use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};
        // Match .desk-art, leaving the entire group on the desktop while
        // over its own surface and showing one icon over external targets.
        let mut root = E::row()
            .size(64., 64.)
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER);
        if visible {
            root = root.child(view::art_image(&self.image, self.photo));
        }
        let layout = layout_to_scene(root, 64, 64, None);
        self.surface.offset(-32, -32);
        if let Err(e) = self.scene.present_node(
            &self.surface,
            &layout.root,
            &Theme::from(settings),
            None,
            64,
            64,
        ) {
            eprintln!("desktop drag icon: {e}");
        }
    }
}

struct Outcome {
    dir: PathBuf,
    placed: Vec<PathBuf>,
    at: (i32, i32),
    failed: bool,
    existing: BTreeMap<String, Cell>,
}

pub(crate) struct Transfer {
    manager: Option<DataDeviceManagerState>,
    device: Option<DataDevice>,
    source: Option<Source>,
    pub touch: Option<WlTouch>,
    tx: channel::Sender<Outcome>,
    busy: bool,
}

impl Transfer {
    pub(crate) fn new(
        events: &EventLoop<Shell>,
        globals: &GlobalList,
        qh: &QueueHandle<Shell>,
    ) -> Result<Self> {
        let manager = DataDeviceManagerState::bind(globals, qh).ok();
        let (tx, rx) = channel::channel::<Outcome>();
        let qh = qh.clone();
        events
            .handle()
            .insert_source(rx, move |event, _, shell| {
                if let channel::Event::Msg(result) = event {
                    shell.transfer.busy = false;
                    if let Some(d) = shell.desktop.as_mut().filter(|d| d.dir == result.dir) {
                        d.refresh(&shell.pacing.peers);
                        d.place_drop(&result.placed, result.at, result.existing);
                    }
                    if result.failed {
                        use l10n::{Key, t};
                        shell.show_notification(t(Key::AiDesktop), t(Key::DesktopFailed), &qh);
                    }
                }
            })
            .map_err(|_| anyhow::anyhow!("desktop drop channel"))?;
        Ok(Self {
            manager,
            device: None,
            source: None,
            touch: None,
            tx,
            busy: false,
        })
    }

    pub(crate) fn attach(
        &mut self,
        seats: &mut SeatState,
        qh: &QueueHandle<Shell>,
        seat: &wl_seat::WlSeat,
        cap: Capability,
    ) {
        if self.device.is_none()
            && let Some(m) = &self.manager
        {
            self.device = Some(m.get_data_device(qh, seat));
        }
        if cap == Capability::Touch && self.touch.is_none() {
            self.touch = seats.get_touch(qh, seat).ok();
        }
    }
    pub(crate) fn detach(&mut self, seat: &wl_seat::WlSeat) {
        if self
            .device
            .as_ref()
            .is_some_and(|d| d.data().seat() == seat)
        {
            self.source = None;
            self.device = None;
            self.touch = None;
        }
    }
    pub(crate) fn dragging(&self) -> bool {
        self.source.as_ref().is_some_and(|s| !s.dropped)
    }
    pub(crate) fn clear_source(&mut self) {
        self.source = None;
    }
    fn offer(&self, device: &WlDataDevice) -> Option<DragOffer> {
        self.device
            .as_ref()
            .filter(|d| d.inner() == device)?
            .data()
            .drag_offer()
    }
    fn owns(&self, source: &WlDataSource) -> bool {
        self.source
            .as_ref()
            .is_some_and(|s| s.drag.inner() == source)
    }
}

impl Desktop {
    fn place_drop(&mut self, paths: &[PathBuf], at: (i32, i32), existing: BTreeMap<String, Cell>) {
        if paths.is_empty() {
            return;
        }
        // Reserve every existing icon before positioning the newcomers. A
        // directory notification can arrive before the worker's completion.
        for file in &self.files {
            if let Some(&cell) = existing.get(&file.key) {
                self.layout.cells.entry(file.key.clone()).or_insert(cell);
            }
        }
        let mut occupied = BTreeSet::new();
        for (idx, cell) in self.grid.assign(&self.files, &self.layout) {
            let entry = &self.files[idx];
            if !paths.contains(&entry.item.path) {
                occupied.insert(cell);
                self.layout.cells.insert(entry.key.clone(), cell);
            }
        }
        self.selected.clear();
        for path in paths {
            let Some(i) = self.files.iter().position(|e| e.item.path == *path) else {
                continue;
            };
            let Some(cell) = self.grid.nearest_vacant(at, occupied.iter().copied()) else {
                break;
            };
            occupied.insert(cell);
            self.layout.offsets.remove(&self.files[i].key);
            self.layout.cells.insert(self.files[i].key.clone(), cell);
            self.selected.insert(i);
        }
        self.persist();
        self.reflow = true;
        self.dirty = true;
    }
}

impl Shell {
    pub(crate) fn start_desktop_drag(&mut self, qh: &QueueHandle<Self>) {
        if self.transfer.dragging() {
            return;
        }
        let Some(d) = &self.desktop else {
            return;
        };
        let Some(p) = d.press.as_ref().filter(|p| {
            p.moved && p.serial != 0 && p.item.is_some_and(|i| d.selected.contains(&i))
        }) else {
            return;
        };
        if !d.unchanged() {
            return;
        }
        let paths = d.paths();
        let uris = files::uris(&paths);
        if uris.len() as u64 > MAX_BYTES {
            return;
        }
        let plain = paths
            .iter()
            .map(|p| p.to_string_lossy())
            .collect::<Vec<_>>()
            .join("\n");
        let i = p.item.unwrap();
        let serial = p.serial;
        let name = d.files[i].icon();
        let photo = d.thumbs.contains_key(&i);
        let image = d
            .thumbs
            .get(&i)
            .cloned()
            .or_else(|| self.dock_icon(name, 112).map(|img| dock::rgba_icon(&img)));
        let transfer = &mut self.transfer;
        let (Some(manager), Some(device), Some(d)) =
            (&transfer.manager, &transfer.device, &mut self.desktop)
        else {
            return;
        };
        let mut icon = image.and_then(|image| {
            let surface = self.compositor_state.create_surface(qh);
            let Ok(scene) =
                SceneSurface::from_scale_globals(&d.scales, qh, &self.shm, &surface, 64 * 64 * 4)
            else {
                surface.destroy();
                return None;
            };
            Some(DragIcon {
                surface,
                scene,
                image,
                photo,
            })
        });
        let drag =
            manager.create_drag_and_drop_source(qh, [URI_LIST, "text/plain"], DndAction::Copy);
        drag.start_drag(
            device,
            d.layer.wl_surface(),
            icon.as_ref().map(|i| &i.surface),
            serial,
        );
        if let Some(i) = &mut icon {
            i.show(true, &self.settings);
        }
        d.outside = true;
        transfer.source = Some(Source {
            drag,
            uris,
            plain,
            icon,
            dropped: false,
        });
    }

    fn drag_at(&mut self, at: (i32, i32)) {
        let Some(d) = &mut self.desktop else {
            return;
        };
        if self.transfer.dragging() {
            if d.outside
                && let Some(icon) = self.transfer.source.as_mut().and_then(|s| s.icon.as_mut())
            {
                icon.show(false, &self.settings);
            }
            d.outside = false;
            d.motion(at);
        } else if d.drop_at != Some(at) {
            d.drop_at = Some(at);
            d.dirty = true;
        }
    }

    fn end_drag(&mut self, source: &WlDataSource) {
        if self.transfer.owns(source) {
            let active = self.transfer.dragging();
            self.transfer.clear_source();
            if active && let Some(d) = &mut self.desktop {
                d.cancel();
                d.hover = None;
            }
        }
    }
}

fn receive(stream: UnixStream, dir: &Path) -> Result<(Vec<PathBuf>, bool)> {
    let paths = files::read_list(stream)?;
    fs::create_dir_all(dir)?;
    let mut placed = Vec::new();
    let mut failed = false;
    for path in paths {
        match files::copy(&path, dir) {
            Ok(dest) => placed.push(dest),
            Err(e) => {
                failed = true;
                eprintln!("desktop drop: {e}");
            }
        }
    }
    Ok((placed, failed))
}

fn drop_mime(offer: &DragOffer) -> &'static str {
    if offer.with_mime_types(|types| types.iter().any(|m| m == files::DESKTOP_TRANSFER)) {
        files::DESKTOP_TRANSFER
    } else {
        URI_LIST
    }
}

impl DataDeviceHandler for Shell {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        x: f64,
        y: f64,
        surface: &WlSurface,
    ) {
        let Some(offer) = self.transfer.offer(device) else {
            return;
        };
        let desktop = self
            .desktop
            .as_ref()
            .is_some_and(|d| d.layer.wl_surface() == surface && d.popup.is_none());
        let valid = desktop
            && !self.clip_locked
            && (!self.transfer.busy || self.transfer.dragging())
            && offer.with_mime_types(|t| t.iter().any(|s| s == URI_LIST));
        let mime = drop_mime(&offer);
        offer.accept_mime_type(offer.serial, valid.then(|| mime.into()));
        if valid {
            let action = if mime == files::DESKTOP_TRANSFER {
                DndAction::Move
            } else {
                DndAction::Copy
            };
            offer.set_actions(DndAction::Copy | action, action);
            self.drag_at((x as i32, y as i32));
        } else {
            offer.set_actions(DndAction::empty(), DndAction::empty());
        }
    }
    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        x: f64,
        y: f64,
    ) {
        if let Some(d) = &self.desktop
            && let Some(o) = self.transfer.offer(device)
            && &o.surface == d.layer.wl_surface()
            && (d.drop_at.is_some() || self.transfer.dragging())
        {
            self.drag_at((x as i32, y as i32));
        }
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        if let Some(d) = &mut self.desktop {
            d.dirty |= d.drop_at.take().is_some();
            if self.transfer.dragging() {
                if !d.outside
                    && let Some(icon) = self.transfer.source.as_mut().and_then(|s| s.icon.as_mut())
                {
                    icon.show(true, &self.settings);
                }
                d.outside = true;
                d.dirty = true;
            }
        }
    }

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        let Some(offer) = self.transfer.offer(device) else {
            return;
        };
        let Some(d) = self
            .desktop
            .as_mut()
            .filter(|d| !self.clip_locked && d.layer.wl_surface() == &offer.surface)
        else {
            offer.destroy();
            return;
        };
        if self.transfer.dragging() {
            d.pointer(
                &PointerEvent {
                    position: (offer.x, offer.y),
                    surface: offer.surface.clone(),
                    kind: PointerEventKind::Release {
                        time: 0,
                        serial: offer.serial,
                        button: 0x110,
                    },
                },
                self.modifiers,
            );
            d.outside = false;
            self.transfer.clear_source();
            offer.finish();
            offer.destroy();
            return;
        }
        let Some(at) = d.drop_at.take() else {
            offer.destroy();
            return;
        };
        d.dirty = true;
        let Ok((read, write)) = UnixStream::pair() else {
            offer.destroy();
            return;
        };
        offer
            .inner()
            .receive(drop_mime(&offer).into(), write.as_fd());
        let tx = self.transfer.tx.clone();
        self.transfer.busy = true;
        let dir = d.dir.clone();
        let existing = d
            .cells
            .iter()
            .map(|(&i, &cell)| (d.files[i].key.clone(), cell))
            .collect();
        std::thread::spawn(move || {
            let (placed, failed) = receive(read, &dir).unwrap_or_else(|e| {
                eprintln!("desktop transfer: {e}");
                (Vec::new(), true)
            });
            // Receipt ends the Wayland transaction even on a local I/O error.
            // No foreign source is asked to delete anything after a copy.
            offer.finish();
            offer.destroy();
            let _ = tx.send(Outcome {
                dir,
                placed,
                existing,
                at,
                failed,
            });
        });
    }
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
}

impl DataOfferHandler for Shell {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl DataSourceHandler for Shell {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &WlDataSource) {
        // Keep the bytes for receive(), but a slow or disconnected target
        // must not hold the desktop gesture until dnd_finished.
        if let Some(source) = self
            .transfer
            .source
            .as_mut()
            .filter(|source| source.drag.inner() == s)
        {
            source.dropped = true;
            source.icon = None;
            if let Some(d) = &mut self.desktop {
                d.press = None;
                d.outside = false;
                d.hover = None;
                d.dirty = true;
            }
        }
    }
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &WlDataSource) {
        self.end_drag(s);
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &WlDataSource) {
        self.end_drag(s);
    }
    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        s: &WlDataSource,
        mime: String,
        pipe: WritePipe,
    ) {
        let Some(source) = self
            .transfer
            .source
            .as_ref()
            .filter(|src| src.drag.inner() == s)
        else {
            return;
        };
        let text = match mime.as_str() {
            URI_LIST => source.uris.clone(),
            "text/plain" => source.plain.clone(),
            _ => return,
        };
        files::send(pipe.into(), move || text);
    }
}
delegate_data_device!(Shell);
