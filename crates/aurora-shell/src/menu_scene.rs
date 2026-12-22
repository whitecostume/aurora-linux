//! Shared scene primitives for the Dock, tray and session menus.
use super::{
    Region, ShellPalette, TextStyle,
    dock::{IdGen, region_rect},
};
use aurora_scene::{Fill, Label, Node, Rect, Stroke, TextAlign};

pub(super) struct MenuScene {
    pub root: Node,
    pub ids: IdGen,
}

impl MenuScene {
    pub fn new(width: i32, height: i32) -> Self {
        Self {
            root: Node::new(1, Rect::xywh(0, 0, width, height)),
            ids: IdGen(2),
        }
    }

    pub fn node(&mut self, bounds: Region) -> &mut Node {
        self.root
            .children
            .push(Node::new(self.ids.next(), region_rect(bounds)));
        self.root.children.last_mut().unwrap()
    }

    pub fn panel(&mut self, bounds: Region, radius: f32, fill: [u8; 4], border: Option<[u8; 4]>) {
        let node = self.node(bounds);
        node.radius = radius;
        node.fill = Some(Fill::Solid(fill));
        node.stroke = border.map(|c| Stroke::new(c, 1.));
    }

    pub fn label(
        &mut self,
        bounds: Region,
        text: &str,
        style: TextStyle,
        color: [u8; 4],
        align: TextAlign,
    ) {
        self.node(bounds).label = Some(
            Label::new(text, style)
                .color(color)
                .align(align)
                .single_line()
                .vertical_center(),
        );
    }

    // .app-menu rows use a 14% accent tint and a keyboard-only inset outline.
    pub fn row(
        &mut self,
        bounds: Region,
        selected: bool,
        keyboard: bool,
        palette: &ShellPalette,
        focus: [u8; 4],
    ) -> [u8; 4] {
        if !selected {
            return palette.text.as_rgba();
        }
        let accent = palette.accent.as_rgba();
        let node = self.node(bounds);
        node.radius = 6.;
        node.fill = Some(Fill::Solid([accent[0], accent[1], accent[2], 36]));
        if keyboard {
            node.stroke = Some(Stroke::new(focus, 2.));
        }
        accent
    }
}
