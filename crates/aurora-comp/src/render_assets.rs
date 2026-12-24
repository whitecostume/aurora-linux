//! Acrylic/screencopy protocols and compositor-side textures and glyphs.

use super::*;

/// Aurora's private acrylic-backdrop protocol.
///
/// The generator emits one module per interface, so the XML is included in
/// two steps: the low-level interface table and the typed request/event API.
pub(super) mod acrylic_protocol {
    #[allow(unused_imports, clippy::single_component_path_imports)]
    use wayland_server;
    #[allow(unused_imports)]
    use wayland_server::protocol::*;

    pub mod __interfaces {
        #[allow(unused_imports, clippy::single_component_path_imports)]
        use wayland_backend;
        #[allow(unused_imports)]
        use wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../../resources/protocols/aurora-acrylic-v1.xml");
    }
    #[allow(unused_imports)]
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("../../resources/protocols/aurora-acrylic-v1.xml");
}

/// Scratch textures for one downsampled, separable Gaussian.
pub(super) struct AcrylicChain {
    pub(super) downs: Vec<GlesTexture>,
    pub(super) horizontal: GlesTexture,
    pub(super) vertical: GlesTexture,
    pub(super) output: GlesTexture,
}

/// Per-surface acrylic description, stored in the surface's `data_map` so it
/// follows the surface for its whole lifetime. `get_acrylic` and the renderer
/// share the same `Arc`.
#[derive(Clone)]
pub(super) struct AcrylicData {
    pub(super) state: Arc<Mutex<AcrylicState>>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct AcrylicState {
    pub(super) enabled: bool,
    /// Surface-local region; `None` means the whole surface.
    pub(super) region: Option<Rectangle<i32, Logical>>,
    pub(super) radius: f32,
    pub(super) tint: Color32F,
    pub(super) opacity: f32,
}

impl Default for AcrylicState {
    fn default() -> Self {
        Self {
            enabled: true,
            region: None,
            radius: 0.0,
            tint: Color32F::new(0.0, 0.0, 0.0, 0.0),
            opacity: 1.0,
        }
    }
}

impl AcrylicData {
    pub(super) fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(AcrylicState::default())),
        }
    }

    pub(super) fn get(&self) -> AcrylicState {
        *self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(super) fn update(&self, update: impl FnOnce(&mut AcrylicState)) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        update(&mut state);
    }
}

impl Default for AcrylicData {
    fn default() -> Self {
        Self::new()
    }
}

/// The wallpaper identity that produced a cached acrylic texture.
pub(super) type WallpaperKey = (i32, i32, bool, usize, bool, wallpaper::Studio);

/// Cached acrylic backdrops keyed by their screen rectangle.
pub(super) type AcrylicCache = HashMap<(i32, i32, i32, i32), (render::BackdropKey, GlesTexture)>;

/// One acrylic layer resolved to physical screen coordinates for this frame.
pub(super) struct AcrylicTarget {
    pub(super) include_layers: bool,
    pub(super) filter: effects::Filter,
    pub(super) layer: usize,
    pub(super) destination: Rectangle<i32, Physical>,
    pub(super) radius: f32,
    pub(super) tint: Color32F,
    pub(super) opacity: f32,
    pub(super) texture: Option<GlesTexture>,
}

/// A frame with a client buffer that is waiting for the compositor to finish
/// rendering the current frame.
pub(super) struct PendingScreencopy {
    pub(super) frame: ZwlrScreencopyFrameV1,
    pub(super) buffer: wl_buffer::WlBuffer,
    pub(super) region: Rectangle<i32, BufferCoord>,
    pub(super) overlay_cursor: bool,
}

pub(super) struct ScreencopyFrameData {
    pub(super) region: Rectangle<i32, BufferCoord>,
    pub(super) overlay_cursor: bool,
}

/// Pre-baked control glyphs for the current theme and output scale.
///
/// The glyph is drawn from the delivered 16 px PNG mask, tinted and cached so
/// a hover or a repaint does not re-run the resize. Three colours cover the
/// design's states: resting `text_2`, hover `text`, and the close button's
/// fixed `#FF6B6B` (the same literal in both themes).
pub(super) struct ControlGlyphs {
    pub(super) key: (u64, [u8; 4], [u8; 4], [u8; 4]),
    pub(super) quiet: Vec<GlesTexture>,
    pub(super) hot: Vec<GlesTexture>,
    pub(super) close_hot: GlesTexture,
}

impl GlobalDispatch<ZwlrScreencopyManagerV1, ()> for App {
    fn bind(
        _state: &mut App,
        _display_handle: &DisplayHandle,
        client: &Client,
        resource: New<ZwlrScreencopyManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, App>,
    ) {
        if trusted_capture_client(client) {
            data_init.init(resource, ());
        } else {
            warn!("rejecting screencopy manager bind from an untrusted client");
            data_init.post_error(resource, 0u32, "screencopy is a trusted-only capability");
        }
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for App {
    fn request(
        state: &mut App,
        _client: &Client,
        _resource: &ZwlrScreencopyManagerV1,
        request: ScreencopyManagerRequest,
        _data: &(),
        _display_handle: &DisplayHandle,
        data_init: &mut DataInit<'_, App>,
    ) {
        match request {
            ScreencopyManagerRequest::CaptureOutput {
                frame,
                overlay_cursor,
                output: _,
            } => {
                let size = state.output_size().to_buffer(1, Transform::Normal);
                let region = Rectangle::from_size(size);
                init_screencopy_frame(data_init, frame, region, overlay_cursor != 0);
            }
            ScreencopyManagerRequest::CaptureOutputRegion {
                frame,
                overlay_cursor,
                output: _,
                x,
                y,
                width,
                height,
            } => match clamp_capture_region(state, x, y, width, height) {
                Some(region) => {
                    init_screencopy_frame(data_init, frame, region, overlay_cursor != 0)
                }
                None => {
                    let frame = data_init.init(
                        frame,
                        ScreencopyFrameData {
                            region: Rectangle::from_size(Size::from((0, 0))),
                            overlay_cursor: false,
                        },
                    );
                    frame.failed();
                }
            },
            ScreencopyManagerRequest::Destroy => {}
            _ => {}
        }
    }
}

/// Create a screencopy frame and immediately advertise the wl_shm buffer
/// parameters. Version 1 clients expect the `buffer` event right after the
/// frame is created, before they send `copy`.
pub(super) fn init_screencopy_frame(
    data_init: &mut DataInit<'_, App>,
    frame: New<ZwlrScreencopyFrameV1>,
    region: Rectangle<i32, BufferCoord>,
    overlay_cursor: bool,
) {
    let frame = data_init.init(
        frame,
        ScreencopyFrameData {
            region,
            overlay_cursor,
        },
    );
    frame.buffer(
        wl_shm::Format::Xrgb8888,
        region.size.w.max(0) as u32,
        region.size.h.max(0) as u32,
        (region.size.w.max(0) * 4) as u32,
    );
}

pub(super) fn clamp_capture_region(
    state: &App,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Option<Rectangle<i32, BufferCoord>> {
    let full = state.output_size().to_buffer(1, Transform::Normal);
    let left = x.max(0);
    let top = y.max(0);
    let right = x.saturating_add(width).min(full.w);
    let bottom = y.saturating_add(height).min(full.h);
    (right > left && bottom > top).then(|| {
        Rectangle::new(
            Point::from((left, top)),
            Size::from((right - left, bottom - top)),
        )
    })
}

impl GlobalDispatch<OrgAuroraAcrylicManagerV1, ()> for App {
    fn bind(
        _state: &mut App,
        _display_handle: &DisplayHandle,
        client: &Client,
        resource: New<OrgAuroraAcrylicManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, App>,
    ) {
        if trusted_capture_client(client) {
            info!("acrylic manager bound by a trusted client");
            data_init.init(resource, ());
        } else {
            warn!("rejecting acrylic manager bind from an untrusted client");
            data_init.post_error(resource, 0u32, "acrylic is a trusted-only capability");
        }
    }
}

impl Dispatch<OrgAuroraAcrylicManagerV1, ()> for App {
    fn request(
        _state: &mut App,
        client: &Client,
        resource: &OrgAuroraAcrylicManagerV1,
        request: AcrylicManagerRequest,
        _data: &(),
        _display_handle: &DisplayHandle,
        data_init: &mut DataInit<'_, App>,
    ) {
        match request {
            AcrylicManagerRequest::GetAcrylic { id, surface } => {
                let same_client = surface
                    .client()
                    .is_some_and(|surface_client| surface_client.id() == client.id());
                if !same_client {
                    resource.post_error(0u32, "acrylic surface belongs to another client");
                    return;
                }
                // Reuse the surface's entry so a second acrylic object and
                // the renderer always observe the same state.
                let data = with_states(&surface, |states| {
                    if states.data_map.get::<AcrylicData>().is_none() {
                        states
                            .data_map
                            .insert_if_missing_threadsafe(AcrylicData::default);
                    }
                    states.data_map.get::<AcrylicData>().cloned()
                })
                .unwrap_or_default();
                data.update(|state| *state = AcrylicState::default());
                info!("acrylic backdrop created");
                data_init.init(id, data);
            }
            AcrylicManagerRequest::Destroy => {}
        }
    }
}

impl Dispatch<OrgAuroraAcrylicV1, AcrylicData> for App {
    fn request(
        _state: &mut App,
        _client: &Client,
        _resource: &OrgAuroraAcrylicV1,
        request: AcrylicRequest,
        data: &AcrylicData,
        _display_handle: &DisplayHandle,
        _data_init: &mut DataInit<'_, App>,
    ) {
        match request {
            AcrylicRequest::SetRegion {
                x,
                y,
                width,
                height,
            } => data.update(|state| {
                state.region = Some(Rectangle::new(
                    Point::from((x.round() as i32, y.round() as i32)),
                    Size::from((
                        width.max(0.0).round() as i32,
                        height.max(0.0).round() as i32,
                    )),
                ));
            }),
            AcrylicRequest::SetCornerRadius { radius } => {
                data.update(|state| state.radius = radius.max(0.0) as f32);
            }
            AcrylicRequest::SetTint {
                red,
                green,
                blue,
                alpha,
            } => data.update(|state| {
                state.tint = Color32F::new(
                    red.clamp(0.0, 1.0) as f32,
                    green.clamp(0.0, 1.0) as f32,
                    blue.clamp(0.0, 1.0) as f32,
                    alpha.clamp(0.0, 1.0) as f32,
                );
            }),
            AcrylicRequest::SetEnabled { enabled } => {
                data.update(|state| state.enabled = enabled != 0);
            }
            AcrylicRequest::SetOpacity { opacity } => {
                data.update(|state| state.opacity = opacity.clamp(0.0, 1.0) as f32);
            }
            AcrylicRequest::Destroy => data.update(|state| state.enabled = false),
        }
    }

    fn destroyed(
        _state: &mut App,
        _client: wayland_server::backend::ClientId,
        _resource: &OrgAuroraAcrylicV1,
        data: &AcrylicData,
    ) {
        data.update(|state| state.enabled = false);
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ScreencopyFrameData> for App {
    fn request(
        state: &mut App,
        _client: &Client,
        resource: &ZwlrScreencopyFrameV1,
        request: ScreencopyFrameRequest,
        data: &ScreencopyFrameData,
        _display_handle: &DisplayHandle,
        _data_init: &mut DataInit<'_, App>,
    ) {
        match request {
            ScreencopyFrameRequest::Copy { buffer } => {
                // A locked session must not leak screen content to any
                // capture path, including trusted components.
                if state.locked {
                    warn!("screencopy refused while the session is locked");
                    resource.failed();
                    return;
                }
                // One frame may be re-copied; the newest buffer wins.
                state
                    .pending_screencopies
                    .retain(|pending| pending.frame.id() != resource.id());
                if state.pending_screencopies.len() >= 4 {
                    warn!("too many pending screencopy frames; rejecting capture");
                    resource.failed();
                    return;
                }
                state.pending_screencopies.push(PendingScreencopy {
                    frame: resource.clone(),
                    buffer,
                    region: data.region,
                    overlay_cursor: data.overlay_cursor,
                });
            }
            ScreencopyFrameRequest::Destroy => {
                state
                    .pending_screencopies
                    .retain(|pending| pending.frame.id() != resource.id());
            }
            _ => {}
        }
    }
}

impl App {
    pub(super) fn rasterize_title(&mut self, index: usize) {
        let title = self.windows[index].title.clone();
        if title.is_empty() {
            self.windows[index].title_bitmap = None;
            self.windows[index].title_texture = None;
            return;
        }

        // The maximum width is the delivered `W - 188` up to the flex gap
        // before the control cluster. The rasterizer ellipsizes at this
        // width, so a long title can never paint under the buttons.
        let available = match &self.windows[index] {
            ManagedWindow::Xdg(w) => w.titlebar_layout(),
            ManagedWindow::X11(w) => titlebar::layout(0, 0, w.geometry.size.w + 2 * BORDER),
        }
        .title
        .width
        .max(1.);
        let color = Theme::from(&self.settings).text;
        let style = titlebar::text_style(self.settings.text_size);
        let bitmap = self
            .text_renderer
            .rasterize_styled(&title, style, color, available);
        self.windows[index].title_bitmap = Some(bitmap);
        self.windows[index].title_texture = None;
    }

    /// The theme icon name for an app id.
    ///
    /// `app_id` is a desktop-file id, not necessarily the icon name:
    /// `org.aurora.Files` ships `files.png`, and a Flatpak id follows the
    /// same reverse-DNS shape. Strip the `.desktop` suffix and take the last
    /// segment, lowercased.
    pub(super) fn title_icon_name(app_id: &str) -> String {
        let id = app_id.strip_suffix(".desktop").unwrap_or(app_id);
        id.rsplit('.').next().unwrap_or(id).to_lowercase()
    }

    /// Decode the 16 px application icon at `target` physical pixels.
    ///
    /// The delivered app PNGs already carry the 5 px/16 px corner radius, so
    /// they are blitted as-is; no placeholder is synthesized when the lookup
    /// fails (the title keeps its X+35 slot).
    pub(super) fn app_icon_bitmap(app_id: &str, target: i32) -> Option<TextBitmap> {
        let name = Self::title_icon_name(app_id);
        if name.is_empty() {
            return None;
        }
        let target = target.max(1) as u32;
        let path = aurora_apps::icon_for_size(&name, &aurora_apps::data_dirs(), target as i32)?;
        let image = image::open(path).ok()?.to_rgba8();
        let image = image::imageops::resize(
            &image,
            target,
            target,
            // The design calls for a smooth icon at 16 px; nearest would
            // destroy the folder/brand strokes.
            image::imageops::FilterType::Triangle,
        );
        let mut pixels = Vec::with_capacity((target * target * 4) as usize);
        for pixel in image.pixels() {
            pixels.extend_from_slice(&pixel.0);
        }
        Some(TextBitmap {
            width: target,
            height: target,
            pixels,
        })
    }

    /// Refresh a window's icon bitmap if its app id or the output scale
    /// changed. Called from the render pass where the scale is known.
    pub(super) fn ensure_window_icon(window: &mut XdgWindow, scale: f64) {
        let target = (titlebar::ICON as f64 * scale).round().max(1.0) as i32;
        let key = (window.app_id.clone(), target);
        if window.icon_key.as_ref() == Some(&key) {
            return;
        }
        window.icon_bitmap = Self::app_icon_bitmap(&window.app_id, target);
        window.icon_texture = None;
        window.icon_key = Some(key);
    }

    pub(super) fn ensure_x11_icon(window: &mut X11Window, scale: f64) {
        let target = (titlebar::ICON as f64 * scale).round().max(1.0) as i32;
        let key = (window.app_id.clone(), target);
        if window.icon_key.as_ref() == Some(&key) {
            return;
        }
        window.icon_bitmap = Self::app_icon_bitmap(&window.app_id, target);
        window.icon_texture = None;
        window.icon_key = Some(key);
    }

    /// Build the four control glyphs for `theme` at `scale`, or reuse them.
    ///
    /// Bitmaps are rasterized from the delivered 16 px PNG mask (vector only
    /// if the raster is absent) and uploaded once per colour. Hovering a
    /// control must not allocate or import a texture on the frame it moves.
    pub(super) fn ensure_control_glyphs(
        &mut self,
        renderer: &mut GlesRenderer,
        scale: f64,
        theme: Theme,
    ) {
        let key = (scale.to_bits(), theme.text_2, theme.text, CLOSE_HOVER);
        if self
            .control_glyphs
            .as_ref()
            .is_some_and(|glyphs| glyphs.key == key)
        {
            return;
        }
        let mut quiet = Vec::with_capacity(titlebar::Control::ALL.len());
        let mut hot = Vec::with_capacity(titlebar::Control::ALL.len());
        for control in titlebar::Control::ALL {
            let Some(texture) = upload_texture(
                renderer,
                &titlebar::glyph_bitmap(control, theme.text_2, scale),
            ) else {
                self.control_glyphs = None;
                return;
            };
            quiet.push(texture);
            let Some(texture) = upload_texture(
                renderer,
                &titlebar::glyph_bitmap(control, theme.text, scale),
            ) else {
                self.control_glyphs = None;
                return;
            };
            hot.push(texture);
        }
        let Some(close_hot) = upload_texture(
            renderer,
            &titlebar::glyph_bitmap(titlebar::Control::Close, CLOSE_HOVER, scale),
        ) else {
            self.control_glyphs = None;
            return;
        };
        self.control_glyphs = Some(ControlGlyphs {
            key,
            quiet,
            hot,
            close_hot,
        });
    }

    pub(super) fn accent_color(&self) -> Color32F {
        let [r, g, b, _] = Theme::from(&self.settings).accent;
        Color32F::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0)
    }

    pub(super) fn background_color(&self) -> Color32F {
        if self.settings.dark {
            Color32F::new(0.055, 0.062, 0.08, 1.0)
        } else {
            Color32F::new(0.94, 0.95, 0.97, 1.0)
        }
    }

    pub(super) fn ensure_wallpaper(
        &mut self,
        renderer: &mut GlesRenderer,
        size: Size<i32, Physical>,
        dark: bool,
    ) -> Result<()> {
        let studio = wallpaper::studio_for(&self.settings);
        let mica_checker = test_hooks::mica_checker(self);
        let key = (
            size.w,
            size.h,
            dark,
            self.settings.accent,
            mica_checker,
            studio,
        );
        if self.wallpaper_key == Some(key) {
            return Ok(());
        }
        let pixels = if mica_checker {
            checkerboard_pixels(size.w, size.h, dark)
        } else if let Some(loaded) = wallpaper::load(studio, size.w, size.h, 1.0) {
            // P0: the Studio PNG is installed. The procedural gradient below
            // stays as the fallback for a session without the image package.
            // Log once per cache key so "the wallpaper is blurry" has an
            // answer in the journal instead of a guess.
            match &loaded.source {
                Some(path) => debug!(
                    path = %path.display(),
                    size = format_args!("{}x{}", size.w, size.h),
                    "wallpaper loaded"
                ),
                None => debug!("wallpaper: no Studio image found, using the gradient"),
            }
            loaded.pixels
        } else {
            wallpaper_pixels(size.w, size.h, dark, self.settings.accent_rgb(dark))
        };
        let buffer_size: Size<i32, BufferCoord> =
            size.to_logical(1).to_buffer(1, Transform::Normal);
        let texture = renderer
            .import_memory(&pixels, DrmFourcc::Abgr8888, buffer_size, false)
            .map_err(|err| anyhow::anyhow!("uploading wallpaper: {err:?}"))?;
        // Check once per upload. Do not infer opacity from the file format:
        // a user wallpaper can have transparent pixels.
        self.wallpaper_opaque = pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
        self.wallpaper = Some(texture);
        self.wallpaper_key = Some(key);
        Ok(())
    }

    pub(super) fn ensure_cursor(
        &mut self,
        renderer: &mut GlesRenderer,
        shape: CursorShape,
        scale: f64,
    ) {
        let slot = shape.slot(scale);
        if self.cursor_textures[slot].is_some() {
            return;
        }
        let pixels = cursor_pixels(shape, scale);
        let width = [24, 36, 48][slot % 3];
        let size: Size<i32, BufferCoord> = Size::from((width, width));
        match renderer.import_memory(&pixels, DrmFourcc::Abgr8888, size, false) {
            Ok(texture) => self.cursor_textures[slot] = Some(texture),
            Err(err) => warn!(%err, "could not upload cursor texture"),
        }
    }

    pub(super) fn ensure_shadow_texture(&mut self, renderer: &mut GlesRenderer) {
        if self.shadow_texture.is_some() {
            return;
        }
        let pixels = [0u8, 0, 0, 255];
        let size: Size<i32, BufferCoord> = Size::from((1, 1));
        match renderer.import_memory(&pixels, DrmFourcc::Abgr8888, size, false) {
            Ok(texture) => self.shadow_texture = Some(texture),
            Err(err) => warn!(%err, "could not upload shadow texture"),
        }
    }

    /// Rasterize the overview's static text for the current state.
    ///
    /// The counts and the active workspace change while the overview can be
    /// open (a drag reassigns a window), so this runs again after a move
    /// rather than only on open.
    pub(super) fn rasterize_overview_text(&mut self) {
        let color = if self.settings.dark {
            [0xDC, 0xE1, 0xEE, 0xFF]
        } else {
            [0x1B, 0x1E, 0x26, 0xFF]
        };
        let muted = if self.settings.dark {
            [0x72, 0x87, 0x7F, 0xFF]
        } else {
            [0x5C, 0x62, 0x70, 0xFF]
        };
        let lang = self.settings.language;
        let title_str = l10n::text(lang, l10n::Key::CompOverviewTitle);
        let footer_str = l10n::text(lang, l10n::Key::CompOverviewFooter);
        let title = self
            .text_renderer
            .rasterize(&title_str, 14.0, 18.0, "Inter", color, 200.0);
        let footer = self
            .text_renderer
            .rasterize(&footer_str, 8.5, 11.0, "Inter", muted, 420.0);
        let counts = self.overview_counts();
        let active = self.active_workspace(self.overview_output);
        let columns = (0..overview::COLUMNS)
            .map(|index| {
                // The design shows the number and a status: "Current" on the
                // active column, the window count otherwise, "Empty" when there
                // is nothing to count.
                let count = counts.get(index).copied().unwrap_or(0);
                let status = if index as u32 == active {
                    l10n::text(lang, l10n::Key::CompOverviewCurrent)
                } else if count == 0 {
                    l10n::text(lang, l10n::Key::CompOverviewEmpty)
                } else {
                    l10n::comp_overview_window_count_for(lang, count as i64)
                };
                let label = format!("0{}  {status}", index + 1);
                self.text_renderer
                    .rasterize(&label, 9.5, 12.0, "Inter", muted, 120.0)
            })
            .collect();
        self.overview_text = Some(OverviewText {
            title,
            footer,
            columns,
        });
        // The old texture is stale the moment the bitmaps are replaced.
        self.overview_textures = None;
    }

    /// Upload the overview text, if it is rasterized and not yet uploaded.
    pub(super) fn ensure_overview_textures(&mut self, renderer: &mut GlesRenderer) {
        if self.overview_textures.is_some() {
            return;
        }
        let Some(text) = self.overview_text.as_ref() else {
            return;
        };
        let upload = |renderer: &mut GlesRenderer, bitmap: &TextBitmap| {
            let size: Size<i32, BufferCoord> =
                Size::from((bitmap.width as i32, bitmap.height as i32));
            let pixels = bitmap.premultiplied_rgba();
            renderer
                .import_memory(&pixels, DrmFourcc::Abgr8888, size, false)
                .ok()
        };
        let (Some(title), Some(footer)) = (
            upload(renderer, &text.title),
            upload(renderer, &text.footer),
        ) else {
            warn!("could not upload the overview text");
            return;
        };
        let columns: Vec<GlesTexture> = text
            .columns
            .iter()
            .filter_map(|bitmap| upload(renderer, bitmap))
            .collect();
        self.overview_textures = Some(OverviewTextures {
            title,
            footer,
            columns,
        });
    }
}
