use super::*;

#[test]
fn submenu_follows_parent_flips_and_clamps() {
    for scale in [1., 1.25, 1.5, 2.] {
        let size = (1440, 900);
        let card = chrome::tray_menu_region(600, 1440, 900, 3, 0, scale);
        let parent = chrome::tray_menu_region(600, 1440, 900, 4, 0, scale);
        let anchor = Region::new(0, 90, 120, 28);
        let right = adjacent(parent, anchor, card, size);
        assert_eq!(right.x, parent.x + parent.width);
        assert_eq!(right.y + f64::from(chrome::APP_MENU_INSET), anchor.y);
        let far = chrome::tray_menu_region(1430, 1440, 900, 4, 0, scale);
        let left = adjacent(far, Region::new(0, 880, 120, 28), card, size);
        assert_eq!(left.x + left.width, far.x);
        assert_eq!(left.y + left.height, 896.);
    }
}

#[test]
fn keyboard_skips_disabled_rows_and_separators() {
    let mut panel = Panel::new(
        (0..4)
            .map(|id| MenuEntry {
                id,
                label: format!("entry {id}"),
                enabled: id != 1,
                is_separator: id == 2,
                toggle_state: -1,
                submenu: false,
                children: vec![],
            })
            .collect(),
    );
    panel.step(false);
    assert_eq!(panel.selected, Some(0));
    panel.step(false);
    assert_eq!(panel.selected, Some(3));
    panel.step(false);
    assert_eq!(panel.selected, Some(0));
    panel.step(true);
    assert_eq!(panel.selected, Some(3));
}
