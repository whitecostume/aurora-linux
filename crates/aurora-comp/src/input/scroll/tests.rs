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
