use super::*;

#[test]
fn high_contrast_keeps_text_edges_and_focus_readable_in_both_themes() {
    let rgb = |[r, g, b, _]: [u8; 4]| [r, g, b];
    for dark in [false, true] {
        for accent in 0..ACCENTS.len() {
            let settings = Settings {
                dark,
                accent,
                high_contrast: true,
                ..Settings::default()
            };
            let theme = Theme::from(&settings);
            assert_eq!(theme.glass[3], 255);
            assert_eq!(theme.glass_strong[3], 255);
            for background in [
                theme.surface,
                theme.sidebar,
                theme.card(),
                theme.accent_soft,
            ] {
                for text in [theme.text, theme.text_2, theme.text_3] {
                    assert!(contrast_ratio(rgb(text), rgb(background)) >= 4.5);
                }
                for edge in [theme.hairline, theme.focus] {
                    assert!(contrast_ratio(rgb(edge), rgb(background)) >= 3.0);
                }
            }
        }
    }
}

#[test]
fn only_the_top_rows_of_the_screen_summon_the_fullscreen_capsule() {
    // The design's "指针移到屏幕上缘" rule, shared by the compositor (which
    // sees the pointer) and the shell (which draws the capsule).
    assert!(pointer_at_top_edge(0.0));
    assert!(pointer_at_top_edge(1.0));
    // Just below it is app content, not chrome.
    assert!(!pointer_at_top_edge(f64::from(METRICS.fullscreen_band)));
    assert!(!pointer_at_top_edge(400.0));
    // A negative position (a pointer outside the output) does not.
    assert!(!pointer_at_top_edge(-1.0));
    // A one-row band would make the edge nearly impossible to hit; the
    // design's own hint assumes a grab-able strip.
    assert_eq!(METRICS.fullscreen_band, 2);
}

#[test]
fn on_accent_switches_at_the_designed_luma_threshold() {
    // Blue: luma 96.0, white text.
    assert_eq!(on_accent([0x40, 0x6E, 0xFF]), [0xFF, 0xFF, 0xFF, 0xFF]);
    // Violet: luma 115.5, white text.
    assert_eq!(on_accent([0x8B, 0x5C, 0xF6]), [0xFF, 0xFF, 0xFF, 0xFF]);
    // Mint: luma 172.9, ink.
    assert_eq!(on_accent([0x3D, 0xDB, 0xA0]), [0x04, 0x14, 0x0D, 0xFF]);
    // Amber: luma 193.7, ink.
    assert_eq!(on_accent([0xF5, 0x9E, 0x0B]), [0x04, 0x14, 0x0D, 0xFF]);
    // The boundary itself: 130.0 is not > 130, so it stays white.
    assert_eq!(on_accent([130, 130, 130]), [0xFF, 0xFF, 0xFF, 0xFF]);
    assert_eq!(on_accent([131, 131, 131]), [0x04, 0x14, 0x0D, 0xFF]);
}

#[test]
fn every_accent_is_readable_on_its_own_on_accent() {
    // design-spec §3.4 asks for 4.5:1 on body text. Mint and amber clear it
    // comfortably. Star blue and violet do not: white on #406EFF is 4.29:1
    // and the dark ink is 4.38:1, so no `on_accent` choice can reach 4.5 —
    // only a darker blue would. That is a design decision, not something to
    // paper over here, so the floor asserted for those two is the 3:1
    // large-text/UI-component minimum and the shortfall is recorded in
    // linux_ai/docs/ui-redesign-plan.md (Q22).
    for (dark, table) in [(true, ACCENTS), (false, ACCENTS_LIGHT)] {
        for rgb in table {
            let text = on_accent(rgb);
            let ratio = contrast_ratio(rgb, [text[0], text[1], text[2]]);
            assert!(
                ratio >= 3.0,
                "accent {rgb:?} (dark={dark}) has contrast {ratio:.2} against its on-accent, \
                     below even the large-text floor"
            );
        }
    }
    // The two memo accents the design uses for emphasis meet AA outright.
    for rgb in [[0x3D, 0xDB, 0xA0], [0xF5, 0x9E, 0x0B]] {
        let text = on_accent(rgb);
        let ratio = contrast_ratio(rgb, [text[0], text[1], text[2]]);
        assert!(ratio >= 4.5, "{rgb:?} must clear AA, got {ratio:.2}");
    }
    // Pin the known shortfall so a later accent tweak cannot quietly move
    // it further down. 4.29 and 4.28 are what the current values measure.
    for (rgb, expected) in [([0x40, 0x6E, 0xFF], 4.29), ([0x8B, 0x5C, 0xF6], 4.28)] {
        let text = on_accent(rgb);
        let ratio = contrast_ratio(rgb, [text[0], text[1], text[2]]);
        assert!(
            (ratio - expected).abs() < 0.05,
            "{rgb:?} measured {ratio:.2}, expected about {expected}"
        );
    }
}

#[test]
fn body_text_meets_wcag_aa_on_its_surfaces() {
    // design-spec §3.4: body text ≥ 4.5:1. This is the test that would have
    // caught a mistyped hex value in the token table.
    let mut settings = Settings::default();
    for dark in [true, false] {
        settings.dark = dark;
        let theme = Theme::from(&settings);
        let rgb = |c: [u8; 4]| [c[0], c[1], c[2]];
        for (name, surface) in [
            ("surface", theme.surface),
            ("titlebar", theme.titlebar),
            ("sidebar", theme.sidebar),
            ("ink", theme.ink),
        ] {
            let ratio = contrast_ratio(rgb(theme.text), rgb(surface));
            assert!(
                ratio >= 4.5,
                "text on {name} (dark={dark}) is {ratio:.2}:1, below AA"
            );
        }
        // Secondary text is allowed to be weaker but must stay above 3:1,
        // the large-text/icon floor.
        for (name, surface) in [("surface", theme.surface), ("sidebar", theme.sidebar)] {
            let ratio = contrast_ratio(rgb(theme.text_2), rgb(surface));
            assert!(
                ratio >= 3.0,
                "text_2 on {name} (dark={dark}) is {ratio:.2}:1, below 3:1"
            );
        }
    }
}

#[test]
fn mint_changes_between_the_dark_and_light_tables() {
    assert_eq!(ACCENTS.len(), ACCENTS_LIGHT.len());
    assert_eq!(ACCENTS[2], [0x3D, 0xDB, 0xA0]);
    assert_eq!(ACCENTS_LIGHT[2], [0x0E, 0x9B, 0x6C]);
    for index in [0, 1, 3] {
        assert_eq!(
            ACCENTS[index], ACCENTS_LIGHT[index],
            "accent {index} must not differ between themes"
        );
    }
}

#[test]
fn the_theme_follows_the_settings_accent_and_theme_mode() {
    let mut settings = Settings {
        accent: 1, // star violet
        dark: true,
        ..Default::default()
    };
    let dark = Theme::from(&settings);
    assert_eq!(dark.accent, [0x8B, 0x5C, 0xF6, 0xFF]);
    assert!(dark.dark);

    settings.dark = false;
    let light = Theme::from(&settings);
    assert!(!light.dark);
    assert_eq!(light.accent, dark.accent, "violet is table-independent");
    assert_ne!(light.surface, dark.surface);

    // Out-of-range indices clamp instead of panicking.
    settings.accent = 99;
    assert_eq!(Theme::from(&settings).accent, [0xF5, 0x9E, 0x0B, 0xFF]);
}

#[test]
fn accent_soft_carries_the_accent_hue_at_fourteen_percent() {
    let settings = Settings {
        accent: 0,
        ..Default::default()
    };
    let theme = Theme::from(&settings);
    assert_eq!(
        theme.accent_soft,
        [0x40, 0x6E, 0xFF, 36],
        "14 % of 255 is 36; the hue must be the accent, not a literal"
    );
}

#[test]
fn reduce_transparency_makes_glass_opaque_but_keeps_its_hue() {
    let mut settings = Settings::default();
    let translucent = Theme::from(&settings);
    assert!(translucent.glass[3] < 0xFF);
    assert!(translucent.glass_strong[3] < 0xFF);

    settings.reduce_transparency = true;
    let solid = Theme::from(&settings);
    assert_eq!(solid.glass[3], 0xFF);
    assert_eq!(solid.glass_strong[3], 0xFF);
    assert_eq!(solid.glass[0..3], translucent.glass[0..3]);
    assert_eq!(
        solid.accent, translucent.accent,
        "tokens are otherwise equal"
    );
}

#[test]
fn the_frame_border_and_hover_use_the_delivered_glass_values() {
    // `--glass-border` is rgba(255,255,255,.10) dark and
    // rgba(11,26,22,.09) light: alpha 26 / 23, and it is not the hairline.
    let mut settings = Settings::default();
    let dark = Theme::from(&settings);
    assert_eq!(dark.glass_border, [0xFF, 0xFF, 0xFF, 26]);
    assert_ne!(dark.glass_border, dark.hairline);
    settings.dark = false;
    let light = Theme::from(&settings);
    assert_eq!(light.glass_border, [0x0B, 0x1A, 0x16, 23]);

    // `.win-controls button:hover` is --card over the titlebar:
    // white 6.5 % over #10191D = (32,40,44);
    // #0B1A16 4.5 % over #F4F8F6 = (234,238,236).
    settings.dark = true;
    assert_eq!(Theme::from(&settings).titlebar_hover(), [32, 40, 44, 0xFF]);
    settings.dark = false;
    assert_eq!(
        Theme::from(&settings).titlebar_hover(),
        [234, 238, 236, 0xFF]
    );
}

#[test]
fn the_workspace_origin_is_derived_from_the_dock() {
    let m = METRICS;
    assert_eq!(
        m.work_left,
        m.dock_left + m.dock_w + m.dock_gap,
        "work_left must equal dock_left + dock_w + dock_gap"
    );
    assert_eq!(m.work_top, m.topbar_h, "windows start under the ribbon");
    // The Dock sits in the gap below the ribbon rather than hanging off
    // it: the pill's top edge is 44 px lower than the ribbon's bottom.
    assert!(
        m.dock_top > m.topbar_h,
        "the Dock must start below the ribbon"
    );
    // The control row has to fit the titlebar exactly, or the four buttons
    // would overflow it by a pixel or leave a sliver.
    assert_eq!(m.control, m.titlebar_h);
    // A drawer narrower than a settings sidebar would make the quick
    // settings tiles unreadable; the design fixes both numbers.
    assert_eq!(m.drawer_w, 402);
    assert_eq!(m.launcher_w, 1040);
}
