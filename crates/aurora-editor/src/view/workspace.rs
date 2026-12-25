//! .ev-side, .ev-group, .ev-file and .ev-home.
use super::*;

impl App {
    fn group(&self, title: String) -> E {
        chrome::strip(8., 0.)
            .padding(16., 8., 10., 8.)
            .flex_shrink(0.)
            .child(line(
                title,
                ui(10.92 * self.scale).weight(WEIGHT_LABEL).tracking(0.04),
                self.theme.editor_secondary(),
            ))
    }

    pub(super) fn sidebar(&self, f: &mut Frame) -> E {
        let th = self.theme;
        let s = self.scale;
        let tab = self.tab();
        let title = self
            .root
            .file_name()
            .and_then(|s| s.to_str())
            .map(String::from)
            .unwrap_or_else(super::super::sidebar::rail_heading);
        let heading = self.group(title).child(E::spacer()).child(
            self.control(f, "quick", A::Quick, &t(K::Quick), false, false)
                .h(20.)
                .w(ICON_BUTTON)
                .px(5.)
                .child(E::image(icon("quick", th.text_2)).size(16., 16.)),
        );
        let height = FILE_MIN.max(FILE_EM * self.unit());
        // Virtualise by visible capacity. The flex column owns row placement.
        let capacity = (self.height as f32 / height).ceil() as usize + 1;
        let column = || E::column().padding(0., 10., 12., 10.).min_h(0.).clip();
        let mut tree = column().flex_1().name("tree").child(heading);
        for (i, row) in self
            .tree
            .iter()
            .enumerate()
            .skip(self.rail_top)
            .take(capacity)
        {
            let action = if row.is_dir {
                A::Folder(row.path.clone())
            } else {
                A::File(row.path.clone())
            };
            let selected = tab.path.as_ref() == Some(&row.path);
            let mark = if row.is_dir {
                let arrow = if row.expanded { "⌄" } else { "›" };
                chrome::strip(0., 8.)
                    .flex_shrink(0.)
                    .child(line(arrow, ui(self.unit()), th.text_2).w(12.))
                    .child(E::image(icon("menu.open", syntax::roles(th.dark)[2])).size(16., 16.))
            } else {
                file_mark(syntax::document_language(Some(&row.path)), &th)
            };
            let mut item = chrome::navigation_row(
                self.control(f, &format!("rail.{i}"), action, &row.name, selected, false),
                height,
                16. * row.depth.min(7) as f32,
            )
            .child(mark)
            .child(line(
                &row.name,
                ui(self.unit()),
                if selected { th.accent } else { th.text_2 },
            ));
            if self
                .tabs
                .iter()
                .any(|t| t.path.as_ref() == Some(&row.path) && t.dirty())
            {
                item = item.child(E::spacer()).child(
                    E::box_()
                        .size(7., 7.)
                        .radius(3.5)
                        .bg(th.accent)
                        .flex_shrink(0.),
                );
            }
            tree = tree.child(item);
        }
        let mut side = f
            .link(
                E::column()
                    .w(RAIL)
                    .padding(0., 1., 0., 0.)
                    .flex_shrink(0.)
                    .bg(th.sidebar)
                    .clip(),
                "sidebar",
                A::Block,
            )
            .child(tree)
            .child(
                E::box_()
                    .absolute()
                    .inset(Some(0.), Some(0.), Some(0.), None)
                    .w(1.)
                    .bg(th.hairline),
            );
        if !tab.outline.is_empty() {
            let mut outline = column()
                .name("outline")
                .max_height_fraction(OUTLINE_MAX / 100.)
                .flex_shrink(0.)
                .child(controls::rule(th.hairline, true))
                .child(self.group(t(K::Outline)));
            for (i, (row, title)) in tab
                .outline
                .iter()
                .enumerate()
                .skip(tab.outline_top)
                .take(capacity)
            {
                outline = outline.child(
                    chrome::navigation_row(
                        self.control(
                            f,
                            &format!("outline.{i}"),
                            A::Line(*row),
                            title,
                            false,
                            false,
                        ),
                        height,
                        0.,
                    )
                    .child(line("#", ui(12.), th.editor_secondary()))
                    .child(line(title, ui(11.4 * s), th.text_2)),
                );
            }
            side = side.child(outline);
        }
        side
    }

    pub(super) fn welcome(&self, f: &mut Frame) -> E {
        let th = self.theme;
        let s = self.scale;
        let small = self.width <= COMPACT;
        let (x, y) = if small {
            (SMALL_HOME_X, SMALL_HOME_Y)
        } else {
            (HOME_X, HOME_Y)
        };
        let header = chrome::strip(0., 15.)
            .margin(0., 0., 10., 0.)
            .flex_shrink(0.)
            .child(
                E::image(icon("app", th.text))
                    .size(60., 60.)
                    .flex_shrink(0.),
            )
            .child(line(
                t(K::Home),
                ui(24. * s).weight(WEIGHT_LABEL).tracking(-0.03),
                th.text,
            ));
        let mut grid = if self.width <= MINI {
            E::grid_columns(&[1.])
        } else {
            E::grid_columns(&[START_FR, RECENT_FR])
        };
        for (idx, heading) in [K::Start, K::Recent].into_iter().enumerate() {
            let mut column = E::column().min_w(0.).child(self.group(t(heading)));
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
                                .into_owned(),
                            p.parent()
                                .and_then(|p| p.file_name())
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                        )
                    })
                    .collect()
            };
            if entries.is_empty() {
                column = column.child(
                    E::column()
                        .p(17.)
                        .margin(self.unit(), 0., self.unit(), 0.)
                        .radius(10.)
                        .dashed_border(th.hairline, 1.)
                        .child(
                            E::text(t(K::NoRecent), ui(self.unit()))
                                .text_color(th.editor_secondary()),
                        ),
                );
            }
            for (i, (a, label, hint)) in entries.into_iter().enumerate() {
                let mark = if idx == 0 {
                    E::image(icon(["new", "menu.open", "find"][i], th.accent)).size(16., 16.)
                } else {
                    file_mark(
                        syntax::document_language(self.recent.get(i).map(|p| p.as_path())),
                        &th,
                    )
                };
                let style = TextStyle::new(10.56 * s, 15.84 * s, "JetBrains Mono");
                column = column.child(
                    self.control(f, &format!("home.{idx}.{i}"), a, &label, false, false)
                        .h_auto()
                        .min_h(40f32.max(self.unit() * 2.7))
                        .p(8.)
                        .gap(10.)
                        .w_full()
                        .justify_content(Justify::FLEX_START)
                        .child(mark.flex_shrink(0.))
                        .child(
                            E::text(label, ui(self.unit()))
                                .text_color(th.text_2)
                                .flex_1()
                                .min_w(0.),
                        )
                        .child(line(hint, style, th.editor_secondary()).max_w(110.)),
                );
            }
            grid = grid.child(column);
        }
        let home = E::column()
            .width_fraction(1. - 2. * HOME_INSET / 100.)
            .max_w(HOME_MAX)
            .name("home")
            .flex_shrink(0.)
            .gap(y)
            .child(header)
            .child(grid.gap_xy(x, y));
        // Flexible margins collapse when content overflows, leaving the top accessible.
        E::column()
            .name("welcome")
            .scroll_offset(0, self.home_top)
            .min_h(0.)
            .flex_1()
            .py(HOME_PAD)
            .clip()
            .align_items(Align::CENTER)
            .child(E::spacer())
            .child(home)
            .child(E::spacer())
    }
}
