//! System sound playback policy (UF40).
//!
//! Decides whether a [`SoundEvent`] should play and at what linear gain given
//! `SoundSettings`, system mute, Do Not Disturb (DND), and fullscreen media
//! suppression rules.

use aurora_common::{
    ipc::{SoundCategory, SoundEvent},
    settings::{SoundSettings, SoundTheme},
};

/// Live desktop conditions that affect whether a cue should be audible.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SoundContext {
    /// True when the default PipeWire audio sink is muted.
    pub system_muted: bool,
    /// True when Do Not Disturb is active.
    pub dnd: bool,
    /// True when any output currently displays a fullscreen window (video/game).
    pub fullscreen: bool,
}

/// Evaluate playback eligibility and return the linear PCM gain (`0.0..=1.0`),
/// or `None` when the event must stay silent.
pub fn evaluate(
    settings: &SoundSettings,
    ctx: SoundContext,
    event: SoundEvent,
    volume_hint: Option<u8>,
) -> Option<f32> {
    evaluate_inner(settings, ctx, event, volume_hint, false)
}

/// Evaluate a Settings preview ("试听") button: still respects system mute and
/// the silent theme, while bypassing individual category toggles and DND so the
/// user can audition any cue they are configuring.
pub fn evaluate_preview(
    settings: &SoundSettings,
    system_muted: bool,
    event: SoundEvent,
) -> Option<f32> {
    let ctx = SoundContext {
        system_muted,
        dnd: false,
        fullscreen: false,
    };
    evaluate_inner(settings, ctx, event, Some(75), true)
}

fn evaluate_inner(
    settings: &SoundSettings,
    ctx: SoundContext,
    event: SoundEvent,
    volume_hint: Option<u8>,
    preview: bool,
) -> Option<f32> {
    if ctx.system_muted || settings.theme == SoundTheme::Silent {
        return None;
    }
    let effects_vol = settings.clamped_volume();
    if effects_vol == 0 {
        return None;
    }
    if !preview {
        if !settings.enabled {
            return None;
        }
        if !category_enabled(settings, event.category()) {
            return None;
        }
        if ctx.dnd && !allowed_in_dnd(event) {
            return None;
        }
        if ctx.fullscreen && !event.is_critical() {
            return None;
        }
    }

    // Perceptual gain curve (power 1.5) feels natural across 0..100%.
    let mut gain = (f32::from(effects_vol) / 100.0).powf(1.5);
    if event == SoundEvent::VolumeFeedback
        && let Some(level) = volume_hint
    {
        if level == 0 {
            return None;
        }
        let level_factor = 0.14 + 0.86 * (f32::from(level.min(100)) / 100.0).powf(1.2);
        gain *= level_factor;
    }
    (gain > 0.001).then_some(gain.clamp(0.0, 1.0))
}

const fn category_enabled(settings: &SoundSettings, category: SoundCategory) -> bool {
    match category {
        SoundCategory::Startup => settings.startup,
        SoundCategory::Shutdown => settings.shutdown,
        SoundCategory::Interaction | SoundCategory::VolumeOsd => settings.interaction,
        SoundCategory::Notification | SoundCategory::NotificationUrgent => settings.notifications,
        SoundCategory::System => settings.system_events,
        SoundCategory::RichAnimation => settings.rich_animations,
    }
}

const fn allowed_in_dnd(event: SoundEvent) -> bool {
    matches!(
        event,
        SoundEvent::DesktopLogin
            | SoundEvent::DesktopLogout
            | SoundEvent::VolumeFeedback
            | SoundEvent::BatteryLow
    )
}

#[cfg(test)]
mod tests;
