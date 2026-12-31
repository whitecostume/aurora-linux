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
            let variance = step * step * moment / sum + (step * step - 1.) / 12. + step * step / 6.;
            assert!((variance.sqrt() / sigma - 1.).abs() < 0.01, "{sigma}");
        }
    }
}
