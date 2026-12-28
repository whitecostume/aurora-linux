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
mod tests {
    use super::*;

    #[test]
    fn system_mute_and_silent_theme_silence_everything() {
        let settings = SoundSettings::default();
        let muted = SoundContext {
            system_muted: true,
            ..Default::default()
        };
        for event in SoundEvent::ALL {
            assert_eq!(evaluate(&settings, muted, event, Some(60)), None);
        }
        let silent = SoundSettings {
            theme: SoundTheme::Silent,
            ..Default::default()
        };
        for event in SoundEvent::ALL {
            assert_eq!(
                evaluate(&silent, SoundContext::default(), event, Some(60)),
                None
            );
        }
    }

    #[test]
    fn dnd_and_fullscreen_suppress_non_critical_cues() {
        let settings = SoundSettings {
            rich_animations: true,
            ..Default::default()
        };
        let dnd = SoundContext {
            dnd: true,
            ..Default::default()
        };
        assert_eq!(
            evaluate(&settings, dnd, SoundEvent::Notification, None),
            None
        );
        assert_eq!(
            evaluate(&settings, dnd, SoundEvent::ButtonClick, None),
            None
        );
        assert!(evaluate(&settings, dnd, SoundEvent::VolumeFeedback, Some(50)).is_some());
        assert!(evaluate(&settings, dnd, SoundEvent::BatteryLow, None).is_some());

        let fs = SoundContext {
            fullscreen: true,
            ..Default::default()
        };
        assert_eq!(evaluate(&settings, fs, SoundEvent::ButtonClick, None), None);
        assert_eq!(
            evaluate(&settings, fs, SoundEvent::Notification, None),
            None
        );
        assert_eq!(
            evaluate(&settings, fs, SoundEvent::WindowAnimation, None),
            None
        );
        assert!(evaluate(&settings, fs, SoundEvent::VolumeFeedback, Some(70)).is_some());
        assert!(evaluate(&settings, fs, SoundEvent::BatteryLow, None).is_some());
        assert!(evaluate(&settings, fs, SoundEvent::NotificationUrgent, None).is_some());
    }

    #[test]
    fn rich_animations_are_off_by_default_and_category_toggles_gate_cues() {
        let mut settings = SoundSettings::default();
        let ctx = SoundContext::default();
        assert_eq!(
            evaluate(&settings, ctx, SoundEvent::WindowAnimation, None),
            None
        );
        settings.rich_animations = true;
        assert!(evaluate(&settings, ctx, SoundEvent::WindowAnimation, None).is_some());

        settings.interaction = false;
        assert_eq!(
            evaluate(&settings, ctx, SoundEvent::ButtonClick, None),
            None
        );
        assert!(evaluate(&settings, ctx, SoundEvent::Notification, None).is_some());
    }

    #[test]
    fn volume_feedback_scales_monotonically_with_volume_hint() {
        let settings = SoundSettings::default();
        let ctx = SoundContext::default();
        assert_eq!(
            evaluate(&settings, ctx, SoundEvent::VolumeFeedback, Some(0)),
            None
        );
        let low = evaluate(&settings, ctx, SoundEvent::VolumeFeedback, Some(20)).unwrap();
        let high = evaluate(&settings, ctx, SoundEvent::VolumeFeedback, Some(90)).unwrap();
        assert!(low > 0.0 && high > low && high <= 1.0);
    }
}
