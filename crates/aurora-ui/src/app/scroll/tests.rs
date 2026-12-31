use super::*;

#[test]
fn fractional_steps_preserve_distance_without_double_counting_discrete() {
    let mut wheel = ScrollSteps::default();
    let half = AxisScroll {
        absolute: -7.5,
        discrete: -1,
        stop: false,
    };
    assert_eq!(wheel.rows(half, 3), -1);
    assert_eq!(wheel.rows(half, 3), -2);
    assert_eq!(
        wheel.rows(
            AxisScroll {
                absolute: 30.,
                ..half
            },
            3
        ),
        6
    );
    assert_eq!(
        wheel.rows(
            AxisScroll {
                absolute: 0.,
                ..half
            },
            3
        ),
        -3
    );
    assert_eq!(wheel.rows(AxisScroll::default(), 3), 0);
    assert_eq!(wheel.rows(AxisScroll { stop: true, ..half }, 1), 0);
    assert_eq!(wheel.rows(half, 1), 0);
}
