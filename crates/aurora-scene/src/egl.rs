//! Skia Ganesh EGL Wayland presenter with `EGL_EXT_buffer_age`, partial-damage
//! replay, `eglSwapBuffersWithDamageKHR`, scale/resize invalidation and idle skip.

use crate::{Rect, Snapshot, raster::replay, scale::physical_damage};
use anyhow::{Context, Result};
use egl::API;
use khronos_egl as egl;
use skia_safe::{ColorType, gpu};
use std::{
    collections::{BTreeMap, VecDeque},
    ffi::c_void,
    sync::Mutex,
};
use wayland_client::{Connection, Proxy, protocol::wl_surface::WlSurface};
use wayland_egl::WlEglSurface;

const EGL_PLATFORM_WAYLAND_KHR: egl::Enum = 0x31d8;
const EGL_BUFFER_AGE_EXT: egl::Int = 0x313d;
const MAX_HISTORY: usize = 4;

// Transient menus share the Wayland EGL display with their parent. EGL
// initialization is not reference counted: terminating one popup would
// invalidate all surviving contexts and silently force them back to SHM.
static DISPLAY_USERS: Mutex<BTreeMap<usize, usize>> = Mutex::new(BTreeMap::new());

type SwapBuffersWithDamageFn = unsafe extern "C" fn(
    egl::EGLDisplay,
    egl::EGLSurface,
    *const egl::Int,
    egl::Int,
) -> egl::Boolean;

/// Outcome of presenting one snapshot on the EGL Ganesh backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EglSubmitReport {
    pub presented: bool,
    pub buffer_age: i32,
    pub full_repaint: bool,
    pub repair_rects: Vec<Rect>,
    pub damage_rects: Vec<Rect>,
}

/// Wayland EGL + Skia Ganesh render target. Drops Ganesh before EGL and
/// `WlEglSurface` so drivers never observe a dangling context or surface.
pub struct EglTarget {
    display: egl::Display,
    surface: Option<egl::Surface>,
    context: Option<egl::Context>,
    gpu: Option<gpu::DirectContext>,
    native: WlEglSurface,
    has_buffer_age: bool,
    swap_with_damage: Option<SwapBuffersWithDamageFn>,
    history: VecDeque<Snapshot>,
    last_geom: Option<(i32, i32, u32)>,
    // Kept alive until after `native` (`WlEglSurface`) drops.
    _surface: WlSurface,
    _connection: Connection,
}

impl EglTarget {
    pub fn new(conn: &Connection, surface: &WlSurface, w: i32, h: i32) -> Result<Self> {
        let native = WlEglSurface::new(surface.id(), w.max(1), h.max(1))?;
        // SAFETY: the platform is explicitly Wayland. Both native handles come
        // from this connection and outlive the EGL display and surface.
        let display = unsafe {
            API.get_platform_display(
                EGL_PLATFORM_WAYLAND_KHR,
                conn.backend().display_ptr().cast(),
                &[egl::ATTRIB_NONE],
            )
        }
        .context("EGL Wayland display")?;
        {
            let key = conn.backend().display_ptr() as usize;
            let mut users = DISPLAY_USERS.lock().unwrap_or_else(|e| e.into_inner());
            if !users.contains_key(&key) {
                API.initialize(display)?;
            }
            *users.entry(key).or_default() += 1;
        }
        let extensions = API
            .query_string(Some(display), egl::EXTENSIONS)
            .ok()
            .and_then(|s| s.to_str().ok())
            .unwrap_or("");
        let has_buffer_age = extensions
            .split_whitespace()
            .any(|e| e == "EGL_EXT_buffer_age" || e == "EGL_KHR_partial_update");
        let swap_with_damage = resolve_swap_with_damage(extensions);

        let mut target = Self {
            display,
            native,
            has_buffer_age,
            swap_with_damage,
            history: VecDeque::with_capacity(MAX_HISTORY),
            last_geom: None,
            _connection: conn.clone(),
            _surface: surface.clone(),
            surface: None,
            context: None,
            gpu: None,
        };
        API.bind_api(egl::OPENGL_ES_API)?;
        let cfg = API
            .choose_first_config(
                display,
                &[
                    egl::SURFACE_TYPE,
                    egl::WINDOW_BIT,
                    egl::RENDERABLE_TYPE,
                    egl::OPENGL_ES2_BIT,
                    egl::RED_SIZE,
                    8,
                    egl::GREEN_SIZE,
                    8,
                    egl::BLUE_SIZE,
                    8,
                    egl::ALPHA_SIZE,
                    8,
                    egl::STENCIL_SIZE,
                    8,
                    egl::NONE,
                ],
            )?
            .context("RGBA8 EGL window config")?;
        // SAFETY: native wraps this display's wl_surface and is dropped last.
        target.surface = Some(unsafe {
            API.create_window_surface(display, cfg, target.native.ptr().cast_mut(), None)
        }?);
        target.context = Some(API.create_context(
            display,
            cfg,
            None,
            &[egl::CONTEXT_CLIENT_VERSION, 2, egl::NONE],
        )?);
        API.make_current(display, target.surface, target.surface, target.context)?;
        let interface = gpu::gl::Interface::new_load_with(|name| {
            API.get_proc_address(name)
                .map_or(std::ptr::null(), |p| p as *const _)
        })
        .context("Ganesh GL interface")?;
        target.gpu =
            Some(gpu::direct_contexts::make_gl(interface, None).context("Ganesh context")?);
        Ok(target)
    }

    pub fn invalidate(&mut self) {
        self.history.clear();
        self.last_geom = None;
    }

    /// Submit `scene` at physical dimensions `(w, h)` and fractional scale
    /// `scale_120` (`120 == 1.0×`). Skips presenting when the scene and geometry
    /// are unchanged, repairs only back-buffer delta when `EGL_EXT_buffer_age`
    /// is valid, and submits exact Y-flipped damage rects via
    /// `eglSwapBuffersWithDamageKHR` when supported.
    pub fn submit(
        &mut self,
        scene: &Snapshot,
        fonts: Option<&aurora_text::TextRenderer>,
        w: i32,
        h: i32,
        scale_120: u32,
    ) -> Result<EglSubmitReport> {
        let w = w.max(1);
        let h = h.max(1);
        let scale_120 = scale_120.max(1);
        let geom = (w, h, scale_120);
        if self.last_geom == Some(geom)
            && let Some(prev) = self.history.front()
            && scene.damage_since(prev).is_empty()
        {
            return Ok(EglSubmitReport {
                presented: false,
                buffer_age: 0,
                full_repaint: false,
                repair_rects: Vec::new(),
                damage_rects: Vec::new(),
            });
        }

        let geom_changed = self.last_geom != Some(geom);
        if geom_changed {
            self.native.resize(w, h, 0, 0);
            self.history.clear();
            self.last_geom = Some(geom);
        }

        let egl_surface = self.surface.context("missing EGL surface")?;
        API.make_current(
            self.display,
            Some(egl_surface),
            Some(egl_surface),
            self.context,
        )?;

        let age = if !geom_changed && self.has_buffer_age {
            API.query_surface(self.display, egl_surface, EGL_BUFFER_AGE_EXT)
                .unwrap_or(0)
        } else {
            0
        };

        let full = Rect::new(0, 0, w, h);
        let (repair_rects, full_repaint) = if age > 0 && (age as usize) <= self.history.len() {
            let old = &self.history[age as usize - 1];
            let logical = scene.damage_since(old);
            let phys = physical_damage(&logical, w, h, scale_120);
            if phys.is_empty() {
                (Vec::new(), false)
            } else {
                (phys, false)
            }
        } else {
            (vec![full], true)
        };

        let damage_rects = if let Some(prev) = self.history.front() {
            let logical = scene.damage_since(prev);
            let phys = physical_damage(&logical, w, h, scale_120);
            if phys.is_empty() { vec![full] } else { phys }
        } else {
            vec![full]
        };

        if !repair_rects.is_empty() {
            let ctx = self.gpu.as_mut().context("missing Ganesh context")?;
            let info = gpu::gl::FramebufferInfo {
                fboid: 0,
                format: gpu::gl::Format::RGBA8.into(),
                ..Default::default()
            };
            let target = gpu::backend_render_targets::make_gl((w, h), 0, 8, info);
            let mut surface = gpu::surfaces::wrap_backend_render_target(
                ctx,
                &target,
                gpu::SurfaceOrigin::BottomLeft,
                ColorType::RGBA8888,
                None,
                None,
            )
            .context("Skia EGL surface")?;
            replay(
                surface.canvas(),
                scene,
                fonts,
                scale_120 as f32 / 120.0,
                &repair_rects,
            )
            .map_err(anyhow::Error::msg)?;
            ctx.flush_and_submit()
                .map_err(|e| anyhow::anyhow!("Ganesh flush: {e:?}"))?;
            drop(surface);
        }

        if let Some(swap_damage) = self.swap_with_damage {
            let egl_rects = to_egl_damage_rects(&damage_rects, h);
            // SAFETY: function pointer was loaded from eglGetProcAddress for
            // this active EGL display and surface.
            let ok = unsafe {
                swap_damage(
                    self.display.as_ptr(),
                    egl_surface.as_ptr(),
                    egl_rects.as_ptr(),
                    damage_rects.len() as egl::Int,
                )
            };
            if ok == egl::FALSE {
                API.swap_buffers(self.display, egl_surface)?;
            }
        } else {
            API.swap_buffers(self.display, egl_surface)?;
        }

        self.history.push_front(scene.clone());
        while self.history.len() > MAX_HISTORY {
            self.history.pop_back();
        }
        Ok(EglSubmitReport {
            presented: true,
            buffer_age: age,
            full_repaint,
            repair_rects,
            damage_rects,
        })
    }
}

/// Convert top-left physical rectangles into EGL bottom-left `(x, y, w, h)`
/// quads for `eglSwapBuffersWithDamageKHR`.
pub fn to_egl_damage_rects(rects: &[Rect], surface_height: i32) -> Vec<egl::Int> {
    let mut out = Vec::with_capacity(rects.len() * 4);
    for r in rects {
        let x = r.left.max(0);
        let w = r.width().max(0);
        let h = r.height().max(0);
        let y_bottom_left = (surface_height - r.bottom).max(0);
        out.push(x);
        out.push(y_bottom_left);
        out.push(w);
        out.push(h);
    }
    out
}

fn resolve_swap_with_damage(extensions: &str) -> Option<SwapBuffersWithDamageFn> {
    let sym = if extensions
        .split_whitespace()
        .any(|e| e == "EGL_KHR_swap_buffers_with_damage")
    {
        "eglSwapBuffersWithDamageKHR"
    } else if extensions
        .split_whitespace()
        .any(|e| e == "EGL_EXT_swap_buffers_with_damage")
    {
        "eglSwapBuffersWithDamageEXT"
    } else {
        return None;
    };
    let ptr = API.get_proc_address(sym)?;
    // SAFETY: `eglGetProcAddress` returned a valid non-null function pointer
    // matching the KHR/EXT `eglSwapBuffersWithDamage` signature.
    Some(unsafe {
        std::mem::transmute::<*const c_void, SwapBuffersWithDamageFn>(ptr as *const c_void)
    })
}

impl Drop for EglTarget {
    fn drop(&mut self) {
        // A sibling surface may have rendered most recently.
        if self.gpu.is_some() {
            let _ = API.make_current(self.display, self.surface, self.surface, self.context);
        }
        drop(self.gpu.take());
        let _ = API.make_current(self.display, None, None, None);
        if let Some(s) = self.surface.take() {
            let _ = API.destroy_surface(self.display, s);
        }
        if let Some(c) = self.context.take() {
            let _ = API.destroy_context(self.display, c);
        }
        let key = self._connection.backend().display_ptr() as usize;
        let mut users = DISPLAY_USERS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = users.get_mut(&key) {
            *count -= 1;
            if *count == 0 {
                users.remove(&key);
                let _ = API.terminate(self.display);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn egl_damage_rects_flip_y_axis_to_bottom_left() {
        let rects = [Rect::xywh(10, 20, 40, 30), Rect::xywh(0, 0, 100, 10)];
        assert_eq!(
            to_egl_damage_rects(&rects, 200),
            vec![10, 150, 40, 30, 0, 190, 100, 10]
        );
    }
}
