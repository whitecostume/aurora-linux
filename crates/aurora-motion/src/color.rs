//! Perceptually uniform Oklab colour conversion and critically damped colour
//! springs (`ColorSpring`).
//!
//! Interpolating UI colours in sRGB mixes dark/accent states through muddy grey
//! midpoints. Oklab keeps perceptual lightness and chroma coherent across both
//! dark and light themes, while enforcing critical damping (`zeta >= 1.0`) so
//! colours never overshoot or flash.

use crate::{Spring, SpringConfig};

/// A straight-alpha colour in Björn Ottosson's Oklab perceptual space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oklab {
    pub l: f32,
    pub a: f32,
    pub b: f32,
    pub alpha: f32,
}

impl Oklab {
    pub const fn new(l: f32, a: f32, b: f32, alpha: f32) -> Self {
        Self { l, a, b, alpha }
    }

    /// Convert an sRGB `[r, g, b, a]` byte colour to Oklab.
    pub fn from_srgba(rgba: [u8; 4]) -> Self {
        let lr = srgb_to_linear(rgba[0] as f32 / 255.0);
        let lg = srgb_to_linear(rgba[1] as f32 / 255.0);
        let lb = srgb_to_linear(rgba[2] as f32 / 255.0);

        let l_ = (0.412_221_46 * lr + 0.536_332_55 * lg + 0.051_445_995 * lb).cbrt();
        let m_ = (0.211_903_5 * lr + 0.680_699_5 * lg + 0.107_396_96 * lb).cbrt();
        let s_ = (0.088_302_46 * lr + 0.281_718_84 * lg + 0.629_978_7 * lb).cbrt();

        Self {
            l: 0.210_454_26 * l_ + 0.793_617_8 * m_ - 0.004_072_047 * s_,
            a: 1.977_998_5 * l_ - 2.428_592_2 * m_ + 0.450_593_7 * s_,
            b: 0.025_904_037 * l_ + 0.782_771_77 * m_ - 0.808_675_77 * s_,
            alpha: rgba[3] as f32 / 255.0,
        }
    }

    /// Convert back to clamped sRGB `[r, g, b, a]` bytes.
    pub fn to_srgba(self) -> [u8; 4] {
        let l_ = self.l + 0.396_337_78 * self.a + 0.215_803_76 * self.b;
        let m_ = self.l - 0.105_561_346 * self.a - 0.063_854_17 * self.b;
        let s_ = self.l - 0.089_484_18 * self.a - 1.291_485_5 * self.b;

        let l = l_ * l_ * l_;
        let m = m_ * m_ * m_;
        let s = s_ * s_ * s_;

        let r = 4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s;
        let g = -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s;
        let b = -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s;

        [
            (linear_to_srgb(r) * 255.0).round().clamp(0.0, 255.0) as u8,
            (linear_to_srgb(g) * 255.0).round().clamp(0.0, 255.0) as u8,
            (linear_to_srgb(b) * 255.0).round().clamp(0.0, 255.0) as u8,
            (self.alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
        ]
    }
}

/// Interpolate two sRGB colours in Oklab space (`t` clamped to `0.0..=1.0`).
///
/// When one endpoint is fully transparent (`alpha == 0`), inherit the opaque
/// endpoint's chromaticity so fading from `[0, 0, 0, 0]` to a highlight colour
/// does not darken through black.
pub fn lerp_oklab(from: [u8; 4], to: [u8; 4], t: f32) -> [u8; 4] {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return from;
    }
    if t >= 1.0 {
        return to;
    }
    let (a, b) = aligned_endpoints(from, to);
    Oklab {
        l: a.l + (b.l - a.l) * t,
        a: a.a + (b.a - a.a) * t,
        b: a.b + (b.b - a.b) * t,
        alpha: a.alpha + (b.alpha - a.alpha) * t,
    }
    .to_srgba()
}

fn aligned_endpoints(from: [u8; 4], to: [u8; 4]) -> (Oklab, Oklab) {
    let mut a = Oklab::from_srgba(from);
    let mut b = Oklab::from_srgba(to);
    if from[3] == 0 && to[3] > 0 {
        a.l = b.l;
        a.a = b.a;
        a.b = b.b;
    } else if to[3] == 0 && from[3] > 0 {
        b.l = a.l;
        b.a = a.a;
        b.b = a.b;
    }
    (a, b)
}

fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Tighter epsilon for normalised `0..1` colour channels so springs do not
/// prematurely snap several byte steps away from the target.
const COLOR_SCALE: f32 = 100.0;

/// Four-channel Oklab colour spring with enforced critical damping (`zeta >= 1`).
#[derive(Clone, Copy, Debug)]
pub struct ColorSpring {
    l: Spring,
    a: Spring,
    b: Spring,
    alpha: Spring,
    target_rgba: [u8; 4],
}

impl ColorSpring {
    pub fn new(config: SpringConfig, initial: [u8; 4]) -> Self {
        let cfg = config.critically_damped();
        let lab = Oklab::from_srgba(initial);
        Self {
            l: Spring::new(cfg, lab.l * COLOR_SCALE),
            a: Spring::new(cfg, lab.a * COLOR_SCALE),
            b: Spring::new(cfg, lab.b * COLOR_SCALE),
            alpha: Spring::new(cfg, lab.alpha * COLOR_SCALE),
            target_rgba: initial,
        }
    }

    pub fn config(&self) -> SpringConfig {
        self.l.config()
    }

    pub fn set_config(&mut self, config: SpringConfig) {
        let cfg = config.critically_damped();
        self.l.set_config(cfg);
        self.a.set_config(cfg);
        self.b.set_config(cfg);
        self.alpha.set_config(cfg);
    }

    pub fn target(&self) -> [u8; 4] {
        self.target_rgba
    }

    pub fn color(&self) -> [u8; 4] {
        if self.is_settled() {
            return self.target_rgba;
        }
        Oklab {
            l: self.l.position() / COLOR_SCALE,
            a: self.a.position() / COLOR_SCALE,
            b: self.b.position() / COLOR_SCALE,
            alpha: self.alpha.position() / COLOR_SCALE,
        }
        .to_srgba()
    }

    pub fn set_target(&mut self, target: [u8; 4]) {
        if target == self.target_rgba {
            return;
        }
        let current_rgba = self.color();
        let (aligned_cur, aligned_tgt) = aligned_endpoints(current_rgba, target);
        // When emerging from full transparency, snap chromaticity to the target
        // so only alpha animates cleanly without a dark halo.
        if current_rgba[3] == 0 && target[3] > 0 {
            self.l.snap_to(aligned_cur.l * COLOR_SCALE);
            self.a.snap_to(aligned_cur.a * COLOR_SCALE);
            self.b.snap_to(aligned_cur.b * COLOR_SCALE);
        }
        self.target_rgba = target;
        self.l.set_target(aligned_tgt.l * COLOR_SCALE);
        self.a.set_target(aligned_tgt.a * COLOR_SCALE);
        self.b.set_target(aligned_tgt.b * COLOR_SCALE);
        self.alpha.set_target(aligned_tgt.alpha * COLOR_SCALE);
    }

    pub fn snap_to(&mut self, color: [u8; 4]) {
        let lab = Oklab::from_srgba(color);
        self.target_rgba = color;
        self.l.snap_to(lab.l * COLOR_SCALE);
        self.a.snap_to(lab.a * COLOR_SCALE);
        self.b.snap_to(lab.b * COLOR_SCALE);
        self.alpha.snap_to(lab.alpha * COLOR_SCALE);
    }

    pub fn is_settled(&self) -> bool {
        self.l.is_settled() && self.a.is_settled() && self.b.is_settled() && self.alpha.is_settled()
    }

    pub fn step(&mut self, dt: f32) -> [u8; 4] {
        self.l.step(dt);
        self.a.step(dt);
        self.b.step(dt);
        self.alpha.step(dt);
        self.color()
    }
}
