//! Software and hardware-plane cursor shapes, bitmaps, and hotspots.
//!
//! Covers default arrow, pointing hand (`Pointer`), text I-beam (`Text`), and
//! the four window resize directions so first-party and third-party surfaces
//! honour Wayland `wp_cursor_shape_v1` requests (UF4).

use super::{App, Grab, Hit, Logical, Point, ResizeEdges};

impl App {
    /// True when the pointer is over a client surface (layer, popup, or window
    /// content) where the client owns the cursor shape/image/hidden state.
    pub(super) fn client_owns_cursor(&self) -> bool {
        if !self.pointer_visible || self.overview || self.locked || self.grab.is_some() {
            return false;
        }
        if self.layer_hit(self.pointer_location).is_some()
            || self.x11_popup_hit_test(self.pointer_location).is_some()
            || self.xdg_popup_hit(self.pointer_location).is_some()
        {
            return true;
        }
        if let Some(index) = self.x11_hit_test(self.pointer_location) {
            return self
                .x11_resize_edges(index, self.pointer_location)
                .is_none();
        }
        matches!(
            self.hit_test(self.pointer_location),
            Some((_, Hit::Content))
        )
    }

    pub(super) fn client_cursor_hidden(&self) -> bool {
        self.client_owns_cursor() && self.timing.cursor_hidden()
    }

    pub(super) fn client_cursor_surface(&self) -> Option<(super::WlSurface, Point<i32, Logical>)> {
        self.client_owns_cursor()
            .then(|| self.timing.cursor_surface())
            .flatten()
    }

    pub(super) fn current_cursor_shape(&self) -> CursorShape {
        if !self.pointer_visible || self.overview || self.locked {
            return CursorShape::Arrow;
        }
        if let Some(Grab::Resize { edges, .. }) = &self.grab {
            return resize_cursor(*edges);
        }
        if matches!(&self.grab, Some(Grab::Move { .. })) {
            return CursorShape::Grabbing;
        }
        if self.layer_hit(self.pointer_location).is_some()
            || self.x11_popup_hit_test(self.pointer_location).is_some()
            || self.xdg_popup_hit(self.pointer_location).is_some()
        {
            return self.timing.cursor_shape();
        }
        if let Some(index) = self.x11_hit_test(self.pointer_location) {
            return self
                .x11_resize_edges(index, self.pointer_location)
                .map_or_else(|| self.timing.cursor_shape(), resize_cursor);
        }
        match self.hit_test(self.pointer_location) {
            Some((_, Hit::Resize(edges))) => resize_cursor(edges),
            Some((_, Hit::Content)) => self.timing.cursor_shape(),
            _ => CursorShape::Arrow,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CursorShape {
    Arrow,
    Pointer,
    Text,
    Grab,
    Grabbing,
    Horizontal,
    Vertical,
    NorthWestSouthEast,
    NorthEastSouthWest,
}

impl CursorShape {
    pub(super) const COUNT: usize = 9;
    pub(super) const SLOTS: usize = Self::COUNT * 3;

    // Choose the smallest source that need not be upsampled. The cache key
    // includes density because different connectors can share one renderer.
    pub(super) fn slot(self, scale: f64) -> usize {
        self as usize * 3 + usize::from(scale > 1.) + usize::from(scale > 1.5)
    }
}

pub(super) const CURSOR_SIZE: i32 = 24;

pub(super) fn cursor_hotspot(shape: CursorShape) -> Point<i32, Logical> {
    match shape {
        CursorShape::Arrow => (4, 2),
        CursorShape::Pointer => (8, 2),
        _ => (12, 12),
    }
    .into()
}

pub(super) fn cursor_pixels(shape: CursorShape, scale: f64) -> Vec<u8> {
    macro_rules! png {
        ($name:literal, $size:literal) => {
            include_bytes!(concat!(
                "../../../resources/assets/cursors/",
                $name,
                "-",
                $size,
                ".png"
            ))
            .as_slice()
        };
    }
    macro_rules! variants {
        ($name:literal) => {
            [png!($name, "24"), png!($name, "36"), png!($name, "48")]
        };
    }
    let sources = match shape {
        CursorShape::Arrow => variants!("arrow"),
        CursorShape::Pointer => variants!("pointer"),
        CursorShape::Text => variants!("text"),
        CursorShape::Grab => variants!("grab"),
        CursorShape::Grabbing => variants!("grabbing"),
        CursorShape::Horizontal => variants!("horizontal"),
        CursorShape::Vertical => variants!("vertical"),
        CursorShape::NorthWestSouthEast => variants!("nwse"),
        CursorShape::NorthEastSouthWest => variants!("nesw"),
    };
    let mut pixels = image::load_from_memory(sources[shape.slot(scale) % 3])
        .expect("embedded Studio cursor PNG")
        .into_rgba8()
        .into_raw();
    // GLES blends premultiplied alpha, including the translucent finger edges.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        for c in &mut pixel[..3] {
            *c = ((u16::from(*c) * alpha + 127) / 255) as u8;
        }
    }
    pixels
}

pub(super) fn resize_cursor(edges: ResizeEdges) -> CursorShape {
    if edges.top && edges.left || edges.bottom && edges.right {
        CursorShape::NorthWestSouthEast
    } else if edges.top && edges.right || edges.bottom && edges.left {
        CursorShape::NorthEastSouthWest
    } else if edges.left || edges.right {
        CursorShape::Horizontal
    } else {
        CursorShape::Vertical
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cursor_shape_has_valid_dimensions_hotspot_and_distinct_pixels() {
        let shapes = [
            CursorShape::Arrow,
            CursorShape::Pointer,
            CursorShape::Text,
            CursorShape::Grab,
            CursorShape::Grabbing,
            CursorShape::Horizontal,
            CursorShape::Vertical,
            CursorShape::NorthWestSouthEast,
            CursorShape::NorthEastSouthWest,
        ];
        assert_eq!(shapes.len(), CursorShape::COUNT);
        let mut rendered = Vec::new();
        for shape in shapes {
            let (w, h) = (CURSOR_SIZE, CURSOR_SIZE);
            let hot = cursor_hotspot(shape);
            assert!(hot.x >= 0 && hot.x < w && hot.y >= 0 && hot.y < h);
            for (scale, size) in [(1., 24), (1.25, 36), (1.5, 36), (2., 48)] {
                let data = cursor_pixels(shape, scale);
                assert_eq!(data.len(), size * size * 4);
                assert!(
                    data.as_chunks::<4>()
                        .0
                        .iter()
                        .any(|p| p[3] > 200 && p[0] > 180),
                    "{shape:?}"
                );
                assert!(
                    data.as_chunks::<4>()
                        .0
                        .iter()
                        .any(|p| p[3] > 150 && p[0] < 90),
                    "{shape:?}"
                );
            }
            let px = cursor_pixels(shape, 1.);
            assert!(!rendered.contains(&px));
            rendered.push(px);
        }
        assert_ne!(rendered[0], rendered[1], "Arrow and Pointer must differ");
        assert_ne!(rendered[1], rendered[2], "Pointer and Text must differ");
    }
}
