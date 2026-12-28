//! The settings window's geometry.
//!
//! The design (`settings.html`) lays the window out at one reference size,
//! 1120×720, and says what to do when the window is smaller:
//!
//! > 设置页在 1120 × 720 的参考窗口内布局完整；视口小于参考尺寸时整页等比缩放、
//! > 不出现横向滚动（`zoom = min(1, vw/W, vh/H)`）；窄栏文本不折行。
//!
//! So this module never reflows: the page is always composed at the reference
//! size and the renderer scales the result. That is what makes "a settings page
//! never overflows its window" true by construction rather than by checking
//! every page at every size — the old code laid each page out against the
//! window's own height and the Appearance page hung 48 px below a 600 px
//! window.
//!
//! Pure arithmetic and constants, so the nav geometry and the search filter are
//! testable without a Wayland connection or a font stack.

use aurora_common::pages;

use crate::Tab;

/// The design's window, which every page is composed against.
pub const REFERENCE: (i32, i32) = (1120, 720);

/// The delivered frame includes the SSD titlebar and the two window borders.
pub fn initial_size(output: (u32, u32)) -> (u32, u32) {
    use aurora_common::theme::METRICS;
    const MARGIN: u32 = 12;
    let width =
        (REFERENCE.0 as u32).min(output.0.saturating_sub(METRICS.work_left as u32 + MARGIN));
    let height =
        (REFERENCE.1 as u32).min(output.1.saturating_sub(METRICS.topbar_h as u32 + MARGIN));
    (
        width.saturating_sub(2).max(1),
        height.saturating_sub(METRICS.titlebar_h as u32 + 2).max(1),
    )
}

/// The window's own 1 px border. The design's 1120 px window is 1118 px
/// inside it; this app paints the client area, so the page starts one pixel
/// inside the nav divider and is two pixels narrower than the outer window.
pub const WINDOW_BORDER: i32 = 1;

/// The nav column: `settings.html`'s `.nav` is 240 px.
pub const NAV_W: i32 = 240;
pub const NAV_PAD_X: i32 = 10;
pub const NAV_PAD_Y: i32 = 12;
/// `.nav { gap:2px }` between the search, every group heading and every item.
pub const NAV_GAP: i32 = 2;
/// The search field at the top of the nav.
pub const SEARCH_H: i32 = 30;
pub const SEARCH_RADIUS: f32 = 8.0;
/// `.search { margin-bottom:9px }`; the flex gap adds another 2 px below it.
pub const SEARCH_GAP: i32 = 9;
/// A group heading: 8.5 px text in a line box plus `padding:9px 8px 4px`.
pub const GROUP_H: i32 = 25;
/// A nav row.
pub const ITEM_H: i32 = 30;
pub const ITEM_RADIUS: f32 = 7.0;
pub const ITEM_PAD_X: i32 = 8;
pub const ITEM_ICON: i32 = 14;
pub const ITEM_GAP: i32 = 9;

/// The page area to the right of the nav: `padding: 24px 28px`.
pub const CONTENT_PAD_X: i32 = 28;
pub const CONTENT_PAD_Y: i32 = 24;
/// The page heading's type sizes, and the line boxes they sit in.
///
/// The design's `.head h1` is 23 px with the font's normal line-height, which
/// for Inter is 34 px; the 10 px description is 15 px. Those are the boxes the
/// heading block is measured from, not the font sizes — using the sizes alone
/// put the first card 16 px too high when measured against the delivered
/// screenshots.
pub const HEAD_H1: f32 = 23.0;
pub const HEAD_H1_LINE: i32 = 34;
pub const HEAD_SUB: f32 = 10.0;
pub const HEAD_SUB_LINE: i32 = 15;
/// The 4 px `margin:4px 0 0` between the title and its description.
pub const HEAD_GAP: i32 = 4;

// The five nav groups live in `aurora_common::pages`; the painted heading is
// `aurora_common::i18n::group_label(page.group)`.

/// A page's place in the nav.
#[derive(Clone, Copy)]
pub struct Page {
    pub tab: Tab,
    /// The shared page identity, label, English name and search keywords.
    pub info: &'static pages::Page,
}

/// Every canonical sidebar page, in UF29 nav order (5 groups, 12 pages).
///
/// The labels themselves live in `aurora_common::pages` because the shell's
/// launcher also needs to turn a query into the flag that opens the page; a
/// second copy of the strings here would let the search result and the page it
/// opens drift apart.
pub const PAGES: [Page; 12] = [
    Page {
        tab: Tab::Appearance,
        info: &pages::PAGES[0],
    },
    Page {
        tab: Tab::Lock,
        info: &pages::PAGES[1],
    },
    Page {
        tab: Tab::Display,
        info: &pages::PAGES[2],
    },
    Page {
        tab: Tab::Sound,
        info: &pages::PAGES[3],
    },
    Page {
        tab: Tab::Pointer,
        info: &pages::PAGES[4],
    },
    Page {
        tab: Tab::Bluetooth,
        info: &pages::PAGES[5],
    },
    Page {
        tab: Tab::Power,
        info: &pages::PAGES[6],
    },
    Page {
        tab: Tab::Network,
        info: &pages::PAGES[7],
    },
    Page {
        tab: Tab::Language,
        info: &pages::PAGES[8],
    },
    Page {
        tab: Tab::Permissions,
        info: &pages::PAGES[9],
    },
    Page {
        tab: Tab::Accessibility,
        info: &pages::PAGES[10],
    },
    Page {
        tab: Tab::About,
        info: &pages::PAGES[11],
    },
];

/// Map any tab (including merged sub-tabs) to its canonical sidebar tab.
pub const fn nav_tab(tab: Tab) -> Tab {
    match tab {
        Tab::Wallpaper => Tab::Appearance,
        Tab::Accounts => Tab::Lock,
        Tab::Keyboard => Tab::Pointer,
        Tab::Printers => Tab::Bluetooth,
        Tab::InputMethod => Tab::Language,
        Tab::Defaults | Tab::Startup => Tab::Permissions,
        Tab::Updates | Tab::Drivers | Tab::Storage => Tab::About,
        other => other,
    }
}

/// Segmented sub-tabs rendered beneath the page header for merged pages.
pub const fn sub_tabs(tab: Tab) -> &'static [Tab] {
    match nav_tab(tab) {
        Tab::Appearance => &[Tab::Appearance, Tab::Wallpaper],
        Tab::Lock => &[Tab::Lock, Tab::Accounts],
        Tab::Pointer => &[Tab::Pointer, Tab::Keyboard],
        Tab::Bluetooth => &[Tab::Bluetooth, Tab::Printers],
        Tab::Language => &[Tab::Language, Tab::InputMethod],
        Tab::Permissions => &[Tab::Permissions, Tab::Defaults, Tab::Startup],
        _ => &[],
    }
}

/// Map any `Tab` (canonical or merged sub-tab) back to its shared `PageId`.
pub const fn page_id_for(tab: Tab) -> pages::PageId {
    match tab {
        Tab::Appearance => pages::PageId::Appearance,
        Tab::Wallpaper => pages::PageId::Wallpaper,
        Tab::Lock => pages::PageId::Lock,
        Tab::Accounts => pages::PageId::Accounts,
        Tab::Display => pages::PageId::Display,
        Tab::Pointer => pages::PageId::Pointer,
        Tab::Keyboard => pages::PageId::Keyboard,
        Tab::Sound => pages::PageId::Sound,
        Tab::Power => pages::PageId::Power,
        Tab::Updates => pages::PageId::Updates,
        Tab::Network => pages::PageId::Network,
        Tab::Bluetooth => pages::PageId::Bluetooth,
        Tab::Permissions => pages::PageId::Permissions,
        Tab::Defaults => pages::PageId::Defaults,
        Tab::About => pages::PageId::About,
        Tab::Language => pages::PageId::Language,
        Tab::InputMethod => pages::PageId::InputMethod,
        Tab::Accessibility => pages::PageId::Accessibility,
        Tab::Drivers => pages::PageId::Drivers,
        Tab::Startup => pages::PageId::Startup,
        Tab::Storage => pages::PageId::Storage,
        Tab::Printers => pages::PageId::Printers,
    }
}

/// One nav row's rectangle, and the group heading above it if it opens one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavRow {
    pub page: usize,
    pub rect: Rect,
    /// The heading drawn above this row, when it is the first of its group.
    pub heading: Option<Rect>,
}

pub use aurora_ui::PixelRect as Rect;

/// The nav's search field.
pub fn search_rect() -> Rect {
    Rect {
        x: NAV_PAD_X,
        y: NAV_PAD_Y,
        width: NAV_W - 2 * NAV_PAD_X,
        height: SEARCH_H,
    }
}

/// Which pages the nav shows for `query`.
///
/// Matching is case-insensitive over the Chinese label, the English name and
/// the page's description, so "wifi", "网络" and "Wi-Fi" all find the network
/// page. An empty query shows everything.
pub fn filter(query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return (0..PAGES.len()).collect();
    }
    PAGES
        .iter()
        .enumerate()
        .filter(|(_, page)| aurora_i18n::page_matches(page.info, &needle))
        .map(|(index, _)| index)
        .collect()
}

/// Lay the nav out for the pages in `shown`.
///
/// Returns one row per page with its rectangle, plus the group heading above
/// the first row of each group. Rows below the visible area are still placed —
/// the caller clips them — so scrolling needs no second layout pass.
pub fn nav_rows(shown: &[usize]) -> Vec<NavRow> {
    let mut rows = Vec::with_capacity(shown.len());
    // `.search { margin-bottom:9px }` plus the nav's 2 px flex gap.
    let mut y = search_rect().y + SEARCH_H + SEARCH_GAP + NAV_GAP;
    let mut previous_group = None;
    for &page in shown {
        let group = PAGES.get(page).map(|page| page.info.group).unwrap_or(0);
        let heading = if previous_group != Some(group) {
            let rect = Rect {
                x: NAV_PAD_X,
                y,
                width: NAV_W - 2 * NAV_PAD_X,
                height: GROUP_H,
            };
            y += GROUP_H + NAV_GAP;
            Some(rect)
        } else {
            None
        };
        previous_group = Some(group);
        rows.push(NavRow {
            page,
            rect: Rect {
                x: NAV_PAD_X,
                y,
                width: NAV_W - 2 * NAV_PAD_X,
                height: ITEM_H,
            },
            heading,
        });
        y += ITEM_H + NAV_GAP;
    }
    rows
}

/// The page area right of the nav: `padding: 24px 28px` inside the 1118 px
/// interior of the design's 1120 px window (the 1 px border is drawn by the
/// compositor, not by this canvas).
pub fn content_rect() -> Rect {
    let x = WINDOW_BORDER + NAV_W + CONTENT_PAD_X;
    Rect {
        x,
        y: CONTENT_PAD_Y,
        width: REFERENCE.0 - x - CONTENT_PAD_X - WINDOW_BORDER,
        height: REFERENCE.1 - 2 * CONTENT_PAD_Y,
    }
}

// --- language page --------------------------------------------------------

/// `settings.html`'s language page, which is the one page the delivery lays out
/// with its own list vocabulary instead of the generic `.row`:
///
/// ```css
/// .lang-list { display:flex; flex-direction:column; gap:1px; margin-top:2px }
/// .lang-row  { height:42px; padding:0 10px; border-radius:8px; gap:10px }
/// .lang-row .bcp { margin-left:2px; font-family:var(--mono); font-size:8.5px }
/// .lang-row .right { margin-left:auto; gap:8px }
/// .lang-row .tick { width:14px; height:14px }
/// .lhint { margin-top:10px; padding:9px 11px; border-radius:8px; gap:8px }
/// ```
///
/// The card is a `.card` too, so it keeps the 16 px top margin, 14 px radius,
/// `padding:14px 16px` and the `card-h` baseline row.
pub const LANG_CARD_RADIUS: f32 = 14.0;
/// `.card { border:1px solid var(--hairline-2); box-sizing:border-box }`; the
/// padding sits inside the border.
pub const LANG_CARD_BORDER: i32 = 1;
pub const LANG_CARD_PAD_X: i32 = 16;
pub const LANG_CARD_PAD_Y: i32 = 14;
/// The `11.5px` card heading in Inter's 16 px line box.
pub const LANG_CARD_HEAD_H: i32 = 16;
/// `.card-h { margin-bottom:8px }`.
pub const LANG_CARD_HEAD_GAP: i32 = 8;
/// `.lang-list`'s own gap and top margin.
pub const LANG_LIST_GAP: i32 = 1;
pub const LANG_LIST_MARGIN: i32 = 2;
/// A `.lang-row`: 42 px tall, 10 px side padding, 8 px radius.
pub const LANG_ROW_H: i32 = 42;
pub const LANG_ROW_PAD_X: i32 = 10;
pub const LANG_ROW_RADIUS: f32 = 8.0;
/// The flex gap between name, BCP tag and the right block.
pub const LANG_ROW_GAP: i32 = 10;
/// `.bcp { margin-left:2px }`, added to the flex gap.
pub const LANG_BCP_MARGIN: i32 = 2;
/// The 14 px tick and the 8 px gap between the tag and it.
pub const LANG_TICK: i32 = 14;
pub const LANG_RIGHT_GAP: i32 = 8;
/// `.lhint`, the delivered note under the card.
pub const LANG_HINT_MARGIN: i32 = 10;
pub const LANG_HINT_BORDER: i32 = 1;
pub const LANG_HINT_PAD_X: i32 = 11;
pub const LANG_HINT_PAD_Y: i32 = 9;
pub const LANG_HINT_RADIUS: f32 = 8.0;
pub const LANG_HINT_ICON: i32 = 12;
pub const LANG_HINT_GAP: i32 = 8;

/// The language card's rectangles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LanguageCard {
    /// The card's own rounded rectangle.
    pub card: Rect,
    /// Where the 11.5 px heading is drawn.
    pub title: Rect,
    /// The first `.lang-row`'s top edge.
    pub list_top: i32,
    /// The hint's top edge, 10 px under the card.
    pub hint_top: i32,
    /// The hint's inner text width (its own padding and globe removed).
    pub hint_text_width: i32,
}

/// The language card for `rows` languages.
pub fn language_card(rows: i32) -> LanguageCard {
    let content = content_rect();
    // `.card { margin-top:16px }` under the heading block; PAGE_HEADING_H
    // already ends with that 16 px, exactly as every other page's first card.
    let top = content.y + PAGE_HEADING_H;
    let list_height = language_list_height(rows);
    let height = LANG_CARD_BORDER * 2
        + LANG_CARD_PAD_Y * 2
        + LANG_CARD_HEAD_H
        + LANG_CARD_HEAD_GAP
        + LANG_LIST_MARGIN
        + list_height;
    LanguageCard {
        card: Rect {
            x: content.x,
            y: top,
            width: content.width,
            height,
        },
        title: Rect {
            x: content.x + LANG_CARD_BORDER + LANG_CARD_PAD_X,
            y: top + LANG_CARD_BORDER + LANG_CARD_PAD_Y,
            width: content.width - 2 * LANG_CARD_BORDER - 2 * LANG_CARD_PAD_X,
            height: LANG_CARD_HEAD_H,
        },
        list_top: top
            + LANG_CARD_BORDER
            + LANG_CARD_PAD_Y
            + LANG_CARD_HEAD_H
            + LANG_CARD_HEAD_GAP
            + LANG_LIST_MARGIN,
        hint_top: top + height + LANG_HINT_MARGIN,
        hint_text_width: content.width
            - 2 * LANG_HINT_BORDER
            - 2 * LANG_HINT_PAD_X
            - LANG_HINT_ICON
            - LANG_HINT_GAP,
    }
}

/// The height of a list of `rows` 42 px rows separated by a 1 px gap.
pub fn language_list_height(rows: i32) -> i32 {
    if rows <= 0 {
        return 0;
    }
    rows * LANG_ROW_H + (rows - 1) * LANG_LIST_GAP
}

/// The `index`th language row inside `card`.
pub fn language_row(card: LanguageCard, index: i32) -> Rect {
    Rect {
        x: card.card.x + LANG_CARD_BORDER + LANG_CARD_PAD_X,
        y: card.list_top + index * (LANG_ROW_H + LANG_LIST_GAP),
        width: card.card.width - 2 * LANG_CARD_BORDER - 2 * LANG_CARD_PAD_X,
        height: LANG_ROW_H,
    }
}

/// The hint's height for `lines` lines of 8.5 px text at 1.5 line height.
pub fn language_hint_height(lines: i32) -> i32 {
    LANG_HINT_PAD_Y * 2 + lines.max(1) * 13
}

// --- page cards -----------------------------------------------------------

/// A card's rounded box, its padding and its title row.
pub const CARD_RADIUS: f32 = 14.0;
pub const CARD_PAD: i32 = 16;
/// `margin-top:16px` between cards.
pub const CARD_GAP: i32 = 16;
/// `settings.html`'s `.content::-webkit-scrollbar` and its thumb.
pub const CONTENT_SCROLL_W: i32 = 7;
pub const CONTENT_SCROLL_RADIUS: f32 = 4.0;
/// The card's title line, and the space under it before the first row.
pub const CARD_TITLE_H: i32 = 26;
/// A row: `padding:9px 0` around two lines of text.
pub const ROW_H: i32 = 44;
/// The control column on the right of a row.
pub const ROW_CONTROL_W: i32 = 180;
/// The gap between a row's text and its control.
pub const ROW_GAP: i32 = 12;
/// The heading block above the first card: the 34 px title line box, the 4 px
/// gap, the 15 px description line and the card gap. 69 px — which, added to
/// the content's 24 px padding, puts the first card at 93, the position the
/// `permissions-dark.png` capture shows.
pub const PAGE_HEADING_H: i32 = HEAD_H1_LINE + HEAD_GAP + HEAD_SUB_LINE + CARD_GAP;

/// One card on a page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    /// The card's background rectangle.
    pub rect: Rect,
    /// Where the card's title is drawn.
    pub title: Rect,
    /// The first row's top edge; each row is [`ROW_H`] tall.
    pub rows_top: i32,
}

/// A row inside a card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub rect: Rect,
    /// The label and description column.
    pub text: Rect,
    /// The control column (a switch, a select, buttons).
    pub control: Rect,
}

/// The height a card needs for `rows` rows plus its title.
pub fn card_height(rows: i32) -> i32 {
    CARD_PAD * 2 + CARD_TITLE_H + 8 + rows.max(0) * ROW_H
}

/// Place the `index`th card on a page, stacked downward from the heading.
///
/// `offset` lets a page put something above its first card (the design's
/// wallpaper and theme pages start with a preview), and `previous` is the
/// height of every card above this one — pages have differently sized cards,
/// so an index alone cannot say where one starts. Scrollable pages pass their
/// current position as a negative offset.
pub fn card(offset: i32, previous: i32, height: i32) -> Card {
    let content = content_rect();
    let top = content.y + PAGE_HEADING_H + offset + previous;
    Card {
        rect: Rect {
            x: content.x,
            y: top,
            width: content.width,
            height,
        },
        title: Rect {
            x: content.x + CARD_PAD,
            y: top + CARD_PAD,
            width: content.width - 2 * CARD_PAD,
            height: CARD_TITLE_H,
        },
        rows_top: top + CARD_PAD + CARD_TITLE_H + 8,
    }
}

/// The `index`th row of `card`.
pub fn row(card: Card, index: i32) -> Row {
    let width = card.rect.width - 2 * CARD_PAD;
    let top = card.rows_top + index * ROW_H;
    Row {
        rect: Rect {
            x: card.rect.x + CARD_PAD,
            y: top,
            width,
            height: ROW_H,
        },
        text: Rect {
            x: card.rect.x + CARD_PAD,
            y: top,
            width: width - ROW_CONTROL_W - ROW_GAP,
            height: ROW_H,
        },
        control: Rect {
            x: card.rect.x + CARD_PAD + width - ROW_CONTROL_W,
            y: top + (ROW_H - 22) / 2,
            width: ROW_CONTROL_W,
            height: 22,
        },
    }
}

/// Settings' `.content` scrolls while the sidebar stays fixed. These cards
/// keep their reference geometry and can grow with the permission records.
pub fn permission_cards(apps: usize, launches: usize, offset: i32) -> [Card; 3] {
    let guarantees = card(offset, 0, card_height(3));
    let apps_top = guarantees.rect.height + CARD_GAP;
    let apps = card(offset, apps_top, card_height(apps.max(1) as i32));
    let audit = card(
        offset,
        apps_top + apps.rect.height + CARD_GAP,
        card_height(launches.max(1) as i32),
    );
    [guarantees, apps, audit]
}

/// The scale a page composed at [`REFERENCE`] is drawn at in a `width` ×
/// `height` window.
///
/// `min(1, …)` deliberately caps at 1: the design says a larger window shows
/// the page at its natural size rather than blowing the text up, and a 4K
/// display already gets its scaling from the compositor's output scale.
///
/// The 100% page fits the client area. The compositor draws the titlebar
/// at its own scale, and on an 800×600 output the Dock and ribbon leave a
/// 698×520 client for a newly opened Settings window.
pub fn zoom(width: i32, height: i32) -> f32 {
    let width = width.max(1) as f32 / REFERENCE.0 as f32;
    let height = height.max(1) as f32 / REFERENCE.1 as f32;
    width.min(height).min(1.0)
}

/// Map a pointer position in window coordinates into page coordinates.
///
/// The inverse of [`zoom`], and the one place the two must agree: drawing
/// scales the page up to the window, so hit-testing has to scale the pointer
/// down by the same factor or every control is off by the letterbox.
pub fn to_page(x: f64, y: f64, zoom: f32) -> (f64, f64) {
    let zoom = f64::from(zoom.max(f32::EPSILON));
    (x / zoom, y / zoom)
}

/// The offset the scaled page is drawn at inside the window.
///
/// The page is centred: at 800×600 the scaled page is 800×514, and pinning it
/// to the top-left would leave a 86 px band of window background at the bottom
/// that reads as a rendering fault.
pub fn page_origin(width: i32, height: i32, zoom: f32) -> (i32, i32) {
    let scaled_w = (REFERENCE.0 as f32 * zoom).round() as i32;
    let scaled_h = (REFERENCE.1 as f32 * zoom).round() as i32;
    ((width - scaled_w) / 2, (height - scaled_h) / 2)
}

#[cfg(test)]
mod tests {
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
}
