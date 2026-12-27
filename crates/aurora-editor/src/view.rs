//! Studio editor-v2.css. Named flex regions are the source of truth for
//! rendering, input hit testing and the headless geometry assertions.
use super::{
    Action as A, App, Focus, Menu, Modal, Rect, SceneNode,
    dialogs::indent_label,
    editor::{Key as K, one, t, two},
    num,
    syntax::{self, Color},
};
use aurora_scene::Rect as R;
use aurora_text::{InputStyle, TextColor, TextStyle, WEIGHT_LABEL};
use aurora_ui::{
    flex::{
        Element as E, LayoutAlignItems as Align, LayoutJustify as Justify, LayoutOutput,
        layout_at_scale,
    },
    scene::{IdGen, text_input_node_at_scale},
    widgets::{ButtonVariant as Variant, ControlOpts, chrome},
};

const EMPTY: Rect = Rect {
    x: 0,
    y: 0,
    width: 0,
    height: 0,
};
pub fn rect(r: R) -> Rect {
    Rect::new(r.left, r.top, r.width(), r.height())
}
pub fn bounds(r: Rect) -> R {
    R::xywh(r.x, r.y, r.width, r.height)
}
pub fn ui(size: f32) -> TextStyle {
    TextStyle::new(size, size * 1.5, "Inter")
}
pub struct Row {
    pub line: usize,
    pub start: usize,
    pub x: Vec<i32>,
    pub y: i32,
}
mod controls;
pub(super) mod metrics;
mod overlays;
mod workspace;
use metrics::*;
use std::collections::HashMap;

pub struct Frame {
    actions: HashMap<String, A>,
    triggers: Vec<(Menu, String)>,
    pub ids: IdGen,
    pub nodes: Vec<SceneNode>,
    pub hits: Vec<(Rect, A)>,
    pub ime: Option<[i32; 4]>,
    pub home_max: i32,
    pub rows: usize,
    pub cols: usize,
    pub visible: Vec<Row>,
    pub source: Rect,
    pub max_left: usize,
    pub max_top: usize,
    pub rail: Rect,
    pub outline: Rect,
    pub menu: Rect,
    pub preview: Rect,
    pub tracks: Vec<(Rect, Rect, bool)>,
    pub dump: bool,
}
impl Default for Frame {
    fn default() -> Self {
        let zero = EMPTY;
        Self {
            actions: HashMap::new(),
            triggers: Vec::new(),
            ids: IdGen::new(1),
            nodes: vec![],
            hits: vec![],
            ime: None,
            home_max: 0,
            rows: 1,
            cols: 1,
            visible: vec![],
            source: zero,
            max_left: 0,
            max_top: 0,
            rail: zero,
            outline: zero,
            menu: zero,
            preview: zero,
            tracks: vec![],
            dump: std::env::var_os("AURORA_LAYOUT_DUMP").is_some(),
        }
    }
}
// Use the shipped Studio bitmaps, so the installed app needs no design checkout.
fn icon(name: &str, tint: Color) -> aurora_scene::Image {
    use aurora_scene::Image;
    use std::sync::OnceLock;
    macro_rules! bitmap {
        ($path:literal) => {{
            static PNG: OnceLock<Image> = OnceLock::new();
            PNG.get_or_init(|| {
                let pixels = image::load_from_memory(include_bytes!(concat!(
                    "../../../resources/assets/icons/png/",
                    $path
                )))
                .expect("Studio icon")
                .into_rgba8();
                let (width, height) = pixels.dimensions();
                if $path.starts_with("apps/") {
                    Image::Rgba {
                        width,
                        height,
                        pixels: pixels.into_raw().into(),
                    }
                } else {
                    Image::AlphaMask {
                        width,
                        height,
                        alpha: pixels.into_raw().into_iter().skip(3).step_by(4).collect(),
                        tint: [0; 4],
                    }
                }
            })
            .clone()
        }};
    }
    let mut image = match name {
        "new" => bitmap!("system/dark/plus-32.png"),
        "menu.open" => bitmap!("system/dark/files-32.png"),
        "menu.new" => bitmap!("system/dark/editor-32.png"),
        "more" => bitmap!("system/dark/more-32.png"),
        "tabs" => bitmap!("system/dark/chevron-32.png"),
        "find" | "quick" => bitmap!("system/dark/search-32.png"),
        "close" => bitmap!("system/dark/close-32.png"),
        _ => bitmap!("apps/editor-128.png"),
    };
    if let Image::AlphaMask { tint: color, .. } = &mut image {
        *color = tint
    }
    image
}
impl Frame {
    pub fn hit(&self, x: f64, y: f64) -> Option<A> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, a)| a.clone())
    }
    pub fn register(&mut self, name: &str, r: Rect, a: A) {
        if self.dump && !name.is_empty() {
            eprintln!(
                "layout name=editor.{name} x={} y={} w={} h={}",
                r.x, r.y, r.width, r.height
            )
        }
        self.hits.push((r, a))
    }
    fn input(&mut self, app: &mut App, r: Rect, local: R, f: Focus, key: K) -> SceneNode {
        let t = app.theme;
        let color = |[r, g, b, a]: Color| TextColor::rgba(r, g, b, a);
        let style = InputStyle {
            family: "Inter",
            font_size: 12. * app.scale,
            line_height: 18. * app.scale,
            text: color(t.text),
            placeholder: color(t.editor_secondary()),
            background: color(t.surface),
            border: color(t.glass_border),
            accent: color(t.accent),
            radius: 8.,
            padding: 12.,
        };
        let focused = if f == Focus::Field {
            true
        } else {
            app.modal.is_none() && app.focus == f
        };
        let input = match f {
            Focus::Query => &mut app.search.query,
            Focus::Replacement => &mut app.search.replacement,
            _ => &mut app.field,
        };
        let preedit = if focused {
            app.ime_preedit.as_ref().and_then(|(text, begin, end)| {
                aurora_ui::ime::preview_with_preedit(input, text, *begin, *end)
            })
        } else {
            None
        };
        let name = format!("input.{f:?}");
        let (node, caret) = if let Some(mut preview) = preedit {
            let result = text_input_node_at_scale(
                &mut self.ids,
                local,
                &app.text,
                &mut preview.field,
                &style,
                focused && preview.show_caret,
                &super::t(key),
                Some(preview.preedit_range),
                Some(&format!("editor.{name}")),
                app.output_scale,
            );
            input.set_scroll(preview.field.scroll());
            result
        } else {
            text_input_node_at_scale(
                &mut self.ids,
                local,
                &app.text,
                input,
                &style,
                focused,
                &super::t(key),
                None,
                Some(&format!("editor.{name}")),
                app.output_scale,
            )
        };
        if focused {
            self.ime = Some([r.x + caret, r.y, 1, r.height]);
        }
        node
    }
}

fn type_style() -> TextStyle {
    // .ev-type
    TextStyle::new(12., 16., "JetBrains Mono").weight(aurora_text::WEIGHT_STRONG)
}

fn file_mark(lang: &str, theme: &aurora_common::theme::Theme) -> E {
    // .ev-type and its language-specific color overrides.
    let roles = syntax::roles(theme.dark);
    let color = match lang {
        "Text" => theme.editor_secondary(),
        "Rust" => roles[1],
        "TOML" => roles[0],
        "JSON" => theme.warning,
        _ => roles[2],
    };
    line(syntax::mark(lang), type_style(), color)
        .w(16.)
        .flex_shrink(0.)
}

fn line(text: impl Into<String>, style: TextStyle, color: Color) -> E {
    E::text(text, style)
        .single_line()
        .vertical_center()
        .text_color(color)
        .min_w(0.)
}

impl Frame {
    fn link(&mut self, e: E, name: impl Into<String>, a: A) -> E {
        let name = name.into();
        if let A::Menu(menu) = a {
            self.triggers.push((menu, format!("editor.{name}")));
        }
        self.actions.insert(format!("editor.{name}"), a);
        e.name(format!("editor.{name}")).interactive()
    }

    fn bind(&mut self, app: &mut App, root: &mut SceneNode) {
        chrome::visit_controls(root, (app.width, app.height), |n, b, visible| {
            let Some(name) = n.name.as_ref() else { return };
            match name.as_str() {
                "tree" => self.rail = rect(visible),
                "outline" => self.outline = rect(visible),
                _ => {}
            }
            let Some(a) = self.actions.remove(name) else {
                return;
            };
            self.register(name.trim_start_matches("editor."), rect(visible), a.clone());
            if let A::Input(field) = a {
                let key = match field {
                    Focus::Query => K::SearchPlaceholder,
                    Focus::Replacement => K::Replace,
                    _ if matches!(app.modal, Some(Modal::Quick)) => K::QuickPlaceholder,
                    _ => K::Jump,
                };
                *n = self.input(app, rect(b), n.bounds, field, key);
            }
        });
    }

    fn mount(&mut self, app: &mut App, mut node: SceneNode) {
        self.bind(app, &mut node);
        self.nodes.push(node);
    }
}

impl App {
    fn unit(&self) -> f32 {
        12. * self.scale
    }
    fn button_h(&self) -> f32 {
        BUTTON_MIN.max(BUTTON_EM * self.unit())
    }
    fn field_h(&self) -> f32 {
        INPUT_MIN.max(INPUT_EM * self.unit())
    }
    fn layout(&self, f: &mut Frame, e: E) -> LayoutOutput {
        layout_at_scale(
            e,
            self.width,
            self.height,
            Some(&self.text),
            &mut f.ids,
            self.output_scale,
        )
    }

    pub fn draw(&mut self) -> SceneNode {
        let mut f = Frame::default();
        let (w, h, s, th) = (self.width, self.height, self.scale, self.theme);
        let sidebar = self.side && !self.home;
        let floating = w <= COMPACT;
        let external = self.tab().external && !self.tab().ignore_change;
        let notice = self.error.is_some() || external || self.draft.is_some();
        let mut root = E::column()
            .size(w as f32, h as f32)
            .clip()
            .bg(th.surface)
            .child(self.toolbar(&mut f));
        if self.home {
            if notice {
                root = root.child(self.notice(&mut f, external));
            }
            root = root.child(self.welcome(&mut f));
        } else {
            let mut main = E::row().flex_1().min_h(0.).name("main");
            if sidebar && !floating {
                main = main.child(self.sidebar(&mut f));
            }
            let mut stack = E::column().flex_1().min_w(0.).min_h(0.);
            if notice {
                stack = stack.child(self.notice(&mut f, external));
            }
            if self.search.open {
                stack = stack.child(self.find_bar(&mut f));
            }
            let mut panes = E::row().flex_1().min_h(0.).child(
                E::column()
                    .flex_1()
                    .min_w(0.)
                    .child(self.path(&mut f, false))
                    .child(
                        E::row()
                            .flex_1()
                            .min_h(0.)
                            .name("source")
                            .child(E::box_().w(self.gutter() as f32).name("numbers")),
                    ),
            );
            if self.tab().split {
                panes = panes.child(
                    E::column()
                        .flex_1()
                        .min_w(0.)
                        .child(self.path(&mut f, true))
                        .child(E::column().flex_1().min_h(0.).name("preview"))
                        .child(
                            E::box_()
                                .absolute()
                                .inset(Some(0.), None, Some(0.), Some(0.))
                                .w(1.)
                                .bg(th.hairline),
                        ),
                );
            }
            main = main.child(stack.child(panes));
            if sidebar && floating {
                main = main.child(
                    E::box_()
                        .absolute()
                        .inset(Some(0.), None, Some(0.), Some(0.))
                        .w(RAIL)
                        .name("floating"),
                )
            }
            root = root.child(main).child(self.status(&mut f));
        }
        let mut out = self.layout(&mut f, root);
        let region = |name: &str| out.rects.get(name).copied().map(rect).unwrap_or(EMPTY);
        if self.home {
            f.home_max =
                (region("home").height + 2 * HOME_PAD as i32 - region("welcome").height).max(0);
            // A larger viewport or fewer recents may invalidate the previous
            // offset. Reflow once with the clamped value, including named hits.
            let top = self.home_top.clamp(0, f.home_max);
            if top != self.home_top {
                self.home_top = top;
                return self.draw();
            }
        }
        f.bind(self, &mut out.root);
        if !self.home {
            f.source = region("source");
            self.content(&mut f);
            if self.tab().split {
                self.preview(&mut f, region("preview"));
            }
            if sidebar && floating {
                let r = region("floating");
                let side = self.sidebar(&mut f).h(r.height as f32);
                let mut layout = self.layout(&mut f, side);
                layout.root.bounds = bounds(r);
                f.mount(self, layout.root);
            }
        }
        if let Some(m) = self.menu {
            self.popup(&mut f, m, &out);
        }
        if self.modal.is_some() {
            self.dialog(&mut f);
        }
        if self.drop_active {
            let drop = E::box_().size(w as f32, h as f32).child(
                E::box_()
                    .absolute()
                    .inset_all(8.)
                    .bg(th.glass_strong)
                    .dashed_border(th.accent, 2.)
                    .radius(9.)
                    .align_items(Align::CENTER)
                    .justify_content(Justify::CENTER)
                    .child(line(t(K::Drop), ui(15.6 * s), th.text)),
            );
            let layer = self.layout(&mut f, drop);
            f.nodes.push(layer.root);
        }
        let (bar, status, path, find, rail) = (
            region("bar").height,
            region("status").height,
            region("path").height,
            region("find").height,
            region("editor.sidebar").width,
        );
        if f.dump {
            let tab = self.tab();
            let d = &tab.doc;
            eprintln!(
                "editor-state tabs={} active={} caret={}:{} modified={} lines={} menu={:?} modal={} matches={} home={} encoding={} crlf={} split={}",
                if self.home { 0 } else { self.tabs.len() },
                self.active,
                d.row(),
                d.column(),
                tab.dirty(),
                d.lines(),
                self.menu,
                self.modal.is_some(),
                self.search.hits.len(),
                self.home,
                tab.encoding.label(),
                tab.crlf,
                tab.split
            );
            eprintln!(
                "editor-layout width={w} height={h} text_size={} toolbar={bar} rail={rail} status={status} path={path} find={find} rows={} source={}x{}+{}+{} gutter={} sidebar_rows={}",
                (s * 100.) as i32,
                f.rows,
                f.source.width,
                f.source.height,
                f.source.x,
                f.source.y,
                self.gutter(),
                f.hits
                    .iter()
                    .filter(|(_, a)| matches!(a, A::Folder(_) | A::File(_)))
                    .count()
            );
        }
        out.root.children.append(&mut f.nodes);
        self.frame = f;
        out.root
    }
}
