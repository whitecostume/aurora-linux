//! Shared `aurora-scene` widget builders and retained SHM surface helper so
//! Shell and all first-party apps share one scene-tree, damage, fractional
//! scale, and pointer-shape pipeline.

use aurora_common::theme::Theme;
pub use aurora_scene::{
    CursorHint, Fill, GradientStop, HitInfo, Image as SceneImage, Label as SceneLabel,
    Node as SceneNode, NodeState, Rect as SceneRect, Semantics, Stroke, TextAlign, VectorPath,
    scale::ScaleGlobals,
};
use aurora_scene::{
    Snapshot,
    egl::EglTarget,
    scale::SurfaceScale,
    shm::{PresentReport, ShmPresenter},
};
use aurora_text::{InputStyle, RasterSurface, TextColor, TextInput, TextRenderer, TextStyle};
use smithay_client_toolkit::shm::Shm;
use std::{ops::Range, sync::Arc};
use wayland_client::{
    Connection, Dispatch, QueueHandle, globals::GlobalList, protocol::wl_surface::WlSurface,
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::WpFractionalScaleV1,
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

/// Monotonic node ID generator for declarative scene-tree construction.
pub struct IdGen(pub u64);

impl IdGen {
    pub fn new(start: u64) -> Self {
        Self(start)
    }

    pub fn next_id(&mut self) -> u64 {
        let id = self.0;
        self.0 += 1;
        id
    }
}

/// Requested presentation backend for [`SceneSurface`].
///
/// Overridable via the `AURORA_UI_BACKEND` environment variable (`egl`, `shm`,
/// or `auto`). Per ADR-0003, security-critical surfaces such as the lock screen
/// and polkit agent may default to [`Self::ForceShm`] so they stay functional
/// without a GPU driver, while ordinary desktop apps use [`Self::Auto`]
/// (EGL GPU first with automatic SHM fallback).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresentBackend {
    /// Prefer Skia Ganesh EGL on `wl_egl_window`, falling back to `wl_shm` CPU
    /// rasterization automatically if EGL initialization or submission fails.
    #[default]
    Auto,
    /// Require Skia Ganesh EGL; fail instead of falling back to CPU `wl_shm`.
    ForceEgl,
    /// Always use triple-buffered CPU `wl_shm` Skia rasterization.
    ForceShm,
}

impl PresentBackend {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" | "" => Some(Self::Auto),
            "egl" | "gpu" | "gl" => Some(Self::ForceEgl),
            "shm" | "cpu" | "raster" => Some(Self::ForceShm),
            _ => None,
        }
    }

    /// Resolve effective preference by applying `AURORA_UI_BACKEND` if set.
    pub fn resolve(app_default: Self) -> Self {
        match std::env::var("AURORA_UI_BACKEND")
            .ok()
            .as_deref()
            .and_then(Self::parse)
        {
            Some(Self::ForceEgl) => Self::ForceEgl,
            Some(Self::ForceShm) => Self::ForceShm,
            Some(Self::Auto) | None => app_default,
        }
    }
}

/// The presentation backend currently active on a [`SceneSurface`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveBackend {
    GpuEgl,
    CpuShm,
}

/// Retained scene-tree surface presenter combining `SurfaceScale`
/// (`wp_fractional_scale_v1` + `wp_viewporter`), Skia Ganesh `EglTarget` (GPU
/// first when a Wayland `Connection` is supplied) with `ShmPresenter` CPU
/// fallback (triple-buffered damage-clipped Skia raster + exact
/// `damage_buffer` + idle skip), and the latest `Snapshot` for hit-testing,
/// layout JSON export, and cursor shapes.
pub struct SceneSurface {
    connection: Option<Connection>,
    backend_pref: PresentBackend,
    egl: Option<EglTarget>,
    egl_failed: bool,
    presenter: ShmPresenter,
    scale: SurfaceScale,
    last_snapshot: Option<Snapshot>,
}

impl SceneSurface {
    pub fn new<D>(
        globals: &GlobalList,
        qh: &QueueHandle<D>,
        shm: &Shm,
        surface: &WlSurface,
        initial_bytes: usize,
    ) -> anyhow::Result<Self>
    where
        D: Dispatch<WpFractionalScaleManagerV1, ()>
            + Dispatch<WpFractionalScaleV1, ()>
            + Dispatch<WpViewporter, ()>
            + Dispatch<WpViewport, ()>
            + 'static,
    {
        let scale_globals = ScaleGlobals::bind(globals, qh);
        Self::from_scale_globals(&scale_globals, qh, shm, surface, initial_bytes)
    }

    /// Construct a GPU-capable `SceneSurface` that tries Skia Ganesh EGL first
    /// (subject to `backend_pref` and `AURORA_UI_BACKEND`) and transparently
    /// falls back to triple-buffered CPU `wl_shm` when EGL is unavailable.
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_backend<D>(
        connection: Connection,
        globals: &GlobalList,
        qh: &QueueHandle<D>,
        shm: &Shm,
        surface: &WlSurface,
        initial_bytes: usize,
        backend_pref: PresentBackend,
    ) -> anyhow::Result<Self>
    where
        D: Dispatch<WpFractionalScaleManagerV1, ()>
            + Dispatch<WpFractionalScaleV1, ()>
            + Dispatch<WpViewporter, ()>
            + Dispatch<WpViewport, ()>
            + 'static,
    {
        Ok(Self::new(globals, qh, shm, surface, initial_bytes)?
            .with_backend(connection, backend_pref))
    }

    /// Enable GPU presentation for a surface built with shared scale globals.
    pub fn with_backend(mut self, connection: Connection, backend_pref: PresentBackend) -> Self {
        self.connection = Some(connection);
        self.backend_pref = PresentBackend::resolve(backend_pref);
        self
    }

    /// Construct a `SceneSurface` from pre-bound `ScaleGlobals` (for multi-surface
    /// clients such as `aurora-lock` that create surfaces dynamically per output).
    pub fn from_scale_globals<D>(
        scale_globals: &ScaleGlobals,
        qh: &QueueHandle<D>,
        shm: &Shm,
        surface: &WlSurface,
        initial_bytes: usize,
    ) -> anyhow::Result<Self>
    where
        D: Dispatch<WpFractionalScaleManagerV1, ()>
            + Dispatch<WpFractionalScaleV1, ()>
            + Dispatch<WpViewporter, ()>
            + Dispatch<WpViewport, ()>
            + 'static,
    {
        let scale = scale_globals.attach(surface, qh);
        let presenter = ShmPresenter::new(initial_bytes, shm)?;
        Ok(Self {
            connection: None,
            backend_pref: PresentBackend::ForceShm,
            egl: None,
            egl_failed: false,
            presenter,
            scale,
            last_snapshot: None,
        })
    }

    /// Update fractional scale from `wp_fractional_scale_v1::Event::PreferredScale`.
    pub fn set_preferred_scale(&mut self, scale_120: u32) -> bool {
        let changed = self.scale.set_preferred_scale(scale_120);
        if changed {
            self.invalidate();
        }
        changed
    }

    /// Update integer scale fallback from `CompositorHandler::scale_factor_changed`.
    pub fn set_integer_scale(&mut self, factor: i32) -> bool {
        let changed = self.scale.set_integer_scale(factor);
        if changed {
            self.invalidate();
        }
        changed
    }

    pub fn scale_120(&self) -> u32 {
        self.scale.scale_120()
    }

    pub fn scale_factor(&self) -> f32 {
        self.scale.factor()
    }

    pub fn invalidate(&mut self) {
        if let Some(egl) = &mut self.egl {
            egl.invalidate();
        }
        self.presenter.invalidate();
    }

    pub fn active_backend(&self) -> ActiveBackend {
        if self.egl.is_some() {
            ActiveBackend::GpuEgl
        } else {
            ActiveBackend::CpuShm
        }
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.last_snapshot.as_ref()
    }

    /// Hit-test the latest presented scene tree at logical surface coordinates.
    pub fn hit_test(&self, x: f64, y: f64) -> Option<HitInfo> {
        self.last_snapshot
            .as_ref()
            .and_then(|s| s.hit_info(x.round() as i32, y.round() as i32))
    }

    /// Query cursor shape at logical pointer coordinates from the active scene tree.
    pub fn cursor_at(&self, x: f64, y: f64) -> CursorHint {
        self.last_snapshot
            .as_ref()
            .map_or(CursorHint::Default, |s| {
                s.cursor_at(x.round() as i32, y.round() as i32)
            })
    }

    /// Present `root` onto `surface` at logical dimensions `(logical_w, logical_h)`.
    /// Skips attaching/committing when the scene is unchanged.
    pub fn present_node(
        &mut self,
        surface: &WlSurface,
        root: &SceneNode,
        theme: &Theme,
        fonts: Option<&TextRenderer>,
        logical_w: i32,
        logical_h: i32,
    ) -> anyhow::Result<PresentReport> {
        let snapshot = root.snapshot(theme);
        self.present_snapshot(surface, snapshot, fonts, logical_w, logical_h)
    }

    /// Present an already-built `Snapshot` onto `surface`.
    pub fn present_snapshot(
        &mut self,
        surface: &WlSurface,
        snapshot: Snapshot,
        fonts: Option<&TextRenderer>,
        logical_w: i32,
        logical_h: i32,
    ) -> anyhow::Result<PresentReport> {
        let (phys_w, phys_h, scale_120) =
            self.scale.configure_surface(surface, logical_w, logical_h);

        let want_egl = match self.backend_pref {
            PresentBackend::ForceShm => false,
            PresentBackend::Auto => !self.egl_failed && self.connection.is_some(),
            PresentBackend::ForceEgl => self.connection.is_some(),
        };

        if want_egl {
            if self.egl.is_none()
                && let Some(conn) = &self.connection
            {
                match EglTarget::new(conn, surface, phys_w, phys_h) {
                    Ok(target) => self.egl = Some(target),
                    Err(err) => {
                        if self.backend_pref == PresentBackend::ForceEgl {
                            return Err(err);
                        }
                        tracing::warn!("Skia EGL init failed, falling back to CPU wl_shm: {err:#}");
                        self.egl_failed = true;
                    }
                }
            }
            if let Some(egl) = &mut self.egl {
                match egl.submit(&snapshot, fonts, phys_w, phys_h, scale_120) {
                    Ok(rep) => {
                        self.last_snapshot = Some(snapshot);
                        return Ok(PresentReport {
                            presented: rep.presented,
                            repair_rects: rep.repair_rects,
                            damage_rects: rep.damage_rects,
                            full_repaint: rep.full_repaint,
                            width: phys_w,
                            height: phys_h,
                            scale_120,
                        });
                    }
                    Err(err) => {
                        if self.backend_pref == PresentBackend::ForceEgl {
                            return Err(err);
                        }
                        tracing::warn!(
                            "Skia EGL submit failed, falling back to CPU wl_shm: {err:#}"
                        );
                        self.egl = None;
                        self.egl_failed = true;
                        self.presenter.invalidate();
                    }
                }
            }
        }

        let report = self
            .presenter
            .present(surface, &snapshot, fonts, logical_w, logical_h, scale_120)?;
        self.last_snapshot = Some(snapshot);
        Ok(report)
    }

    /// Present a rendered `RasterSurface` wrapped as a root scene image node
    /// with retained semantic/interactive overlay children for hit-testing,
    /// layout JSON export, UF4 cursor shapes, and damage-clipped commits.
    ///
    /// Useful as an incremental bridge for custom canvas surfaces (such as the
    /// terminal grid or syntax-highlighted editor canvas) while interactive
    /// chrome, scrollbars, tabs, toolbars, and text fields live as native scene
    /// tree nodes.
    #[allow(clippy::too_many_arguments)]
    pub fn present_canvas_with_overlay(
        &mut self,
        surface: &WlSurface,
        canvas: &RasterSurface,
        theme: &Theme,
        fonts: Option<&TextRenderer>,
        logical_w: i32,
        logical_h: i32,
        overlays: Vec<SceneNode>,
    ) -> anyhow::Result<PresentReport> {
        self.present_canvas_with_opacity(
            surface, canvas, theme, fonts, logical_w, logical_h, 1.0, overlays,
        )
    }

    /// Like `present_canvas_with_overlay`, with an explicit root opacity
    /// (used e.g. for the lock screen's unlock fade).
    #[allow(clippy::too_many_arguments)]
    pub fn present_canvas_with_opacity(
        &mut self,
        surface: &WlSurface,
        canvas: &RasterSurface,
        theme: &Theme,
        fonts: Option<&TextRenderer>,
        logical_w: i32,
        logical_h: i32,
        opacity: f32,
        overlays: Vec<SceneNode>,
    ) -> anyhow::Result<PresentReport> {
        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, logical_w.max(1), logical_h.max(1)));
        root.opacity = opacity.clamp(0.0, 1.0);
        let pixels = canvas.clone().into_pixels();
        root.image = Some(SceneImage::Rgba {
            width: canvas.width.max(1) as u32,
            height: canvas.height.max(1) as u32,
            pixels: Arc::from(pixels),
        });
        root.children = overlays;
        self.present_node(surface, &root, theme, fonts, logical_w, logical_h)
    }

    /// Present a `RasterSurface` that may be letterboxed/zoomed inside
    /// `(logical_w, logical_h)` (used by Settings on narrow/scaled windows).
    #[allow(clippy::too_many_arguments)]
    pub fn present_canvas_fitted(
        &mut self,
        surface: &WlSurface,
        canvas: &RasterSurface,
        theme: &Theme,
        fonts: Option<&TextRenderer>,
        logical_w: i32,
        logical_h: i32,
        origin: (i32, i32),
        zoom: f32,
        background: TextColor,
        overlays: Vec<SceneNode>,
    ) -> anyhow::Result<PresentReport> {
        if canvas.width == logical_w && canvas.height == logical_h && (zoom - 1.0).abs() < 1e-4 {
            return self.present_canvas_with_overlay(
                surface, canvas, theme, fonts, logical_w, logical_h, overlays,
            );
        }
        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, logical_w.max(1), logical_h.max(1)));
        root.fill = Some(Fill::Solid(background.as_rgba()));
        let dw = (canvas.width as f32 * zoom).round().max(1.0) as i32;
        let dh = (canvas.height as f32 * zoom).round().max(1.0) as i32;
        let mut page = SceneNode::new(2, SceneRect::xywh(origin.0, origin.1, dw, dh));
        page.image = Some(SceneImage::Rgba {
            width: canvas.width.max(1) as u32,
            height: canvas.height.max(1) as u32,
            pixels: Arc::from(canvas.clone().into_pixels()),
        });
        root.children.push(page);
        root.children.extend(overlays);
        self.present_node(surface, &root, theme, fonts, logical_w, logical_h)
    }
}

/// Build a styled rounded button node with label, semantics, focus ring, and
/// UF4 pointing-hand cursor (or default cursor when disabled).
#[allow(clippy::too_many_arguments)]
pub fn button_node(
    ids: &mut IdGen,
    bounds: SceneRect,
    label: impl Into<String>,
    style: TextStyle,
    fill: [u8; 4],
    text_color: [u8; 4],
    border: Option<Stroke>,
    radius: f32,
    disabled: bool,
    focused: bool,
    name: Option<&str>,
) -> SceneNode {
    let label_str = label.into();
    let mut node = SceneNode::new(ids.next_id(), bounds);
    node.fill = Some(Fill::Solid(fill));
    node.radius = radius;
    node.stroke = border;
    node.interactive = !disabled;
    node.cursor = if disabled {
        CursorHint::Default
    } else {
        CursorHint::Pointer
    };
    node.semantics = Some(Semantics::new("button", label_str.clone()).disabled(disabled));
    node.state = NodeState {
        focused,
        ..NodeState::default()
    };
    if let Some(n) = name {
        node.name = Some(n.to_string());
    }
    let mut text = SceneNode::new(
        ids.next_id(),
        SceneRect::xywh(0, 0, bounds.width(), bounds.height()),
    );
    text.label = Some(
        SceneLabel::new(label_str, style)
            .color(text_color)
            .align(TextAlign::Center)
            .single_line()
            .vertical_center(),
    );
    node.children.push(text);
    node
}

/// Build a vertical linear-gradient backdrop node (matching CSS linear-gradient).
pub fn vertical_gradient_node(
    ids: &mut IdGen,
    bounds: SceneRect,
    top: [u8; 4],
    bottom: [u8; 4],
    radius: f32,
) -> SceneNode {
    let mut node = SceneNode::new(ids.next_id(), bounds);
    node.radius = radius;
    node.fill = Some(Fill::LinearGradient {
        angle_deg: 180.0,
        stops: vec![GradientStop::new(0.0, top), GradientStop::new(1.0, bottom)],
    });
    node
}

/// Build a single-line text input subtree with background, border/focus ring,
/// selection highlight, IME preedit underline, blinking caret, and I-beam
/// [`CursorHint::Text`].
#[allow(clippy::too_many_arguments)]
pub fn text_input_node(
    ids: &mut IdGen,
    bounds: SceneRect,
    fonts: &TextRenderer,
    input: &mut TextInput,
    style: &InputStyle<'static>,
    focused: bool,
    placeholder: &str,
    preedit_range: Option<Range<usize>>,
    name: Option<&str>,
) -> SceneNode {
    text_input_node_at_scale(
        ids,
        bounds,
        fonts,
        input,
        style,
        focused,
        placeholder,
        preedit_range,
        name,
        1.,
    )
    .0
}

/// Resolve selection, caret and scroll at the same scale used by replay.
/// Return the field-local caret offset for IME, even during a blink.
#[allow(clippy::too_many_arguments)]
pub fn text_input_node_at_scale(
    ids: &mut IdGen,
    bounds: SceneRect,
    fonts: &TextRenderer,
    input: &mut TextInput,
    style: &InputStyle<'static>,
    focused: bool,
    placeholder: &str,
    preedit_range: Option<Range<usize>>,
    name: Option<&str>,
    scale: f32,
) -> (SceneNode, i32) {
    let mut box_node = SceneNode::new(ids.next_id(), bounds);
    box_node.fill = Some(Fill::Solid(style.background.as_rgba()));
    box_node.radius = style.radius;
    box_node.clip_children = true;
    box_node.interactive = true;
    box_node.cursor = CursorHint::Text;
    box_node.stroke = Some(Stroke::new(
        if focused {
            style.accent.as_rgba()
        } else {
            style.border.as_rgba()
        },
        if focused { 1.5 } else { 1.0 },
    ));
    box_node.semantics = Some(Semantics::new("textbox", placeholder));
    box_node.state = NodeState {
        focused,
        value: Some(input.display_text().into_owned()),
        ..NodeState::default()
    };
    if let Some(n) = name {
        box_node.name = Some(n.to_string());
    }

    let pad = style.padding.round() as i32;
    let inner_w = (bounds.width() - pad * 2).max(1);
    let inner_h = bounds.height().max(1);
    let text_style = TextStyle::new(style.font_size, style.line_height, style.family);
    let display = input.display_text().into_owned();

    let mut viewport = SceneNode::new(ids.next_id(), SceneRect::xywh(pad, 0, inner_w, inner_h));
    viewport.clip_children = true;

    let mut caret_offset = 0;
    if display.is_empty() && !placeholder.is_empty() {
        let mut ph = SceneNode::new(ids.next_id(), SceneRect::xywh(0, 0, inner_w, inner_h));
        ph.label = Some(
            SceneLabel::new(placeholder, text_style)
                .color(style.placeholder.as_rgba())
                .single_line()
                .vertical_center(),
        );
        viewport.children.push(ph);
    }
    if !display.is_empty() {
        let metrics = fonts.measure_input_at_scale(&display, text_style, scale);
        let caret_x = metrics
            .caret_x
            .get(input.cursor())
            .copied()
            .unwrap_or(metrics.width);
        let mut scroll = input.scroll();
        let avail = inner_w as f32;
        if caret_x - scroll > avail - 4.0 {
            scroll = (caret_x - avail + 8.0).max(0.0);
        } else if caret_x < scroll {
            scroll = caret_x.max(0.0);
        }
        input.set_scroll(scroll);

        let text_y = ((inner_h as f32 - style.line_height) * 0.5).round() as i32;
        if let Some((start, end)) = input.selection() {
            let sx = metrics.caret_x.get(start).copied().unwrap_or(0.0) - scroll;
            let ex = metrics.caret_x.get(end).copied().unwrap_or(sx + scroll) - scroll;
            let sw = (ex - sx).round().max(1.0) as i32;
            let [r, g, b, _] = style.accent.as_rgba();
            let mut sel = SceneNode::new(
                ids.next_id(),
                SceneRect::xywh(
                    sx.round() as i32,
                    text_y,
                    sw,
                    style.line_height.ceil() as i32,
                ),
            );
            sel.fill = Some(Fill::Solid([r, g, b, 72]));
            sel.radius = 2.0;
            viewport.children.push(sel);
        }

        let run_w = (metrics.width.ceil() as i32 + 16).max(inner_w);
        let mut text = SceneNode::new(
            ids.next_id(),
            SceneRect::xywh(-(scroll.round() as i32), 0, run_w, inner_h),
        );
        text.label = Some(
            SceneLabel::new(display.as_str(), text_style)
                .color(style.text.as_rgba())
                .single_line()
                .vertical_center(),
        );
        viewport.children.push(text);

        if let Some(range) = preedit_range
            && range.start < range.end
        {
            let ux0 = metrics.caret_x.get(range.start).copied().unwrap_or(0.0) - scroll;
            let ux1 = metrics
                .caret_x
                .get(range.end)
                .copied()
                .unwrap_or(ux0 + scroll)
                - scroll;
            let uw = (ux1 - ux0).round().max(1.0) as i32;
            let uy = text_y + style.line_height.ceil() as i32 - 2;
            let mut underline = SceneNode::new(
                ids.next_id(),
                SceneRect::xywh(ux0.round() as i32, uy, uw, 2),
            );
            underline.fill = Some(Fill::Solid(style.accent.as_rgba()));
            viewport.children.push(underline);
        }

        caret_offset = (caret_x - scroll).round() as i32;
    } else {
        input.set_scroll(0.);
    }
    if focused && input.caret_visible() {
        let text_y = ((inner_h as f32 - style.line_height) * 0.5).round() as i32;
        let mut caret = SceneNode::new(
            ids.next_id(),
            SceneRect::xywh(
                caret_offset,
                text_y + 1,
                2,
                (style.line_height.ceil() as i32 - 2).max(4),
            ),
        );
        caret.fill = Some(Fill::Solid(style.accent.as_rgba()));
        viewport.children.push(caret);
    }

    box_node.children.push(viewport);
    (box_node, pad + caret_offset)
}

/// Build a thin rounded scrollbar track + thumb node pair (shared by Terminal
/// UF1, Files, Settings, Picker, Editor).
pub fn scrollbar_nodes(
    ids: &mut IdGen,
    track_bounds: SceneRect,
    thumb_bounds: SceneRect,
    track_color: [u8; 4],
    thumb_color: [u8; 4],
    name: Option<&str>,
) -> SceneNode {
    let mut track = SceneNode::new(ids.next_id(), track_bounds);
    track.fill = Some(Fill::Solid(track_color));
    track.radius = (track_bounds.width().min(track_bounds.height()) as f32 * 0.5).max(2.0);
    track.interactive = true;
    track.cursor = CursorHint::Pointer;
    track.semantics = Some(Semantics::new("scrollbar", "scrollbar"));
    if let Some(n) = name {
        track.name = Some(n.to_string());
    }
    let rel = SceneRect::xywh(
        thumb_bounds.left - track_bounds.left,
        thumb_bounds.top - track_bounds.top,
        thumb_bounds.width(),
        thumb_bounds.height(),
    );
    let mut thumb = SceneNode::new(ids.next_id(), rel);
    thumb.fill = Some(Fill::Solid(thumb_color));
    thumb.radius = (rel.width().min(rel.height()) as f32 * 0.5).max(2.0);
    thumb.interactive = true;
    thumb.cursor = CursorHint::Pointer;
    track.children.push(thumb);
    track
}

/// Wrap a `RasterSurface` as a root [`SceneNode`] image with optional retained
/// semantic/interactive overlay children. Lets custom canvas surfaces (such as
/// terminal grids or syntax editors) present directly through [`AuroraApp`]
/// and GPU-first [`SceneSurface`] (`EglTarget` with `wl_shm` fallback).
pub fn canvas_node(
    id: u64,
    logical_w: i32,
    logical_h: i32,
    canvas: &RasterSurface,
    overlays: Vec<SceneNode>,
) -> SceneNode {
    let mut root = SceneNode::new(
        id,
        SceneRect::xywh(0, 0, logical_w.max(1), logical_h.max(1)),
    );
    let pixels = canvas.clone().into_pixels();
    root.image = Some(SceneImage::Rgba {
        width: canvas.width.max(1) as u32,
        height: canvas.height.max(1) as u32,
        pixels: Arc::from(pixels),
    });
    root.children = overlays;
    root
}

/// Wrap a `RasterSurface` fitted/letterboxed inside `(logical_w, logical_h)`
/// as a root [`SceneNode`] (used by zoomed reference-size surfaces such as
/// Settings).
#[allow(clippy::too_many_arguments)]
pub fn fitted_canvas_node(
    id: u64,
    logical_w: i32,
    logical_h: i32,
    canvas: &RasterSurface,
    origin: (i32, i32),
    zoom: f32,
    background: TextColor,
    overlays: Vec<SceneNode>,
) -> SceneNode {
    if canvas.width == logical_w && canvas.height == logical_h && (zoom - 1.0).abs() < 1e-4 {
        return canvas_node(id, logical_w, logical_h, canvas, overlays);
    }
    let mut root = SceneNode::new(
        id,
        SceneRect::xywh(0, 0, logical_w.max(1), logical_h.max(1)),
    );
    root.fill = Some(Fill::Solid(background.as_rgba()));
    let dw = (canvas.width as f32 * zoom).round().max(1.0) as i32;
    let dh = (canvas.height as f32 * zoom).round().max(1.0) as i32;
    let mut page = SceneNode::new(id + 1, SceneRect::xywh(origin.0, origin.1, dw, dh));
    page.image = Some(SceneImage::Rgba {
        width: canvas.width.max(1) as u32,
        height: canvas.height.max(1) as u32,
        pixels: Arc::from(canvas.clone().into_pixels()),
    });
    root.children.push(page);
    root.children.extend(overlays);
    root
}

/// Helper to wrap a `TextColor` into straight RGBA bytes.
pub fn rgba(c: TextColor) -> [u8; 4] {
    c.as_rgba()
}

/// Pure GPU retained-scene painter emitting native [`aurora_scene::Node`] trees
/// without any CPU pixel buffer (`RasterSurface`) or whole-frame bitmap bridge.
///
/// Used alongside `aurora_ui::flex` (`taffy`) to compile vector shapes,
/// gradients, paths, images, and SkParagraph text directly for Skia Ganesh
/// `EglTarget` GPU rendering with partial damage tracking.
pub struct GpuPainter {
    pub width: i32,
    pub height: i32,
    pub ids: IdGen,
    pub nodes: Vec<SceneNode>,
}

impl GpuPainter {
    pub fn new(width: i32, height: i32) -> Self {
        Self {
            width: width.max(1),
            height: height.max(1),
            ids: IdGen::new(2),
            nodes: Vec::new(),
        }
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn push_node(&mut self, node: SceneNode) {
        self.nodes.push(node);
    }

    pub fn extend(&mut self, nodes: impl IntoIterator<Item = SceneNode>) {
        self.nodes.extend(nodes);
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: TextColor) {
        if w <= 0 || h <= 0 || color.a() == 0 {
            return;
        }
        let mut node = SceneNode::new(self.ids.next_id(), SceneRect::xywh(x, y, w, h));
        node.fill = Some(Fill::Solid(color.as_rgba()));
        self.nodes.push(node);
    }

    pub fn fill_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: TextColor,
    ) {
        let rw = w.round() as i32;
        let rh = h.round() as i32;
        if rw <= 0 || rh <= 0 || color.a() == 0 {
            return;
        }
        let mut node = SceneNode::new(
            self.ids.next_id(),
            SceneRect::xywh(x.round() as i32, y.round() as i32, rw, rh),
        );
        node.fill = Some(Fill::Solid(color.as_rgba()));
        node.radius = radius.max(0.0);
        self.nodes.push(node);
    }

    pub fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: TextColor) {
        if w <= 0 || h <= 0 || color.a() == 0 {
            return;
        }
        let mut node = SceneNode::new(self.ids.next_id(), SceneRect::xywh(x, y, w, h));
        node.stroke = Some(Stroke::new(color.as_rgba(), 1.0));
        self.nodes.push(node);
    }

    pub fn stroke_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: TextColor,
    ) {
        self.stroke_rounded_rect_width(x, y, w, h, radius, 1.0, color);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stroke_rounded_rect_width(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        stroke_w: f32,
        color: TextColor,
    ) {
        let rw = w.round() as i32;
        let rh = h.round() as i32;
        if rw <= 0 || rh <= 0 || color.a() == 0 || stroke_w <= 0.0 {
            return;
        }
        let mut node = SceneNode::new(
            self.ids.next_id(),
            SceneRect::xywh(x.round() as i32, y.round() as i32, rw, rh),
        );
        node.radius = radius.max(0.0);
        node.stroke = Some(Stroke::new(color.as_rgba(), stroke_w));
        self.nodes.push(node);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_linear_gradient(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        angle_deg: f32,
        stops: Vec<GradientStop>,
    ) {
        let rw = w.round() as i32;
        let rh = h.round() as i32;
        if rw <= 0 || rh <= 0 || stops.is_empty() {
            return;
        }
        let mut node = SceneNode::new(
            self.ids.next_id(),
            SceneRect::xywh(x.round() as i32, y.round() as i32, rw, rh),
        );
        node.radius = radius.max(0.0);
        node.fill = Some(Fill::LinearGradient { angle_deg, stops });
        self.nodes.push(node);
    }

    pub fn stroke_path(
        &mut self,
        points: &[(f32, f32)],
        closed: bool,
        width: f32,
        color: TextColor,
    ) {
        if points.len() < 2 || width <= 0.0 || color.a() == 0 {
            return;
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for &(px, py) in points {
            min_x = min_x.min(px);
            min_y = min_y.min(py);
            max_x = max_x.max(px);
            max_y = max_y.max(py);
        }
        let pad = width.ceil() + 1.0;
        let left = (min_x - pad).floor() as i32;
        let top = (min_y - pad).floor() as i32;
        let right = (max_x + pad).ceil() as i32;
        let bottom = (max_y + pad).ceil() as i32;
        let local_pts: Vec<(f32, f32)> = points
            .iter()
            .map(|&(px, py)| (px - left as f32, py - top as f32))
            .collect();
        let mut node = SceneNode::new(self.ids.next_id(), SceneRect::new(left, top, right, bottom));
        node.path = Some(VectorPath {
            points: local_pts,
            closed,
            width,
            color: color.as_rgba(),
        });
        self.nodes.push(node);
    }

    pub fn blend_rgba(&mut self, pixels: &[u8], w: u32, h: u32, x: i32, y: i32) {
        if w == 0 || h == 0 {
            return;
        }
        let mut node = SceneNode::new(
            self.ids.next_id(),
            SceneRect::xywh(x, y, w as i32, h as i32),
        );
        node.image = Some(SceneImage::Rgba {
            width: w,
            height: h,
            pixels: Arc::from(pixels),
        });
        self.nodes.push(node);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_rgba_rect(
        &mut self,
        pixels: &[u8],
        src_w: u32,
        src_h: u32,
        x: i32,
        y: i32,
        dst_w: i32,
        dst_h: i32,
        radius: f32,
    ) {
        if src_w == 0 || src_h == 0 || dst_w <= 0 || dst_h <= 0 {
            return;
        }
        let mut node = SceneNode::new(self.ids.next_id(), SceneRect::xywh(x, y, dst_w, dst_h));
        node.radius = radius.max(0.0);
        node.image = Some(SceneImage::Rgba {
            width: src_w,
            height: src_h,
            pixels: Arc::from(pixels),
        });
        self.nodes.push(node);
    }

    pub fn blend_mask(
        &mut self,
        alpha: &[u8],
        w: u32,
        h: u32,
        x: i32,
        y: i32,
        tint: TextColor,
    ) {
        if w == 0 || h == 0 || tint.a() == 0 {
            return;
        }
        let mut node = SceneNode::new(
            self.ids.next_id(),
            SceneRect::xywh(x, y, w as i32, h as i32),
        );
        node.image = Some(SceneImage::AlphaMask {
            width: w,
            height: h,
            alpha: Arc::from(alpha),
            tint: tint.as_rgba(),
        });
        self.nodes.push(node);
    }

    pub fn blend_bitmap(&mut self, bitmap: &aurora_text::TextBitmap, x: i32, y: i32) {
        if bitmap.width == 0 || bitmap.height == 0 {
            return;
        }
        self.blend_rgba(&bitmap.pixels, bitmap.width, bitmap.height, x, y);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_styled(
        &mut self,
        text: &str,
        x: i32,
        y: i32,
        max_width: f32,
        style: TextStyle,
        color: TextColor,
    ) {
        if text.is_empty() || color.a() == 0 {
            return;
        }
        let w = max_width.ceil().max(1.0) as i32;
        let h = (self.height - y).max(style.line_height.ceil() as i32);
        let mut node = SceneNode::new(self.ids.next_id(), SceneRect::xywh(x, y, w, h));
        node.label = Some(SceneLabel::new(text, style).color(color.as_rgba()));
        self.nodes.push(node);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_styled_h(
        &mut self,
        fonts: &TextRenderer,
        text: &str,
        x: i32,
        y: i32,
        max_width: f32,
        style: TextStyle,
        color: TextColor,
    ) -> i32 {
        if text.is_empty() {
            return 0;
        }
        let h = fonts.measure_wrapped_styled(text, style, max_width);
        self.draw_styled(text, x, y, max_width, style, color);
        h
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        text: &str,
        x: i32,
        y: i32,
        max_width: f32,
        font_size: f32,
        line_height: f32,
        family: &'static str,
        weight: aurora_text::TextWeight,
        color: TextColor,
    ) {
        let style = TextStyle::new(font_size, line_height, family).weight(weight);
        self.draw_styled(text, x, y, max_width, style, color);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_styled_in(
        &mut self,
        text: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        style: TextStyle,
        color: TextColor,
        align: TextAlign,
        single_line: bool,
        vertical_center: bool,
    ) {
        if text.is_empty() || w <= 0 || h <= 0 || color.a() == 0 {
            return;
        }
        let mut label = SceneLabel::new(text, style)
            .color(color.as_rgba())
            .align(align);
        if single_line {
            label = label.single_line();
        }
        if vertical_center {
            label = label.vertical_center();
        }
        let mut node = SceneNode::new(self.ids.next_id(), SceneRect::xywh(x, y, w, h));
        node.label = Some(label);
        self.nodes.push(node);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_input(
        &mut self,
        fonts: &TextRenderer,
        input: &mut TextInput,
        rect: aurora_text::InputRect,
        style: &InputStyle<'static>,
        focused: bool,
        placeholder: &str,
        preedit_range: Option<Range<usize>>,
    ) {
        let node = text_input_node(
            &mut self.ids,
            SceneRect::xywh(rect.x, rect.y, rect.width, rect.height),
            fonts,
            input,
            style,
            focused,
            placeholder,
            preedit_range,
            None,
        );
        self.nodes.push(node);
    }

    pub fn fill_linear_gradient_css(
        &mut self,
        r: crate::Rect,
        radius: f32,
        horizontal_axis: f32,
        stops: impl IntoIterator<Item = (f32, TextColor)>,
    ) {
        // Matches `RasterSurface::fill_linear_gradient(rect, radius, dir, stops)`:
        // `dir` is horizontal (1.0 -> 90 deg left-to-right; 0.0 -> 180 deg top-to-bottom).
        let angle_deg = if horizontal_axis.abs() >= 0.5 {
            90.0
        } else {
            180.0
        };
        let stops: Vec<GradientStop> = stops
            .into_iter()
            .map(|(off, c)| GradientStop::new(off, c.as_rgba()))
            .collect();
        self.fill_linear_gradient(r.x, r.y, r.width, r.height, radius, angle_deg, stops);
    }

    pub fn fill_radial_gradient(
        &mut self,
        r: crate::Rect,
        radius: f32,
        center: (f32, f32),
        radii: (f32, f32),
        colors: [TextColor; 2],
    ) {
        let rw = r.width.round() as i32;
        let rh = r.height.round() as i32;
        if rw <= 0 || rh <= 0 {
            return;
        }
        let mut node = SceneNode::new(
            self.ids.next_id(),
            SceneRect::xywh(r.x.round() as i32, r.y.round() as i32, rw, rh),
        );
        node.radius = radius.max(0.0);
        node.fill = Some(Fill::RadialGradient {
            center,
            radii,
            stops: vec![
                GradientStop::new(0.0, colors[0].as_rgba()),
                GradientStop::new(1.0, colors[1].as_rgba()),
            ],
        });
        self.nodes.push(node);
    }

    pub fn blend_rgba_scaled(
        &mut self,
        pixels: &[u8],
        src: (u32, u32),
        dst: (i32, i32),
        size: (u32, u32),
    ) {
        self.draw_rgba_rect(
            pixels,
            src.0,
            src.1,
            dst.0,
            dst.1,
            size.0 as i32,
            size.1 as i32,
            0.0,
        );
    }

    pub fn with_rounded_clip(
        &mut self,
        r: crate::Rect,
        radius: f32,
        f: impl FnOnce(&mut GpuPainter),
    ) {
        let clip_rect = SceneRect::xywh(
            r.x.round() as i32,
            r.y.round() as i32,
            r.width.round().max(1.0) as i32,
            r.height.round().max(1.0) as i32,
        );
        let mut sub = GpuPainter {
            width: self.width,
            height: self.height,
            ids: IdGen::new(self.ids.0),
            nodes: Vec::new(),
        };
        f(&mut sub);
        self.ids.0 = sub.ids.0;
        // Shift sub-nodes into clip container's local coordinate system.
        for child in &mut sub.nodes {
            child.bounds = SceneRect::new(
                child.bounds.left - clip_rect.left,
                child.bounds.top - clip_rect.top,
                child.bounds.right - clip_rect.left,
                child.bounds.bottom - clip_rect.top,
            );
        }
        let mut container = SceneNode::new(self.ids.next_id(), clip_rect);
        container.radius = radius.max(0.0);
        container.clip_children = true;
        container.children = sub.nodes;
        self.nodes.push(container);
    }

    pub fn draw_sub_painter(&mut self, mut sub: GpuPainter, dx: i32, dy: i32) {
        let mut container = SceneNode::new(
            self.ids.next_id(),
            SceneRect::xywh(dx, dy, sub.width, sub.height),
        );
        container.clip_children = true;
        container.children.append(&mut sub.nodes);
        self.ids.0 = self.ids.0.max(sub.ids.0);
        self.nodes.push(container);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_input_caret(
        &mut self,
        fonts: &TextRenderer,
        input: &mut TextInput,
        rect: aurora_text::InputRect,
        style: &InputStyle<'static>,
        focused: bool,
        placeholder: &str,
        preedit_range: Option<Range<usize>>,
    ) -> i32 {
        let (node, caret_local) = text_input_node_at_scale(
            &mut self.ids,
            SceneRect::xywh(rect.x, rect.y, rect.width, rect.height),
            fonts,
            input,
            style,
            focused,
            placeholder,
            preedit_range,
            None,
            1.0,
        );
        self.nodes.push(node);
        rect.x + caret_local
    }

    pub fn into_node(self) -> SceneNode {
        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, self.width, self.height));
        root.clip_children = true;
        root.children = self.nodes;
        root
    }

    pub fn into_node_with_overlays(self, overlays: Vec<SceneNode>) -> SceneNode {
        let mut root = self.into_node();
        root.children.extend(overlays);
        root
    }

    /// Wrap this pure GPU node tree inside `(logical_w, logical_h)` with
    /// crisp vector GPU scaling when `zoom != 1.0` (zero pixel rasterization).
    pub fn into_fitted_node(
        self,
        logical_w: i32,
        logical_h: i32,
        origin: (i32, i32),
        zoom: f32,
        background: TextColor,
        overlays: Vec<SceneNode>,
    ) -> SceneNode {
        if self.width == logical_w
            && self.height == logical_h
            && origin == (0, 0)
            && (zoom - 1.0).abs() < 1e-4
        {
            return self.into_node_with_overlays(overlays);
        }
        let mut root = SceneNode::new(
            1,
            SceneRect::xywh(0, 0, logical_w.max(1), logical_h.max(1)),
        );
        root.fill = Some(Fill::Solid(background.as_rgba()));
        let mut page = SceneNode::new(
            self.ids.0.saturating_add(1),
            SceneRect::xywh(origin.0, origin.1, self.width, self.height),
        );
        page.clip_children = true;
        page.transform = Some(
            aurora_scene::NodeTransform::scale(zoom).with_origin(0.0, 0.0),
        );
        page.children = self.nodes;
        root.children.push(page);
        root.children.extend(overlays);
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn present_backend_parses_known_values() {
        assert_eq!(PresentBackend::parse("auto"), Some(PresentBackend::Auto));
        assert_eq!(PresentBackend::parse(""), Some(PresentBackend::Auto));
        assert_eq!(PresentBackend::parse("egl"), Some(PresentBackend::ForceEgl));
        assert_eq!(PresentBackend::parse("GPU"), Some(PresentBackend::ForceEgl));
        assert_eq!(PresentBackend::parse("shm"), Some(PresentBackend::ForceShm));
        assert_eq!(
            PresentBackend::parse("raster"),
            Some(PresentBackend::ForceShm)
        );
        assert_eq!(PresentBackend::parse("unknown"), None);
    }
}
