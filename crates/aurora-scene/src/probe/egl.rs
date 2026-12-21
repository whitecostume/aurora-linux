//! The fixture owns one EGL display and drops Ganesh before EGL and wl_surface.
use anyhow::{Context, Result};
use aurora_scene::{Rect, Snapshot, raster::replay, text::SkiaTextRenderer};
use egl::API;
use khronos_egl as egl;
use skia_safe::{ColorType, gpu};
use wayland_client::{Connection, Proxy, protocol::wl_surface::WlSurface};
use wayland_egl::WlEglSurface;

pub struct Target<'a> {
    display: egl::Display,
    surface: Option<egl::Surface>,
    context: Option<egl::Context>,
    gpu: Option<gpu::DirectContext>,
    native: WlEglSurface,
    _surface: &'a WlSurface,
    _connection: &'a Connection,
}

impl<'a> Target<'a> {
    pub fn new(conn: &'a Connection, surface: &'a WlSurface, w: i32, h: i32) -> Result<Self> {
        let native = WlEglSurface::new(surface.id(), w, h)?;
        const EGL_PLATFORM_WAYLAND_KHR: egl::Enum = 0x31d8;
        // SAFETY: the platform is explicitly Wayland. Both native handles
        // come from this connection and outlive the EGL display and surface.
        let display = unsafe {
            API.get_platform_display(
                EGL_PLATFORM_WAYLAND_KHR,
                conn.backend().display_ptr().cast(),
                &[egl::ATTRIB_NONE],
            )
        }
        .context("EGL Wayland display")?;
        API.initialize(display)?;
        let mut target = Self {
            display,
            native,
            _connection: conn,
            _surface: surface,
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

    pub fn submit(
        &mut self,
        scene: &Snapshot,
        fonts: &SkiaTextRenderer,
        w: i32,
        h: i32,
        scale: f32,
    ) -> Result<()> {
        self.native.resize(w, h, 0, 0);
        let ctx = self.gpu.as_mut().unwrap();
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
        // No buffer age contract on this EGL path. Redraw the whole back buffer.
        replay(
            surface.canvas(),
            scene,
            Some(fonts),
            scale,
            &[Rect::new(0, 0, w, h)],
        )
        .map_err(anyhow::Error::msg)?;
        ctx.flush_and_submit()
            .map_err(|e| anyhow::anyhow!("Ganesh flush: {e:?}"))?;
        drop(surface);
        API.swap_buffers(self.display, self.surface.unwrap())?;
        Ok(())
    }
}

impl Drop for Target<'_> {
    fn drop(&mut self) {
        drop(self.gpu.take());
        let _ = API.make_current(self.display, None, None, None);
        if let Some(s) = self.surface.take() {
            let _ = API.destroy_surface(self.display, s);
        }
        if let Some(c) = self.context.take() {
            let _ = API.destroy_context(self.display, c);
        }
        let _ = API.terminate(self.display);
    }
}
