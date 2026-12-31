use super::*;
use aurora_common::i18n::Language;
use std::sync::Mutex;

/// Serializes the tests that change the process language or XDG_CONFIG_HOME;
/// the catalogue's `t()` reads process-global state.
pub(super) static CHROME_LOCK: Mutex<()> = Mutex::new(());
use super::sidebar::rail_heading;
#[test]
fn external_same_name_and_close_whole_window() {
    let _lock = CHROME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let paths = ["a", "b"].map(|name| {
        let folder = dir.path().join(name);
        std::fs::create_dir(&folder).unwrap();
        let p = folder.join("same.rs");
        std::fs::write(&p, name).unwrap();
        p
    });
    let mut app = App::new(&Settings::default(), Some(paths[0].clone()));
    app.insert("edit");
    app.open(&paths[1]);
    assert_eq!(app.tabs.len(), 2);
    assert_eq!(app.root, paths[0].parent().unwrap());
    app.open(&paths[0]);
    assert_eq!(app.active, 0);
    app.open(&dir.path().join("missing"));
    assert_eq!(app.active, 0);
    assert_eq!(app.tabs.len(), 2);
    assert_eq!(app.tab().doc.body(), "edita");
    app.switch(1);
    app.close_window();
    assert!(!app.exit);
    assert_eq!(app.active, 0);
    app.act(Action::Cancel);
    assert!(app.tab().dirty());
    app.close_window();
    app.act(Action::Accept);
    assert!(app.exit);
    assert_eq!(std::fs::read_to_string(&paths[0]).unwrap(), "edita");
    assert_eq!(std::fs::read_to_string(&paths[1]).unwrap(), "b");
}
#[test]
fn same_trigger_closes_encoding_submenus() {
    let _lock = CHROME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = App::new(&Settings::default(), None);
    app.act(Action::New);
    for sub in [Menu::Reopen, Menu::Convert] {
        app.act(Action::Menu(Menu::Encoding));
        app.act(Action::Menu(sub));
        assert_eq!(app.menu, Some(sub));
        app.act(Action::Menu(Menu::Encoding));
        assert_eq!(app.menu, None)
    }
    app.act(Action::Menu(Menu::Encoding));
    app.act(Action::Menu(Menu::Indent));
    assert_eq!(app.menu, Some(Menu::Indent));
    app.act(Action::Menu(Menu::Indent));
    assert!(app.menu.is_none())
}
#[test]
fn studio_client_at_reference_size() {
    use aurora_scene::{Rect as R, raster::RasterTarget};
    let _guard = CHROME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let settings = Settings {
        text_size: aurora_common::settings::TextSize::Normal,
        dark: true,
        reduce_motion: true,
        ..Settings::default()
    };
    i18n::set_language(Language::ZhCn);
    let mut app = App::new(&settings, None);
    app.width = 1182;
    app.height = 716;
    app.recent.clear();
    let tmp = tempfile::tempdir().unwrap();
    app.root = tmp.path().to_path_buf();
    app.refresh_tree();
    for scene in ["blank", "split", "encoding", "goto", "quick", "replace"] {
        app.output_scale = 1.;
        match scene {
            "split" => {
                app.act(Action::New);
                app.act(Action::Lang("Markdown"));
                app.act(Action::Preview);
                app.tab_mut().doc = document::Document::from_text("\n\n\n\n\n\n");
                app.tab_mut().doc.set(6, false);
            }
            "encoding" => {
                app.act(Action::Preview);
                app.act(Action::Lang("Text"));
                app.tab_mut().encoding = codec::Encoding::Gb18030;
                app.tab_mut().crlf = true;
                app.tab_mut().wrap = false;
                app.tab_mut().doc = document::Document::from_text("\n\n");
                app.tab_mut().doc.set(2, false);
                app.act(Action::Menu(Menu::Encoding))
            }
            "goto" => {
                app.menu = None;
                app.act(Action::Jump);
            }
            "quick" => {
                app.modal = Some(Modal::Quick);
                app.field.clear();
                app.files = (0..8)
                    .map(|i| app.root.join(format!("note-{i}.md")))
                    .collect();
            }
            "replace" => {
                app.modal = None;
                app.act(Action::Find(true));
                app.search.query.set_text("窗口");
                app.search.replacement.set_text("应用窗口");
                app.tab_mut().doc = document::Document::from_text(&"窗口 ".repeat(9));
                app.scan();
                app.find_next(1);
            }
            _ => {}
        }
        let snap = app.draw().snapshot(&app.theme);
        assert_eq!(snap.find_by_name("bar"), Some(R::xywh(0, 0, 1182, 46)));
        if scene == "blank" {
            let new = app
                .frame
                .hits
                .iter()
                .find(|(r, a)| *a == Action::New && r.y > 46)
                .unwrap()
                .0;
            assert_eq!(new, Rect::new(251, 386, 275, 40));
        } else {
            assert_eq!(snap.find_by_name("status"), Some(R::xywh(0, 680, 1182, 36)));
            assert_eq!(
                app.frame.source,
                if scene == "replace" {
                    Rect::new(224, 184, 958, 496)
                } else {
                    Rect::new(224, 82, if scene == "split" { 479 } else { 958 }, 598)
                }
            );
            assert_eq!(app.gutter(), 50);
        }
        if scene == "encoding" {
            let anchor = app
                .frame
                .hits
                .iter()
                .find(|(_, a)| *a == Action::Menu(Menu::Encoding))
                .unwrap()
                .0;
            let r = app.frame.menu;
            assert_eq!((r.width, r.height), (212, 110));
            // A font-dependent x is checked with the packaged fonts by
            // editor-reference. All hosts must preserve the title gap and anchor.
            assert!((r.y as f32 - 570.5).abs() <= 0.5);
            assert_eq!(snap.find_by_name("editor.card"), Some(view::bounds(r)));
            assert_eq!(r.y + r.height + 6, anchor.y);
            assert_eq!(r.x + r.width, anchor.x + anchor.width)
        }
        let Some(out) = env::var_os("AURORA_EDITOR_REFERENCE").map(PathBuf::from) else {
            continue;
        };
        std::fs::create_dir_all(&out).unwrap();
        for scale_120 in [120u32, 150, 180, 240] {
            app.output_scale = scale_120 as f32 / 120.;
            let snap = app.draw().snapshot(&app.theme);
            std::fs::write(
                out.join(format!("{scene}-scene-{scale_120}.json")),
                snap.layout_json().unwrap(),
            )
            .unwrap();
            let width = (1182 * scale_120).div_ceil(120);
            let height = (716 * scale_120).div_ceil(120);
            let mut pixels = vec![0u8; (width * height * 4) as usize];
            RasterTarget {
                pixels: &mut pixels,
                width: width as i32,
                height: height as i32,
                stride: width as usize * 4,
                scale_120,
            }
            .paint_with_text(&snap, None, Some(&app.text))
            .unwrap();
            for px in pixels.as_chunks_mut::<4>().0 {
                px.swap(0, 2)
            }
            image::save_buffer(
                out.join(format!("{scene}-native-{scale_120}.png")),
                &pixels,
                width,
                height,
                image::ColorType::Rgba8,
            )
            .unwrap()
        }
    }
}
#[test]
fn the_rail_heading_follows_the_delivery_uppercase() {
    let _guard = CHROME_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let pseudo = i18n::pseudo_locale();
    i18n::set_pseudo_locale(false);

    i18n::set_language(Language::En);
    assert_eq!(rail_heading(), "EXPLORER");
    i18n::set_language(Language::Fr);
    assert_eq!(rail_heading(), "EXPLORATEUR");
    i18n::set_language(Language::It);
    assert_eq!(rail_heading(), "ESPLORA RISORSE");
    i18n::set_language(Language::Ja);
    assert_eq!(
        rail_heading(),
        "エクスプローラー",
        "CJK has no case and must stay unchanged"
    );

    i18n::set_language(Language::ZhCn);
    i18n::set_pseudo_locale(pseudo);
}

#[test]
fn every_editor_key_has_nine_languages() {
    let mut seen = std::collections::HashSet::new();
    for key in editor::ALL {
        assert!(seen.insert(*key), "{key:?} is listed twice in ALL");
        for language in Language::ALL {
            assert!(
                !editor::text(language, *key).trim().is_empty(),
                "{key:?} has no text in {language:?}"
            );
        }
    }
}

#[test]
fn every_editor_key_keeps_its_placeholder_count() {
    for key in editor::ALL {
        let expected = editor::text(Language::En, *key).matches("$arg").count();
        for language in Language::ALL {
            let actual = editor::text(language, *key).matches("$arg").count();
            assert_eq!(
                actual, expected,
                "{key:?} has {actual} placeholders in {language:?}, English has {expected}"
            );
        }
    }
}

#[test]
fn the_chrome_templates_fill_in_order() {
    let _guard = CHROME_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let pseudo = i18n::pseudo_locale();
    i18n::set_pseudo_locale(false);

    i18n::set_language(Language::En);
    assert_eq!(
        editor::three(editor::Key::StatusLine, 18, 24, 5),
        "Ln 18, Col 24   lines: 5"
    );
    assert_eq!(
        editor::two(editor::Key::OpenFailed, "a.txt", "denied"),
        "Could not open a.txt: denied"
    );
    assert_eq!(
        editor::one(editor::Key::SavedPath, "/tmp/a.txt"),
        "Saved /tmp/a.txt"
    );

    i18n::set_language(Language::De);
    assert_eq!(
        editor::one(editor::Key::SavedPath, "/tmp/a.txt"),
        "/tmp/a.txt gespeichert"
    );

    i18n::set_language(Language::ZhCn);
    i18n::set_pseudo_locale(pseudo);
}

#[test]
fn the_language_is_read_from_the_shared_settings_file() {
    let _guard = CHROME_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = env::temp_dir().join(format!("aurora-editor-language-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("aurora")).unwrap();
    std::fs::write(
        root.join("aurora").join("settings.json"),
        r#"{"language": "ru"}"#,
    )
    .unwrap();

    let previous = env::var_os("XDG_CONFIG_HOME");
    // Settings::path resolves the env var lazily; the lock keeps this test
    // from racing the other tests that render chrome.
    unsafe { env::set_var("XDG_CONFIG_HOME", &root) };
    let settings = Settings::load();
    i18n::set_language(settings.language);
    let active = i18n::language();
    match previous {
        Some(value) => unsafe { env::set_var("XDG_CONFIG_HOME", value) },
        None => unsafe { env::remove_var("XDG_CONFIG_HOME") },
    }
    i18n::set_language(Language::ZhCn);
    let _ = std::fs::remove_dir_all(root);

    assert_eq!(settings.language, Language::Ru);
    assert_eq!(active, Language::Ru);
}
