use crate::theme::METRICS;

pub const APP_ID: &str = "org.aurora.Calendar";

// stage-three.html .window: the limits include the compositor's frame.
pub const OUTER_WIDTH: i32 = 1120;
pub const OUTER_HEIGHT: i32 = 720;
pub const MARGIN: i32 = 12;
pub const CLIENT_WIDTH: i32 = OUTER_WIDTH - 2;
pub const CLIENT_HEIGHT: i32 = OUTER_HEIGHT - METRICS.titlebar_h - 2;

pub fn initial_client_size(width: i32, height: i32) -> (i32, i32) {
    (
        (width - 2 * MARGIN - 2).clamp(1, CLIENT_WIDTH),
        (height - METRICS.topbar_h - 2 * MARGIN - METRICS.titlebar_h - 2).clamp(1, CLIENT_HEIGHT),
    )
}
