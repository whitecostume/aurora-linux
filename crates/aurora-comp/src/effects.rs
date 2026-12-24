//! Studio CSS effects shared by immediate rendering and the DRM plane stack.
use super::*;

// prototype.html --shadow-win: 34 - 18 + 3 * (76 / 2) below the dark frame.
pub(super) const SHADOW_MARGIN: i32 = 130;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shadow {
    offset: (f32, f32),
    blur: f32,
    spread: f32,
    color: (f32, f32, f32, f32),
    ring: (f32, f32, f32, f32),
}

impl Shadow {
    pub fn window(dark: bool) -> Self {
        if dark {
            Self {
                offset: (0., 34.),
                blur: 76.,
                spread: -18.,
                color: (0., 0., 0., 0.78),
                ring: (1., 1., 1., 0.045),
            }
        } else {
            Self {
                offset: (0., 28.),
                blur: 56.,
                spread: -24.,
                color: (8. / 255., 48. / 255., 34. / 255., 0.32),
                ring: (11. / 255., 26. / 255., 22. / 255., 0.07),
            }
        }
    }

    pub fn uniforms(
        self,
        size: Size<i32, Physical>,
        radius: f32,
        scale: f64,
        margin: i32,
    ) -> Vec<Uniform<'static>> {
        let s = scale as f32;
        vec![
            Uniform::new("size", (size.w as f32, size.h as f32)),
            Uniform::new("radius", radius * s),
            Uniform::new("inset", margin as f32 * s),
            Uniform::new("sigma", self.blur * 0.5 * s),
            Uniform::new("offset", (self.offset.0 * s, self.offset.1 * s)),
            Uniform::new("spread", self.spread * s),
            Uniform::new("shadow_color", self.color),
            Uniform::new("ring_color", self.ring),
            Uniform::new("pixel", s),
        ]
    }
}

// The negative spread consumes the frame corner radius. The integral of
// the remaining rectangle factors into CDF differences. Both CSS layers
// are knocked out inside the original rounded frame, including under glass.
pub(super) const WINDOW_SHADOW_SHADER: &str = r#"
#version 100
//_DEFINES_
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
uniform sampler2D tex;
uniform float alpha;
uniform vec2 size;
uniform float radius, inset, sigma, spread, pixel;
uniform vec2 offset;
uniform vec4 shadow_color, ring_color;
varying vec2 v_coords;

// Symmetric normal CDF approximation. Clamp the tails on mediump GPUs.
vec2 cdf(vec2 x) {
    vec2 z = min(abs(x), vec2(6.0));
    vec2 t = 1.0 / (1.0 + 0.2316419 * z);
    vec2 tail = 0.39894228 * exp(-0.5 * z*z) * t *
        (0.31938153 + t * (-0.35656378 + t * (1.78147794 + t * (-1.82125598 + t * 1.33027443))));
    return mix(tail, 1.0 - tail, step(vec2(0.0), x));
}
void main() {
    vec2 p = (v_coords - 0.5) * size;
    vec2 half_box = max(size * 0.5 - inset, vec2(0.0));
    float r = min(radius, min(half_box.x, half_box.y));
    vec2 q = abs(p) - half_box + r;
    float d = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
    if (d <= -0.5) {
        gl_FragColor = vec4(0.0);
        return;
    }
    vec2 b = max(half_box + spread, vec2(0.0));
    vec2 a = abs(p - offset);
    vec2 area = cdf((b - a) / sigma) - cdf((-b - a) / sigma);
    float shade = area.x * area.y * shadow_color.a;
    float line = clamp(pixel + 0.5 - d, 0.0, 1.0) * ring_color.a * (1.0 - shade);
    gl_FragColor = vec4(shadow_color.rgb * shade + ring_color.rgb * line, shade + line)
        * (clamp(d + 0.5, 0.0, 1.0) * alpha * texture2D(tex, v_coords).a);
}
"#;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Filter {
    pub sigma: f32,
    pub saturation: f32,
}

impl Filter {
    // prototype.html .c-topbar, .dock, .launcher, .drawer, .cal,
    // .clip, .switcher, .menu, .modal, .toast, .app-menu and .osd.
    // The acrylic protocol radius is a corner radius, independent of blur.
    pub fn for_layer(name: &str, scale: f64) -> Self {
        let (blur, saturation) = match name {
            "aurora-ribbon" | "aurora-ribbon-secondary" => (22., 1.5),
            "aurora-dock" => (30., 1.65),
            "aurora-dock-window-list" => (30., 1.),
            "aurora-app-expose" => (28., 1.),
            "aurora-launcher" => (36., 1.4),
            "aurora-smart-centre" => (46., 1.6),
            "aurora-calendar" | "aurora-clipboard" | "aurora-switcher" => (40., 1.),
            "aurora-ai-modal" => (10., 1.),
            "aurora-session-menu" => (34., 1.),
            "aurora-toast" => (36., 1.6),
            _ => (30., 1.),
        };
        Self {
            sigma: blur * scale as f32,
            saturation,
        }
    }
    pub fn guard(self) -> i32 {
        (self.sigma * 3.5).ceil() as i32
    }
}

// Keep the working sigma at 1.5–3 texels. Box reduction adds variance
// (step² - 1)/12, linear reconstruction step²/6, in source pixels.
pub(super) fn levels(sigma: f32) -> u32 {
    (sigma / 3.).log2().ceil().clamp(0., 8.) as u32
}
pub(super) fn kernel_sigma(sigma: f32, step: f32) -> f32 {
    (sigma * sigma - (3. * step * step - 1.) / 12.)
        .max(0.25)
        .sqrt()
        / step
}

pub(super) const BLUR_SHADER: &str = r#"
#version 100
//_DEFINES_
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
uniform sampler2D tex;
uniform vec2 texel;
uniform float decay;
varying vec2 v_coords;
void main() {
    if (decay == 0.0) {
        vec2 diag = vec2(texel.x, -texel.y);
        gl_FragColor = 0.25 * (texture2D(tex,v_coords-texel) + texture2D(tex,v_coords+texel)
            + texture2D(tex,v_coords-diag) + texture2D(tex,v_coords+diag));
        return;
    }
    // Gaussian recurrence w(i+1)/w(i) = decay^(2i+1). Combine adjacent
    // samples in a single bilinear fetch and normalise for constant colours.
    vec4 sum = texture2D(tex, v_coords);
    float total = 1.0;
    float weight = 1.0;
    float ratio = decay;
    for (int i = 1; i <= 9; i += 2) {
        float first = weight * ratio;
        ratio *= decay * decay;
        weight = first * ratio;
        ratio *= decay * decay;
        float pair = first + weight;
        vec2 delta = texel * (float(i) + weight / max(pair, 0.0001));
        sum += pair * (texture2D(tex,v_coords-delta) + texture2D(tex,v_coords+delta));
        total += 2.0 * pair;
    }
    gl_FragColor = sum / total;
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_damage_contains_three_sigma_and_outline() {
        for (dark, extent) in [(true, 130.), (false, 88.)] {
            let shadow = Shadow::window(dark);
            let reach = shadow.offset.0.abs().max(shadow.offset.1.abs())
                + shadow.spread
                + 3. * shadow.blur / 2.;
            assert_eq!(reach, extent);
            assert!(reach.max(1.) <= SHADOW_MARGIN as f32);
        }
    }

    #[test]
    fn css_backdrop_scales_sigma_but_not_saturation() {
        for (name, radius, saturation) in [
            ("aurora-ribbon", 22., 1.5),
            ("aurora-dock", 30., 1.65),
            ("aurora-launcher", 36., 1.4),
            ("aurora-smart-centre", 46., 1.6),
            ("aurora-calendar", 40., 1.),
            ("aurora-ai-modal", 10., 1.),
            ("aurora-session-menu", 34., 1.),
            ("aurora-toast", 36., 1.6),
        ] {
            for scale in [1., 1.25, 1.5, 2.] {
                let filter = Filter::for_layer(name, scale);
                assert_eq!(filter.sigma, radius * scale as f32);
                assert_eq!(filter.saturation, saturation);
                assert_eq!(filter.guard(), (3.5 * radius * scale as f32).ceil() as i32);
            }
        }
    }

    #[test]
    fn truncated_gaussian_recovers_css_sigma_after_resampling() {
        for radius in [3., 5., 8., 22., 30., 34., 36., 40., 46.] {
            for scale in [1., 1.25, 1.5, 2.] {
                let sigma = radius * scale;
                let step = (1 << levels(sigma)) as f32;
                let kernel = kernel_sigma(sigma, step);
                // Five bilinear pairs on each side in BLUR_SHADER.
                let mut sum = 1.;
                let mut moment = 0.;
                for i in 1..=10 {
                    let x2 = (i * i) as f32;
                    let w = 2. * (-0.5 * x2 / (kernel * kernel)).exp();
                    sum += w;
                    moment += w * x2;
                }
                let variance =
                    step * step * moment / sum + (step * step - 1.) / 12. + step * step / 6.;
                assert!((variance.sqrt() / sigma - 1.).abs() < 0.01, "{sigma}");
            }
        }
    }
}
