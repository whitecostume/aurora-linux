//! Retained multi-slot CPU `wl_shm` presenter with exact partial-damage repair,
//! `damage_buffer` submission, resize/scale invalidation and idle commit skip.

use crate::{Rect, Snapshot, raster::RasterTarget, scale::physical_size};

/// Outcome of presenting one snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentReport {
    /// Whether a buffer was actually attached and committed. `false` means the
    /// scene was identical to the last presented frame (zero duplicate commit).
    pub presented: bool,
    /// Physical rectangles repainted into the chosen back-buffer slot.
    pub repair_rects: Vec<Rect>,
    /// Physical rectangles reported to `wl_surface.damage_buffer`.
    pub damage_rects: Vec<Rect>,
    /// True when buffer resize, scale switch, or first use forced a full paint.
    pub full_repaint: bool,
    pub width: i32,
    pub height: i32,
    pub scale_120: u32,
}

/// Pure-CPU triple-buffered ring for deterministic testing of slot-age partial
/// redraws, scale switches and pixel equivalence without a live Wayland socket.
pub struct ShmRing {
    slots: Vec<CpuSlot>,
    next_slot: usize,
    front: Option<(Snapshot, i32, i32, u32)>,
}

struct CpuSlot {
    pixels: Vec<u8>,
    width: i32,
    height: i32,
    scale_120: u32,
    content: Option<Snapshot>,
}

impl ShmRing {
    pub fn new(slot_count: usize) -> Self {
        let count = slot_count.max(1);
        Self {
            slots: (0..count)
                .map(|_| CpuSlot {
                    pixels: Vec::new(),
                    width: 0,
                    height: 0,
                    scale_120: 0,
                    content: None,
                })
                .collect(),
            next_slot: 0,
            front: None,
        }
    }

    pub fn invalidate(&mut self) {
        for slot in &mut self.slots {
            slot.content = None;
        }
        self.front = None;
    }

    /// Paint `scene` into the next ring slot, repairing only what changed since
    /// that slot was last used, and returning both repair and surface damage.
    pub fn paint(
        &mut self,
        scene: &Snapshot,
        fonts: Option<&aurora_text::TextRenderer>,
        logical_w: i32,
        logical_h: i32,
        scale_120: u32,
    ) -> Result<(PresentReport, &[u8]), &'static str> {
        let (width, height) = physical_size(logical_w, logical_h, scale_120);
        if let Some((prev, pw, ph, ps)) = &self.front
            && *pw == width
            && *ph == height
            && *ps == scale_120
            && scene.damage_since(prev).is_empty()
        {
            let last = (self.next_slot + self.slots.len() - 1) % self.slots.len();
            return Ok((
                PresentReport {
                    presented: false,
                    repair_rects: Vec::new(),
                    damage_rects: Vec::new(),
                    full_repaint: false,
                    width,
                    height,
                    scale_120,
                },
                &self.slots[last].pixels,
            ));
        }

        let idx = self.next_slot % self.slots.len();
        self.next_slot = (idx + 1) % self.slots.len();
        let slot = &mut self.slots[idx];
        let stride = width as usize * 4;
        let needed = stride * height as usize;
        if slot.width != width || slot.height != height || slot.scale_120 != scale_120 {
            slot.pixels.resize(needed, 0);
            slot.pixels.fill(0);
            slot.width = width;
            slot.height = height;
            slot.scale_120 = scale_120;
            slot.content = None;
        }
        let full_repaint = slot.content.is_none();
        let mut target = RasterTarget {
            pixels: &mut slot.pixels,
            width,
            height,
            stride,
            scale_120,
        };
        let repair_rects = target.paint_with_text(scene, slot.content.as_ref(), fonts)?;
        let prev_front = self
            .front
            .as_ref()
            .filter(|(_, pw, ph, ps)| *pw == width && *ph == height && *ps == scale_120)
            .map(|(s, _, _, _)| s);
        let damage_rects = target.damage(scene, prev_front);
        slot.content = Some(scene.clone());
        self.front = Some((scene.clone(), width, height, scale_120));
        Ok((
            PresentReport {
                presented: true,
                repair_rects,
                damage_rects,
                full_repaint,
                width,
                height,
                scale_120,
            },
            &slot.pixels,
        ))
    }
}

#[cfg(feature = "wayland")]
mod wayland_shm {
    use super::*;
    use anyhow::{Context, Result};
    use smithay_client_toolkit::shm::{
        Shm,
        slot::{Buffer, SlotPool},
    };
    use wayland_client::protocol::{wl_shm::Format, wl_surface::WlSurface};

    struct ShmSlot {
        buffer: Buffer,
        width: i32,
        height: i32,
        scale_120: u32,
        content: Option<Snapshot>,
    }

    /// Wayland `wl_shm` presenter backed by a 3-slot `SlotPool`.
    ///
    /// Tracks the snapshot last painted into each individual slot so reusing an
    /// older buffer repairs only the delta since *that* slot's snapshot while
    /// submitting exact `damage_buffer` rectangles relative to the last commit.
    pub struct ShmPresenter {
        pool: SlotPool,
        slots: Vec<ShmSlot>,
        front: Option<(Snapshot, i32, i32, u32)>,
        max_slots: usize,
    }

    impl ShmPresenter {
        pub fn new(initial_bytes: usize, shm: &Shm) -> Result<Self> {
            let pool =
                SlotPool::new(initial_bytes.max(4096), shm).context("creating scene SlotPool")?;
            Ok(Self {
                pool,
                slots: Vec::new(),
                front: None,
                max_slots: 3,
            })
        }

        pub fn invalidate(&mut self) {
            for slot in &mut self.slots {
                slot.content = None;
            }
            self.front = None;
        }

        /// Present `scene` onto `surface` at `(logical_w, logical_h)` and
        /// `scale_120`, attaching and committing only when pixels changed.
        pub fn present(
            &mut self,
            surface: &WlSurface,
            scene: &Snapshot,
            fonts: Option<&aurora_text::TextRenderer>,
            logical_w: i32,
            logical_h: i32,
            scale_120: u32,
        ) -> Result<PresentReport> {
            self.present_with_post(
                surface,
                scene,
                fonts,
                logical_w,
                logical_h,
                scale_120,
                false,
                |_, _, _| {},
            )
        }

        /// Present `scene`, optionally running a post-process pass on the SHM
        /// pixel buffer (e.g. interactive press-shrink feedback). When
        /// `force_full` is true (during an active post-effect), idle skip is
        /// bypassed and the slot's cached snapshot is invalidated after commit
        /// so the next clean frame repairs it without ghosting.
        #[allow(clippy::too_many_arguments)]
        pub fn present_with_post<F>(
            &mut self,
            surface: &WlSurface,
            scene: &Snapshot,
            fonts: Option<&aurora_text::TextRenderer>,
            logical_w: i32,
            logical_h: i32,
            scale_120: u32,
            force_full: bool,
            post: F,
        ) -> Result<PresentReport>
        where
            F: FnOnce(&mut [u8], i32, i32),
        {
            let (width, height) = physical_size(logical_w, logical_h, scale_120);
            if !force_full
                && let Some((prev, pw, ph, ps)) = &self.front
                && *pw == width
                && *ph == height
                && *ps == scale_120
                && scene.damage_since(prev).is_empty()
            {
                return Ok(PresentReport {
                    presented: false,
                    repair_rects: Vec::new(),
                    damage_rects: Vec::new(),
                    full_repaint: false,
                    width,
                    height,
                    scale_120,
                });
            }

            // Drop buffers from an older size/scale so pool slots stay compact.
            self.slots
                .retain(|s| s.width == width && s.height == height && s.scale_120 == scale_120);

            let slot_idx = self
                .slots
                .iter()
                .position(|s| self.pool.canvas(&s.buffer).is_some());
            let idx = if let Some(idx) = slot_idx {
                idx
            } else {
                if self.slots.len() >= self.max_slots {
                    self.slots.remove(0);
                }
                let (buffer, _) = self
                    .pool
                    .create_buffer(width, height, width * 4, Format::Argb8888)
                    .context("allocating scene shm slot")?;
                self.slots.push(ShmSlot {
                    buffer,
                    width,
                    height,
                    scale_120,
                    content: None,
                });
                self.slots.len() - 1
            };

            let slot = &mut self.slots[idx];
            if force_full {
                slot.content = None;
            }
            let full_repaint = slot.content.is_none();
            let pixels = self
                .pool
                .canvas(&slot.buffer)
                .context("scene shm slot unexpectedly busy")?;
            let stride = width as usize * 4;
            let mut target = RasterTarget {
                pixels,
                width,
                height,
                stride,
                scale_120,
            };
            let repair_rects = target
                .paint_with_text(scene, slot.content.as_ref(), fonts)
                .map_err(anyhow::Error::msg)?;
            let prev_front = (!force_full)
                .then(|| {
                    self.front
                        .as_ref()
                        .filter(|(_, pw, ph, ps)| *pw == width && *ph == height && *ps == scale_120)
                        .map(|(s, _, _, _)| s)
                })
                .flatten();
            let damage_rects = target.damage(scene, prev_front);
            post(target.pixels, width, height);

            for rect in &damage_rects {
                surface.damage_buffer(rect.left, rect.top, rect.width(), rect.height());
            }
            slot.buffer
                .attach_to(surface)
                .context("attaching scene shm buffer")?;
            surface.commit();

            slot.content = (!force_full).then(|| scene.clone());
            self.front = (!force_full).then(|| (scene.clone(), width, height, scale_120));
            Ok(PresentReport {
                presented: true,
                repair_rects,
                damage_rects,
                full_repaint,
                width,
                height,
                scale_120,
            })
        }
    }
}

#[cfg(feature = "wayland")]
pub use wayland_shm::ShmPresenter;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fill, Node, Scene};
    use aurora_common::{settings::Settings, theme::Theme};

    #[test]
    fn triple_buffered_partial_redraw_matches_full_and_handles_scale_switch() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(0, Rect::xywh(0, 0, 120, 80));
        root.fill = Some(Fill::Surface);
        let mut badge = Node::new(1, Rect::xywh(4, 10, 20, 20));
        badge.fill = Some(Fill::Accent);
        root.children.push(badge);
        let mut scene = Scene::new(root, theme);
        let mut ring = ShmRing::new(3);

        for scale_120 in [120, 150, 180, 240] {
            for step in 0..6 {
                let x = 4 + step * 14;
                scene
                    .edit(&[0], |n| n.bounds = Rect::xywh(x, 10, 20, 20))
                    .unwrap();
                let snap = scene.snapshot();
                let (report, pixels) = ring.paint(&snap, None, 120, 80, scale_120).unwrap();
                assert!(report.presented);
                if step == 0 {
                    assert!(report.full_repaint);
                } else if step >= 3 {
                    assert!(!report.full_repaint);
                    assert!(report.damage_rects.iter().all(|r| r.width() < report.width));
                }
                let mut expected = vec![0u8; (report.width * report.height * 4) as usize];
                RasterTarget {
                    pixels: &mut expected,
                    width: report.width,
                    height: report.height,
                    stride: report.width as usize * 4,
                    scale_120,
                }
                .paint(&snap, None)
                .unwrap();
                assert_eq!(
                    pixels,
                    expected.as_slice(),
                    "mismatch at scale {scale_120} step {step}"
                );
            }
            // Identical stationary submission produces zero commit.
            let snap = scene.snapshot();
            let (idle, _) = ring.paint(&snap, None, 120, 80, scale_120).unwrap();
            assert!(!idle.presented);
            assert!(idle.damage_rects.is_empty());
        }
    }
}
