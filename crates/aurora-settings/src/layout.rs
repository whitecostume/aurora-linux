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
mod tests;
