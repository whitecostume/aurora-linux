use super::*;

#[test]
fn the_reference_window_is_the_designs() {
    assert_eq!(REFERENCE, (1120, 720));
    // The nav is 240, the page 880 including its 28 px padding on each
    // side, and the design's 1 px window border sits outside both. The
    // card is therefore 822 px, as settings.html's box model says.
    assert_eq!(NAV_W, 240);
    let content = content_rect();
    assert_eq!(
        content.width + NAV_W + 2 * CONTENT_PAD_X + 2 * WINDOW_BORDER,
        REFERENCE.0
    );
    assert_eq!(content.x, 269);
    assert_eq!(content.width, 822);
}

#[test]
fn a_larger_window_shows_the_page_at_its_natural_size() {
    // Never upscale: a 4K panel already has the compositor's output scale,
    // and blowing a 10 px label up to 20 would break the design's type
    // hierarchy.
    assert_eq!(zoom(1120, 720), 1.0);
    assert_eq!(zoom(1600, 900), 1.0);
    assert_eq!(zoom(3840, 2160), 1.0);
}

#[test]
fn a_smaller_window_scales_the_whole_page_down() {
    // 800×600 is the acceptance size: 800/1120 = 0.714 is the limiting
    // ratio, since 600/720 = 0.833 is larger.
    let scale = zoom(800, 600);
    assert!((scale - 800.0 / 1120.0).abs() < 0.001);
    // Whatever the window, the scaled page fits inside it — this is the
    // property the design's rule exists for.
    for (w, h) in [(800, 600), (760, 520), (900, 600), (1024, 768)] {
        let scale = zoom(w, h) as f64;
        assert!(
            REFERENCE.0 as f64 * scale <= f64::from(w) + 1.0,
            "page wider than {w}"
        );
        assert!(
            REFERENCE.1 as f64 * scale <= f64::from(h) + 1.0,
            "page taller than {h}"
        );
    }
}

#[test]
fn the_pointer_is_mapped_back_through_the_same_scale() {
    // The round trip that matters: a control at page (500, 300) is at
    // window (500·zoom, 300·zoom), and hit-testing must invert it.
    for zoom in [1.0, 800.0 / 1120.0, 0.5] {
        let (x, y) = to_page(500.0 * zoom as f64, 300.0 * zoom as f64, zoom);
        assert!((x - 500.0).abs() < 0.01, "x drifted to {x}");
        assert!((y - 300.0).abs() < 0.01, "y drifted to {y}");
    }
    // A zero zoom cannot divide; it must not produce NaN.
    let (x, y) = to_page(10.0, 10.0, 0.0);
    assert!(x.is_finite() && y.is_finite());
}

#[test]
fn the_scaled_page_is_centred() {
    // 800×600: the page scales to 800×514, so it is pinned to the top and
    // 43 px of window background shows at the bottom.
    let scale = zoom(800, 600);
    let (x, y) = page_origin(800, 600, scale);
    assert_eq!(x, 0, "the width-limits scale leaves no side margin");
    assert!(y > 0, "a shorter window leaves a band to centre in");
    // At the reference size there is no offset at all.
    assert_eq!(page_origin(1120, 720, 1.0), (0, 0));
}

#[test]
fn every_page_is_listed_once_in_a_group() {
    // A duplicate would paint two nav rows over each other; a missing page
    // would be unreachable.
    let mut seen = Vec::new();
    for page in PAGES {
        assert!(
            !seen.contains(&page.info.english),
            "duplicate {}",
            page.info.english
        );
        seen.push(page.info.english);
        assert!(
            page.info.group < pages::GROUPS.len(),
            "{} has no group",
            page.info.english
        );
    }
    // Every group has at least one page, or its heading would be orphaned.
    for group in 0..pages::GROUPS.len() {
        assert!(
            PAGES.iter().any(|page| page.info.group == group),
            "group {group} is empty"
        );
    }
}

#[test]
fn every_page_maps_to_its_shared_identity() {
    // The settings nav and the launcher's search both index this table.
    // Keeping the order pinned here means a page inserted in one place but
    // not the other is caught before a search result opens the wrong page.
    assert_eq!(PAGES.len(), pages::PAGES.len());
    for (index, page) in PAGES.iter().enumerate() {
        assert_eq!(page.info.id, pages::PAGES[index].id);
        assert_eq!(crate::tab_for(page.info.id), page.tab);
    }
}

#[test]
fn the_nav_puts_the_search_above_the_first_heading() {
    let rows = nav_rows(&[0, 1, 2, 3]);
    let search = search_rect();
    let first = rows[0];
    assert!(first.heading.is_some(), "the first row opens its group");
    let heading = first.heading.unwrap();
    assert!(heading.y >= search.y + search.height + SEARCH_GAP);
    assert!(first.rect.y > heading.y, "the row sits under its heading");
    // Pages 0–1 are both in 外观与个性, so only the first carries a heading;
    // page 2 is 显示, which opens 硬件与视听 and gets its own.
    assert!(rows[1].heading.is_none());
    assert!(rows[2].heading.is_some(), "a new group opens a heading");
    assert!(
        rows[3].heading.is_none(),
        "the rest of group 1 are plain rows"
    );
}

#[test]
fn streamlined_twelve_page_nav_order_matches_spec() {
    let rows = nav_rows(&(0..PAGES.len()).collect::<Vec<_>>());
    let ordered: Vec<Tab> = rows.iter().map(|row| PAGES[row.page].tab).collect();
    assert_eq!(
        ordered,
        vec![
            Tab::Appearance,
            Tab::Lock,
            Tab::Display,
            Tab::Sound,
            Tab::Pointer,
            Tab::Bluetooth,
            Tab::Power,
            Tab::Network,
            Tab::Language,
            Tab::Permissions,
            Tab::Accessibility,
            Tab::About,
        ]
    );
    // Language follows Network inside Connection & Input without a new heading.
    assert!(rows[8].heading.is_none());
    assert_eq!(rows[8].rect.height, ITEM_H);
    assert_eq!(rows[8].rect.y, rows[7].rect.y + ITEM_H + NAV_GAP);
}

#[test]
fn the_language_page_is_nine_rows_that_fit_the_reference_page() {
    // `.lang-row` 42 px + 1 px gap: 9×42 + 8×1 = 386, the delivered
    // scrollHeight for the 1120×720 window.
    assert_eq!(language_list_height(9), 386);
    assert_eq!(LANG_ROW_H, 42);
    assert_eq!(LANG_LIST_GAP, 1);
    let card = language_card(9);
    assert_eq!(card.card.x, content_rect().x);
    assert_eq!(card.card.width, 822);
    assert_eq!(card.card.height, 2 + 14 * 2 + 16 + 8 + 2 + 386);
    // `.lang-row` is the card's 822 px minus its 2 px border and 32 px
    // padding: 788, the delivered width.
    let first = language_row(card, 0);
    assert_eq!(first.width, 788);
    assert_eq!(first.x, card.card.x + 1 + 16);
    // `.lhint` is 822 px wide; its text loses the 2 px border, 22 px
    // padding and the 12+8 px globe/gap: 778.
    assert_eq!(card.hint_text_width, 778);
    // The card starts where every page's first card does and ends well
    // above the window's bottom; the hint follows 10 px below.
    assert_eq!(card.card.y, 24 + PAGE_HEADING_H);
    assert!(card.hint_top + language_hint_height(1) < REFERENCE.1);
    // Rows are 42 px apart and never overlap.
    for index in 1..9 {
        let previous = language_row(card, index - 1);
        let row = language_row(card, index);
        assert_eq!(row.y, previous.y + LANG_ROW_H + LANG_LIST_GAP);
        assert_eq!(row.height, LANG_ROW_H);
        assert!(row.x + row.width <= card.card.x + card.card.width);
    }
    // 800×600 scales the whole page; the last row and hint stay inside the
    // scaled page, so the language page needs no scrolling.
    let zoom = zoom(800, 600);
    let last = language_row(card, 8);
    let scaled_bottom = (last.y + last.height) as f32 * zoom;
    assert!(scaled_bottom <= 600.0);
    let hint_bottom = (card.hint_top + language_hint_height(2)) as f32 * zoom;
    assert!(hint_bottom <= 600.0);
}

#[test]
fn a_dense_language_page_still_fits_the_height() {
    // The delivery's reason for choosing 42 px: nine rows plus the hint
    // must fit without scrolling. Guard the arithmetic, not the pixels.
    let card = language_card(9);
    assert!(card.card.y + card.card.height <= REFERENCE.1);
    assert!(card.hint_top + language_hint_height(3) <= REFERENCE.1);
}

#[test]
fn a_group_that_starts_mid_list_still_gets_its_heading() {
    let _lock = crate::tests::LANGUAGE_LOCK.lock().unwrap();
    aurora_common::i18n::set_language(aurora_common::i18n::Language::ZhCn);
    // Searching for two pages in different groups must show both headings.
    let shown = filter("网络");
    let rows = nav_rows(&shown);
    assert_eq!(shown.len(), 1);
    assert!(rows[0].heading.is_some());
    // And a filtered list keeps the design's order.
    let both = filter("e");
    let mut last = 0;
    for page in &both {
        assert!(*page >= last, "filter reordered the pages");
        last = *page;
    }
}

#[test]
fn the_search_matches_labels_english_names_and_keywords() {
    let _lock = crate::tests::LANGUAGE_LOCK.lock().unwrap();
    aurora_common::i18n::set_language(aurora_common::i18n::Language::ZhCn);
    // Empty shows everything.
    assert_eq!(filter("").len(), PAGES.len());
    assert_eq!(filter("   ").len(), PAGES.len());
    // The Chinese label, the English name and a keyword all work.
    let by_label = filter("网络");
    assert_eq!(by_label.len(), 1);
    assert_eq!(PAGES[by_label[0]].tab, Tab::Network);
    let by_english = filter("network");
    assert_eq!(by_english, by_label);
    let by_keyword = filter("wifi");
    assert_eq!(by_keyword, by_label);
    // Merged sub-page keywords still resolve to their canonical parent.
    assert!(
        filter("壁纸")
            .iter()
            .any(|&i| PAGES[i].tab == Tab::Appearance)
    );
    assert!(
        filter("打印机")
            .iter()
            .any(|&i| PAGES[i].tab == Tab::Bluetooth)
    );
    assert!(
        filter("输入法")
            .iter()
            .any(|&i| PAGES[i].tab == Tab::Language)
    );
    assert!(filter("更新").iter().any(|&i| PAGES[i].tab == Tab::About));
    // Case does not matter.
    assert_eq!(filter("NETWORK"), by_label);
    // A query nothing matches shows nothing, so the nav is empty rather
    // than silently showing everything.
    assert!(filter("zzzz").is_empty());
}

#[test]
fn rows_never_overlap_and_the_column_fits_reference_without_scrolling() {
    let rows = nav_rows(&(0..PAGES.len()).collect::<Vec<_>>());
    for pair in rows.windows(2) {
        assert!(
            pair[0].rect.y + pair[0].rect.height <= pair[1].rect.y,
            "rows overlap"
        );
    }
    // UF29: all 5 groups and 12 pages fit inside the 1120×720 client area
    // (height 684 px) without scrolling.
    let bottom = rows.last().expect("rows").rect.y + rows.last().unwrap().rect.height;
    assert!(
        bottom + NAV_PAD_Y <= REFERENCE.1 - 36,
        "12-page nav overflows 1120x720 client height: bottom={bottom}"
    );
    // And it fits the column's width.
    for row in &rows {
        assert!(row.rect.x + row.rect.width <= NAV_W);
    }
}

#[test]
fn the_page_area_fits_the_reference_window() {
    let content = content_rect();
    assert_eq!(content.x, WINDOW_BORDER + NAV_W + CONTENT_PAD_X);
    assert!(content.y > 0);
    assert!(content.y + content.height <= REFERENCE.1);
    assert!(content.x + content.width <= REFERENCE.0);
}

#[test]
fn cards_stack_downward_below_the_heading() {
    let first = card(0, 0, card_height(3));
    assert_eq!(first.rect.x, content_rect().x);
    assert_eq!(first.rect.width, content_rect().width);
    // The first card starts below the title and its description.
    assert!(first.rect.y > content_rect().y + HEAD_H1 as i32);
    // The second card starts after the first plus the gap.
    let second = card(0, card_height(3) + CARD_GAP, card_height(2));
    let gap = second.rect.y - (first.rect.y + first.rect.height);
    assert_eq!(gap, CARD_GAP, "cards are 16 px apart");
}

#[test]
fn a_cards_rows_leave_room_for_their_controls() {
    let card = card(0, 0, card_height(3));
    let mut previous = card.rows_top;
    for index in 0..3 {
        let row = row(card, index);
        assert!(row.rect.y >= previous, "rows overlap");
        previous = row.rect.y + ROW_H;
        // The text column stops short of the control column.
        assert!(
            row.text.x + row.text.width <= row.control.x,
            "the text runs into the control"
        );
        // The control ends at the card's inner edge.
        assert_eq!(
            row.control.x + row.control.width,
            card.rect.x + card.rect.width - CARD_PAD
        );
        // And the row stays inside the card.
        assert!(row.rect.y + row.rect.height <= card.rect.y + card.rect.height);
    }
}

#[test]
fn a_card_is_exactly_as_tall_as_its_rows() {
    // The height helper and the row placement must agree, or the last row
    // is clipped by its own card.
    for rows in 1..=5 {
        let height = card_height(rows);
        let card = card(0, 0, height);
        let last = row(card, rows - 1);
        assert!(
            last.rect.y + last.rect.height <= card.rect.y + card.rect.height,
            "{rows} rows overflow a card of height {height}"
        );
    }
    assert_eq!(card_height(0), CARD_PAD * 2 + CARD_TITLE_H + 8);
}

#[test]
fn the_first_card_lands_where_the_design_puts_it() {
    // The delivered `permissions-dark.png` capture has its first card's top
    // edge 94 px into the client area (218 px in the 1440×900 frame, minus
    // the window's 90 px top and 34 px titlebar). The content's own 24 px
    // padding plus this heading block produce 93 — a pixel of rounding
    // against a browser's own line-height, which is as close as an integer
    // layout can get without pinning a font's metrics.
    let first = card(0, 0, card_height(3));
    assert_eq!(first.rect.y, 24 + PAGE_HEADING_H);
    assert!(
        (first.rect.y - 94).abs() <= 1,
        "first card at {}",
        first.rect.y
    );
    // …and the card is as tall as the design's: the capture measures 198 px
    // from the first card's top edge to its bottom (218..415).
    assert_eq!(card_height(3), 198);
}

#[test]
fn a_page_of_three_row_cards_fits_the_reference_page() {
    // The design's densest pages are three cards; if that ever stops
    // fitting, the page would be clipped rather than scaled.
    let mut previous = 0;
    let mut bottom = 0;
    for _ in 0..3 {
        let card = card(0, previous, card_height(3));
        bottom = card.rect.y + card.rect.height;
        previous += card_height(3) + CARD_GAP;
    }
    assert!(
        bottom <= REFERENCE.1,
        "three three-row cards end at {bottom}, past the {REFERENCE:?} page"
    );
}
