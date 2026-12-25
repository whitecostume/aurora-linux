//! Studio editor-v2.css. Named flex regions are the source of truth for
//! rendering, input hit testing and the headless geometry assertions.
use super::{
    Action as A, App, Focus, Menu, Modal, Rect, SceneNode,
    dialogs::indent_label,
    editor::{Key as K, one, t, two},
    num,
    sidebar::RAIL,
    syntax::{self, Color},
};
use aurora_scene::{Fill, Label, Rect as R, Semantics, Stroke, TextAlign};
use aurora_text::{InputStyle, TextColor, TextStyle, WEIGHT_LABEL};
use aurora_ui::{
    flex::{Element as E, layout_with_ids},
    scene::{IdGen, text_input_node},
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
pub struct Frame {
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
    pub hover: Option<A>,
}
impl Default for Frame {
    fn default() -> Self {
        let zero = Rect::new(0, 0, 0, 0);
        Self {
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
            hover: None,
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
    pub fn box_(&mut self, r: Rect, c: Color, radius: f32) -> &mut SceneNode {
        let mut n = SceneNode::new(self.ids.next_id(), bounds(r));
        n.fill = Some(Fill::Solid(c));
        n.radius = radius;
        self.nodes.push(n);
        self.nodes.last_mut().unwrap()
    }
    pub fn label(
        &mut self,
        r: Rect,
        text: impl Into<String>,
        style: TextStyle,
        c: Color,
        align: TextAlign,
    ) {
        if r.width <= 0 || r.height <= 0 {
            return;
        }
        let mut n = SceneNode::new(self.ids.next_id(), bounds(r));
        n.label = Some(
            Label::new(text, style)
                .color(c)
                .align(align)
                .single_line()
                .vertical_center(),
        );
        self.nodes.push(n)
    }
    pub fn left(&mut self, r: Rect, text: impl Into<String>, s: TextStyle, c: Color) {
        self.label(r, text, s, c, TextAlign::Left)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn button(
        &mut self,
        app: &App,
        name: &str,
        r: Rect,
        a: A,
        text: impl Into<String>,
        size: f32,
        on: bool,
    ) {
        let t = app.theme;
        let caption = text.into();
        let status = name.starts_with("status.");
        let bg = if on {
            t.accent_soft
        } else if self.hover.as_ref() == Some(&a) {
            t.card_hover()
        } else if status || name.starts_with("dialog.") {
            t.card()
        } else {
            [0; 4]
        };
        let symbol = match name {
            "menu.open" | "menu.new" | "find" | "quick" | "tabs" | "more" => Some(name),
            _ if caption == "×" => Some("close"),
            _ => None,
        };
        let icon_ids = [self.ids.next_id(), self.ids.next_id(), self.ids.next_id()];
        let image_id = self.ids.next_id();
        let text_id = self.ids.next_id();
        let n = self.box_(r, bg, if status { 14. } else { 7. });
        n.interactive = true;
        n.name = Some(format!("editor.{name}"));
        let description = match name {
            "save" => super::t(K::Save),
            "preview" => super::t(K::Preview),
            "side" => super::t(K::Explorer),
            "menu.open" => super::t(K::OpenFile),
            "menu.new" => super::t(K::MenuNew),
            "quick" => super::t(K::Quick),
            "tabs" => super::t(K::AllTabs),
            "find" => super::t(K::Find),
            "status.wrap" => super::t(K::Wrap),
            _ => caption.clone(),
        };
        n.semantics = Some(Semantics::new("button", description));
        if matches!(name, "side" | "preview" | "save") {
            let (x, y) = ((r.width - 14) / 2, (r.height - 14) / 2);
            let shapes = match name {
                "side" => [(0, 0, 14, 14), (5, 0, 1, 14), (5, 0, 1, 1)],
                "preview" => [(0, 1, 14, 12), (7, 1, 1, 12), (2, 5, 3, 1)],
                _ => [(1, 1, 12, 12), (4, 1, 6, 4), (4, 8, 6, 5)],
            };
            for (id, (dx, dy, w, h)) in icon_ids.into_iter().zip(shapes) {
                let mut mark = SceneNode::new(id, R::xywh(x + dx, y + dy, w, h));
                let color = if on { t.accent } else { t.text_2 };
                if w == 1 || h == 1 {
                    mark.fill = Some(Fill::Solid(color))
                } else {
                    mark.radius = 2.;
                    mark.stroke = Some(Stroke::new(color, 1.2))
                }
                n.children.push(mark)
            }
        } else if let Some(symbol) = symbol {
            let side = if symbol == "close" { 13 } else { 16 };
            let dx = if r.width <= 34 {
                (r.width - side) / 2
            } else if app.width <= 940 {
                6
            } else {
                10
            };
            let mut mark = SceneNode::new(image_id, R::xywh(dx, (r.height - side) / 2, side, side));
            mark.image = Some(icon(symbol, t.text_2));
            n.children.push(mark);
            if r.width > 34 {
                let text = caption;
                let start = dx + side + if app.width <= 940 { 4 } else { 7 };
                n.children.push(SceneNode::new(
                    text_id,
                    R::xywh(start, 0, r.width - start - dx, r.height),
                ));
                n.children.last_mut().unwrap().label = Some(
                    Label::new(text, ui(size))
                        .color(t.text_2)
                        .single_line()
                        .vertical_center(),
                );
            }
        } else {
            n.label = Some(
                Label::new(caption, ui(size))
                    .color(if on { t.accent } else { t.text_2 })
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            );
        }
        self.register(name, r, a)
    }
    fn input(&mut self, app: &mut App, r: Rect, f: Focus, key: K) {
        let t = app.theme;
        let color = |[r, g, b, a]: Color| TextColor::rgba(r, g, b, a);
        let style = InputStyle {
            family: "Inter",
            font_size: 12. * app.scale,
            line_height: 18. * app.scale,
            text: color(t.text),
            placeholder: color(t.text_3),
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
        let name = format!("input.{f:?}");
        self.nodes.push(text_input_node(
            &mut self.ids,
            bounds(r),
            &app.text,
            input,
            &style,
            focused,
            &super::t(key),
            None,
            Some(&name),
        ));
        if focused {
            let prefix: String = input.text().chars().take(input.cursor()).collect();
            self.ime = Some([
                r.x + 12
                    + (app.text.measure_styled(&prefix, ui(style.font_size)) - input.scroll())
                        as i32,
                r.y,
                1,
                r.height,
            ])
        }
        self.register(&name, r, A::Input(f))
    }
}
fn fixed(h: i32, name: &str) -> E {
    E::row().w_full().h(h as f32).flex_shrink(0.).name(name)
}
impl App {
    pub fn measure(&self, s: &str, size: f32) -> i32 {
        self.text.measure_styled(s, ui(size)).ceil() as i32
    }
    fn button_h(&self) -> i32 {
        (30. * self.scale).round().max(34.) as i32
    }
    fn field_h(&self) -> i32 {
        (31.8 * self.scale).round().max(38.) as i32
    }
    pub fn draw(&mut self) -> SceneNode {
        let mut f = Frame {
            hover: self.hover.clone(),
            ..Default::default()
        };
        let (w, h, s, th) = (self.width, self.height, self.scale, self.theme);
        // .ev-bar, .ev-path, .ev-status, .ev-find, .ev-side.
        let bar = (39. * s).max(46.).round() as i32;
        let status = if self.home {
            0
        } else {
            (29.808 * s).max(36.).round() as i32
        };
        let path = (31.02 * s).max(36.).round() as i32;
        let sidebar = self.side && !self.home;
        let rail = if sidebar && w > 940 { RAIL } else { 0 };
        let find = if self.search.open {
            19 + self.field_h()
                + if self.search.expanded {
                    7 + self.field_h()
                } else {
                    0
                }
        } else {
            0
        };
        let external = self.tab().external && !self.tab().ignore_change;
        let notice = if self.error.is_some() || external || self.draft.is_some() {
            47
        } else {
            0
        };
        let stack = E::column()
            .flex_1()
            .min_w(0.)
            .min_h(0.)
            .child(fixed(notice, "notice"))
            .child(fixed(find, "find").bg(th.titlebar))
            .child(fixed(path, "path"))
            .child(
                E::row()
                    .flex_1()
                    .min_h(0.)
                    .name("body")
                    .child(E::column().flex_1().min_w(0.).name("source"))
                    .maybe_child(
                        self.tab()
                            .split
                            .then(|| E::column().flex_1().min_w(0.).name("preview")),
                    ),
            );
        let layout = E::column()
            .size(w as f32, h as f32)
            .clip()
            .bg(th.surface)
            .child(fixed(bar, "bar").bg(th.titlebar))
            .child(
                E::row()
                    .flex_1()
                    .min_h(0.)
                    .name("main")
                    .child(E::column().w(rail as f32).flex_shrink(0.).bg(th.sidebar))
                    .child(stack),
            )
            .child(fixed(status, "status").bg(th.titlebar));
        let out = layout_with_ids(layout, w, h, Some(&self.text), &mut f.ids);
        let region = |name: &str| rect(out.rect(name).unwrap());
        let main = region("main");
        if !self.home {
            self.toolbar(&mut f, bar);
        }
        if self.home {
            f.register("canvas", main, A::Block);
            self.welcome(&mut f, main);
            self.toolbar(&mut f, bar)
        } else {
            self.status(&mut f, region("status"));
            if find > 0 {
                self.find_bar(&mut f, region("find"))
            }
            let r = region("path");
            let src = region("source");
            f.source = src;
            let tab = self.tab();
            let location = tab
                .path
                .as_deref()
                .and_then(|p| p.parent())
                .map(|p| p.to_string_lossy().replace('/', "  ›  "))
                .unwrap_or_default();
            let file = format!("{}   {}", syntax::mark(tab.lang()), tab.name());
            let room = (src.width - 36).max(1);
            let name_w = self.measure(&file, 11.28 * s).min(room);
            let dir_w = if w <= 760 || location.is_empty() {
                0
            } else {
                (self.measure(&location, 11.28 * s) + 24).min(room - name_w)
            };
            f.left(
                Rect::new(r.x + 18, r.y, dir_w, r.height),
                format!("{location}  ›"),
                ui(11.28 * s),
                th.text_3,
            );
            f.left(
                Rect::new(r.x + 18 + dir_w, r.y, room - dir_w, r.height),
                file,
                ui(11.28 * s),
                th.text_2,
            );
            f.box_(
                Rect::new(r.x, r.y + r.height - 1, r.width, 1),
                th.hairline,
                0.,
            );
            self.content(&mut f);
            if self.tab().split {
                self.preview(&mut f, region("preview"), path)
            }
            if sidebar {
                self.sidebar(&mut f, main)
            }
        }
        if notice > 0 {
            self.notice(&mut f, region("notice"), external)
        }
        if let Some(m) = self.menu {
            self.popup(&mut f, m)
        }
        if self.modal.is_some() {
            self.dialog(&mut f)
        }
        if self.drop_active {
            let r = Rect::new(8, 8, w - 16, h - 16);
            let n = f.box_(r, th.glass_strong, 9.);
            n.stroke = Some(Stroke {
                color: th.accent,
                width: 2.,
                dashed: true,
            });
            f.label(r, t(K::Drop), ui(15.6 * s), th.text, TextAlign::Center)
        }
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
        let mut root = out.root;
        root.children.append(&mut f.nodes);
        self.frame = f;
        root
    }
    fn toolbar(&self, f: &mut Frame, bar: i32) {
        let (w, s, th) = (self.width, self.scale, self.theme);
        let small = w <= 940;
        let pad = if small { 6 } else { 10 };
        let gap = if small { 1 } else { 4 };
        let h = self.button_h();
        let y = (bar - h) / 2;
        let mut x = pad;
        if self.home {
            f.box_(Rect::new(0, 0, w, bar), th.titlebar, 0.);
            f.register("bar", Rect::new(0, 0, w, bar), A::Block);
        }
        for (name, a, label) in [
            ("side", A::Side, "◫".into()),
            ("menu.open", A::Open, format!("{}…", t(K::OpenFile))),
            ("menu.new", A::New, t(K::MenuNew)),
        ] {
            let icon = a == A::Side || w <= 620;
            let caption = label;
            let width = if icon {
                34
            } else {
                // .ev-bar [data-act=open] reserves a full em for the ellipsis.
                let text_width = if a == A::Open {
                    self.measure(caption.trim_end_matches('…'), 12. * s) + (11. * s).ceil() as i32
                } else {
                    self.measure(&caption, 12. * s)
                };
                (text_width + if small { 32 } else { 43 }).min(if small {
                    (66. * s) as i32 + 32
                } else {
                    180
                })
            };
            if self.home && a == A::Side {
                f.label(
                    Rect::new(x, y, width, h),
                    caption,
                    ui(16.),
                    th.text_3,
                    TextAlign::Center,
                )
            } else {
                let on = a == A::Side && self.side;
                f.button(
                    self,
                    name,
                    Rect::new(x, y, width, h),
                    a,
                    caption,
                    if icon { 16. } else { 12. * s },
                    on,
                )
            }
            x += width + gap
        }
        f.box_(Rect::new(x + gap, bar / 2 - 8, 1, 17), th.hairline, 0.);
        x += gap * 2 + 7;
        let mut right = w - pad;
        for (name, a, label) in [
            ("more", A::Menu(Menu::More), "⋯"),
            ("preview", A::Preview, "◫"),
            ("find", A::Find(false), "⌕"),
            ("save", A::Save, "▣"),
        ] {
            right -= 34;
            let r = Rect::new(right, y, 34, h);
            if name != "more" && (self.home || a == A::Preview && self.tab().lang() != "Markdown") {
                f.label(r, label, ui(16.), th.text_3, TextAlign::Center)
            } else {
                f.button(
                    self,
                    name,
                    r,
                    a,
                    label,
                    16.,
                    name == "preview" && self.tab().split,
                )
            }
            right -= gap
        }
        if !self.home {
            let min = (120. * s) as i32;
            let count = self.tabs.len();
            if (right - x) / min < count as i32 {
                right -= 34;
                f.button(
                    self,
                    "tabs",
                    Rect::new(right, y, 34, h),
                    A::Menu(Menu::Tabs),
                    "⌄",
                    16.,
                    false,
                );
                right -= gap;
            }
            let n = (((right - x) / min).max(1) as usize).min(count);
            let start = self.active.saturating_sub(n / 2).min(count - n);
            let max = ((right - x - 4 * (n as i32 - 1)) / n as i32).min(if w <= 620 {
                145
            } else if w <= 760 {
                175
            } else {
                210
            });
            for i in start..start + n {
                let tab = &self.tabs[i];
                let active = i == self.active;
                let width = (self.measure(&tab.name(), 12. * s) + 72).min(max);
                let r = Rect::new(x, y, width, h);
                let bg = if active {
                    th.accent_soft
                } else if f.hover == Some(A::Tab(i)) {
                    th.card()
                } else {
                    [0; 4]
                };
                let node = f.box_(r, bg, 8.);
                if active {
                    node.stroke = Some(Stroke::new(th.accent_soft, 1.))
                }
                node.name = Some(format!("editor.tab.{i}"));
                f.register(&format!("tab.{i}"), r, A::Tab(i));
                f.left(
                    Rect::new(x + 10, y, 23, h),
                    syntax::mark(tab.lang()),
                    ui(12.).weight(WEIGHT_LABEL),
                    syntax::roles(th.dark)[2],
                );
                let style = ui(12. * s);
                f.left(
                    Rect::new(x + 33, y, width - 64, h),
                    tab.name(),
                    if active {
                        style.weight(WEIGHT_LABEL)
                    } else {
                        style
                    },
                    if active { th.text } else { th.text_2 },
                );
                let dot = tab.dirty() && f.hover != Some(A::Close(i));
                f.button(
                    self,
                    &format!("close.{i}"),
                    Rect::new(x + width - 28, y + (h - 24) / 2, 24, 24),
                    A::Close(i),
                    if dot { "●" } else { "×" },
                    12.,
                    false,
                );
                x += width + 4
            }
        }
        f.box_(Rect::new(0, bar - 1, w, 1), th.hairline, 0.);
    }
    fn status(&self, f: &mut Frame, r: Rect) {
        let tab = self.tab();
        let d = &tab.doc;
        let s = 11.04 * self.scale;
        let th = self.theme;
        let pad = if self.width <= 940 { 6 } else { 9 };
        let gap = if self.width <= 940 { 3 } else { 5 };
        let mut x = self.width - if self.width <= 940 { 6 } else { 12 };
        let h = (s * 1.85).max(24.).round() as i32;
        f.box_(Rect::new(0, r.y, r.width, 1), th.hairline, 0.);
        let mut items = vec![];
        if self.width > 760 {
            items.push(("zoom", A::Menu(Menu::Zoom), format!("{}%", num(self.zoom))))
        }
        if self.width > 620 {
            items.push(("wrap", A::Wrap, "↩".into()))
        }
        items.extend([
            ("language", A::Menu(Menu::Language), tab.lang().into()),
            (
                "eol",
                A::Menu(Menu::Eol),
                if tab.crlf { "CRLF" } else { "LF" }.into(),
            ),
            (
                "encoding",
                A::Menu(Menu::Encoding),
                tab.encoding.label().into(),
            ),
            (
                "indent",
                A::Menu(Menu::Indent),
                indent_label(tab.spaces, tab.indent),
            ),
            (
                "goto",
                A::Jump,
                two(K::Position, num(d.row() + 1), num(d.column() + 1)),
            ),
        ]);
        let widths: Vec<_> = items
            .iter()
            // .ev-status button uses tabular numerals. Keep the Studio intrinsic
            // widths as minima for fallback fonts with narrower figure advances.
            .map(|(name, _, v)| {
                let reference = match (*name, v.as_str()) {
                    ("wrap", _) => return 14 + pad * 2,
                    ("zoom", "100%") => 33,
                    ("indent", _) => 33,
                    ("encoding", "UTF-8") => 37,
                    ("encoding", "GB18030") => 55,
                    ("language", "Markdown") => 57,
                    ("eol", "CRLF") => 28,
                    ("eol", "LF") => 13,
                    _ => 0,
                };
                let intrinsic = self.text.measure_styled(v, ui(s).tabular(true)).ceil() as i32;
                intrinsic.max((reference as f32 * self.scale).round() as i32) + pad * 2
            })
            .collect();
        let fit = ((x - 28 - gap * items.len() as i32) as f32 / widths.iter().sum::<i32>() as f32)
            .min(1.);
        for ((name, a, value), width) in items.into_iter().zip(widths) {
            let width = (width as f32 * fit) as i32;
            x -= width;
            f.button(
                self,
                &format!("status.{name}"),
                Rect::new(x, r.y + (r.height - h) / 2, width, h),
                a,
                value,
                s,
                name == "wrap" && tab.wrap,
            );
            x -= gap
        }
        let mut summary = if tab.dirty() {
            "●".to_owned()
        } else {
            "✓".to_owned()
        };
        if self.width > 760 {
            summary += &format!("  {}", t(if tab.dirty() { K::Unsaved } else { K::Saved }))
        }
        if self.width > 940 {
            summary += &format!(" · {}", one(K::Lines, num(d.lines())))
        }
        f.left(
            Rect::new(12, r.y, x - 12, r.height),
            summary,
            ui(s),
            th.text_3,
        );
    }

    fn sidebar(&self, f: &mut Frame, r: Rect) {
        let th = self.theme;
        let s = self.scale;
        let h = (29.4 * s).max(31.).round() as i32 + 1;
        let head = 26 + (16.38 * s).max(20.).ceil() as i32;
        let tab = self.tab();
        let outline = if tab.outline.is_empty() {
            0
        } else {
            (head + tab.outline.len() as i32 * h + 12).min((r.height as f32 * 0.36) as i32)
        };
        f.rail = Rect::new(0, r.y, RAIL, r.height - outline);
        f.outline = Rect::new(0, r.y + r.height - outline, RAIL, outline);
        f.box_(Rect::new(0, r.y, RAIL, r.height), th.sidebar, 0.);
        f.register("sidebar", Rect::new(0, r.y, RAIL, r.height), A::Block);
        let style = ui(10.92 * s).weight(WEIGHT_LABEL);
        let title = self
            .root
            .file_name()
            .and_then(|s| s.to_str())
            .map(String::from)
            .unwrap_or_else(super::sidebar::rail_heading);
        f.left(
            Rect::new(18, r.y + 3, RAIL - 62, head),
            title,
            style,
            th.text_3,
        );
        f.button(
            self,
            "quick",
            Rect::new(RAIL - 42, r.y + (head - 20) / 2, 26, 20),
            A::Quick,
            "⌕",
            16.,
            false,
        );
        for (i, row) in self.tree.iter().enumerate().skip(self.rail_top) {
            let y = r.y + head + (i - self.rail_top) as i32 * h;
            if y + h > f.outline.y {
                break;
            }
            let a = if row.is_dir {
                A::Folder(row.path.clone())
            } else {
                A::File(row.path.clone())
            };
            let area = Rect::new(10, y, RAIL - 20, h - 1);
            let on = tab.path.as_ref() == Some(&row.path);
            if f.hover.as_ref() == Some(&a) || on {
                f.box_(area, if on { th.accent_soft } else { th.card_hover() }, 7.);
            }
            f.register(&format!("rail.{i}"), area, a);
            let x = 18 + (16 * row.depth).min(112);
            let mark = if row.is_dir {
                if row.expanded { "⌄  ▱" } else { "›  ▱" }
            } else {
                syntax::mark(syntax::document_language(Some(&row.path)))
            };
            f.left(
                Rect::new(x, y, 35, h),
                mark,
                ui(12.).weight(WEIGHT_LABEL),
                syntax::roles(th.dark)[2],
            );
            let x = x + if row.is_dir { 43 } else { 24 };
            f.left(
                Rect::new(x, y, RAIL - x - 18, h),
                &row.name,
                ui(12. * s),
                if on { th.accent } else { th.text_2 },
            )
        }
        if outline > 0 {
            let top = f.outline.y;
            f.box_(Rect::new(0, top, RAIL, 1), th.hairline, 0.);
            f.left(
                Rect::new(18, top, RAIL - 36, head),
                t(K::Outline),
                style,
                th.text_3,
            );
            for (i, (row, label)) in tab.outline.iter().skip(tab.outline_top).enumerate() {
                let y = top + head + h * i as i32;
                if y + h > r.y + r.height {
                    break;
                }
                let rect = Rect::new(10, y, RAIL - 20, h - 1);
                f.register("outline", rect, A::Line(*row));
                f.left(
                    Rect::new(18, y, RAIL - 36, h),
                    format!("#   {label}"),
                    ui(11.4 * s),
                    th.text_2,
                )
            }
        }
        f.box_(Rect::new(RAIL - 1, r.y, 1, r.height), th.hairline, 0.);
    }
    fn welcome(&self, f: &mut Frame, r: Rect) {
        let th = self.theme;
        let s = self.scale;
        let w = ((r.width as f32 * 0.88) as i32).min(680);
        let x = (r.width - w) / 2;
        let gap = if r.width <= 940 { 20 } else { 48 };
        let single = r.width <= 620;
        let col = if single {
            w
        } else {
            ((w - gap) as f32 / 2.3).round() as i32
        };
        // .ev-home grid: 60px header + 10px margin + row gap. The group
        // heading adds 16px above / 10px below its 0.91em label.
        let head = (16.38 * s).round() as i32 + 26;
        let h = (18. * s + 16.).max(40.).round() as i32;
        let row_gap = if r.width <= 940 { 8 } else { 18 };
        let header = 70 + row_gap;
        let rows = self.recent.len().max(3) as i32;
        let content = if single {
            header + 2 * head + row_gap + (3 + self.recent.len().max(1) as i32) * h
        } else {
            header + head + rows * h
        };
        f.home_max = (content + 64 - r.height).max(0);
        let y = r.y + ((r.height - content) / 2).max(4) - self.home_top.min(f.home_max);
        f.box_(Rect::new(x, y, 60, 60), [0; 4], 0.).image = Some(icon("app", th.text));
        f.left(
            Rect::new(x + 75, y, w - 75, 60),
            t(K::Home),
            ui(24. * s).weight(WEIGHT_LABEL),
            th.text,
        );
        let mut top = y + header;
        for (idx, heading) in [K::Start, K::Recent].into_iter().enumerate() {
            if single && idx == 1 {
                top += head + 3 * h + row_gap
            }
            let left = if idx == 0 || single { x } else { x + col + gap };
            let width = if idx == 0 { col } else { x + w - left };
            f.left(
                Rect::new(left + 8, top + 3, width - 16, head),
                t(heading),
                ui(10.92 * s).weight(WEIGHT_LABEL),
                th.text_3,
            );
            let entries = if idx == 0 {
                vec![
                    (A::New, t(K::MenuNew), "Ctrl N".into()),
                    (A::Open, format!("{}…", t(K::OpenFile)), "Ctrl O".into()),
                    (A::Quick, t(K::Quick), "Ctrl P".into()),
                ]
            } else {
                self.recent
                    .iter()
                    .map(|p| {
                        (
                            A::File(p.clone()),
                            p.file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string(),
                            p.parent()
                                .and_then(|p| p.file_name())
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string(),
                        )
                    })
                    .collect()
            };
            if entries.is_empty() {
                let box_h = 34 + (18. * s).round() as i32;
                f.box_(Rect::new(left, top + head + 12, width, box_h), [0; 4], 10.)
                    .stroke = Some(Stroke {
                    color: th.hairline,
                    width: 1.,
                    dashed: true,
                });
                f.left(
                    Rect::new(left + 17, top + head + 12, width - 34, box_h),
                    t(K::NoRecent),
                    ui(12. * s),
                    th.text_3,
                )
            }
            for (i, (a, label, hint)) in entries.into_iter().enumerate() {
                let y = top + head + i as i32 * h;
                let rect = Rect::new(left, y, width, h);
                if f.hover.as_ref() == Some(&a) {
                    f.box_(rect, th.card_hover(), 7.);
                }
                if idx == 0 {
                    f.box_(Rect::new(left + 8, y + (h - 16) / 2, 16, 16), [0; 4], 0.)
                        .image = Some(icon(["new", "menu.open", "find"][i], th.accent));
                }
                f.register(&format!("home.{idx}.{i}"), rect, a);
                let mono = TextStyle::new(10.56 * s, 15.84 * s, "JetBrains Mono");
                let end = (self.text.measure_styled(&hint, mono).ceil() as i32 + 2).min(width / 3);
                f.left(
                    Rect::new(left + if idx == 0 { 34 } else { 8 }, y, width - 50 - end, h),
                    label,
                    ui(12. * s),
                    th.text_2,
                );
                f.label(
                    Rect::new(left + width - end - 8, y, end, h),
                    hint,
                    mono,
                    th.text_3,
                    TextAlign::Right,
                )
            }
        }
    }
    fn find_bar(&mut self, f: &mut Frame, r: Rect) {
        let h = self.field_h();
        let s = self.scale * 12.;
        let y = r.y + 9;
        let x = r.x + 12;
        let end = r.x + r.width - 12;
        f.button(
            self,
            "expand",
            Rect::new(x, y, 34, h),
            A::Expand,
            if self.search.expanded { "⌄" } else { "›" },
            16.,
            false,
        );
        let count = self.search.hits.len();
        let label = if self.search.invalid {
            t(K::RegexError)
        } else if count == 0 {
            t(K::NoMatchesShort)
        } else {
            format!("{} / {}", num(self.search.current + 1), num(count))
        };
        let cw = (self.measure(&label, s) + 12).min(125);
        let start = end - 3 * 37 - 3 * 39 - cw;
        f.input(
            self,
            Rect::new(x + 39, y, start - x - 44, h),
            Focus::Query,
            K::SearchPlaceholder,
        );
        for (i, (a, label, on)) in [
            (A::Exact, "Aa", self.search.exact),
            (A::Word, "ab", self.search.word),
            (A::Regex, ".*", self.search.regex),
        ]
        .into_iter()
        .enumerate()
        {
            f.button(
                self,
                &format!("option.{i}"),
                Rect::new(start + i as i32 * 37, y, 32, h),
                a,
                label,
                s,
                on,
            )
        }
        f.label(
            Rect::new(start + 111, y, cw, h),
            label,
            ui(s),
            if self.search.invalid {
                self.theme.danger
            } else {
                self.theme.text_3
            },
            TextAlign::Center,
        );
        for (i, (a, label)) in [(A::Next(-1), "↑"), (A::Next(1), "↓"), (A::Hide, "×")]
            .into_iter()
            .enumerate()
        {
            f.button(
                self,
                &format!("nav.{i}"),
                Rect::new(end - 112 + i as i32 * 39, y, 34, h),
                a,
                label,
                16.,
                false,
            )
        }
        if self.search.expanded {
            let y = y + h + 7;
            let mut right = end;
            for (name, key, all) in [
                ("replace.all", K::ReplaceAll, true),
                ("replace.one", K::Replace, false),
            ] {
                let caption = t(key);
                let w = (self.measure(&caption, s) + 16).min((end - x - 160) / 2);
                right -= w;
                f.button(
                    self,
                    name,
                    Rect::new(right, y, w, h),
                    A::Replace(all),
                    caption,
                    s,
                    false,
                );
                right -= 5
            }
            f.input(
                self,
                Rect::new(x + 39, y, right - x - 39, h),
                Focus::Replacement,
                K::Replace,
            )
        }
    }
}
mod overlays;
