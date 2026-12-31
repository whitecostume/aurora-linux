use super::*;

#[test]
fn every_page_has_a_unique_identity_flag_and_english_name() {
    let mut ids = Vec::new();
    let mut flags = Vec::new();
    let mut names = Vec::new();
    for page in PAGES {
        assert!(!ids.contains(&page.id), "duplicate id {:?}", page.id);
        ids.push(page.id);
        assert!(!page.flag.is_empty(), "{} has no CLI flag", page.english);
        assert!(!flags.contains(&page.flag), "duplicate flag {}", page.flag);
        flags.push(page.flag);
        assert!(!names.contains(&page.english), "duplicate {}", page.english);
        names.push(page.english);
        assert!(page.group < GROUPS.len(), "{} has no group", page.english);
    }
    assert_eq!(PAGES.len(), 12);
}

#[test]
fn every_group_has_at_least_one_page() {
    for group in 0..GROUPS.len() {
        assert!(
            PAGES.iter().any(|page| page.group == group),
            "group {group} is empty"
        );
    }
}

#[test]
fn legacy_cli_flags_resolve_and_map_to_canonical_parents() {
    let legacy = [
        ("wallpaper", PageId::Wallpaper, PageId::Appearance),
        ("accounts", PageId::Accounts, PageId::Lock),
        ("keyboard", PageId::Keyboard, PageId::Pointer),
        ("printers", PageId::Printers, PageId::Bluetooth),
        ("input-method", PageId::InputMethod, PageId::Language),
        ("defaults", PageId::Defaults, PageId::Permissions),
        ("startup", PageId::Startup, PageId::Permissions),
        ("updates", PageId::Updates, PageId::About),
        ("drivers", PageId::Drivers, PageId::About),
        ("storage", PageId::Storage, PageId::About),
    ];
    for (flag, expected_id, expected_parent) in legacy {
        let resolved = resolve_flag(flag).expect(flag);
        assert_eq!(resolved, expected_id);
        assert_eq!(resolved.nav_parent(), expected_parent);
        assert!(
            PAGES.iter().any(|p| p.id == expected_parent),
            "parent {expected_parent:?} missing from PAGES"
        );
    }
    for page in PAGES {
        assert_eq!(resolve_flag(page.flag), Some(page.id));
        assert_eq!(page.id.nav_parent(), page.id);
    }
}

#[test]
fn a_page_matches_its_english_name_flag_and_sub_pages() {
    let network = PAGES
        .iter()
        .find(|page| page.id == PageId::Network)
        .expect("network page");
    assert!(network.matches("network"));
    assert!(!network.matches("bluetooth"));

    let about = PAGES
        .iter()
        .find(|page| page.id == PageId::About)
        .expect("about page");
    assert!(about.matches("updates"));
    assert!(about.matches("drivers"));
    assert!(about.matches("storage"));

    let perms = PAGES
        .iter()
        .find(|page| page.id == PageId::Permissions)
        .expect("permissions page");
    assert!(perms.matches("defaults"));
    assert!(perms.matches("startup"));
}
