//! The Files sidebar geometry (`prototype.html:170-185`).
//!
//! `.files-side` is 178 px wide and carries its own 1 px right rule, 11/9 px
//! padding and a 2 px flex gap. The design's CSS line-height is inherited from
//! `.screen` (1.45), so an 8.5 px heading has a 12.325 px line box and a 26.325
//! px flow advance even though its painted block is 26 px. That fractional
//! flow is what puts 下载 at y=158 and 废纸篓 at y=276 in the measured table;
//! rounding each block to 26 would drift by a pixel from the third group on.
//!
//! Everything here is pure geometry: no Wayland, no text renderer, no image
//! decoding. `main.rs` draws the returned rectangles and builds hit regions
//! from the same values, so the picture and the click target cannot diverge.

use std::path::PathBuf;

use aurora_text::layout::{Align, Edges, Justify, Rect, column};

/// `.files-side{width:178px;border-right:1px}`.
pub const WIDTH: i32 = 178;
/// The rule is inside the 178 px border box.
pub const RULE_X: i32 = WIDTH - 1;
pub const PADDING_Y: i32 = 11;
pub const PADDING_X: i32 = 9;
pub const GAP: i32 = 2;
/// `.side-title{padding:9px 8px 5px}` + a 12 px line box.
pub const TITLE_PAD_TOP: i32 = 9;
pub const TITLE_PAD_X: i32 = 8;
pub const TITLE_LINE: f32 = 12.0;
/// `.side-item{height:28px;padding:0 8px;border-radius:6px}`.
pub const ITEM: i32 = 28;
pub const ITEM_RADIUS: f32 = 6.0;
/// `.files-side{padding:11px 9px}`: the pill starts at the left padding.
pub const ITEM_X: i32 = PADDING_X;
pub const ITEM_WIDTH: i32 = 160;
/// `.side-item .sic svg{width:13px;height:13px;opacity:.9}`.
pub const ICON: i32 = 13;
pub const ICON_X: i32 = 17;
pub const ICON_GAP: i32 = 8;
pub const ICON_TOP: i32 = 8;
/// Icon right edge + the 8 px `.side-item` gap: 17 + 13 + 8 = 38.
pub const LABEL_X: i32 = ICON_X + ICON + ICON_GAP;
pub const LABEL_WIDTH: i32 = 123;
/// `.side-item` line box: 11/16, vertically centred in the 28 px row.
pub const LABEL_LINE: f32 = 16.0;
pub const LABEL_TOP: i32 = 6;
/// `.side-foot{margin-top:auto;padding:8px}`.
pub const FOOT_X: i32 = 17;
pub const FOOT_WIDTH: i32 = 144;
pub const FOOT_LINE: i32 = 12;
/// The measured line-box top is `H - 31`.
pub const FOOT_FROM_BOTTOM: i32 = 31;

/// The CSS flow advance of a heading: 9 + 12.325 + 5 = 26.325.
///
/// The painted block is still 26 px; only the flex flow keeps the fraction,
/// which is why the measured item list is 158/188/218/276 rather than
/// 157/187/217/275.
const TITLE_ADVANCE: f32 = TITLE_PAD_TOP as f32 + 12.325 + 5.0;

/// The seven sidebar entries in the order of the delivered Files window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Home,
    Recent,
    Starred,
    Downloads,
    Pictures,
    Documents,
    Trash,
}

impl Item {
    /// In the delivery's top-to-bottom order.
    pub const ALL: [Item; 7] = [
        Item::Home,
        Item::Recent,
        Item::Starred,
        Item::Downloads,
        Item::Pictures,
        Item::Documents,
        Item::Trash,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::Home => 0,
            Self::Recent => 1,
            Self::Starred => 2,
            Self::Downloads => 3,
            Self::Pictures => 4,
            Self::Documents => 5,
            Self::Trash => 6,
        }
    }

    /// The dump/inspection name (`files.item.home`, ...).
    pub const fn id(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Recent => "recent",
            Self::Starred => "starred",
            Self::Downloads => "downloads",
            Self::Pictures => "pictures",
            Self::Documents => "documents",
            Self::Trash => "trash",
        }
    }

    /// The Aurora system icon under `status/`.
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Recent => "clock",
            Self::Starred => "star",
            Self::Downloads => "download",
            Self::Pictures => "image",
            Self::Documents => "monitor",
            Self::Trash => "trash",
        }
    }
}

/// One heading: the 26 px block and its 12 px text line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Title {
    pub id: &'static str,
    pub block: Rect,
    pub text: Rect,
}

/// One entry row, its icon and its label line box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemRow {
    pub item: Item,
    /// The 160×28 pill (`border-radius:6`).
    pub rect: Rect,
    pub icon: Rect,
    pub label: Rect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub sidebar: Rect,
    pub rule: Rect,
    pub titles: [Title; 3],
    pub items: [ItemRow; 7],
    pub foot: Rect,
    pub height: i32,
}

/// Lay the sidebar out at the application surface height `height`.
pub fn layout(height: i32, scale: f32, scroll: i32) -> Layout {
    let height = height.max(1);
    let groups: [(&str, &[Item]); 3] = [
        ("favorites", &[Item::Home, Item::Recent, Item::Starred]),
        (
            "locations",
            &[Item::Downloads, Item::Pictures, Item::Documents],
        ),
        ("other", &[Item::Trash]),
    ];

    let mut titles = Vec::with_capacity(3);
    let mut items = Vec::with_capacity(Item::ALL.len());
    let mut flow = PADDING_Y as f32 - scroll as f32;
    let line_height = TITLE_LINE * scale;
    let title_height = TITLE_PAD_TOP as f32 + 5.0 + line_height;
    let row_height = (ITEM as f32 * scale).round();
    for (id, group) in groups {
        let block = Rect::new(ITEM_X as f32, flow.round(), ITEM_WIDTH as f32, title_height);
        titles.push(Title {
            id,
            block,
            // `.side-title{padding:9px 8px 5px}`: 17 px from the sidebar's
            // outer edge and 12 px tall.
            text: block.inset(Edges::new(
                TITLE_PAD_TOP as f32,
                TITLE_PAD_X as f32,
                5.0,
                TITLE_PAD_X as f32,
            )),
        });
        flow += TITLE_ADVANCE + TITLE_LINE * (scale - 1.0) + GAP as f32;

        // The items are a real flex column: fixed 28 px rows, 2 px gap. Its
        // rounded starts are the y values in the measured table.
        let start = flow;
        let count = group.len();
        let inner_height = count as f32 * row_height + (count as i32 - 1) as f32 * GAP as f32;
        let rects = column(
            Rect::new(ITEM_X as f32, start, ITEM_WIDTH as f32, inner_height),
            Edges::default(),
            GAP as f32,
            &vec![aurora_text::layout::Item::fixed(row_height); count],
            Align::Stretch,
            Justify::Start,
        );
        for (item, rect) in group.iter().zip(rects) {
            let y = rect.y;
            items.push(ItemRow {
                item: *item,
                rect,
                icon: Rect::new(
                    ICON_X as f32,
                    y + ICON_TOP as f32 + ((row_height - ITEM as f32) / 2.0).floor(),
                    ICON as f32,
                    ICON as f32,
                ),
                label: Rect::new(
                    LABEL_X as f32,
                    y + LABEL_TOP as f32
                        + ((row_height - ITEM as f32 - LABEL_LINE * (scale - 1.0)) / 2.0).floor(),
                    LABEL_WIDTH as f32,
                    LABEL_LINE * scale,
                ),
            });
        }
        flow = start + inner_height + GAP as f32;
    }

    Layout {
        sidebar: Rect::new(0.0, 0.0, WIDTH as f32, height as f32),
        rule: Rect::new(RULE_X as f32, 0.0, 1.0, height as f32),
        titles: titles.try_into().expect("three sidebar groups"),
        items: items.try_into().expect("seven sidebar entries"),
        foot: Rect::new(
            FOOT_X as f32,
            (height - FOOT_FROM_BOTTOM - (FOOT_LINE as f32 * (scale - 1.0)).ceil() as i32).max(0)
                as f32,
            FOOT_WIDTH as f32,
            FOOT_LINE as f32 * scale,
        ),
        height,
    }
}

impl Layout {
    /// Print the named rectangles when `AURORA_LAYOUT_DUMP` is enabled.
    pub fn dump(&self, dump: &aurora_text::layout::LayoutDump) {
        dump.rect("files.sidebar", self.sidebar);
        dump.rect("files.sidebar.rule", self.rule);
        for title in &self.titles {
            dump.rect(&format!("files.title.{}", title.id), title.block);
        }
        for item in &self.items {
            dump.rect(&format!("files.item.{}", item.item.id()), item.rect);
        }
        dump.rect("files.foot", self.foot);
    }
}

/// The theme's 16 px system icon for `name`, honouring the dark/light PNG set.
///
/// The installed theme wins; the vendored packaging tree is a development
/// fallback so a test running from the checkout draws the same raster the
/// image ships. Only PNG is considered: the image has no SVG decoder.
pub fn icon_path(dirs: &[PathBuf], name: &str, dark: bool, size: i32) -> Option<PathBuf> {
    let variant = if dark { "dark" } else { "light" };
    let mut sizes = [16_i32, 24, 32, 48];
    sizes.sort_by_key(|candidate| (candidate - size).abs());
    for dir in dirs {
        for size in sizes {
            let size = format!("{size}x{size}");
            let status = dir.join("icons").join("Aurora").join(size).join("status");
            for file in [
                format!("aurora-{variant}-{name}.png"),
                format!("{name}.png"),
            ] {
                let candidate = status.join(file);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    let bundled = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../resources/assets/icons/png/system")
        .join(variant)
        .join(format!("{name}-{}.png", sizes[0]));
    bundled.is_file().then_some(bundled)
}

#[cfg(test)]
mod tests;
