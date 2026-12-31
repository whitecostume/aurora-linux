use super::*;
use aurora_common::settings::Settings;

#[cfg(feature = "skia-clock-test")]
#[test]
fn skia_clock_migration() {
    let dir = std::path::PathBuf::from(
        std::env::var_os("AURORA_TEST_FONT_DIR").expect("run just skia-clock"),
    );
    let skia = aurora_text::TextRenderer::from_dir(&dir).unwrap();
    let mut measurements = Vec::new();
    let mut new_strip = image::RgbaImage::new(1440, 32 * 18);
    for scale in [1., 1.25, 1.5] {
        let style = clock_style(scale);
        for date in ["12月4日 周五", "Fri, Dec 4"] {
            let mut previous = None;
            for time in ["15:08", "11:11", "00:00"] {
                let text = format!("{date} · {time}");
                let width = skia.measure_styled(&text, style).ceil() as i32;
                let measured = skia.measure_styled("AI", ai_style(scale)).ceil() as i32;
                let label = ai_label_slot(scale, measured);
                assert!(measured <= label + 2);
                let layout = ribbon_layout(1440, 4, 0, 64, width, label);
                let line = clock_line(layout.clock, METRICS.topbar_h, style);
                assert_eq!(layout.clock.x + layout.clock.width + 2., layout.ai.x);
                assert!(layout.ai.width >= (AI_INSETS + label) as f64);
                assert_eq!(layout.clock.height, 22.);
                assert_eq!(line.width as i32, width);
                assert!(
                    line.y >= layout.clock.y
                        && line.y + line.height <= layout.clock.y + layout.clock.height
                );
                if let Some(prev) = previous {
                    assert_eq!(width, prev, "clock jumps when digits change");
                }
                previous = Some(width);
                let mut paragraph = skia.layout(&text, style, [255; 4], width as f32, true);
                assert_eq!(paragraph.unresolved_glyphs(), Some(0));
                assert!(
                    !paragraph.did_exceed_max_lines(),
                    "{text} truncated at {width}"
                );
                let bitmap = skia.try_single_line(&text, style, [255; 4]).unwrap();
                assert_eq!(bitmap.width as i32, width);
                assert!(bitmap.pixels.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
                let row = measurements.len() as i32 * METRICS.topbar_h;
                let image =
                    image::RgbaImage::from_raw(bitmap.width, bitmap.height, bitmap.pixels).unwrap();
                image::imageops::replace(
                    &mut new_strip,
                    &image,
                    line.x as i64,
                    i64::from(row) + line.y as i64,
                );
                measurements.push(serde_json::json!({"text":text,"font_size":style.font_size,
                "text_scale":scale,"skia_width":width,
                "clock_right":layout.clock.x + layout.clock.width,"line_x":line.x,"line_y":line.y,"line_height":style.line_height}));
            }
        }
    }

    if let Some(dir) = std::env::var_os("AURORA_CLOCK_REPORT") {
        let dir = std::path::PathBuf::from(dir);
        new_strip.save(dir.join("skia.png")).unwrap();
        std::fs::write(
            dir.join("metrics.json"),
            serde_json::to_vec_pretty(&measurements).unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn the_ribbon_left_group_starts_at_the_padding_and_the_chips_do_not_overlap() {
    let layout = ribbon_layout(1440, 4, 0, 32, 104, 10);
    assert_eq!(layout.chips.len(), 4);
    assert_eq!(layout.chips[0], Region::new(12, 6, 26, 20));
    for pair in layout.chips.windows(2) {
        let gap = pair[1].x - (pair[0].x + pair[0].width);
        assert_eq!(gap, 3.0, "chip gap changed");
        assert!(
            pair[0].x + pair[0].width <= pair[1].x,
            "chips overlap: {pair:?}"
        );
    }
    // The app name follows the chips with the design's 9 px gap, then the
    // two tool buttons.
    let last_chip = layout.chips.last().unwrap();
    assert_eq!(last_chip.width, 20.);
    assert_eq!(layout.app_name.x, 119.);
    for i in 0..4 {
        let shifted = ribbon_layout(1440, 4, i, 32, 104, 10);
        assert_eq!(shifted.chips[i as usize].width, 26.);
        assert_eq!(shifted.app_name, layout.app_name);
    }
    assert_eq!(layout.search.x, layout.app_name.x + 32.0 + 9.0);
    assert_eq!(layout.overview.x, layout.search.x + 24.0 + 9.0);
}

#[test]
fn the_right_hand_group_is_pinned_to_the_right_edge_at_any_width() {
    for width in [1280, 1440, 1920, 3840] {
        let layout = ribbon_layout(width, 4, 0, 32, 104, 10);
        assert_eq!(
            layout.avatar.x + layout.avatar.width,
            width as f64 - 12.0 - f64::from(USER_TAIL),
            "the user button must sit 12 px from the right edge at {width}"
        );
        // Left to right: clock, AI, wifi, volume, battery, bell, avatar.
        let order = [
            layout.clock,
            layout.ai,
            layout.wifi,
            layout.volume,
            layout.battery,
            layout.bell,
            layout.avatar,
        ];
        for pair in order.windows(2) {
            assert!(
                pair[0].x + pair[0].width <= pair[1].x,
                "the right group overlaps at width {width}: {pair:?}"
            );
        }
    }
}

#[test]
fn a_narrow_output_keeps_the_right_group_on_screen() {
    let layout = ribbon_layout(800, 4, 0, 900, 230, 10);
    assert_eq!(layout.clock.width, 244.0);
    assert_eq!(layout.clock.x + layout.clock.width, 800.0 - 213.);
    assert_eq!(
        layout.overview.x + layout.overview.width + 9.0,
        layout.clock.x
    );
    assert!(layout.app_name.width > 0.0);
    assert_eq!(
        layout.app_name.x + layout.app_name.width + 9.0,
        layout.search.x
    );
    assert!(layout.clock.y >= 0.0 && layout.clock.y + layout.clock.height <= 32.0);
    for region in [
        layout.ai,
        layout.wifi,
        layout.volume,
        layout.battery,
        layout.bell,
        layout.avatar,
    ] {
        assert!(
            region.y + region.height <= 32.0,
            "a control is taller than the ribbon: {region:?}"
        );
    }
}

#[test]
fn the_ribbon_gradient_follows_the_theme_and_fades_downwards() {
    let mut settings = Settings::default();
    let dark = Theme::from(&settings);
    let (top, bottom) = ribbon_gradient(&dark);
    assert_eq!(top[3], 224, "the dark ribbon starts at the design's 88 %");
    assert_eq!(bottom[3], 107, "and ends at the design's 42 %");
    assert_eq!(&top[..3], &dark.sidebar[..3], "the hue must be the theme's");

    settings.dark = false;
    let light = Theme::from(&settings);
    let (top, bottom) = ribbon_gradient(&light);
    assert_eq!(&top[..3], &light.surface[..3]);
    assert!(
        top[3] > bottom[3],
        "the gradient must fade downwards in both themes"
    );
}

#[test]
fn the_dock_ends_after_the_bottom_group_with_all_six_apps() {
    let layout = dock_layout(6, true);
    assert_eq!(layout.height, 483);
    assert_eq!(layout.pill.height, 483.0);
}

#[test]
fn the_dock_shrinks_when_an_app_is_not_installed() {
    let four = dock_layout(4, true);
    assert_eq!(four.height, 483 - 2 * (CELL + DOCK_GAP));
    // Every cell still sits inside the pill.
    for cell in four.apps.iter().chain(four.bottom.iter()) {
        assert!(
            cell.region.y >= four.orb.y + four.orb.height
                && cell.region.y + cell.region.height <= four.height as f64,
            "a cell escaped the pill: {cell:?}"
        );
    }
    assert!(four.bottom.len() == 2);
    let trash = four.bottom.last().unwrap().region;
    assert_eq!(four.height as f64 - trash.y - trash.height, 10.0);
}

#[test]
fn each_dock_cell_centres_its_icon() {
    let layout = dock_layout(6, true);
    let cell = &layout.apps[0];
    assert_eq!(
        cell.icon.x,
        (METRICS.dock_w - METRICS.dock_icon) as f64 / 2.0
    );
    assert_eq!(cell.icon.width, METRICS.dock_icon as f64);
    assert_eq!(
        cell.icon.y - cell.region.y,
        (CELL - METRICS.dock_icon) as f64 / 2.0
    );
    let compact = &layout.bottom[0];
    assert!(compact.compact);
    assert_eq!(compact.icon.width, 34.0);
    assert_eq!(compact.icon.y - compact.region.y, 3.0);
}

#[test]
fn the_dock_tooltip_starts_clear_of_the_pill() {
    let layout = dock_layout(6, true);
    let tip = layout.tooltip(layout.apps[2].region, 70, 26);
    let (x, y) = (tip.x, tip.y + 13.);
    assert_eq!(x, METRICS.dock_w as f64 + 10.0);
    assert_eq!(y, layout.apps[2].region.y + 22.0);
    // The strip reserved for it is inside the surface.
    assert!(
        x + 12.0 < (METRICS.dock_w + TOOLTIP_SPACE) as f64,
        "the tooltip would be clipped"
    );
}

#[test]
fn the_dock_top_matches_the_metrics_gap() {
    // 76 = 32 ribbon + 44 of breathing space. The dock must start below
    // the ribbon, or its first cell would sit under the titlebar area.
    assert_eq!(METRICS.dock_top, 76);
    assert_eq!(dock_layout(6, true).pill.y, 0.0, "the pill is the surface");
}

#[test]
fn app_names_come_from_the_last_component_of_the_id() {
    assert_eq!(app_display_name("org.aurora.Files"), "Files");
    assert_eq!(app_display_name("org.chromium.Chromium"), "Chromium");
    assert_eq!(app_display_name("flatpak"), "flatpak");
    assert_eq!(app_display_name(""), "");
}

#[test]
fn the_pinned_apps_are_unique_and_carry_a_label_and_an_icon() {
    // A duplicate id would make two cells point at one window, and an
    // empty icon name would silently draw an initial-letter tile in the
    // image we ship.
    let mut seen = std::collections::HashSet::new();
    for (app_id, label, icon) in PINNED_APPS {
        assert!(seen.insert(app_id), "duplicate pinned app {app_id}");
        assert!(!label.is_empty(), "{app_id} has no label");
        assert!(!icon.is_empty(), "{app_id} has no icon");
        // The icon name must be the file stem the asset installer writes.
        assert!(
            !icon.contains('.') && !icon.contains('/'),
            "{app_id}: {icon} is not a bare icon name"
        );
    }
    assert_eq!(PINNED_APPS.len(), 6, "the design pins six cells");
}
