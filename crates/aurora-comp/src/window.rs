//! One bottom-to-top stack and unified window animation lifecycle.
//!
//! Both Wayland (xdg-toplevel) and XWayland (X11) windows share `WindowState`,
//! `FrameMotion`, `DockMotion`, `WindowLifecycle` (open/close opacity, slide
//! and fullscreen decoration fade) and `ClosingWindow` offscreen fade-outs.
use super::*;

pub(super) struct WindowState {
    pub id: u64,
    pub workspace: u32,
    pub output: usize,
    pub position: Point<i32, Logical>,
    pub title: String,
    pub app_id: String,
    pub maximized: bool,
    pub snapped: bool,
    pub restore: Option<(Point<i32, Logical>, Size<i32, Logical>)>,
    pub dock: DockMotion,
    pub title_bitmap: Option<TextBitmap>,
    pub title_texture: Option<GlesTexture>,
    pub icon_bitmap: Option<TextBitmap>,
    pub icon_texture: Option<GlesTexture>,
    pub icon_key: Option<(String, i32)>,
}

impl WindowState {
    pub fn new(
        id: u64,
        output: usize,
        workspace: u32,
        position: Point<i32, Logical>,
        title: String,
        app_id: String,
    ) -> Self {
        Self {
            id,
            output,
            workspace,
            position,
            title,
            app_id,
            maximized: false,
            snapped: false,
            restore: None,
            dock: DockMotion::default(),
            title_bitmap: None,
            title_texture: None,
            icon_bitmap: None,
            icon_texture: None,
            icon_key: None,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct FullscreenRestore {
    pub position: Point<i32, Logical>,
    pub size: Size<i32, Logical>,
    pub maximized: bool,
}

pub(super) struct X11Window {
    // Client geometry is authoritative. Animate only the texture destination.
    pub transition: Option<FrameMotion>,
    pub lifecycle: WindowLifecycle,
    pub common: WindowState,
    pub surface: WlSurface,
    pub x11: X11Surface,
    pub geometry: Rectangle<i32, Logical>,
    pub fullscreen_restore: Option<(FullscreenRestore, Rectangle<i32, Logical>)>,
}

impl X11Window {
    pub fn frame_rect(&self) -> Rectangle<i32, Logical> {
        let size = self.geometry.size + crate::xwayland::x11_insets(&self.x11);
        Rectangle::new(self.position, size)
    }

    pub fn alpha(&self) -> f32 {
        self.lifecycle.alpha() * self.dock.alpha()
    }

    pub fn chrome(&self) -> f32 {
        self.lifecycle.chrome()
    }

    pub fn visual_frame(&self) -> Rectangle<i32, Logical> {
        let target = self.frame_rect();
        let base = self
            .transition
            .as_ref()
            .filter(|m| m.targets(target))
            .map_or(target, FrameMotion::rect);
        let transform = self.lifecycle.appearance(false);
        let (dx, dy) = transform.offset(base.size.w, base.size.h);
        let slide = self.lifecycle.slide.position().round() as i32;
        let scaled = Rectangle::new(
            Point::from((
                base.loc.x + dx.round() as i32,
                base.loc.y + slide + dy.round() as i32,
            )),
            Size::from((
                (base.size.w as f32 * transform.scale).round().max(1.0) as i32,
                (base.size.h as f32 * transform.scale).round().max(1.0) as i32,
            )),
        );
        self.dock.frame(scaled)
    }

    pub fn animate_from(
        &mut self,
        from: Rectangle<i32, Logical>,
        config: SpringConfig,
        reduced: bool,
    ) {
        let target = self.frame_rect();
        if reduced || from == target {
            self.transition = None;
            return;
        }
        let motion = self
            .transition
            .get_or_insert_with(|| FrameMotion::new(from));
        motion.retarget(target, config, false);
    }

    pub fn advance_frame(&mut self, dt: f32, reduced: bool) {
        self.lifecycle.step(dt, reduced);
        let target = self.frame_rect();
        if let Some(motion) = &mut self.transition {
            // A move, client resize or output removal supersedes the animation.
            if reduced || !motion.targets(target) {
                self.transition = None;
            } else {
                motion.step(dt);
                if motion.settled() {
                    self.transition = None;
                }
            }
        }
    }

    /// Square corners for maximised, snapped, or fullscreen windows (`prototype.html`).
    pub fn radius(&self) -> f32 {
        frame_radius(
            self.maximized || self.snapped,
            crate::xwayland::x11_ssd(&self.x11),
        )
    }
}

/// An override-redirect X11 window: a menu, tooltip or combo popup.
///
/// These are not toplevels. X11 places them in root coordinates and owns
/// their position, so the compositor draws the raw `wl_surface` at that
/// rectangle with no Aurora titlebar, shadow, Mica or taskbar entry. They are
/// composited after the X11 toplevels and before the shell's layer surfaces,
/// which is the same order X11 clients expect from a stacking WM: a menu is
/// above the window that owns it, while a panel or the cursor stays on top.
pub(super) struct X11Popup {
    /// X11 window id. It is unique within the XWayland server and is the key
    /// the XWM lifecycle callbacks carry, so no shared toplevel id is needed.
    pub window: u32,
    /// The X11 handle: geometry, transient parent and the associated
    /// `wl_surface`. Override-redirect windows are never focused directly.
    pub x11: X11Surface,
    /// The Wayland surface XWayland paired with the X11 window. It is `None`
    /// until the xwayland-shell serial handshake completes, and can briefly
    /// be a dead handle after an unmap; both cases are filtered at use.
    pub surface: Option<WlSurface>,
    /// Root-coordinate rectangle from the X server, without decoration.
    pub geometry: Rectangle<i32, Logical>,
    /// X11 mapped state. A wl_surface can keep its last buffer after the X11
    /// window unmaps, so this — not buffer presence — gates drawing.
    pub mapped: bool,
    pub owner: Option<u64>,
    pub workspace: u32,
}

pub(super) struct XdgWindow {
    pub permission_scope: Option<String>,
    pub common: WindowState,
    pub toplevel: ToplevelSurface,
    pub content_size: Size<i32, Logical>,
    /// The visible frame starts inside the wl_surface when a client commits
    /// its own shadow margins outside xdg_surface.window_geometry.
    pub surface_offset: Point<i32, Logical>,
    pub mapped: bool,
    /// True when the client negotiated `zxdg_decoration_manager_v1` and we
    /// draw the titlebar. CSD clients keep their own decorations; we only add
    /// a shadow around them.
    pub ssd: bool,
    /// A fullscreen toplevel fills its output and is drawn without Aurora's
    /// titlebar or resize border. It is a distinct state from maximize: the
    /// client receives `xdg_toplevel.state.fullscreen`, and installers, media
    /// players and games expect no decorations at all.
    pub fullscreen: bool,
    pub fullscreen_restore: Option<FullscreenRestore>,
    /// Old buffers can arrive while the client is processing a resize for
    /// fullscreen, maximization, or snap. Keep the target geometry until an
    /// acknowledged configure is applied with a commit.
    pub geometry_configure: Option<Serial>,
    pub(super) interactive_resize: Option<InteractiveResize>,
    pub work_top: i32,

    pub scale: Spring,
    pub opacity: Spring,
    pub slide: Spring,
    pub motion: FrameMotion,
    /// 1.0 decorated, 0.0 undecorated. Drives the frame inset and the titlebar's
    /// opacity, so entering fullscreen shrinks the titlebar away as the window
    /// grows instead of popping it off in a single frame.
    pub chrome: Spring,
    pub render_offset: Point<i32, Logical>,
    pub render_visible: bool,
    pub minimized: bool,
    pub minimizing: bool,

    /// Control under the pointer. Hover is a per-window property so the
    /// cached window texture and the direct path draw the same state.
    pub hovered_control: Option<titlebar::Control>,
    pub control_fades: [HoverFade; 4],
    /// A restored size configure was already sent; a client that ignores it
    /// must not be asked again on every commit.
    pub restore_sent: bool,
}

impl XdgWindow {
    pub fn new(toplevel: ToplevelSurface, id: u64) -> Self {
        Self {
            permission_scope: None,
            common: WindowState::new(id, 0, 0, (80, 80).into(), String::new(), String::new()),
            toplevel,
            content_size: Size::from((800, 520)),
            surface_offset: Point::from((0, 0)),
            mapped: false,
            ssd: false,
            fullscreen: false,
            fullscreen_restore: None,
            geometry_configure: None,
            interactive_resize: None,
            // `prototype.html` reserves the 32 px workspace ribbon.
            work_top: METRICS.work_top,
            scale: Spring::new(SpringConfig::SMOOTH, 0.0),
            opacity: Spring::new(SpringConfig::SNAPPY.critically_damped(), 0.0),
            slide: Spring::new(SpringConfig::SMOOTH, 12.0),
            motion: FrameMotion::new(Rectangle::new((80, 80).into(), (800, 520).into())),
            chrome: Spring::new(SpringConfig::SMOOTH, 1.0),
            render_offset: Point::from((0, 0)),
            render_visible: true,
            minimized: false,
            minimizing: false,
            hovered_control: None,
            control_fades: [HoverFade::default(); 4],
            restore_sent: false,
        }
    }

    pub fn alpha(&self) -> f32 {
        self.opacity.position().clamp(0.0, 1.0) * self.dock.alpha()
    }

    // Normal geometry springs track the configured content. The map
    // transform affects only the destination, never a client configure.
    pub fn appearance(&self) -> aurora_motion::Transform2D {
        aurora_motion::Transform2D::window(self.scale.position(), false)
    }

    pub fn visual_position(&self) -> Point<i32, Logical> {
        self.visual_rect().loc
    }

    pub fn visual_rect(&self) -> Rectangle<i32, Logical> {
        let y = self.motion.pos_y.position().round() as i32 + self.slide.position().round() as i32;
        let y = if self.fullscreen {
            y
        } else {
            y.max(self.work_top)
        };
        let (dx, dy) = self.appearance().offset(
            self.motion.size_w.position().round() as i32,
            self.motion.size_h.position().round() as i32,
        );
        let position = Point::from((
            self.motion.pos_x.position().round() as i32 + dx.round() as i32,
            y + dy.round() as i32,
        ));
        let size = frame_size_for(self.visual_content_size(), self.chrome());
        let target = self
            .interactive_resize
            .map_or(Rectangle::new(position, size), |r| r.preview(self.chrome()));
        let mut frame = self.dock.frame(target);
        // Workspace motion translates both endpoints on the owning output.
        frame.loc += self.render_offset;
        frame
    }

    /// True when Aurora draws the frame and titlebar. Fullscreen windows are
    /// always undecorated, even when the client negotiated server-side
    /// decorations.
    ///
    /// This is the *target* state, which is what configures, hit testing and
    /// layout use. Drawing uses [`Self::chrome`], which fades between the two
    /// so the titlebar does not disappear in one frame.
    pub fn decorated(&self) -> bool {
        self.ssd && !self.fullscreen
    }

    /// How much of the frame is currently drawn: 1.0 fully decorated, 0.0
    /// undecorated. Clamped so a spring overshoot cannot draw a negative
    /// titlebar or an over-wide border.
    pub fn chrome(&self) -> f32 {
        self.chrome.position().clamp(0.0, 1.0)
    }

    /// The corner radius the frame shader must use (0 when maximised, snapped, or fullscreen).
    pub fn radius(&self) -> f32 {
        frame_radius(self.maximized || self.snapped, !self.fullscreen)
    }

    /// The animated content size.
    pub fn visual_content_size(&self) -> Size<i32, Logical> {
        let scale = self.appearance().scale;
        Size::from((
            (self.motion.size_w.position() * scale).round().max(1.0) as i32,
            (self.motion.size_h.position() * scale).round().max(1.0) as i32,
        ))
    }

    /// The animated frame size: the content plus the *current* frame inset.
    pub fn visual_frame_size(&self) -> Size<i32, Logical> {
        self.visual_rect().size
    }

    pub fn visual_content_origin(&self) -> Point<i32, Logical> {
        let pos = self.visual_position();
        let chrome = self.chrome();
        Point::from((
            pos.x + (BORDER as f32 * chrome).round() as i32,
            pos.y + (FRAME_TOP as f32 * chrome).round() as i32,
        ))
    }

    pub fn visual_surface_origin(&self) -> Point<i32, Logical> {
        self.visual_content_origin() - self.surface_offset
    }

    pub fn surface(&self) -> &WlSurface {
        self.toplevel.wl_surface()
    }

    /// Retarget the window's position, content size and decoration fade.
    pub fn set_geometry(
        &mut self,
        position: Point<i32, Logical>,
        content_size: Size<i32, Logical>,
        decorated: bool,
        snap: bool,
    ) {
        self.position = position;
        self.content_size = content_size;
        let chrome = if decorated { 1.0 } else { 0.0 };
        let config = if self.fullscreen || self.chrome.target() != chrome {
            SpringConfig::SMOOTH
        } else {
            SpringConfig::SNAPPY
        };
        self.motion
            .retarget(Rectangle::new(position, content_size), config, snap);
        if snap {
            self.chrome.snap_to(chrome);
        } else {
            self.chrome.set_config(config);
            self.chrome.set_target(chrome);
        }
    }

    /// Jump to the target geometry for the current state, no animation.
    pub fn snap_geometry(&mut self) {
        let position = self.position;
        let content_size = self.content_size;
        let decorated = self.decorated();
        self.set_geometry(position, content_size, decorated, true);
    }

    pub fn frame_size(&self) -> Size<i32, Logical> {
        if self.decorated() {
            Size::from((
                self.content_size.w + 2 * BORDER,
                self.content_size.h + FRAME_TOP + BORDER,
            ))
        } else {
            self.content_size
        }
    }

    #[cfg(feature = "test-hooks")]
    pub fn content_origin(&self) -> Point<i32, Logical> {
        if self.decorated() {
            Point::from((self.position.x + BORDER, self.position.y + FRAME_TOP))
        } else {
            self.position
        }
    }

    pub fn frame_rect(&self) -> Rectangle<i32, Logical> {
        Rectangle::new(self.position, self.frame_size())
    }

    pub fn content_rect(&self) -> Rectangle<i32, Logical> {
        Rectangle::new(self.visual_content_origin(), self.visual_content_size())
    }

    pub fn title_rect(&self) -> Rectangle<i32, Logical> {
        Rectangle::new(
            self.visual_position(),
            Size::from((self.visual_frame_size().w, FRAME_TOP)),
        )
    }

    /// The rendered titlebar geometry. Used by hit testing, rasterization and
    /// the frame painter so all three cannot disagree about where a control
    /// or the title text starts.
    pub fn titlebar_layout(&self) -> titlebar::Layout {
        titlebar::layout(self.position.x, self.position.y, self.frame_size().w)
    }

    fn button_rect(&self, index: i32) -> Rectangle<i32, Logical> {
        let frame = self.visual_frame_size();
        let position = self.visual_position();
        let x = position.x + frame.w - BORDER - titlebar::PADDING_RIGHT - (index + 1) * BUTTON_SIZE;
        let y = position.y + BORDER;
        Rectangle::new(
            Point::from((x, y)),
            Size::from((BUTTON_SIZE, titlebar::CONTENT_HEIGHT)),
        )
    }

    pub fn close_rect(&self) -> Rectangle<i32, Logical> {
        self.button_rect(0)
    }

    pub fn maximize_rect(&self) -> Rectangle<i32, Logical> {
        self.button_rect(1)
    }

    pub fn minimize_rect(&self) -> Rectangle<i32, Logical> {
        self.button_rect(2)
    }

    /// The fullscreen control sits leftmost, then minimise, maximise, close.
    pub fn fullscreen_rect(&self) -> Rectangle<i32, Logical> {
        self.button_rect(3)
    }

    pub fn hit(&self, point: Point<i32, Logical>) -> Hit {
        let frame = Rectangle::new(self.visual_position(), self.visual_frame_size());
        if !rect_contains(frame, point) {
            return Hit::None;
        }
        if !self.maximized && !self.fullscreen {
            let edges = ResizeEdges::at(frame, point);
            if edges.any() {
                return Hit::Resize(edges);
            }
        }
        if !self.decorated() {
            return Hit::Content;
        }
        if rect_contains(self.content_rect(), point) {
            return Hit::Content;
        }
        if rect_contains(self.close_rect(), point) {
            return Hit::Close;
        }
        if rect_contains(self.maximize_rect(), point) {
            return Hit::Maximize;
        }
        if rect_contains(self.minimize_rect(), point) {
            return Hit::Minimize;
        }
        if rect_contains(self.fullscreen_rect(), point) {
            return Hit::Fullscreen;
        }
        if rect_contains(self.title_rect(), point) {
            return Hit::Titlebar;
        }
        Hit::None
    }
}

// Moving a window in the stack only moves its handle, never its textures.
pub(super) enum ManagedWindow {
    Xdg(Box<XdgWindow>),
    X11(Box<X11Window>),
}

impl std::ops::Deref for ManagedWindow {
    type Target = WindowState;
    fn deref(&self) -> &WindowState {
        match self {
            Self::Xdg(w) => w,
            Self::X11(w) => w,
        }
    }
}
impl std::ops::DerefMut for ManagedWindow {
    fn deref_mut(&mut self) -> &mut WindowState {
        match self {
            Self::Xdg(w) => w,
            Self::X11(w) => w,
        }
    }
}

pub(super) trait WindowLookup {
    fn find_xdg(&self, predicate: impl FnMut(&XdgWindow) -> bool) -> Option<usize>;
    fn find_x11(&self, predicate: impl FnMut(&X11Window) -> bool) -> Option<usize>;
}
impl WindowLookup for [ManagedWindow] {
    fn find_xdg(&self, mut predicate: impl FnMut(&XdgWindow) -> bool) -> Option<usize> {
        self.iter()
            .position(|w| w.as_xdg().is_some_and(&mut predicate))
    }
    fn find_x11(&self, mut predicate: impl FnMut(&X11Window) -> bool) -> Option<usize> {
        self.iter()
            .position(|w| w.as_x11().is_some_and(&mut predicate))
    }
}

impl ManagedWindow {
    pub fn surface(&self) -> &WlSurface {
        match self {
            Self::Xdg(w) => w.surface(),
            Self::X11(w) => &w.surface,
        }
    }
    pub fn listed(&self) -> bool {
        match self {
            Self::Xdg(w) => w.mapped,
            Self::X11(w) => w.x11.is_mapped(),
        }
    }
    pub fn minimized(&self) -> bool {
        match self {
            Self::Xdg(w) => w.minimized || w.minimizing,
            Self::X11(w) => w.x11.is_minimized(),
        }
    }
    pub fn fullscreen(&self) -> bool {
        match self {
            Self::Xdg(w) => w.fullscreen,
            Self::X11(w) => w.x11.is_fullscreen(),
        }
    }
    /// The X server owns X11 geometry. Only publish a placement it accepted.
    pub fn move_frame(&mut self, position: Point<i32, Logical>, top: i32) -> bool {
        match self {
            Self::Xdg(w) => {
                w.clear_finished_resize();
                w.work_top = top;
                w.motion.pos_x.snap_to(position.x as f32);
                w.motion.pos_y.snap_to(position.y as f32);
            }
            Self::X11(w) => {
                let geometry =
                    Rectangle::new(position + (w.geometry.loc - w.position), w.geometry.size);
                if w.x11.configure(geometry).is_err() {
                    return false;
                }
                w.geometry = geometry;
                w.transition = None;
            }
        }
        self.position = position;
        self.snapped = false;
        true
    }

    pub fn frame_rect(&self) -> Rectangle<i32, Logical> {
        match self {
            Self::Xdg(w) => w.frame_rect(),
            Self::X11(w) => w.frame_rect(),
        }
    }

    pub fn request_close(&self) {
        match self {
            Self::Xdg(w) => w.toplevel.send_close(),
            Self::X11(w) => {
                if let Err(err) = w.x11.close() {
                    warn!(%err,"closing an X11 window failed");
                }
            }
        }
    }
    pub fn set_activated(&self, activated: bool) {
        match self {
            Self::X11(w) => {
                let _ = w.x11.set_activated(activated);
            }
            Self::Xdg(w) => {
                w.toplevel.with_pending_state(|state| {
                    if activated {
                        state.states.set(xdg_toplevel::State::Activated);
                    } else {
                        state.states.unset(xdg_toplevel::State::Activated);
                    }
                });
                w.toplevel.send_configure();
            }
        }
    }
}

impl App {
    pub(super) fn active_window(&self) -> Option<&ManagedWindow> {
        let surface = self.active.as_ref()?;
        self.windows.iter().find(|w| w.surface() == surface)
    }

    pub(super) fn active_id(&self) -> Option<u64> {
        self.active_window().map(|w| w.id)
    }

    pub(super) fn top_window(&self, output: usize) -> Option<&ManagedWindow> {
        self.windows.iter().rev().find(|w| {
            w.output == output
                && w.workspace == self.active_workspace(output)
                && w.listed()
                && !w.minimized()
        })
    }

    pub(super) fn activate_window(&mut self, index: usize) {
        match &self.windows[index] {
            ManagedWindow::X11(_) => {
                self.raise_x11_window(index, true);
            }
            ManagedWindow::Xdg(w) if w.minimized || w.minimizing => {
                let index = self.raise_window(index);
                self.restore_window(index);
            }
            ManagedWindow::Xdg(_) => {
                self.focus_window_at(index);
            }
        }
    }
}
impl std::ops::Deref for XdgWindow {
    type Target = WindowState;
    fn deref(&self) -> &WindowState {
        &self.common
    }
}
impl std::ops::DerefMut for XdgWindow {
    fn deref_mut(&mut self) -> &mut WindowState {
        &mut self.common
    }
}
impl ManagedWindow {
    pub fn as_xdg(&self) -> Option<&XdgWindow> {
        if let Self::Xdg(w) = self {
            Some(w)
        } else {
            None
        }
    }
    pub fn xdg(&self) -> &XdgWindow {
        self.as_xdg().expect("Xdg window index")
    }
    pub fn as_xdg_mut(&mut self) -> Option<&mut XdgWindow> {
        if let Self::Xdg(w) = self {
            Some(w)
        } else {
            None
        }
    }
    pub fn xdg_mut(&mut self) -> &mut XdgWindow {
        self.as_xdg_mut().expect("Xdg window index")
    }
}
impl std::ops::Deref for X11Window {
    type Target = WindowState;
    fn deref(&self) -> &WindowState {
        &self.common
    }
}
impl std::ops::DerefMut for X11Window {
    fn deref_mut(&mut self) -> &mut WindowState {
        &mut self.common
    }
}
impl ManagedWindow {
    pub fn as_x11(&self) -> Option<&X11Window> {
        if let Self::X11(w) = self {
            Some(w)
        } else {
            None
        }
    }
    pub fn x11(&self) -> &X11Window {
        self.as_x11().expect("X11 window index")
    }
    pub fn as_x11_mut(&mut self) -> Option<&mut X11Window> {
        if let Self::X11(w) = self {
            Some(w)
        } else {
            None
        }
    }
    pub fn x11_mut(&mut self) -> &mut X11Window {
        self.as_x11_mut().expect("X11 window index")
    }
}
