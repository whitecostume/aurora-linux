use super::AxisSource;

/// Winit may report only v120. Older clients still need the logical delta.
/// Preserve sub-unit travel independently on each high-resolution wheel axis.
pub(super) fn scale(
    source: AxisSource,
    amount: Option<f64>,
    v120: Option<f64>,
    speed: f64,
    remainder: &mut f64,
) -> (f64, i32) {
    let amount = amount.unwrap_or_else(|| v120.unwrap_or_default() * 15.0 / 120.0);
    if !matches!(source, AxisSource::Wheel | AxisSource::WheelTilt) {
        return (amount, v120.unwrap_or_default().round() as i32);
    }
    let units = v120.map_or(0, |value| {
        let scaled = value * speed + *remainder;
        *remainder = scaled - scaled.round();
        scaled.round() as i32
    });
    (amount * speed, units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_wheel_axes_scale_but_finger_and_continuous_are_unchanged() {
        let mut rem = 0.;
        assert_eq!(
            scale(AxisSource::Wheel, Some(-15.), Some(-120.), 1.5, &mut rem),
            (-22.5, -180)
        );
        assert_eq!(
            scale(AxisSource::WheelTilt, None, Some(120.), 0.5, &mut rem),
            (7.5, 60)
        );
        for source in [AxisSource::Finger, AxisSource::Continuous] {
            assert_eq!(scale(source, Some(9.5), None, 2., &mut rem), (9.5, 0));
        }
    }

    #[test]
    fn absent_axes_cannot_consume_fractional_travel() {
        let mut rem = 0.;
        let mut total = 0;
        for _ in 0..120 {
            total += scale(AxisSource::Wheel, None, Some(1.), 0.5, &mut rem).1;
            assert_eq!(scale(AxisSource::Wheel, None, None, 0.5, &mut rem), (0., 0));
        }
        assert_eq!(total, 60);
    }
}
