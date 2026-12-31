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
mod tests;
