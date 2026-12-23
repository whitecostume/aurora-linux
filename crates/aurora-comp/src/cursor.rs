//! Software and hardware-plane cursor shapes, bitmaps, and hotspots.
//!
//! Covers default arrow, pointing hand (`Pointer`), text I-beam (`Text`), and
//! the four window resize directions so first-party and third-party surfaces
//! honour Wayland `wp_cursor_shape_v1` requests (UF4).

use super::{App, CURSOR_HEIGHT, CURSOR_WIDTH, Grab, Hit, Logical, Point, ResizeEdges};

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
    Grabbing,
    Horizontal,
    Vertical,
    NorthWestSouthEast,
    NorthEastSouthWest,
}

impl CursorShape {
    pub(super) const COUNT: usize = 8;

    pub(super) fn index(self) -> usize {
        match self {
            Self::Arrow => 0,
            Self::Pointer => 1,
            Self::Text => 2,
            Self::Grabbing => 3,
            Self::Horizontal => 4,
            Self::Vertical => 5,
            Self::NorthWestSouthEast => 6,
            Self::NorthEastSouthWest => 7,
        }
    }
}

pub(super) fn cursor_dimensions(shape: CursorShape) -> (i32, i32) {
    match shape {
        CursorShape::Arrow => (CURSOR_WIDTH, CURSOR_HEIGHT),
        CursorShape::Pointer | CursorShape::Grabbing => (24, 24),
        CursorShape::Text => (16, 24),
        CursorShape::Horizontal => (24, 20),
        CursorShape::Vertical => (20, 24),
        CursorShape::NorthWestSouthEast | CursorShape::NorthEastSouthWest => (24, 24),
    }
}

pub(super) fn cursor_hotspot(shape: CursorShape) -> Point<i32, Logical> {
    match shape {
        CursorShape::Arrow => Point::from((0, 0)),
        CursorShape::Pointer => Point::from((7, 1)),
        CursorShape::Text => Point::from((8, 12)),
        CursorShape::Grabbing => Point::from((11, 11)),
        CursorShape::Horizontal => Point::from((12, 10)),
        CursorShape::Vertical => Point::from((10, 12)),
        CursorShape::NorthWestSouthEast | CursorShape::NorthEastSouthWest => Point::from((12, 12)),
    }
}

/// A crisp cursor bitmap: white interior, dark outline, straight RGBA8888.
#[allow(clippy::type_complexity)]
pub(super) fn cursor_pixels(shape: CursorShape) -> Vec<u8> {
    const ARROW_OUTER: &[(f32, f32)] = &[
        (0.6, 0.6),
        (0.6, 18.6),
        (4.8, 14.6),
        (7.9, 21.7),
        (10.5, 20.7),
        (7.4, 13.6),
        (12.6, 13.6),
    ];
    const ARROW_INNER: &[(f32, f32)] = &[
        (2.2, 3.2),
        (2.2, 15.0),
        (5.0, 12.2),
        (8.4, 19.6),
        (8.9, 19.3),
        (5.7, 11.4),
        (10.1, 11.4),
    ];
    // Classic pointing index finger hand cursor (24x24, hotspot at index tip (7, 1)).
    const HAND_OUTER: &[(f32, f32)] = &[
        (6.0, 1.0),
        (8.5, 1.0),
        (9.5, 2.2),
        (9.5, 8.0),
        (11.5, 7.5),
        (13.0, 8.5),
        (13.0, 9.2),
        (14.8, 8.5),
        (16.2, 9.5),
        (16.2, 10.4),
        (17.8, 9.8),
        (19.2, 11.0),
        (19.2, 16.5),
        (17.2, 20.8),
        (15.2, 22.2),
        (8.4, 22.2),
        (6.0, 19.8),
        (2.6, 14.6),
        (2.0, 12.5),
        (3.4, 11.2),
        (5.4, 12.2),
        (5.4, 2.2),
    ];
    const HAND_INNER: &[(f32, f32)] = &[
        (6.9, 2.6),
        (7.8, 2.6),
        (8.1, 10.2),
        (9.8, 10.2),
        (10.6, 9.1),
        (11.6, 9.5),
        (11.7, 11.4),
        (13.2, 11.4),
        (14.1, 10.1),
        (14.9, 10.6),
        (14.9, 12.2),
        (16.4, 12.2),
        (17.2, 11.4),
        (17.7, 12.0),
        (17.7, 16.2),
        (15.9, 19.8),
        (14.5, 20.7),
        (9.1, 20.7),
        (7.2, 18.8),
        (3.9, 13.8),
        (3.6, 12.9),
        (4.1, 12.6),
        (6.8, 14.5),
    ];
    // Text I-beam cursor (16x24, hotspot at center (8, 12)).
    const IBEAM_STEM_OUT: &[(f32, f32)] = &[(6.0, 3.0), (10.0, 3.0), (10.0, 21.0), (6.0, 21.0)];
    const IBEAM_TOP_OUT: &[(f32, f32)] = &[(3.0, 1.0), (13.0, 1.0), (13.0, 5.0), (3.0, 5.0)];
    const IBEAM_BOT_OUT: &[(f32, f32)] = &[(3.0, 19.0), (13.0, 19.0), (13.0, 23.0), (3.0, 23.0)];
    const IBEAM_STEM_IN: &[(f32, f32)] = &[(7.2, 3.5), (8.8, 3.5), (8.8, 20.5), (7.2, 20.5)];
    const IBEAM_TOP_IN: &[(f32, f32)] = &[(4.2, 2.2), (11.8, 2.2), (11.8, 3.8), (4.2, 3.8)];
    const IBEAM_BOT_IN: &[(f32, f32)] = &[(4.2, 20.2), (11.8, 20.2), (11.8, 21.8), (4.2, 21.8)];

    const H_BAR: &[(f32, f32)] = &[(4.0, 8.0), (20.0, 8.0), (20.0, 12.0), (4.0, 12.0)];
    const H_LEFT: &[(f32, f32)] = &[(2.0, 10.0), (8.0, 5.0), (8.0, 15.0)];
    const H_RIGHT: &[(f32, f32)] = &[(22.0, 10.0), (16.0, 5.0), (16.0, 15.0)];
    const H_BAR_IN: &[(f32, f32)] = &[(6.0, 9.0), (18.0, 9.0), (18.0, 11.0), (6.0, 11.0)];
    const H_LEFT_IN: &[(f32, f32)] = &[(4.0, 10.0), (8.5, 6.5), (8.5, 13.5)];
    const H_RIGHT_IN: &[(f32, f32)] = &[(20.0, 10.0), (15.5, 6.5), (15.5, 13.5)];
    const V_BAR: &[(f32, f32)] = &[(8.0, 4.0), (12.0, 4.0), (12.0, 20.0), (8.0, 20.0)];
    const V_TOP: &[(f32, f32)] = &[(10.0, 2.0), (5.0, 8.0), (15.0, 8.0)];
    const V_BOTTOM: &[(f32, f32)] = &[(10.0, 22.0), (5.0, 16.0), (15.0, 16.0)];
    const V_BAR_IN: &[(f32, f32)] = &[(9.0, 6.0), (11.0, 6.0), (11.0, 18.0), (9.0, 18.0)];
    const V_TOP_IN: &[(f32, f32)] = &[(10.0, 4.0), (6.5, 8.5), (13.5, 8.5)];
    const V_BOTTOM_IN: &[(f32, f32)] = &[(10.0, 20.0), (6.5, 15.5), (13.5, 15.5)];

    // Closed grabbing hand for window move / drag gestures (UF4).
    const GRAB_OUTER: &[(f32, f32)] = &[
        (6.0, 7.0),
        (17.5, 7.0),
        (19.5, 9.5),
        (19.5, 16.5),
        (16.5, 20.5),
        (8.5, 20.5),
        (4.5, 15.5),
        (4.5, 10.5),
    ];
    const GRAB_INNER: &[(f32, f32)] = &[
        (7.5, 8.8),
        (16.2, 8.8),
        (17.7, 10.5),
        (17.7, 15.8),
        (15.5, 18.7),
        (9.3, 18.7),
        (6.3, 14.8),
        (6.3, 11.2),
    ];

    let (width, height, black, white): (i32, i32, &[&[(f32, f32)]], &[&[(f32, f32)]]) = match shape
    {
        CursorShape::Arrow => (CURSOR_WIDTH, CURSOR_HEIGHT, &[ARROW_OUTER], &[ARROW_INNER]),
        CursorShape::Pointer => (24, 24, &[HAND_OUTER], &[HAND_INNER]),
        CursorShape::Grabbing => (24, 24, &[GRAB_OUTER], &[GRAB_INNER]),
        CursorShape::Text => (
            16,
            24,
            &[IBEAM_STEM_OUT, IBEAM_TOP_OUT, IBEAM_BOT_OUT],
            &[IBEAM_STEM_IN, IBEAM_TOP_IN, IBEAM_BOT_IN],
        ),
        CursorShape::Horizontal => (
            24,
            20,
            &[H_BAR, H_LEFT, H_RIGHT],
            &[H_BAR_IN, H_LEFT_IN, H_RIGHT_IN],
        ),
        CursorShape::Vertical => (
            20,
            24,
            &[V_BAR, V_TOP, V_BOTTOM],
            &[V_BAR_IN, V_TOP_IN, V_BOTTOM_IN],
        ),
        CursorShape::NorthWestSouthEast | CursorShape::NorthEastSouthWest => {
            let direction = if shape == CursorShape::NorthWestSouthEast {
                1.0
            } else {
                -1.0
            };
            let rotate = |polygons: &[&[(f32, f32)]]| {
                polygons
                    .iter()
                    .map(|polygon| {
                        polygon
                            .iter()
                            .map(|&(x, y)| {
                                let x = (x - 12.0) * std::f32::consts::FRAC_1_SQRT_2;
                                let y = (y - 10.0) * std::f32::consts::FRAC_1_SQRT_2;
                                (12.0 + x - direction * y, 12.0 + direction * x + y)
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            };
            let black = rotate(&[H_BAR, H_LEFT, H_RIGHT]);
            let white = rotate(&[H_BAR_IN, H_LEFT_IN, H_RIGHT_IN]);
            let black = black.iter().map(Vec::as_slice).collect::<Vec<_>>();
            let white = white.iter().map(Vec::as_slice).collect::<Vec<_>>();
            return cursor_bitmap(24, 24, &black, &white);
        }
    };
    cursor_bitmap(width, height, black, white)
}

fn cursor_bitmap(
    width: i32,
    height: i32,
    black: &[&[(f32, f32)]],
    white: &[&[(f32, f32)]],
) -> Vec<u8> {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let mut black_hits = 0;
            let mut white_hits = 0;
            for sy in 0..2 {
                for sx in 0..2 {
                    let px = x as f32 + 0.25 + sx as f32 * 0.5;
                    let py = y as f32 + 0.25 + sy as f32 * 0.5;
                    if black
                        .iter()
                        .any(|polygon| point_in_polygon(polygon, px, py))
                    {
                        black_hits += 1;
                    }
                    if white
                        .iter()
                        .any(|polygon| point_in_polygon(polygon, px, py))
                    {
                        white_hits += 1;
                    }
                }
            }
            if black_hits == 0 {
                continue;
            }
            let index = ((y * width + x) * 4) as usize;
            let color = if white_hits >= 2 {
                [255, 255, 255, 255]
            } else {
                [10, 12, 16, 255]
            };
            pixels[index..index + 4].copy_from_slice(&color);
        }
    }
    pixels
}

fn point_in_polygon(polygon: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut inside = false;
    let mut previous = polygon.len() - 1;
    for current in 0..polygon.len() {
        let (xi, yi) = polygon[current];
        let (xj, yj) = polygon[previous];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        previous = current;
    }
    inside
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
            CursorShape::Grabbing,
            CursorShape::Horizontal,
            CursorShape::Vertical,
            CursorShape::NorthWestSouthEast,
            CursorShape::NorthEastSouthWest,
        ];
        assert_eq!(shapes.len(), CursorShape::COUNT);
        let mut rendered = Vec::new();
        for shape in shapes {
            let (w, h) = cursor_dimensions(shape);
            let hot = cursor_hotspot(shape);
            assert!(hot.x >= 0 && hot.x < w && hot.y >= 0 && hot.y < h);
            let px = cursor_pixels(shape);
            assert_eq!(px.len(), (w * h * 4) as usize);
            let white = px
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] == 255 && p[0] == 255)
                .count();
            let dark = px
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] == 255 && p[0] < 32)
                .count();
            assert!(
                white > 10 && dark > 10,
                "cursor {shape:?} missing fill/outline"
            );
            rendered.push(px);
        }
        assert_ne!(rendered[0], rendered[1], "Arrow and Pointer must differ");
        assert_ne!(rendered[1], rendered[2], "Pointer and Text must differ");
    }
}
