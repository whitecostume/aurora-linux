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
mod tests;
