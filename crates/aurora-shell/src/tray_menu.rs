//! prototype.html .tray-menu and .tray-menu button. Each level is a
//! separate Flex card on the same overlay. Its resolved row anchors the
//! next level and supplies the pointer target.
use super::*;
use aurora_sni::MenuEntry;
use aurora_ui::flex::{Element as E, LayoutAlignItems, layout_at_scale};
use aurora_ui::scene::IdGen;

#[derive(Default)]
pub(super) struct Panel {
    pub entries: Vec<MenuEntry>,
    pub selected: Option<usize>,
    pub region: Region,
    pub rows: Vec<Region>,
    pub offset: i32,
    pub max_offset: i32,
}

impl Panel {
    pub fn new(entries: Vec<MenuEntry>) -> Self {
        Self {
            entries,
            ..Self::default()
        }
    }
    pub fn selectable(&self, index: usize) -> bool {
        self.entries
            .get(index)
            .is_some_and(|e| e.enabled && !e.is_separator)
    }
    pub fn step(&mut self, backward: bool) {
        let n = self.entries.len();
        let start = self
            .selected
            .unwrap_or(if backward { 0 } else { n.saturating_sub(1) });
        self.selected = (1..=n)
            .map(|i| {
                if backward {
                    (start + n - i) % n
                } else {
                    (start + i) % n
                }
            })
            .find(|&i| self.selectable(i));
        if let Some(row) = self.selected.and_then(|i| self.rows.get(i)) {
            let top = self.region.y + f64::from(chrome::APP_MENU_INSET);
            let bottom = self.region.y + self.region.height - f64::from(chrome::APP_MENU_INSET);
            let delta = (row.y + row.height - bottom).max(0.) + (row.y - top).min(0.);
            self.offset = (self.offset + delta as i32).clamp(0, self.max_offset);
        }
    }
    pub fn bounds(&self, right: i32, size: (u32, u32), scale: f32) -> Region {
        let seps = self.entries.iter().filter(|e| e.is_separator).count();
        chrome::tray_menu_region(
            right,
            size.0 as i32,
            size.1 as i32,
            self.entries.len() - seps,
            seps,
            scale,
        )
    }
}

pub(super) fn adjacent(
    parent: Region,
    anchor: Region,
    mut card: Region,
    size: (u32, u32),
) -> Region {
    let right = parent.x + parent.width;
    let left = parent.x - card.width;
    let limit = (size.0 as f64 - card.width - 4.).max(4.);
    card.x = if right <= limit {
        right
    } else {
        left.clamp(4., limit)
    };
    card.y = (anchor.y - f64::from(chrome::APP_MENU_INSET))
        .clamp(4., (size.1 as f64 - card.height - 4.).max(4.));
    card
}

pub(super) fn scene(
    popup: &mut TrayPopup,
    palette: &ShellPalette,
    theme: &aurora_common::theme::Theme,
    overflow_icons: &[Option<IconImage>],
    fonts: &aurora_text::TextRenderer,
) -> aurora_scene::Node {
    let size = popup.size;
    let scale = popup.scale;
    let inset = chrome::APP_MENU_INSET;
    let row_h = chrome::app_menu_row_height(scale);
    let style = TextStyle::new(11. * scale, 16. * scale, "Inter");
    let mut root = crate::menu_scene::MenuScene::new(size.0 as i32, size.1 as i32).root;
    root.semantics = Some(aurora_scene::Semantics::new("menu", "tray-menu"));
    let mut ids = IdGen::new(root.id + 1);
    let last = popup.panels.len() - 1;
    let mut parent = None;
    for (depth, panel) in popup.panels.iter_mut().enumerate() {
        let mut region = panel.bounds(popup.anchor_right_x, size, scale);
        let limit = (size.1 as i32 - 40).max(1);
        panel.max_offset = (region.height as i32 - limit).max(0);
        panel.offset = panel.offset.min(panel.max_offset);
        region.height = region.height.min(f64::from(limit));
        region.y = 36.;
        if let Some((outer, anchor)) = parent {
            region = adjacent(outer, anchor, region, size);
        }
        panel.region = region;
        let (x, y, w, h) = (
            region.x as i32,
            region.y as i32,
            region.width as i32,
            region.height as i32,
        );
        let selected_idx = panel.selected;
        let keyboard_focus = popup.keyboard_focus && depth == last;
        let overflow = matches!(popup.kind, TrayPopupKind::Overflow { .. });
        let tag = if overflow {
            "tray.overflow".to_string()
        } else if depth == 0 {
            "tray.menu".into()
        } else {
            format!("tray.submenu.{depth}")
        };
        let mut menu_col = E::column()
            .name(&tag)
            .size(w as f32, h as f32)
            .p(inset as f32)
            .clip()
            .scroll_offset(0, panel.offset)
            .radius(10.)
            .bg(palette.launcher_bg.as_rgba())
            .border(palette.glass_border.as_rgba(), 1.);
        for (index, entry) in panel.entries.iter().enumerate() {
            if entry.is_separator {
                menu_col = menu_col.child(
                    E::column()
                        .name(format!("row.{index}"))
                        .w_full()
                        .h(chrome::MENU_SEPARATOR_HEIGHT as f32)
                        .flex_shrink(0.)
                        .px(4.)
                        .justify_content(aurora_ui::flex::LayoutJustify::CENTER)
                        .child(E::box_().w_full().h(1.).bg(palette.hairline.as_rgba())),
                );
                continue;
            }
            let enabled = entry.enabled;
            let label = entry.label.clone();
            let is_selected = enabled && selected_idx == Some(index);
            let accent = palette.accent.as_rgba();
            let ink = if !enabled {
                dock::scale_alpha(palette.text.as_rgba(), 0.42)
            } else if is_selected {
                accent
            } else {
                palette.text.as_rgba()
            };
            let mut row_el = aurora_ui::widgets::chrome::strip(8., 7.)
                .name(format!("row.{index}"))
                .w_full()
                .h(row_h as f32)
                .flex_shrink(0.)
                .radius(6.0)
                .align_items(LayoutAlignItems::CENTER);
            row_el.interactive = enabled;
            if is_selected {
                row_el = row_el.bg([accent[0], accent[1], accent[2], 36]);
                if keyboard_focus {
                    row_el = row_el.border(theme.focus, 2.0);
                }
            }
            if overflow {
                let mut icon_box = E::row()
                    .size(16.0, 16.0)
                    .flex_shrink(0.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(aurora_ui::flex::LayoutJustify::CENTER);
                if let Some(Some(image)) = overflow_icons.get(index) {
                    let img_scale = 16.0 / image.width.max(image.height).max(1) as f32;
                    let iw = (image.width as f32 * img_scale).round().max(1.0);
                    let ih = (image.height as f32 * img_scale).round().max(1.0);
                    icon_box = icon_box.child(E::image(dock::rgba_icon(image)).size(iw, ih));
                } else {
                    let tint = TILE_TINTS[icon_tint(&label)];
                    icon_box = icon_box.radius(4.0).bg([tint.0, tint.1, tint.2, 255]);
                }
                row_el = row_el.child(icon_box);
            }
            if entry.toggle_state >= 0 {
                row_el = row_el.child(
                    E::text(if entry.toggle_state == 1 { "✓" } else { "" }, style)
                        .w(12. * scale)
                        .text_color(ink)
                        .single_line(),
                );
            }
            row_el = row_el.child(
                E::label(
                    aurora_scene::Label::new(label, style)
                        .color(ink)
                        .align(aurora_scene::TextAlign::Left)
                        .single_line()
                        .vertical_center(),
                )
                .flex_1()
                .min_w(1.0)
                .h_full(),
            );

            if entry.submenu {
                let arrow = if region.x + 2. * region.width <= size.0 as f64 - 4. {
                    "›"
                } else {
                    "‹"
                };
                row_el = row_el.child(
                    E::text(arrow, TextStyle::new(15. * scale, 18. * scale, "Inter"))
                        .text_color(ink)
                        .single_line(),
                );
            }
            menu_col = menu_col.child(row_el);
        }
        let mut out = layout_at_scale(menu_col, w, h, Some(fonts), &mut ids, 1.);
        let dump = std::env::var_os("AURORA_LAYOUT_DUMP").is_some();
        if dump {
            eprintln!("layout name={tag} x={x} y={y} w={w} h={h}");
        }
        panel.rows = panel
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let r = out.rect(&format!("row.{i}")).unwrap();
                let row = Region::new(x + r.left, y + r.top, r.width(), r.height());
                if dump {
                    let kind = if e.is_separator { "sep" } else { "row" };
                    eprintln!(
                        "layout name={tag}.{kind}.{i} x={} y={} w={} h={}",
                        row.x, row.y, row.width, row.height
                    );
                }
                row
            })
            .collect();
        parent = panel.selected.map(|i| (region, panel.rows[i]));
        out.root.bounds = dock::region_rect(region);
        root.children.push(out.root);
    }
    root
}

#[cfg(test)]
mod tests {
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
}
