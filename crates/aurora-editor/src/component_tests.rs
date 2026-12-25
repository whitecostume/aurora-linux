//! Control-level regressions are independent of the external Studio checkout.
use super::*;
use aurora_common::i18n::Language;
use aurora_scene::Snapshot;

fn visible(snap: &Snapshot, name: &str) -> aurora_scene::Rect {
    snap.find_by_name(name)
        .unwrap_or_else(|| panic!("missing control {name}"))
}

#[test]
fn chrome_survives_breakpoints_translations_and_long_tabs() {
    let _lock = tests::CHROME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let settings = Settings {
        reduce_motion: true,
        ..Default::default()
    };
    let mut app = App::new(&settings, None);
    app.tree.clear();
    app.act(Action::New);
    for _ in 0..12 {
        app.act(Action::New);
    }
    app.tab_mut().path = Some(PathBuf::from(
        "very-long-document-name-for-the-narrowest-client.md",
    ));
    app.act(Action::Find(true));
    for language in Language::ALL {
        i18n::set_language(language);
        for width in [560, 620, 621, 694, 760, 761, 940, 941, 1182] {
            app.width = width;
            app.height = if width == 560 { 360 } else { 508 };
            app.scale = 1.5;
            app.side = width > 940;
            let snap = app.draw().snapshot(&app.theme);
            let open = visible(&snap, "editor.menu.open");
            let new = visible(&snap, "editor.menu.new");
            assert!(open.right < new.left);
            assert_eq!(open.width() == 34, width <= 620);
            let active = visible(&snap, &format!("editor.tab.{}", app.active));
            let close = visible(&snap, &format!("editor.close.{}", app.active));
            let list = visible(&snap, "editor.tabs");
            assert!(
                active.left >= new.right && active.right <= close.left && close.right <= list.left
            );
            assert_eq!(close.width(), 24);
            assert_eq!(
                snap.find_by_name("editor.status.zoom").is_some(),
                width > 760
            );
            assert_eq!(
                snap.find_by_name("editor.status.wrap").is_some(),
                width > 620
            );
            let mut end = 0;
            for name in ["goto", "indent", "encoding", "eol", "language"] {
                let r = visible(&snap, &format!("editor.status.{name}"));
                assert!(
                    r.left >= end && r.right <= width && r.width() > 12,
                    "{language:?} {width}: {name} {r:?}"
                );
                end = r.right;
                let hit = app.frame.hit(
                    (r.left + r.width() / 2) as f64,
                    (r.top + r.height() / 2) as f64,
                );
                assert!(matches!(hit, Some(Action::Menu(_) | Action::Jump)));
            }
            let q = visible(&snap, "editor.input.Query");
            let r = visible(&snap, "editor.input.Replacement");
            assert!(
                q.width() >= 110
                    && r.width() >= 110
                    && q.bottom <= r.top
                    && r.bottom <= app.frame.source.y
            );
            assert!(app.frame.source.height > 0);
        }
    }
    i18n::set_language(Language::ZhCn);
}

#[test]
fn menu_reanchors_after_resize_and_escape_returns_keyboard_focus() {
    let _lock = tests::CHROME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = App::new(
        &Settings {
            reduce_motion: true,
            ..Default::default()
        },
        None,
    );
    app.act(Action::New);
    app.act(Action::Menu(Menu::Encoding));
    app.act(Action::Menu(Menu::Convert));
    for (w, h) in [(1182, 716), (694, 508), (560, 360)] {
        app.width = w;
        app.height = h;
        let snap = app.draw().snapshot(&app.theme);
        let trigger = visible(&snap, "editor.status.encoding");
        let panel = visible(&snap, "editor.card");
        assert!(
            panel.left >= 8 && panel.top >= 8 && panel.right <= w - 8 && panel.bottom < trigger.top
        );
        assert!((panel.right - trigger.right).abs() <= 1);
        assert_eq!(app.frame.menu, view::rect(panel));
    }
    let key = |keysym| KeyInput {
        keysym,
        raw_code: 0,
        utf8: None,
        modifiers: Default::default(),
        pressed: true,
        repeat: false,
        serial: 1,
    };
    assert!(app.overlay_key(&key(Keysym::Escape)));
    assert_eq!(app.trigger_focus, Some(Menu::Encoding));
    let snap = app.draw().snapshot(&app.theme);
    let trigger = visible(&snap, "editor.status.encoding");
    assert!(
        snap.hit_info(trigger.left + 4, trigger.top + 4)
            .unwrap()
            .state
            .focused
    );
    assert!(app.overlay_key(&key(Keysym::Return)));
    assert_eq!(app.menu, Some(Menu::Encoding));
}

#[test]
fn quick_open_and_close_protection_keep_actions_reachable() {
    let _lock = tests::CHROME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = App::new(
        &Settings {
            reduce_motion: true,
            ..Default::default()
        },
        None,
    );
    app.width = 560;
    app.height = 360;
    app.scale = 1.5;
    app.act(Action::New);
    app.files = (0..30)
        .map(|i| app.root.join(format!("document-{i}.md")))
        .collect();
    app.modal = Some(Modal::Quick);
    app.index = 20;
    let snap = app.draw().snapshot(&app.theme);
    let browse = visible(&snap, "editor.browse");
    assert!(visible(&snap, "editor.result.20").bottom <= browse.top);
    assert_eq!(browse.height(), 45);
    let field = visible(&snap, "editor.input.Field");
    assert_eq!(
        app.frame.ime,
        Some([field.left + 12, field.top, 1, field.height()])
    );
    assert_eq!(app.frame.hit(2., 2.), Some(Action::Cancel));
    app.tab_mut().path = Some(PathBuf::from("x".repeat(240)));
    app.modal = Some(Modal::Close(false));
    app.index = 0;
    for language in Language::ALL {
        i18n::set_language(language);
        let snap = app.draw().snapshot(&app.theme);
        let panel = visible(&snap, "editor.card");
        for i in 0..3 {
            let action = visible(&snap, &format!("editor.dialog.{i}"));
            assert!(
                action.bottom <= panel.bottom && action.height() == 45,
                "{language:?}: {action:?}"
            );
        }
    }
    i18n::set_language(Language::ZhCn);
}

#[test]
fn scrolling_and_floating_sidebars_use_visible_hit_regions() {
    let _lock = tests::CHROME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = App::new(&Settings::default(), None);
    app.width = 560;
    app.height = 360;
    app.recent = (0..8)
        .map(|i| app.root.join(format!("note-{i}.md")))
        .collect();
    app.home_top = 10000;
    let snap = app.draw().snapshot(&app.theme);
    assert!(app.home_top > 0 && app.home_top == app.frame.home_max);
    let last = visible(&snap, "editor.home.1.7");
    assert_eq!(
        app.frame.hit(last.left as f64 + 5., last.top as f64 + 5.),
        Some(Action::File(app.recent[7].clone()))
    );
    app.width = 1182;
    app.height = 716;
    app.recent.clear();
    app.draw();
    assert_eq!(app.home_top, 0);
    app.width = 694;
    app.height = 508;
    app.act(Action::New);
    app.side = true;
    app.tab_mut().outline = vec![(0, "Heading".into())];
    let snap = app.draw().snapshot(&app.theme);
    assert_eq!(app.frame.rail, view::rect(visible(&snap, "tree")));
    assert_eq!(app.frame.outline, view::rect(visible(&snap, "outline")));
    assert_eq!(app.frame.hit(2., 125.), Some(Action::Block));
    app.modal = Some(Modal::Quick);
    let snap = app.draw().snapshot(&app.theme);
    assert_eq!(
        snap.hit_info(20, 20).unwrap().name.as_deref(),
        Some("editor.shade")
    );
}

#[test]
fn full_size_status_captions_fit_their_painted_line() {
    let _lock = tests::CHROME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = App::new(&Settings::default(), None);
    app.width = 1182;
    app.height = 716;
    app.act(Action::New);
    for language in ["Text", "Markdown"] {
        app.act(Action::Lang(language));
        for scale in [1., 1.25, 1.5, 2.] {
            app.output_scale = scale;
            let mut root = app.draw();
            let mut count = 0;
            aurora_ui::widgets::chrome::visit_controls(
                &mut root,
                (app.width, app.height),
                |node, _, _| {
                    if !node.name.as_deref().is_some_and(|name| {
                        name.starts_with("editor.status.") && name != "editor.status.wrap"
                    }) {
                        return;
                    }
                    let child = &node.children[0];
                    let l = child.label.as_ref().unwrap();
                    let width = l.paragraph_width(child.bounds.width() as f32);
                    let para = app.text.layout_at_scale(
                        &l.text,
                        l.style,
                        [0; 4],
                        width,
                        l.max_lines,
                        scale,
                    );
                    assert!(
                        !para.did_exceed_max_lines(),
                        "truncated {} at {scale}x (width {width})",
                        l.text
                    );
                    count += 1;
                },
            );
            assert_eq!(count, 6);
        }
    }
}
