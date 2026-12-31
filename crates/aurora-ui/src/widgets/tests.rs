use super::*;
use crate::flex::layout_to_scene;
use aurora_common::settings::Settings;

#[test]
fn scroll_state_clamps_reveals_and_computes_thumb() {
    let mut s = ScrollState {
        offset: 0,
        content_height: 1000,
        viewport_height: 250,
    };
    assert!(s.scrollable());
    assert_eq!(s.max_offset(), 750);
    assert!(s.scroll_by(120));
    assert_eq!(s.offset, 120);
    assert!(!s.scroll_by(-500) || s.offset == 0);
    assert_eq!(s.offset, 0);

    assert!(s.ensure_visible(400, 460, 10));
    assert_eq!(s.offset, 220);

    let track = SceneRect::xywh(0, 0, 6, 200);
    let thumb = s.thumb_rect(track).expect("thumb");
    assert_eq!(thumb.height(), 50);
    assert!(thumb.top > 0 && thumb.bottom < 200);
}

#[test]
fn studio_widgets_compile_cleanly_to_scene_tree() {
    let theme = Theme::from(&Settings::default());
    let ui = Element::column()
        .size(480.0, 400.0)
        .p(16.0)
        .gap(10.0)
        .bg(theme.surface)
        .child(card(
            &theme,
            Some("Appearance"),
            Some("Theme and accent"),
            1.0,
            [
                setting_row(
                    &theme,
                    "Dark mode",
                    Some("Use dark surfaces"),
                    Some(switch(
                        &theme,
                        true,
                        "Dark mode",
                        1.0,
                        ControlOpts::named("sw.dark"),
                    )),
                    1.0,
                    ControlOpts::named("row.dark"),
                ),
                divider(&theme),
                list_row(
                    &theme,
                    "Documents",
                    Some("42 items"),
                    None,
                    Some(badge(&theme, "Pinned", BadgeTone::Ok, 1.0)),
                    1.0,
                    ControlOpts::named("row.docs").selected(true),
                ),
            ],
        ))
        .child(segmented_control(
            &theme,
            &[("tab.a", "All"), ("tab.b", "Installed")],
            0,
            Some(0),
            1.0,
        ))
        .child(
            Element::row()
                .w_full()
                .justify_content(LayoutJustify::END)
                .gap(8.0)
                .child(button(
                    &theme,
                    "Cancel",
                    ButtonVariant::Secondary,
                    1.0,
                    ControlOpts::named("btn.cancel"),
                ))
                .child(button(
                    &theme,
                    "Save",
                    ButtonVariant::Primary,
                    1.0,
                    ControlOpts::named("btn.save").focused(true),
                )),
        );

    let out = layout_to_scene(ui, 480, 400, None);
    assert!(out.rect("sw.dark").is_some());
    assert!(out.rect("btn.save").is_some());
    assert!(out.rect("tab.a").is_some());
    let snap = out.root.snapshot(&theme);
    let save_rect = out.rect("btn.save").unwrap();
    let hit = snap
        .hit_info(save_rect.left + 4, save_rect.top + 4)
        .expect("hit save button");
    assert_eq!(hit.name.as_deref(), Some("btn.save"));
    assert_eq!(hit.cursor, CursorHint::Pointer);
}

#[test]
fn shared_round7_widgets_layout_and_hittest() {
    let theme = Theme::from(&Settings::default());
    let body = Element::column()
        .w_full()
        .gap(8.0)
        .child(progress_bar(&theme, 0.65, 8.0, Some("prog.main".into())))
        .child(slider(
            &theme,
            0.4,
            "Volume",
            1.0,
            ControlOpts::named("sld.vol"),
        ))
        .child(checkbox(
            &theme,
            true,
            "Remember choice",
            1.0,
            ControlOpts::named("chk.remember"),
        ))
        .child(radio_row(
            &theme,
            true,
            "Erase disk",
            Some("Recommended for clean install"),
            1.0,
            ControlOpts::named("rad.erase"),
        ))
        .child(key_value_row(&theme, "Language", "zh_CN.UTF-8", 120.0, 1.0))
        .child(table_row(
            &theme,
            &[("Name", 2.0), ("Size", -80.0)],
            true,
            1.0,
            ControlOpts::default(),
        ))
        .child(table_row(
            &theme,
            &[("nvme0n1", 2.0), ("512 GB", -80.0)],
            false,
            1.0,
            ControlOpts::named("tbl.row0").selected(true),
        ))
        .child(banner(
            &theme,
            "Ready to install",
            BadgeTone::Info,
            1.0,
            None,
        ))
        .child(empty_state(
            &theme,
            "No items",
            Some("Nothing here yet"),
            None,
            1.0,
        ));

    let nav = sidebar_nav(
        &theme,
        180.0,
        None,
        [sidebar_nav_item(
            &theme,
            "General",
            Some("1"),
            None,
            1.0,
            ControlOpts::named("nav.general").selected(true),
        )],
        None,
        1.0,
    );
    let root = Element::row().size(720.0, 560.0).child(nav).child(
        Element::box_().flex_1().h_full().child(dialog_shell(
            &theme,
            "Install",
            Some("Review options"),
            body,
            [button(
                &theme,
                "Continue",
                ButtonVariant::Primary,
                1.0,
                ControlOpts::named("btn.ok"),
            )],
            1.0,
        )),
    );
    let out = layout_to_scene(root, 720, 560, None);
    for name in [
        "nav.general",
        "prog.main",
        "sld.vol",
        "chk.remember",
        "rad.erase",
        "tbl.row0",
        "btn.ok",
    ] {
        let r = out.rect(name).unwrap_or_else(|| panic!("missing {name}"));
        assert!(r.width() > 0 && r.height() > 0, "empty rect for {name}");
    }
    let snap = out.root.snapshot(&theme);
    let ok = out.rect("btn.ok").unwrap();
    let hit = snap.hit_info(ok.left + 8, ok.top + 8).expect("hit btn.ok");
    assert_eq!(hit.name.as_deref(), Some("btn.ok"));
}
