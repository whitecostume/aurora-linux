use super::*;

const H: i32 = 434;

fn item(layout: &Layout, item: Item) -> ItemRow {
    layout
        .items
        .iter()
        .copied()
        .find(|row| row.item == item)
        .expect("item exists")
}

#[test]
fn the_sidebar_is_178_wide_with_a_rule_at_177() {
    let layout = layout(H, 1.0, 0);
    assert_eq!(layout.sidebar, Rect::new(0.0, 0.0, 178.0, 434.0));
    assert_eq!(layout.rule, Rect::new(177.0, 0.0, 1.0, 434.0));
    assert_eq!(layout.height, H);
}

#[test]
fn headings_are_26_high_at_the_measured_tops() {
    let layout = layout(H, 1.0, 0);
    let expected = [("favorites", 11), ("locations", 129), ("other", 248)];
    for (title, (id, y)) in layout.titles.iter().zip(expected) {
        assert_eq!(title.id, id);
        assert_eq!(title.block, Rect::new(9.0, y as f32, 160.0, 26.0));
        assert_eq!(title.text, Rect::new(17.0, (y + 9) as f32, 144.0, 12.0));
    }
}

#[test]
fn items_are_28_high_and_follow_the_measured_table() {
    let layout = layout(H, 1.0, 0);
    let expected = [
        (Item::Home, 39),
        (Item::Recent, 69),
        (Item::Starred, 99),
        (Item::Downloads, 158),
        (Item::Pictures, 188),
        (Item::Documents, 218),
        (Item::Trash, 276),
    ];
    assert_eq!(layout.items.len(), expected.len());
    for (index, (item, y)) in expected.into_iter().enumerate() {
        let row = layout.items[index];
        assert_eq!(row.item, item);
        assert_eq!(row.rect, Rect::new(9.0, y as f32, 160.0, 28.0));
    }
    // The 2 px gap inside a group; the 26 px heading (and the fractional
    // flow) sits between the third and fourth rows, so a cross-group
    // difference is not a row gap.
    assert_eq!(layout.items[1].rect.y - layout.items[0].rect.bottom(), 2.0);
    assert_eq!(layout.items[2].rect.y - layout.items[1].rect.bottom(), 2.0);
    assert_eq!(layout.items[4].rect.y - layout.items[3].rect.bottom(), 2.0);
    assert_eq!(layout.items[5].rect.y - layout.items[4].rect.bottom(), 2.0);
    // 图片 ends at 216, the 其他 heading starts at 248 and 废纸篓 at 276.
    assert_eq!(layout.titles[2].block.y, 248.0);
    assert_eq!(layout.items[6].rect.y, 276.0);
}

#[test]
fn icons_and_labels_sit_on_the_measured_columns() {
    let layout = layout(H, 1.0, 0);
    for row in &layout.items {
        assert_eq!(
            row.icon,
            Rect::new(17.0, row.rect.y + 8.0, 13.0, 13.0),
            "{:?}",
            row.item
        );
        assert_eq!(
            row.label,
            Rect::new(38.0, row.rect.y + 6.0, 123.0, 16.0),
            "{:?}",
            row.item
        );
        assert_eq!(row.label.right(), 161.0);
        assert_eq!(row.icon.right() + 8.0, row.label.x);
    }
}

#[test]
fn home_active_pill_is_the_designed_rect() {
    let layout = layout(H, 1.0, 0);
    let home = item(&layout, Item::Home);
    assert_eq!(home.rect, Rect::new(9.0, 39.0, 160.0, 28.0));
    assert_eq!((home.rect.width, home.rect.height), (160.0, 28.0));
    assert_eq!(ITEM_RADIUS, 6.0);
}

#[test]
fn recent_and_starred_use_clock_and_star_icons() {
    assert_eq!(Item::Recent.icon(), "clock");
    assert_eq!(Item::Starred.icon(), "star");
    for item in Item::ALL {
        assert!(!item.icon().is_empty());
    }
}

#[test]
fn the_path_is_pinned_31_px_above_the_bottom() {
    assert_eq!(layout(H, 1.0, 0).foot, Rect::new(17.0, 403.0, 144.0, 12.0));
    assert_eq!(
        layout(832, 1.0, 0).foot,
        Rect::new(17.0, 801.0, 144.0, 12.0)
    );
    // The footer never moves the rows above it; it is margin-top:auto.
    let short = layout(434, 1.0, 0);
    let tall = layout(832, 1.0, 0);
    assert_eq!(short.items, tall.items);
    assert_eq!(short.titles, tall.titles);
}

#[test]
fn the_measured_table_does_not_depend_on_the_window_width() {
    // The module has no width input, which is the point: a narrow window
    // cannot move the sidebar rows, and the 178 px column stays fixed.
    let layout = layout(620, 1.0, 0);
    assert_eq!(layout.items[0].rect.x, 9.0);
    assert_eq!(layout.sidebar.width, 178.0);
}
