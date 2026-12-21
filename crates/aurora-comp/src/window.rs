//! One bottom-to-top stack. Protocol adapters borrow the same persistent
//! state for placement, decoration, workspace and Dock transitions.
use super::*;

pub(super) struct WindowState {
    pub id: u64,
    pub workspace: u32,
    pub output: usize,
    pub position: Point<i32, Logical>,
    pub title: String,
    pub app_id: String,
    pub maximized: bool,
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
            Self::Xdg(w) => w.mapped && !w.closing,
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
            }
        }
        self.position = position;
        true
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

/// Both protocols animate the four edges with the same spring preset.
/// A reversal changes targets in place, preserving the current velocity.
pub(super) struct FrameMotion {
    pub pos_x: Spring,
    pub pos_y: Spring,
    pub size_w: Spring,
    pub size_h: Spring,
}

impl FrameMotion {
    pub fn new(r: Rectangle<i32, Logical>) -> Self {
        let spring = |x| Spring::new(SpringConfig::SNAPPY, x as f32);
        Self {
            pos_x: spring(r.loc.x),
            pos_y: spring(r.loc.y),
            size_w: spring(r.size.w),
            size_h: spring(r.size.h),
        }
    }
    fn axes(&mut self) -> [&mut Spring; 4] {
        [
            &mut self.pos_x,
            &mut self.pos_y,
            &mut self.size_w,
            &mut self.size_h,
        ]
    }
    pub fn retarget(&mut self, r: Rectangle<i32, Logical>, config: SpringConfig, snap: bool) {
        for (axis, value) in self
            .axes()
            .into_iter()
            .zip([r.loc.x, r.loc.y, r.size.w, r.size.h])
        {
            if snap {
                axis.snap_to(value as f32);
            } else {
                axis.set_config(config);
                axis.set_target(value as f32);
            }
        }
    }
    pub fn step(&mut self, dt: f32) {
        for axis in self.axes() {
            axis.step(dt);
        }
    }
    pub fn settled(&self) -> bool {
        [&self.pos_x, &self.pos_y, &self.size_w, &self.size_h]
            .iter()
            .all(|s| s.is_settled())
    }
    pub fn targets(&self, r: Rectangle<i32, Logical>) -> bool {
        self.pos_x.target() == r.loc.x as f32
            && self.pos_y.target() == r.loc.y as f32
            && self.size_w.target() == r.size.w as f32
            && self.size_h.target() == r.size.h as f32
    }
    pub fn rect(&self) -> Rectangle<i32, Logical> {
        let px = |s: &Spring| s.position().round() as i32;
        Rectangle::new(
            (px(&self.pos_x), px(&self.pos_y)).into(),
            (px(&self.size_w).max(1), px(&self.size_h).max(1)).into(),
        )
    }
}

#[test]
fn geometry_reverses_continuously_and_reduced_motion_snaps() {
    let start = Rectangle::new((230, 160).into(), (640, 480).into());
    let end = Rectangle::new((88, 32).into(), (1352, 868).into());
    let mut motion = FrameMotion::new(start);
    motion.retarget(end, SpringConfig::SNAPPY, false);
    motion.step(1. / 60.);
    let middle = motion.rect();
    assert!(
        middle.loc.x < start.loc.x
            && middle.loc.y < start.loc.y
            && middle.size.w > start.size.w
            && middle.size.h > start.size.h
    );
    assert_ne!(middle, end);
    motion.retarget(start, SpringConfig::SNAPPY, false);
    assert_eq!(motion.rect(), middle);
    for _ in 0..180 {
        motion.step(1. / 60.);
    }
    assert!(motion.settled() && motion.targets(start));
    assert_eq!(motion.rect(), start);
    motion.retarget(end, SpringConfig::GENTLE, true);
    assert_eq!(motion.rect(), end);
    assert!(motion.settled());
}
