//! Compositor-driven surface animation channel (`org_aurora_anim_manager_v1` v2).
//!
//! Trusted shell clients declare transform, opacity, clip, corner radius and
//! backdrop blur transitions with `aurora-motion` v2 curve tokens; the
//! compositor steps them per vblank, handles mid-flight retargeting, velocity
//! handoff and reversal, enforces global `reduce_motion`, and moves attached
//! acrylic backdrops in lockstep.

use std::sync::{Arc, Mutex};

use aurora_motion::{CubicBezier, Spring, SpringConfig};
use smithay::{
    backend::renderer::{
        element::{
            render_elements,
            surface::WaylandSurfaceRenderElement,
            utils::{CropRenderElement, RescaleRenderElement},
        },
        gles::GlesRenderer,
    },
    reexports::wayland_server::{
        Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
        protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Physical, Point, Rectangle, Scale, Size},
    wayland::compositor::with_states,
};
use tracing::{info, warn};

use crate::{App, trusted_capture_client};

pub(crate) mod protocol {
    use smithay::reexports::wayland_server;
    use smithay::reexports::wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../../resources/protocols/aurora-anim-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("../../resources/protocols/aurora-anim-v1.xml");
}

pub(crate) use protocol::{
    org_aurora_anim_manager_v1::{OrgAuroraAnimManagerV1, Request as AnimManagerRequest},
    org_aurora_surface_anim_v1::{
        Curve as WireCurve, OrgAuroraSurfaceAnimV1, Request as SurfaceAnimRequest,
    },
};

/// Signature ease-out curve matching `prototype.html` `.launch-inner` / `.drawer`.
const STUDIO_EASE_OUT: CubicBezier = CubicBezier::EASE_OUT;
/// Standard CSS `ease` curve matching `prototype.html` opacity fades.
const STUDIO_EASE_STANDARD: CubicBezier = CubicBezier::EASE_STANDARD;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Curve {
    Instant,
    SpringTactile,
    SpringSnappy,
    SpringSmooth,
    SpringFluid,
    SpringBouncy,
    EaseOut,
    EaseStandard,
    Linear,
}

impl Curve {
    fn from_wire(value: smithay::reexports::wayland_server::WEnum<WireCurve>) -> Self {
        match value.into_result() {
            Ok(WireCurve::Instant) => Self::Instant,
            Ok(WireCurve::SpringTactile) => Self::SpringTactile,
            Ok(WireCurve::SpringSnappy) => Self::SpringSnappy,
            Ok(WireCurve::SpringSmooth) => Self::SpringSmooth,
            Ok(WireCurve::SpringGentle | WireCurve::SpringFluid) => Self::SpringFluid,
            Ok(WireCurve::SpringBouncy) => Self::SpringBouncy,
            Ok(WireCurve::EaseOut) => Self::EaseOut,
            Ok(WireCurve::EaseStandard) => Self::EaseStandard,
            Ok(WireCurve::Linear) => Self::Linear,
            Err(_) => Self::EaseOut,
        }
    }

    fn spring_config(self) -> Option<SpringConfig> {
        match self {
            Self::SpringTactile => Some(SpringConfig::TACTILE),
            Self::SpringSnappy => Some(SpringConfig::SNAPPY),
            Self::SpringSmooth => Some(SpringConfig::SMOOTH),
            Self::SpringFluid => Some(SpringConfig::FLUID),
            Self::SpringBouncy => Some(SpringConfig::BOUNCY),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum ScalarDriver {
    Settled,
    Spring(Spring),
    Timed {
        from: f32,
        to: f32,
        elapsed: f32,
        duration: f32,
        bezier: CubicBezier,
    },
}

#[derive(Clone, Copy, Debug)]
struct AnimatedScalar {
    value: f32,
    target: f32,
    pending_velocity: f32,
    driver: ScalarDriver,
}

impl AnimatedScalar {
    fn new(initial: f32) -> Self {
        Self {
            value: initial,
            target: initial,
            pending_velocity: 0.0,
            driver: ScalarDriver::Settled,
        }
    }

    fn is_moving(&self) -> bool {
        !matches!(self.driver, ScalarDriver::Settled)
    }

    fn set_from_if_idle(&mut self, value: f32) {
        if !self.is_moving() && value.is_finite() {
            self.value = value;
            self.target = value;
        }
    }

    fn set_velocity(&mut self, velocity: f32) {
        if !velocity.is_finite() {
            return;
        }
        match &mut self.driver {
            ScalarDriver::Spring(spring) => {
                spring.set_velocity(velocity);
                self.pending_velocity = 0.0;
            }
            _ => {
                self.pending_velocity = velocity;
            }
        }
    }

    fn retarget(
        &mut self,
        target: f32,
        curve: Curve,
        duration_ms: u32,
        reduce_motion: bool,
        allow_overshoot: bool,
    ) {
        if !target.is_finite() {
            return;
        }
        let seeded_velocity = std::mem::take(&mut self.pending_velocity);
        self.target = target;
        if reduce_motion
            || matches!(curve, Curve::Instant)
            || ((self.value - target).abs() <= 1e-4
                && !self.is_moving()
                && seeded_velocity.abs() <= 1e-3)
        {
            self.value = target;
            self.driver = ScalarDriver::Settled;
            return;
        }
        if let Some(mut config) = curve.spring_config() {
            if !allow_overshoot {
                config = config.critically_damped();
            }
            let mut spring = match self.driver {
                ScalarDriver::Spring(existing) => {
                    let mut s = existing;
                    s.set_config(config);
                    if seeded_velocity.abs() > 1e-5 {
                        s.set_velocity(seeded_velocity);
                    }
                    s
                }
                _ => {
                    let mut s = Spring::new(config, self.value);
                    if seeded_velocity.abs() > 1e-5 {
                        s.set_velocity(seeded_velocity);
                    }
                    s
                }
            };
            spring.set_target(target);
            self.driver = ScalarDriver::Spring(spring);
            return;
        }
        match curve {
            Curve::EaseOut | Curve::EaseStandard | Curve::Linear => {
                let duration = (duration_ms as f32) / 1000.0;
                if duration <= 0.0 {
                    self.value = target;
                    self.driver = ScalarDriver::Settled;
                    return;
                }
                let bezier = match curve {
                    Curve::EaseOut => STUDIO_EASE_OUT,
                    Curve::EaseStandard => STUDIO_EASE_STANDARD,
                    Curve::Linear => CubicBezier::LINEAR,
                    _ => unreachable!(),
                };
                self.driver = ScalarDriver::Timed {
                    from: self.value,
                    to: target,
                    elapsed: 0.0,
                    duration,
                    bezier,
                };
            }
            _ => {
                self.value = target;
                self.driver = ScalarDriver::Settled;
            }
        }
    }

    fn snap(&mut self) {
        self.value = self.target;
        self.pending_velocity = 0.0;
        self.driver = ScalarDriver::Settled;
    }

    fn reset(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.pending_velocity = 0.0;
        self.driver = ScalarDriver::Settled;
    }

    fn step(&mut self, dt: f32, reduce_motion: bool) -> bool {
        if reduce_motion {
            if self.is_moving() || (self.value - self.target).abs() > 1e-5 {
                self.snap();
                return true;
            }
            return false;
        }
        match &mut self.driver {
            ScalarDriver::Settled => false,
            ScalarDriver::Spring(spring) => {
                self.value = spring.step(dt);
                if spring.is_settled() {
                    self.value = self.target;
                    self.driver = ScalarDriver::Settled;
                }
                true
            }
            ScalarDriver::Timed {
                from,
                to,
                elapsed,
                duration,
                bezier,
            } => {
                *elapsed += dt;
                let t = (*elapsed / *duration).clamp(0.0, 1.0);
                let eased = bezier.ease(t);
                self.value = *from + (*to - *from) * eased;
                if t >= 1.0 {
                    self.value = *to;
                    self.driver = ScalarDriver::Settled;
                }
                true
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct SurfaceAnimSnapshot {
    pub dx: f32,
    pub dy: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub anchor_x: f32,
    pub anchor_y: f32,
    pub opacity: f32,
    pub clip: Option<[f32; 4]>,
    pub corner_radius: Option<f32>,
    pub blur_strength: f32,
    pub active: bool,
}

impl Default for SurfaceAnimSnapshot {
    fn default() -> Self {
        Self {
            dx: 0.0,
            dy: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            anchor_x: 0.5,
            anchor_y: 0.5,
            opacity: 1.0,
            clip: None,
            corner_radius: None,
            blur_strength: 1.0,
            active: false,
        }
    }
}

impl SurfaceAnimSnapshot {
    pub(crate) fn is_identity(&self) -> bool {
        !self.active
            && self.dx.abs() < 1e-3
            && self.dy.abs() < 1e-3
            && (self.scale_x - 1.0).abs() < 1e-4
            && (self.scale_y - 1.0).abs() < 1e-4
            && (self.opacity - 1.0).abs() < 1e-4
            && self.clip.is_none()
            && self.corner_radius.is_none()
            && (self.blur_strength - 1.0).abs() < 1e-4
    }

    pub(crate) fn has_scale(&self) -> bool {
        (self.scale_x - 1.0).abs() >= 1e-4 || (self.scale_y - 1.0).abs() >= 1e-4
    }

    /// Transform a surface-local rectangle (such as an acrylic backdrop region)
    /// into animated output-local logical coordinates.
    pub(crate) fn transform_rect(
        &self,
        layer_pos: Point<i32, Logical>,
        layer_size: Size<i32, Logical>,
        local_rect: Rectangle<i32, Logical>,
    ) -> Option<Rectangle<i32, Logical>> {
        let mut x0 = local_rect.loc.x as f32;
        let mut y0 = local_rect.loc.y as f32;
        let mut x1 = (local_rect.loc.x + local_rect.size.w) as f32;
        let mut y1 = (local_rect.loc.y + local_rect.size.h) as f32;

        if let Some([cx, cy, cw, ch]) = self.clip {
            x0 = x0.max(cx);
            y0 = y0.max(cy);
            x1 = x1.min(cx + cw);
            y1 = y1.min(cy + ch);
            if x1 <= x0 || y1 <= y0 {
                return None;
            }
        }

        let px = layer_size.w as f32 * self.anchor_x;
        let py = layer_size.h as f32 * self.anchor_y;
        let tx0 = layer_pos.x as f32 + self.dx + px + (x0 - px) * self.scale_x;
        let ty0 = layer_pos.y as f32 + self.dy + py + (y0 - py) * self.scale_y;
        let tx1 = layer_pos.x as f32 + self.dx + px + (x1 - px) * self.scale_x;
        let ty1 = layer_pos.y as f32 + self.dy + py + (y1 - py) * self.scale_y;

        let w = (tx1 - tx0).round() as i32;
        let h = (ty1 - ty0).round() as i32;
        if w <= 0 || h <= 0 {
            return None;
        }
        Some(Rectangle::new(
            Point::from((tx0.round() as i32, ty0.round() as i32)),
            Size::from((w, h)),
        ))
    }
}

#[derive(Debug)]
struct SurfaceAnimState {
    dx: AnimatedScalar,
    dy: AnimatedScalar,
    scale_x: AnimatedScalar,
    scale_y: AnimatedScalar,
    anchor_x: f32,
    anchor_y: f32,
    opacity: AnimatedScalar,
    clip_enabled: bool,
    clip_x: AnimatedScalar,
    clip_y: AnimatedScalar,
    clip_w: AnimatedScalar,
    clip_h: AnimatedScalar,
    corner_radius_enabled: bool,
    corner_radius: AnimatedScalar,
    blur_strength: AnimatedScalar,
    serial: u32,
    pending_settled: Option<u32>,
    resource: Option<OrgAuroraSurfaceAnimV1>,
}

impl Default for SurfaceAnimState {
    fn default() -> Self {
        Self {
            dx: AnimatedScalar::new(0.0),
            dy: AnimatedScalar::new(0.0),
            scale_x: AnimatedScalar::new(1.0),
            scale_y: AnimatedScalar::new(1.0),
            anchor_x: 0.5,
            anchor_y: 0.5,
            opacity: AnimatedScalar::new(1.0),
            clip_enabled: false,
            clip_x: AnimatedScalar::new(0.0),
            clip_y: AnimatedScalar::new(0.0),
            clip_w: AnimatedScalar::new(0.0),
            clip_h: AnimatedScalar::new(0.0),
            corner_radius_enabled: false,
            corner_radius: AnimatedScalar::new(0.0),
            blur_strength: AnimatedScalar::new(1.0),
            serial: 0,
            pending_settled: None,
            resource: None,
        }
    }
}

impl SurfaceAnimState {
    fn transform_moving(&self) -> bool {
        self.dx.is_moving()
            || self.dy.is_moving()
            || self.scale_x.is_moving()
            || self.scale_y.is_moving()
    }

    fn clip_moving(&self) -> bool {
        self.clip_enabled
            && (self.clip_x.is_moving()
                || self.clip_y.is_moving()
                || self.clip_w.is_moving()
                || self.clip_h.is_moving())
    }

    fn is_moving(&self) -> bool {
        self.transform_moving()
            || self.opacity.is_moving()
            || self.clip_moving()
            || (self.corner_radius_enabled && self.corner_radius.is_moving())
            || self.blur_strength.is_moving()
    }

    fn snapshot(&self) -> SurfaceAnimSnapshot {
        SurfaceAnimSnapshot {
            dx: self.dx.value,
            dy: self.dy.value,
            scale_x: self.scale_x.value.max(0.01),
            scale_y: self.scale_y.value.max(0.01),
            anchor_x: self.anchor_x,
            anchor_y: self.anchor_y,
            opacity: self.opacity.value.clamp(0.0, 1.0),
            clip: self.clip_enabled.then_some([
                self.clip_x.value,
                self.clip_y.value,
                self.clip_w.value,
                self.clip_h.value,
            ]),
            corner_radius: self
                .corner_radius_enabled
                .then_some(self.corner_radius.value.max(0.0)),
            blur_strength: self.blur_strength.value.clamp(0.0, 1.0),
            active: self.is_moving(),
        }
    }

    fn queue_settled(&mut self) {
        self.serial = self.serial.wrapping_add(1);
        self.pending_settled = Some(self.serial);
    }

    fn step(
        &mut self,
        dt: f32,
        reduce_motion: bool,
    ) -> (bool, Option<(OrgAuroraSurfaceAnimV1, u32)>) {
        let was_moving = self.is_moving();
        let mut changed = false;
        changed |= self.dx.step(dt, reduce_motion);
        changed |= self.dy.step(dt, reduce_motion);
        changed |= self.scale_x.step(dt, reduce_motion);
        changed |= self.scale_y.step(dt, reduce_motion);
        changed |= self.opacity.step(dt, reduce_motion);
        if self.clip_enabled {
            changed |= self.clip_x.step(dt, reduce_motion);
            changed |= self.clip_y.step(dt, reduce_motion);
            changed |= self.clip_w.step(dt, reduce_motion);
            changed |= self.clip_h.step(dt, reduce_motion);
        }
        if self.corner_radius_enabled {
            changed |= self.corner_radius.step(dt, reduce_motion);
        }
        changed |= self.blur_strength.step(dt, reduce_motion);
        let now_moving = self.is_moving();
        if was_moving && !now_moving {
            self.queue_settled();
        }
        let settled_event = if !now_moving && self.resource.is_some() {
            self.pending_settled
                .take()
                .and_then(|serial| self.resource.clone().map(|res| (res, serial)))
        } else {
            None
        };
        (changed, settled_event)
    }

    fn clear(&mut self) {
        self.dx.reset(0.0);
        self.dy.reset(0.0);
        self.scale_x.reset(1.0);
        self.scale_y.reset(1.0);
        self.anchor_x = 0.5;
        self.anchor_y = 0.5;
        self.opacity.reset(1.0);
        self.clip_enabled = false;
        self.clip_x.reset(0.0);
        self.clip_y.reset(0.0);
        self.clip_w.reset(0.0);
        self.clip_h.reset(0.0);
        self.corner_radius_enabled = false;
        self.corner_radius.reset(0.0);
        self.blur_strength.reset(1.0);
        self.pending_settled = None;
    }
}

#[derive(Clone, Default, Debug)]
pub(crate) struct SurfaceAnimData(Arc<Mutex<SurfaceAnimState>>);

impl SurfaceAnimData {
    pub(crate) fn snapshot(&self) -> SurfaceAnimSnapshot {
        self.0
            .lock()
            .map(|state| state.snapshot())
            .unwrap_or_default()
    }

    pub(crate) fn is_moving(&self) -> bool {
        self.0
            .lock()
            .map(|state| state.is_moving() || state.pending_settled.is_some())
            .unwrap_or(false)
    }

    pub(crate) fn is_alive(&self) -> bool {
        self.0
            .lock()
            .map(|state| state.resource.as_ref().is_some_and(Resource::is_alive))
            .unwrap_or(false)
    }

    pub(crate) fn step(
        &self,
        dt: f32,
        reduce_motion: bool,
    ) -> (bool, Option<(OrgAuroraSurfaceAnimV1, u32)>) {
        if let Ok(mut state) = self.0.lock() {
            state.step(dt, reduce_motion)
        } else {
            (false, None)
        }
    }

    fn update(&self, f: impl FnOnce(&mut SurfaceAnimState)) {
        if let Ok(mut state) = self.0.lock() {
            f(&mut state);
        }
    }
}

/// Read the current animation snapshot for a `wl_surface` (identity if none attached).
pub(crate) fn snapshot(surface: &WlSurface) -> SurfaceAnimSnapshot {
    with_states(surface, |states| {
        states
            .data_map
            .get::<SurfaceAnimData>()
            .map(SurfaceAnimData::snapshot)
    })
    .unwrap_or_default()
}

render_elements! {
    pub(crate) AnimatedLayerElement<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Scaled=RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>,
    Cropped=CropRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>,
    ScaledCropped=CropRenderElement<RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>>,
}

/// Wrap a layer surface element with compositor-side scale and/or clip.
/// Translation (`dx, dy`) and opacity (`alpha`) are applied when collecting the
/// surface tree so the common translate+fade case incurs zero wrapper overhead.
pub(crate) fn wrap_element(
    element: WaylandSurfaceRenderElement<GlesRenderer>,
    anim: &SurfaceAnimSnapshot,
    layer_origin_phys: Point<i32, Physical>,
    layer_size: Size<i32, Logical>,
    scale: f64,
) -> Option<AnimatedLayerElement> {
    let has_scale = anim.has_scale();
    let clip_rect_phys = anim.clip.map(|[cx, cy, cw, ch]| {
        let local_x = (cx as f64 * scale).round() as i32;
        let local_y = (cy as f64 * scale).round() as i32;
        let w = (cw.max(0.0) as f64 * scale).round() as i32;
        let h = (ch.max(0.0) as f64 * scale).round() as i32;
        Rectangle::new(
            Point::from((layer_origin_phys.x + local_x, layer_origin_phys.y + local_y)),
            Size::from((w, h)),
        )
    });

    if !has_scale {
        return match clip_rect_phys {
            None => Some(AnimatedLayerElement::Surface(element)),
            Some(clip) => CropRenderElement::from_element(element, Scale::from(scale), clip)
                .map(AnimatedLayerElement::Cropped),
        };
    }

    let pivot = Point::from((
        layer_origin_phys.x + (layer_size.w as f64 * anim.anchor_x as f64 * scale).round() as i32,
        layer_origin_phys.y + (layer_size.h as f64 * anim.anchor_y as f64 * scale).round() as i32,
    ));
    let scaled = RescaleRenderElement::from_element(
        element,
        pivot,
        (anim.scale_x as f64, anim.scale_y as f64),
    );
    match clip_rect_phys {
        None => Some(AnimatedLayerElement::Scaled(scaled)),
        Some(clip) => CropRenderElement::from_element(scaled, Scale::from(scale), clip)
            .map(AnimatedLayerElement::ScaledCropped),
    }
}

impl GlobalDispatch<OrgAuroraAnimManagerV1, ()> for App {
    fn bind(
        _state: &mut App,
        _display_handle: &DisplayHandle,
        client: &Client,
        resource: New<OrgAuroraAnimManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, App>,
    ) {
        if trusted_capture_client(client) {
            info!("surface animation manager bound by a trusted client");
            data_init.init(resource, ());
        } else {
            warn!("rejecting surface animation manager bind from an untrusted client");
            data_init.post_error(
                resource,
                0u32,
                "surface animation is a trusted-only capability",
            );
        }
    }
}

impl Dispatch<OrgAuroraAnimManagerV1, ()> for App {
    fn request(
        state: &mut App,
        client: &Client,
        resource: &OrgAuroraAnimManagerV1,
        request: AnimManagerRequest,
        _data: &(),
        _display_handle: &DisplayHandle,
        data_init: &mut DataInit<'_, App>,
    ) {
        match request {
            AnimManagerRequest::GetAnimation { id, surface } => {
                let same_client = surface
                    .client()
                    .is_some_and(|surface_client| surface_client.id() == client.id());
                if !same_client {
                    resource.post_error(0u32, "animation surface belongs to another client");
                    return;
                }
                let data = with_states(&surface, |states| {
                    if states.data_map.get::<SurfaceAnimData>().is_none() {
                        states
                            .data_map
                            .insert_if_missing_threadsafe(SurfaceAnimData::default);
                    }
                    states.data_map.get::<SurfaceAnimData>().cloned()
                })
                .unwrap_or_default();
                let obj = data_init.init(id, data.clone());
                data.update(|s| {
                    s.clear();
                    s.resource = Some(obj);
                });
                if !state
                    .surface_anims
                    .iter()
                    .any(|existing| Arc::ptr_eq(&existing.0, &data.0))
                {
                    state.surface_anims.push(data);
                }
                info!("surface animation controller created");
            }
            AnimManagerRequest::Destroy => {}
        }
    }
}

impl Dispatch<OrgAuroraSurfaceAnimV1, SurfaceAnimData> for App {
    fn request(
        state: &mut App,
        _client: &Client,
        _resource: &OrgAuroraSurfaceAnimV1,
        request: SurfaceAnimRequest,
        data: &SurfaceAnimData,
        _display_handle: &DisplayHandle,
        _data_init: &mut DataInit<'_, App>,
    ) {
        let reduce_motion = state.settings.reduce_motion;
        match request {
            SurfaceAnimRequest::SetFromTransform {
                dx,
                dy,
                scale_x,
                scale_y,
                anchor_x,
                anchor_y,
            } => {
                data.update(|s| {
                    if !s.transform_moving() {
                        s.dx.set_from_if_idle(dx as f32);
                        s.dy.set_from_if_idle(dy as f32);
                        s.scale_x.set_from_if_idle((scale_x as f32).max(0.01));
                        s.scale_y.set_from_if_idle((scale_y as f32).max(0.01));
                        s.anchor_x = (anchor_x as f32).clamp(0.0, 1.0);
                        s.anchor_y = (anchor_y as f32).clamp(0.0, 1.0);
                    }
                });
                state.note_scene_change();
            }
            SurfaceAnimRequest::SetFromOpacity { opacity } => {
                data.update(|s| s.opacity.set_from_if_idle((opacity as f32).clamp(0.0, 1.0)));
                state.note_scene_change();
            }
            SurfaceAnimRequest::SetFromClip {
                x,
                y,
                width,
                height,
            } => {
                data.update(|s| {
                    if width < 0.0 || height < 0.0 {
                        s.clip_enabled = false;
                    } else if !s.clip_moving() {
                        s.clip_enabled = true;
                        s.clip_x.set_from_if_idle(x as f32);
                        s.clip_y.set_from_if_idle(y as f32);
                        s.clip_w.set_from_if_idle(width as f32);
                        s.clip_h.set_from_if_idle(height as f32);
                    }
                });
                state.note_scene_change();
            }
            SurfaceAnimRequest::SetTransformVelocity {
                vx,
                vy,
                vscale_x,
                vscale_y,
            } => {
                data.update(|s| {
                    s.dx.set_velocity(vx as f32);
                    s.dy.set_velocity(vy as f32);
                    s.scale_x.set_velocity(vscale_x as f32);
                    s.scale_y.set_velocity(vscale_y as f32);
                });
            }
            SurfaceAnimRequest::SetFromCornerRadius { radius } => {
                data.update(|s| {
                    if radius < 0.0 {
                        s.corner_radius_enabled = false;
                    } else if !s.corner_radius.is_moving() {
                        s.corner_radius_enabled = true;
                        s.corner_radius.set_from_if_idle(radius as f32);
                    }
                });
                state.note_scene_change();
            }
            SurfaceAnimRequest::SetFromBlurStrength { strength } => {
                data.update(|s| {
                    s.blur_strength
                        .set_from_if_idle((strength as f32).clamp(0.0, 1.0));
                });
                state.note_scene_change();
            }
            SurfaceAnimRequest::AnimateTransform {
                dx,
                dy,
                scale_x,
                scale_y,
                anchor_x,
                anchor_y,
                curve,
                duration_ms,
            } => {
                let curve = Curve::from_wire(curve);
                data.update(|s| {
                    s.anchor_x = (anchor_x as f32).clamp(0.0, 1.0);
                    s.anchor_y = (anchor_y as f32).clamp(0.0, 1.0);
                    s.dx.retarget(dx as f32, curve, duration_ms, reduce_motion, true);
                    s.dy.retarget(dy as f32, curve, duration_ms, reduce_motion, true);
                    s.scale_x.retarget(
                        (scale_x as f32).max(0.01),
                        curve,
                        duration_ms,
                        reduce_motion,
                        true,
                    );
                    s.scale_y.retarget(
                        (scale_y as f32).max(0.01),
                        curve,
                        duration_ms,
                        reduce_motion,
                        true,
                    );
                    if !s.is_moving() {
                        s.queue_settled();
                    }
                });
                state.note_scene_change();
            }
            SurfaceAnimRequest::AnimateOpacity {
                opacity,
                curve,
                duration_ms,
            } => {
                let curve = Curve::from_wire(curve);
                data.update(|s| {
                    s.opacity.retarget(
                        (opacity as f32).clamp(0.0, 1.0),
                        curve,
                        duration_ms,
                        reduce_motion,
                        false,
                    );
                    if !s.is_moving() {
                        s.queue_settled();
                    }
                });
                state.note_scene_change();
            }
            SurfaceAnimRequest::AnimateClip {
                x,
                y,
                width,
                height,
                curve,
                duration_ms,
            } => {
                let curve = Curve::from_wire(curve);
                data.update(|s| {
                    if width < 0.0 || height < 0.0 {
                        s.clip_enabled = false;
                        if !s.is_moving() {
                            s.queue_settled();
                        }
                    } else {
                        if !s.clip_enabled {
                            s.clip_enabled = true;
                            s.clip_x.reset(x as f32);
                            s.clip_y.reset(y as f32);
                            s.clip_w.reset(width as f32);
                            s.clip_h.reset(height as f32);
                        }
                        s.clip_x
                            .retarget(x as f32, curve, duration_ms, reduce_motion, true);
                        s.clip_y
                            .retarget(y as f32, curve, duration_ms, reduce_motion, true);
                        s.clip_w
                            .retarget(width as f32, curve, duration_ms, reduce_motion, true);
                        s.clip_h
                            .retarget(height as f32, curve, duration_ms, reduce_motion, true);
                        if !s.is_moving() {
                            s.queue_settled();
                        }
                    }
                });
                state.note_scene_change();
            }
            SurfaceAnimRequest::AnimateCornerRadius {
                radius,
                curve,
                duration_ms,
            } => {
                let curve = Curve::from_wire(curve);
                data.update(|s| {
                    if radius < 0.0 {
                        s.corner_radius_enabled = false;
                        if !s.is_moving() {
                            s.queue_settled();
                        }
                    } else {
                        if !s.corner_radius_enabled {
                            s.corner_radius_enabled = true;
                            s.corner_radius.reset(radius as f32);
                        }
                        s.corner_radius.retarget(
                            radius as f32,
                            curve,
                            duration_ms,
                            reduce_motion,
                            true,
                        );
                        if !s.is_moving() {
                            s.queue_settled();
                        }
                    }
                });
                state.note_scene_change();
            }
            SurfaceAnimRequest::AnimateBlurStrength {
                strength,
                curve,
                duration_ms,
            } => {
                let curve = Curve::from_wire(curve);
                data.update(|s| {
                    s.blur_strength.retarget(
                        (strength as f32).clamp(0.0, 1.0),
                        curve,
                        duration_ms,
                        reduce_motion,
                        false,
                    );
                    if !s.is_moving() {
                        s.queue_settled();
                    }
                });
                state.note_scene_change();
            }
            SurfaceAnimRequest::Snap => {
                data.update(|s| {
                    let was_moving = s.is_moving();
                    s.dx.snap();
                    s.dy.snap();
                    s.scale_x.snap();
                    s.scale_y.snap();
                    s.opacity.snap();
                    s.clip_x.snap();
                    s.clip_y.snap();
                    s.clip_w.snap();
                    s.clip_h.snap();
                    s.corner_radius.snap();
                    s.blur_strength.snap();
                    if was_moving {
                        s.queue_settled();
                    }
                });
                state.note_scene_change();
            }
            SurfaceAnimRequest::Clear => {
                data.update(SurfaceAnimState::clear);
                state.note_scene_change();
            }
            SurfaceAnimRequest::Destroy => {
                data.update(|s| {
                    s.clear();
                    s.resource = None;
                });
                state.note_scene_change();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_ease_out_matches_cubic_bezier_midpoints() {
        let mut s = SurfaceAnimState::default();
        s.dy.set_from_if_idle(10.0);
        s.dy.retarget(0.0, Curve::EaseOut, 500, false, true);
        assert!(s.is_moving());
        s.step(0.25, false);
        let expected = 10.0 * (1.0 - STUDIO_EASE_OUT.ease(0.5));
        assert!(
            (s.dy.value - expected).abs() < 1e-3,
            "dy={} expected={expected}",
            s.dy.value
        );
        s.step(0.25, false);
        assert!(!s.is_moving());
        assert!((s.dy.value - 0.0).abs() < 1e-5);
        assert!(s.pending_settled.is_some());
    }

    #[test]
    fn mid_flight_reversal_is_continuous_and_ignores_set_from() {
        let mut s = SurfaceAnimState::default();
        s.opacity.set_from_if_idle(0.0);
        s.opacity
            .retarget(1.0, Curve::SpringSnappy, 0, false, false);
        for _ in 0..8 {
            s.step(1.0 / 120.0, false);
        }
        let mid = s.opacity.value;
        assert!(mid > 0.1 && mid < 0.99, "mid={mid}");

        // set_from while moving must be ignored.
        s.opacity.set_from_if_idle(1.0);
        assert!((s.opacity.value - mid).abs() < 1e-6);

        // Retargeting back to 0 starts smoothly from `mid` without a jump.
        s.opacity
            .retarget(0.0, Curve::SpringSnappy, 0, false, false);
        assert!((s.opacity.value - mid).abs() < 1e-6);
        for _ in 0..240 {
            s.step(1.0 / 120.0, false);
        }
        assert!(!s.is_moving());
        assert!((s.opacity.value - 0.0).abs() < 1e-4);
    }

    #[test]
    fn v2_velocity_corner_radius_and_no_overshoot_opacity_blur() {
        // Velocity injection accelerates a transform spring beyond a rest start.
        let mut rest = SurfaceAnimState::default();
        rest.dx.retarget(100.0, Curve::SpringFluid, 0, false, true);
        let mut flung = SurfaceAnimState::default();
        flung.dx.set_velocity(800.0);
        flung.dx.retarget(100.0, Curve::SpringFluid, 0, false, true);
        rest.step(1.0 / 60.0, false);
        flung.step(1.0 / 60.0, false);
        assert!(flung.dx.value > rest.dx.value + 5.0);

        // Opacity & blur enforce critical damping even when passed SpringBouncy.
        let mut s = SurfaceAnimState::default();
        s.opacity.set_from_if_idle(0.0);
        s.opacity
            .retarget(1.0, Curve::SpringBouncy, 0, false, false);
        s.blur_strength.set_from_if_idle(0.0);
        s.blur_strength
            .retarget(1.0, Curve::SpringBouncy, 0, false, false);
        s.corner_radius_enabled = true;
        s.corner_radius.set_from_if_idle(10.0);
        s.corner_radius
            .retarget(0.0, Curve::SpringSnappy, 0, false, true);

        for _ in 0..300 {
            s.step(1.0 / 120.0, false);
            assert!(s.opacity.value <= 1.0 + 1e-4);
            assert!(s.blur_strength.value <= 1.0 + 1e-4);
        }
        let snap = s.snapshot();
        assert!(!snap.active);
        assert_eq!(snap.corner_radius, Some(0.0));
        assert!((snap.blur_strength - 1.0).abs() < 1e-4);
    }

    #[test]
    fn reduce_motion_snaps_immediately_and_queues_settled() {
        let mut s = SurfaceAnimState::default();
        s.dx.set_from_if_idle(360.0);
        s.dx.retarget(0.0, Curve::EaseOut, 300, true, true);
        assert!(!s.is_moving());
        assert_eq!(s.dx.value, 0.0);
        s.queue_settled();
        assert!(s.pending_settled.is_some());
    }

    #[test]
    fn transform_rect_moves_and_scales_backdrop_around_anchor() {
        let snap = SurfaceAnimSnapshot {
            dx: 20.0,
            dy: -10.0,
            scale_x: 0.5,
            scale_y: 0.5,
            anchor_x: 0.5,
            anchor_y: 0.5,
            opacity: 0.8,
            clip: None,
            corner_radius: Some(12.0),
            blur_strength: 1.0,
            active: true,
        };
        let rect = snap
            .transform_rect(
                Point::from((100, 100)),
                Size::from((200, 100)),
                Rectangle::new((0, 0).into(), (200, 100).into()),
            )
            .expect("transformed rect");
        assert_eq!(rect, Rectangle::new((170, 115).into(), (100, 50).into()));
    }
}
