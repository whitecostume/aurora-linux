//! editor-v2.css .ev-bar, .ev-tabs, .ev-status and .ev-find.
use super::*;

fn glyph(name: &str, color: Color) -> E {
    if matches!(name, "side" | "preview" | "save") {
        // Icon paths only. Flex positions the 16px icon box.
        let marks = match name {
            "side" => [(1., 1., 14., 14.), (6., 1., 1., 14.), (6., 1., 1., 1.)],
            "preview" => [(1., 2., 14., 12.), (8., 2., 1., 12.), (3., 6., 3., 1.)],
            _ => [(2., 2., 12., 12.), (5., 2., 6., 4.), (5., 9., 6., 5.)],
        };
        return E::box_()
            .size(16., 16.)
            .flex_shrink(0.)
            .children(marks.into_iter().map(|(x, y, w, h)| {
                let e = E::box_()
                    .absolute()
                    .inset(Some(y), None, None, Some(x))
                    .size(w, h);
                if w == 1. || h == 1. {
                    e.bg(color)
                } else {
                    e.radius(2.).border(color, 1.2)
                }
            }));
    }
    let size = if name == "close" { 13. } else { 16. };
    E::image(icon(name, color)).size(size, size).flex_shrink(0.)
}

impl App {
    pub(super) fn control(
        &self,
        f: &mut Frame,
        name: &str,
        a: A,
        label: &str,
        on: bool,
        disabled: bool,
    ) -> E {
        let focused =
            matches!(a,A::Menu(m) if self.trigger_focus==Some(m) && !name.starts_with("option."));
        let id = format!("editor.{name}");
        let pressed = self.pressed.as_ref() == Some(&id);
        let opts = ControlOpts::named(id)
            .disabled(disabled)
            .selected(on)
            .pressed(pressed)
            .focused(focused);
        let variant = if a == A::Accept {
            Variant::Primary
        } else if name.starts_with("status.")
            || name.starts_with("dialog.")
            || name.starts_with("notice.")
        {
            Variant::Secondary
        } else {
            Variant::Ghost
        };
        let mut e = chrome::control(&self.theme, opts, variant, label, self.button_h(), 10.);
        if let A::Menu(m) = a {
            e.state.expanded = Some(
                self.menu
                    .is_some_and(|open| open == m || open.anchor() == m),
            );
        }
        if !disabled {
            e = f.link(e, name, a);
        }
        e
    }

    pub(super) fn field(&self, f: &mut Frame, field: Focus) -> E {
        f.link(
            E::box_().h(self.field_h()).min_w(110.).flex_grow(1.),
            format!("input.{field:?}"),
            A::Input(field),
        )
    }

    pub(super) fn toolbar(&self, f: &mut Frame) -> E {
        // Resolve actual remaining flex space before applying fitTabs().
        let count = if self.home { 0 } else { self.tabs.len() };
        let range = if count <= 1 {
            0..count
        } else {
            let mut probe = Frame::default();
            let bar = self.bar(&mut probe, 0..0, false);
            let room = self
                .layout(&mut probe, bar.w(self.width as f32))
                .rect("tabs")
                .unwrap()
                .width() as f32
                - 2. * TAB_PAD;
            chrome::visible_tabs(room, count, self.active, 120. * self.scale, ICON_BUTTON)
        };
        let overflow = range.len() < count;
        self.bar(f, range, overflow)
    }

    fn bar(&self, f: &mut Frame, range: std::ops::Range<usize>, overflow: bool) -> E {
        let th = self.theme;
        let small = self.width <= COMPACT;
        let compact = self.width <= MINI;
        let unit = self.unit();
        let mut bar = chrome::strip(
            if small { SMALL_PAD } else { BAR_PAD },
            if small { SMALL_GAP } else { BAR_GAP },
        )
        .name("bar")
        .w_full()
        .h(BAR_MIN.max(BAR_EM * unit))
        .flex_shrink(0.)
        .bg(th.titlebar)
        .padding(
            0.,
            if small { SMALL_PAD } else { BAR_PAD },
            chrome::hairline(self.output_scale),
            if small { SMALL_PAD } else { BAR_PAD },
        );
        for (name, a, label) in [
            ("side", A::Side, t(K::Explorer)),
            ("menu.open", A::Open, format!("{}…", t(K::OpenFile))),
            ("menu.new", A::New, t(K::MenuNew)),
        ] {
            let disabled = self.home && a == A::Side;
            let on = a == A::Side && self.side && !self.home;
            let mut b = self
                .control(f, name, a, &label, on, disabled)
                .child(glyph(name, if on { th.accent } else { th.text_2 }));
            if name == "side" || compact {
                b = b.w(ICON_BUTTON).px(0.);
            } else {
                let mut caption = line(label, ui(unit), th.text_2);
                if small {
                    b = b.px(6.).gap(4.);
                    caption = caption.max_w(unit * 5.5);
                }
                b = b.child(caption);
            }
            bar = bar.child(b);
        }
        let margin = if small { 2. } else { 5. };
        bar = bar.child(
            E::box_()
                .size(1., 17.)
                .flex_shrink(0.)
                .margin(0., margin, 0., margin)
                .bg(th.hairline),
        );
        let mut strip = chrome::strip(TAB_PAD, TAB_GAP).name("tabs").flex_1().clip();
        for i in range {
            let tab = &self.tabs[i];
            let selected = i == self.active;
            let max = if compact {
                MINI_TAB
            } else if self.width <= SHORT {
                SHORT_TAB
            } else {
                TAB_MAX
            };
            let title = tab.name();
            let color = if selected { th.text } else { th.text_2 };
            let style = if selected {
                ui(unit).weight(WEIGHT_LABEL)
            } else {
                ui(unit)
            };
            let mut select = self
                .control(f, &format!("tab.{i}"), A::Tab(i), &title, false, false)
                .padding(0., 6., 0., 10.)
                .bg([0; 4])
                .child(file_mark(tab.lang(), &th))
                .child(line(title, style, color));
            select.state.selected = selected;
            let dot = tab.dirty() && self.hover != Some(A::Close(i));
            let close = self
                .control(
                    f,
                    &format!("close.{i}"),
                    A::Close(i),
                    &t(K::CloseTab),
                    false,
                    false,
                )
                .px(0.)
                .child(if dot {
                    E::box_().size(7., 7.).radius(3.5).bg(th.accent)
                } else {
                    glyph("close", color)
                });
            strip = strip.child(chrome::tab(
                &th,
                selected,
                self.hover == Some(A::Tab(i)),
                max,
                select,
                close,
            ));
        }
        bar = bar.child(strip);
        for (name, a, key, disabled, on) in [
            ("tabs", A::Menu(Menu::Tabs), K::AllTabs, false, false),
            ("save", A::Save, K::Save, self.home, false),
            ("find", A::Find(false), K::Find, self.home, self.search.open),
            (
                "preview",
                A::Preview,
                K::Preview,
                self.home || self.tab().lang() != "Markdown",
                !self.home && self.tab().split,
            ),
            ("more", A::Menu(Menu::More), K::More, false, false),
        ] {
            if name == "tabs" && !overflow {
                continue;
            }
            bar = bar.child(
                self.control(f, name, a, &t(key), on, disabled)
                    .w(ICON_BUTTON)
                    .px(0.)
                    .child(glyph(name, if on { th.accent } else { th.text_2 })),
            );
        }
        bar.child(rule(th.hairline, false))
    }

    pub(super) fn status(&self, f: &mut Frame) -> E {
        let tab = self.tab();
        let d = &tab.doc;
        let th = self.theme;
        let small = self.width <= COMPACT;
        let size = self.unit() * STATUS_FONT;
        let style = ui(size).tabular(true);
        let pad = if small { SMALL_STATUS_PAD } else { STATUS_PAD };
        let mut status = chrome::strip(pad, if small { SMALL_STATUS_GAP } else { STATUS_GAP })
            .padding(chrome::hairline(self.output_scale), pad, 0., pad)
            .h(STATUS_MIN.max(size * STATUS_EM))
            .flex_shrink(0.)
            .name("status")
            .bg(th.titlebar)
            .child(rule(th.hairline, true));
        let mut summary = chrome::strip(0., 7.)
            .clip()
            .child(line(if tab.dirty() { "●" } else { "✓" }, style, th.accent).flex_shrink(0.));
        if self.width > SHORT {
            summary = summary.child(line(
                t(if tab.dirty() { K::Unsaved } else { K::Saved }),
                style,
                th.editor_secondary(),
            ));
        }
        status = status.child(summary);
        if !small {
            status = status.child(line(
                format!("· {}", one(K::Lines, num(d.lines()))),
                style,
                th.editor_secondary(),
            ));
        }
        status = status.child(E::spacer());
        for (name, a, value) in [
            (
                "goto",
                A::Jump,
                two(K::Position, num(d.row() + 1), num(d.column() + 1)),
            ),
            (
                "indent",
                A::Menu(Menu::Indent),
                indent_label(tab.spaces, tab.indent),
            ),
            (
                "encoding",
                A::Menu(Menu::Encoding),
                tab.encoding.label().into(),
            ),
            (
                "eol",
                A::Menu(Menu::Eol),
                if tab.crlf { "CRLF" } else { "LF" }.into(),
            ),
            ("language", A::Menu(Menu::Language), tab.lang().into()),
            ("wrap", A::Wrap, t(K::Wrap)),
            ("zoom", A::Menu(Menu::Zoom), format!("{}%", num(self.zoom))),
        ] {
            if (name == "wrap" && self.width <= MINI) || (name == "zoom" && self.width <= SHORT) {
                continue;
            }
            let on = name == "wrap" && tab.wrap;
            let mut b = chrome::pill(
                self.control(f, &format!("status.{name}"), a, &value, on, false),
                PILL_MIN.max(size * PILL_EM),
                if small { SMALL_PILL_PAD } else { PILL_PAD },
                PILL_RADIUS,
            );
            if name == "wrap" {
                b = b.child(line("↩", ui(14.), if on { th.accent } else { th.text_2 }).w(14.));
            } else {
                if matches!(name, "goto" | "indent" | "language") {
                    b = b.flex_shrink(1.);
                }
                b = b.child(chrome::tabular_label(
                    &self.text,
                    value,
                    style,
                    self.output_scale,
                    th.text_2,
                ));
            }
            status = status.child(b);
        }
        status
    }

    pub(super) fn path(&self, f: &mut Frame, preview: bool) -> E {
        let th = self.theme;
        let size = self.unit() * PATH_FONT;
        let mut path = chrome::strip(18., 8.)
            .h(PATH_MIN.max(PATH_EM * size))
            .flex_shrink(0.)
            .child(rule(th.hairline, false));
        if preview {
            return path
                .name("preview.path")
                .child(glyph("preview", th.editor_secondary()).size(13., 13.))
                .child(line(t(K::Preview), ui(size), th.editor_secondary()))
                .child(E::spacer())
                .child(
                    self.control(f, "preview.close", A::Preview, &t(K::Preview), false, false)
                        .size(24., 24.)
                        .px(0.)
                        .child(glyph("close", th.text_2)),
                );
        }
        if self.width > SHORT
            && let Some(dir) = self.tab().path.as_deref().and_then(|p| p.parent())
        {
            path = path
                .child(
                    line(
                        dir.to_string_lossy().replace('/', "  ›  "),
                        ui(size),
                        th.editor_secondary(),
                    )
                    .flex_shrink(3.),
                )
                .child(line("›", ui(size), th.editor_secondary()));
        }
        path.name("path")
            .child(file_mark(self.tab().lang(), &th))
            .child(line(self.tab().name(), ui(size), th.text_2))
    }

    pub(super) fn find_bar(&self, f: &mut Frame) -> E {
        let th = self.theme;
        let s = self.unit();
        let count = self.search.hits.len();
        let label = if self.search.query.is_empty() {
            String::new()
        } else if self.search.invalid {
            t(K::RegexError)
        } else if count == 0 {
            t(K::NoMatchesShort)
        } else {
            format!("{} / {}", num(self.search.current + 1), num(count))
        };
        let row = || {
            let row = chrome::strip(0., 5.);
            if self.width <= SHORT { row.wrap() } else { row }
        };
        let mut query = row()
            .child(
                self.control(
                    f,
                    "expand",
                    A::Expand,
                    &t(K::Replace),
                    self.search.expanded,
                    false,
                )
                .w(ICON_BUTTON)
                .px(0.)
                .child(line(
                    if self.search.expanded { "⌄" } else { "›" },
                    ui(16.),
                    th.text_2,
                )),
            )
            .child(self.field(f, Focus::Query));
        for (i, (a, value, on)) in [
            (A::Exact, "Aa", self.search.exact),
            (A::Word, "ab", self.search.word),
            (A::Regex, ".*", self.search.regex),
        ]
        .into_iter()
        .enumerate()
        {
            query = query.child(
                self.control(f, &format!("option.{i}"), a, value, on, false)
                    .w(32.)
                    .px(0.)
                    .child(line(
                        value,
                        TextStyle::new(s, s * 1.5, "JetBrains Mono").weight(WEIGHT_LABEL),
                        if on { th.accent } else { th.text_2 },
                    )),
            );
        }
        let m = if self.width <= SHORT { 3. } else { 6. };
        query = query.child(
            chrome::tabular_label(
                &self.text,
                label,
                ui(s),
                self.output_scale,
                if self.search.invalid {
                    th.danger
                } else {
                    th.editor_secondary()
                },
            )
            .margin(0., m, 0., m),
        );
        for (i, (a, label)) in [(A::Next(-1), "↑"), (A::Next(1), "↓"), (A::Hide, "×")]
            .into_iter()
            .enumerate()
        {
            query = query.child(
                self.control(f, &format!("nav.{i}"), a, label, false, count == 0 && i < 2)
                    .w(ICON_BUTTON)
                    .px(0.)
                    .child(line(label, ui(16.), th.text_2)),
            );
        }
        let mut find = E::column()
            .name("find")
            .flex_shrink(0.)
            .padding(
                FIND_Y,
                FIND_X,
                FIND_Y + chrome::hairline(self.output_scale),
                FIND_X,
            )
            .gap(FIND_GAP)
            .bg(th.titlebar)
            .child(query)
            .child(rule(th.hairline, false));
        if self.search.expanded {
            let mut replace = row()
                .padding(0., 0., 0., 39.)
                .child(self.field(f, Focus::Replacement));
            for (name, key, all) in [
                ("replace.one", K::Replace, false),
                ("replace.all", K::ReplaceAll, true),
            ] {
                let label = t(key);
                replace = replace.child(
                    self.control(f, name, A::Replace(all), &label, false, count == 0)
                        .px(8.)
                        .child(line(label, ui(s), th.text_2)),
                );
            }
            find = find.child(replace);
        }
        find
    }
}

pub(super) fn rule(color: Color, top: bool) -> E {
    E::box_()
        .absolute()
        .inset(top.then_some(0.), Some(0.), (!top).then_some(0.), Some(0.))
        .h(1.)
        .bg(color)
}
