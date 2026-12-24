use smithay_client_toolkit::seat::pointer::AxisScroll;

/// Row-based controls must retain sub-row travel. In particular, discrete
/// steps may be missing or rounded by the protocol at fractional wheel speeds.
#[derive(Default)]
pub struct ScrollSteps(f64);

impl ScrollSteps {
    pub fn rows(&mut self, axis: AxisScroll, per_step: i32) -> i32 {
        // Aurora's compositor and RemoteDesktop use 15 logical units per notch.
        let steps = if axis.absolute != 0.0 {
            axis.absolute / 15.0
        } else {
            f64::from(axis.discrete)
        };
        self.0 += steps * f64::from(per_step);
        let rows = self.0.trunc();
        self.0 = if axis.stop { 0.0 } else { self.0 - rows };
        rows as i32
    }
}

#[cfg(test)]
mod tests {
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
}
