use super::*;
use smithay::output::Subpixel;
use smithay::reexports::drm::control::{connector::SubPixel, from_u32};

#[test]
fn hotplug_burst_probes_once_after_the_last_change() {
    let mut pending = HotplugDebounce::default();
    let start = Instant::now();
    let last = start + Duration::from_millis(100);
    assert!(!pending.take_due(start));
    pending.schedule(start);
    pending.schedule(last);
    assert!(!pending.take_due(start + HotplugDebounce::QUIET));
    assert!(pending.take_due(last + HotplugDebounce::QUIET));
    assert!(!pending.take_due(last + Duration::from_secs(1)));
}

#[test]
fn preferred_resize_follows_successive_sizes_with_scale_only() {
    let mut settings = Settings::default();
    settings.set_display("Virtual-1", |d| d.scale = Some(1.25));
    let pinned = pinned_size(&settings, "Virtual-1");
    let current = (1280, 800);
    let next = (1512, 920);
    assert_eq!(
        automatic_resize(current, Some(next), None, pinned),
        Some(next)
    );
    assert_eq!(
        automatic_resize(next, Some(current), None, pinned),
        Some(current)
    );
    assert_eq!(automatic_resize(next, Some(next), None, pinned), None);
    assert_eq!(automatic_resize(next, None, None, pinned), None);
}

#[test]
fn preferred_resize_respects_per_connector_pins() {
    let mut settings = Settings::default();
    settings.set_display("Virtual-1", |d| {
        d.mode_width = Some(1920);
        d.mode_height = Some(1080);
    });
    let resize = |name| {
        automatic_resize(
            (1280, 800),
            Some((1440, 900)),
            None,
            pinned_size(&settings, name),
        )
    };
    assert_eq!(resize("Virtual-1"), None);
    assert_eq!(resize("Virtual-2"), Some((1440, 900)));
}

#[test]
fn explicit_drm_mode_blocks_resize_even_when_boot_used_a_fallback() {
    let request = parse_mode_request("1920x1080@60").unwrap();
    assert_eq!(
        automatic_resize((1280, 800), Some((1440, 900)), Some(request), None),
        None
    );
}

#[test]
fn rescue_console_consumes_only_the_local_ctrl_alt_f6_chord() {
    use {KeyState::*, RescueKeyAction::*};

    let mut keyboard = RescueKeys::default();
    let mut other_keyboard = RescueKeys::default();
    assert_eq!(keyboard.key_event(LEFT_CTRL, Pressed), Forward);
    assert_eq!(other_keyboard.key_event(LEFT_ALT, Pressed), Forward);
    assert_eq!(keyboard.key_event(RESCUE_F6, Pressed), Forward);
    assert_eq!(keyboard.key_event(LEFT_ALT, Pressed), Forward);
    assert_eq!(keyboard.key_event(RESCUE_F6, Pressed), Forward);
    assert_eq!(keyboard.key_event(RESCUE_F6, Released), Forward);
    assert_eq!(keyboard.key_event(RESCUE_F6 - 1, Pressed), Forward);
    assert_eq!(keyboard.key_event(RESCUE_F6, Pressed), Switch);
    assert_eq!(keyboard.key_event(RESCUE_F6, Pressed), Consume);
    assert_eq!(keyboard.key_event(LEFT_ALT, Released), Forward);
    assert_eq!(keyboard.key_event(RESCUE_F6, Released), Consume);
    assert_eq!(keyboard.key_event(RESCUE_F6, Pressed), Forward);
}

#[test]
fn drm_selection_tries_the_next_card_until_an_output_initializes() {
    let candidates = [
        "/dev/dri/card2",
        "/dev/dri/card0",
        "/dev/dri/card1",
        "/dev/dri/card3",
    ];
    let mut attempted = Vec::new();
    let (path, device) = try_drm_devices(candidates.map(PathBuf::from).into(), |path| {
        attempted.push(path.to_path_buf());
        match attempted.len() {
            1 => bail!("no connected DRM connector"),
            2 => bail!("initializing DRM output HDMI-A-1 failed"),
            _ => Ok("ready"),
        }
    })
    .unwrap();
    assert_eq!(
        attempted,
        candidates[..3]
            .iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>()
    );
    assert_eq!(path, Path::new(candidates[2]));
    assert_eq!(device, "ready");
}

#[test]
fn drm_selection_keeps_failure_details_for_every_card() {
    let candidates = ["/dev/dri/card0", "/dev/dri/card1"].map(PathBuf::from);
    let err = try_drm_devices::<()>(candidates.into(), |path| {
        if path.ends_with("card0") {
            bail!("no connected DRM connector");
        }
        bail!("creating EGL context failed");
    })
    .unwrap_err()
    .to_string();
    assert!(err.contains("/dev/dri/card0: no connected DRM connector"));
    assert!(err.contains("/dev/dri/card1: creating EGL context failed"));
}

#[test]
fn crtc_assignment_respects_encoder_routes() {
    let first = from_u32::<crtc::Handle>(46).unwrap();
    let second = from_u32::<crtc::Handle>(57).unwrap();
    let last = from_u32::<crtc::Handle>(123).unwrap();
    let assignments = assign_crtcs(&[
        CrtcCandidates {
            current: None,
            compatible: vec![first],
        },
        CrtcCandidates {
            current: None,
            compatible: vec![last, second],
        },
        CrtcCandidates {
            current: Some(last),
            compatible: vec![last],
        },
        CrtcCandidates {
            current: None,
            compatible: vec![first],
        },
    ]);
    assert_eq!(assignments, [Some(first), Some(second), Some(last), None]);
}

#[test]
fn drm_mode_requests_are_parsed() {
    assert_eq!(
        parse_mode_request("1920x1080").unwrap(),
        ModeRequest {
            width: 1920,
            height: 1080,
            refresh: None
        }
    );
    assert_eq!(
        parse_mode_request("1280x768@60").unwrap(),
        ModeRequest {
            width: 1280,
            height: 768,
            refresh: Some(60)
        }
    );
    assert!(parse_mode_request("1920").is_err());
    assert!(parse_mode_request("1920x").is_err());
    assert!(parse_mode_request("1920x1080@x").is_err());
}

#[test]
fn subpixel_geometry_is_mapped() {
    assert_eq!(subpixel(SubPixel::Unknown), Subpixel::Unknown);
    assert_eq!(subpixel(SubPixel::None), Subpixel::None);
    assert_eq!(subpixel(SubPixel::HorizontalRgb), Subpixel::HorizontalRgb);
    assert_eq!(subpixel(SubPixel::HorizontalBgr), Subpixel::HorizontalBgr);
    assert_eq!(subpixel(SubPixel::VerticalRgb), Subpixel::VerticalRgb);
    assert_eq!(subpixel(SubPixel::VerticalBgr), Subpixel::VerticalBgr);
}
