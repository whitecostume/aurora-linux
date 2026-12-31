use super::*;

#[test]
fn menu_snaps_combined_borders_at_fractional_output_scales() {
    let size = (1440, 900);
    let dock = chrome::dock_for_output(6, true, size, &Default::default());
    for (scale, h, row_y, w, action_y) in [
        (1., 187, 83, 262, 128),
        (1.25, 186, 83, 262, 127),
        (1.5, 186, 82, 263, 127),
        (2., 187, 83, 262, 128),
    ] {
        let metrics = PanelMetrics {
            header: [40, 8, 84],
            meta: vec![92],
            scale,
        };
        let menu = panel_layout(Mode::Menu, size, &dock, dock.apps[0].region, 0, &metrics);
        assert_eq!(menu.region, Region::new(86, 76, 276, h));
        assert_eq!(menu.tiles[0].card, Region::new(7, row_y - 76, w, 34));
        assert_eq!(menu.tiles[0].dismiss, Region::new(240, row_y - 71, 24, 24));
        assert_eq!(menu.actions[0].1, Region::new(7, action_y - 76, w, 32));
    }
}

#[test]
fn dock_panels_track_the_rail_and_keep_controls_inside_the_output() {
    use aurora_common::settings::DockSettings;
    for size in [(1440, 900), (1280, 800), (800, 600)] {
        for position in [
            DockPosition::Left,
            DockPosition::Right,
            DockPosition::Bottom,
        ] {
            for percent in [80, 90, 100, 110, 120] {
                let prefs = DockSettings {
                    position,
                    size: percent,
                    ..Default::default()
                };
                let dock = chrome::dock_for_output(6, true, size, &prefs);
                let cell = dock.apps[0].region;
                let metrics = PanelMetrics {
                    header: [40, 8, 84],
                    meta: vec![92, 36, 56],
                    scale: 1.,
                };
                let panel = |mode| panel_layout(mode, size, &dock, cell, 0, &metrics);
                for m in [Mode::Preview, Mode::Menu] {
                    let p = panel(m);
                    let b = p.region;
                    assert!(
                        b.x >= 14.
                            && b.y >= 46.
                            && b.x + b.width <= size.0 as f64 - 14.
                            && b.y + b.height <= size.1 as f64 - 14.
                    );
                    let inset = f64::from(prefs.thickness() + 24);
                    match position {
                        DockPosition::Left => assert_eq!(b.x, inset),
                        DockPosition::Right => assert_eq!(b.x + b.width, size.0 as f64 - inset),
                        DockPosition::Bottom => {
                            assert_eq!(b.y + b.height, size.1 as f64 - inset)
                        }
                    }
                    assert_eq!(p.tiles[0].meta.width, 92.);
                    assert_eq!(p.tiles[1].meta.width, 36.);
                    for t in &p.tiles {
                        assert!(t.title.x + t.title.width <= t.meta.x);
                        assert!(
                            t.meta.x + t.meta.width <= t.dismiss.x
                                || t.meta.y >= t.dismiss.y + t.dismiss.height
                        );
                        assert_eq!(t.dismiss.width, 24.);
                        let inset = if m == Mode::Menu { 5. } else { 10. };
                        assert_eq!(
                            t.dismiss.x + t.dismiss.width + inset,
                            t.card.x + t.card.width
                        );
                        assert_eq!(t.dismiss.y, t.card.y + inset);
                        assert_eq!(t.title.height, 18.);
                        assert!(t.title.width > 0. && t.card.y + t.card.height <= b.height);
                        if m == Mode::Preview {
                            assert_eq!((t.card.width, t.card.height), (234., 169.));
                            let s = t.shot.unwrap();
                            assert_eq!((s.width, s.height), (224., 134.));
                        }
                    }
                }
                let menu = panel(Mode::Menu);
                assert_eq!((menu.region.width, menu.region.height), (276., 259.));
                assert_eq!(menu.tiles[1].card, Region::new(7, 43, 262, 34));
                assert_eq!(menu.actions.len(), 4);
                assert!(menu.actions.iter().all(|a| a.1.height == 32.));
                let p = panel(Mode::Preview);
                assert_eq!(
                    p.region.width,
                    if position == DockPosition::Bottom {
                        740.
                    } else {
                        256.
                    }
                );
                let view = panel(Mode::Expose);
                assert_eq!(
                    view.region,
                    Region::new(0, 32, size.0 as i32, size.1 as i32 - 32)
                );
                assert_eq!(view.tiles.len(), 3);
                let last = &view.tiles[2];
                assert_eq!(last.card.x * 2. + last.card.width, view.region.width);
                assert_eq!(
                    (last.card.width, last.shot.unwrap().height),
                    if size.0 == 800 {
                        (290., 160.)
                    } else {
                        (436., 265.)
                    }
                );
            }
        }
    }
}

fn window(id: u64, title: &str, rank: Option<usize>) -> WindowInfo {
    WindowInfo {
        id,
        title: title.to_owned(),
        app_id: "org.aurora.Files".to_owned(),
        workspace: 0,
        output: 0,
        active: false,
        minimized: false,
        mru_rank: rank,
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    }
}

#[test]
fn ranks_minimized_windows_across_workspaces_and_outputs() {
    let mut latest = window(2, "Downloads", Some(0));
    latest.minimized = true;
    latest.workspace = 1;
    latest.output = 1;
    let older = window(1, "Home", Some(2));
    let mut legacy_active = window(3, "Projects", None);
    legacy_active.active = true;
    let legacy_inactive = window(4, "Documents", None);
    let mut windows = [&legacy_inactive, &older, &legacy_active, &latest];
    windows.sort_by_key(|window| recent_window_key(window));
    assert_eq!(windows.map(|window| window.id), [2, 1, 3, 4]);
}

#[test]
fn trash_menu_anchors_to_dock_edges_and_sizes_intrinsically() {
    use aurora_common::settings::DockSettings;
    for size in [(1440, 900), (1280, 800), (800, 600)] {
        for position in [
            DockPosition::Left,
            DockPosition::Right,
            DockPosition::Bottom,
        ] {
            for percent in [80, 100, 120] {
                let prefs = DockSettings {
                    position,
                    size: percent,
                    ..Default::default()
                };
                let dock = chrome::dock_for_output(6, true, size, &prefs);
                let trash_cell = dock.bottom.last().expect("trash cell").region;
                let layout = trash_menu_layout(size, &dock, trash_cell, 110);
                let b = layout.region;
                assert!(
                    b.x >= 14.
                        && b.y >= 46.
                        && b.x + b.width <= size.0 as f64 - 14.
                        && b.y + b.height <= size.1 as f64 - 14.
                );
                assert_eq!(b.width, 184.);
                assert_eq!(b.height, 78.);
                assert_eq!(layout.actions.len(), 2);
                assert_eq!(layout.actions[0].0, Target::OpenTrash);
                assert_eq!(layout.actions[1].0, Target::EmptyTrash);
                assert!(layout.actions.iter().all(|a| a.1.height == 32.));
            }
        }
    }
    // Long translated labels expand width cleanly up to the panel ceiling.
    let dock = chrome::dock_for_output(6, true, (1440, 900), &Default::default());
    let trash_cell = dock.bottom.last().expect("trash cell").region;
    let wide = trash_menu_layout((1440, 900), &dock, trash_cell, 180);
    assert_eq!(wide.region.width, 218.);
    let capped = trash_menu_layout((1440, 900), &dock, trash_cell, 400);
    assert_eq!(capped.region.width, 276.);
}

#[test]
fn duplicate_ordinals_follow_window_ids_and_empty_titles_use_the_app_name() {
    let older = window(1, "Projects", Some(1));
    let latest = window(2, "Projects", Some(0));
    let no_title = window(3, " ", Some(2));
    let rows = WindowRow::from_windows(vec![&latest, &older, &no_title], "Files");
    assert_eq!(rows[0].ordinal, Some(2));
    assert_eq!(rows[1].ordinal, Some(1));
    assert_eq!(rows[2].title, "Files");
    assert_eq!(rows[2].ordinal, None);
}
