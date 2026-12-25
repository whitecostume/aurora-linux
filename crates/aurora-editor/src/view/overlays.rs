//! .ev-notice, .ev-pop, .ev-card and .ev-quick.
use super::*;
impl App {
    pub(super) fn notice(&self, f: &mut Frame, external: bool) -> E {
        let th = self.theme;
        let (msg, buttons) = if external {
            (
                t(K::External),
                vec![
                    (A::Keep, t(K::Keep)),
                    (A::Reload, t(K::Reload)),
                    (A::SaveAs, t(K::SaveAs)),
                ],
            )
        } else if let Some(err) = &self.error {
            (
                err.clone(),
                vec![(A::Dismiss, "×".into()), (A::SaveAs, t(K::SaveAs))],
            )
        } else {
            (
                t(K::Draft),
                vec![(A::Dismiss, "×".into()), (A::Restore, t(K::Restore))],
            )
        };
        let mut row = chrome::strip(16., 7.)
            .padding(8., 16., 9., 16.)
            .wrap()
            .flex_shrink(0.)
            .bg(th.card())
            .name("notice")
            .child(
                E::text(msg, ui(self.unit()))
                    .text_color(if self.error.is_some() {
                        th.danger
                    } else {
                        th.warning
                    })
                    .flex_1()
                    .min_w(220.)
                    .max_lines(3),
            );
        for (i, (a, label)) in buttons.into_iter().enumerate().rev() {
            if self.home && a == A::SaveAs {
                continue;
            }
            row = row.child(
                self.control(f, &format!("notice.{i}"), a, &label, false, false)
                    .h(30.)
                    .child(line(label, ui(self.unit()), th.text_2)),
            );
        }
        row.child(controls::rule(th.hairline, false))
    }

    fn animate(&self, panel: E) -> E {
        if self.theme.reduce_motion {
            return panel;
        }
        let progress = (self.appear.elapsed().as_secs_f32() / 0.16).min(1.);
        let k = 1. - (1. - progress).powi(3);
        panel.opacity(k).scale(0.985 + 0.015 * k)
    }

    pub(super) fn popup(&mut self, f: &mut Frame, m: Menu, base: &LayoutOutput) {
        let Some((_, key)) = f
            .triggers
            .iter()
            .find(|(menu, _)| *menu == m.anchor())
            .or_else(|| f.triggers.iter().find(|(menu, _)| *menu == Menu::More))
        else {
            self.menu = None;
            return;
        };
        let Some(mut anchor) = base.rect(key) else {
            self.menu = None;
            return;
        };
        if let Some(edge) = base.trailing_edges.get(key) {
            anchor.right = *edge;
        }
        let th = self.theme;
        let items = self.options(m);
        let title = m.title();
        let max = (self.width as f32 * MENU_PERCENT / 100.).min(MENU_MAX);
        let mut panel = chrome::panel(&th, MENU_PAD, self.output_scale)
            .min_w(MENU_MIN)
            .max_w(max);
        let head = if title.is_empty() {
            0.
        } else {
            let style = ui(10.92 * self.scale).weight(WEIGHT_LABEL).tracking(0.04);
            panel = panel.child(E::column().padding(6., 10., 6., 10.).child(line(
                title,
                style,
                th.editor_secondary(),
            )));
            style.line_height + 12.
        };
        let capacity = (((self.height - 60) as f32
            - head
            - 2. * (MENU_PAD + chrome::hairline(self.output_scale)))
            / self.button_h())
        .floor()
        .max(1.) as usize;
        let start = (self.index + 1)
            .saturating_sub(capacity)
            .min(items.len().saturating_sub(capacity));
        for (i, (label, a, on)) in items.into_iter().enumerate().skip(start).take(capacity) {
            let (caption, hint) = if m == Menu::More {
                label.split_once("    ").unwrap_or((&label, ""))
            } else {
                (label.as_str(), "")
            };
            let sub = matches!(a, A::Menu(_));
            let mut row = self
                .control(f, &format!("option.{m:?}.{i}"), a, caption, on, false)
                .gap(12.)
                .justify_content(Justify::FLEX_START)
                .child(
                    line(
                        caption,
                        ui(self.unit()),
                        if on { th.accent } else { th.text_2 },
                    )
                    .flex_grow(1.),
                );
            if i == self.index {
                row = row.border(th.focus, 2.);
                row.state.focused = true;
            }
            if !hint.is_empty() {
                row = row.child(line(
                    hint,
                    TextStyle::new(10.56 * self.scale, 15.84 * self.scale, "JetBrains Mono"),
                    th.editor_secondary(),
                ));
            } else if on || sub {
                row = row.child(
                    line(if on { "✓" } else { "›" }, ui(14.), th.text_2)
                        .w(16.)
                        .flex_shrink(0.),
                );
            }
            panel = panel.child(row);
        }
        let panel = f.link(self.animate(panel), "card", A::Block);
        let mut node = self.layout(f, panel).root;
        chrome::place_popover(&mut node, anchor, (self.width, self.height));
        f.menu = rect(node.bounds);
        f.mount(self, node);
    }

    pub(super) fn dialog(&mut self, f: &mut Frame) {
        let (w, h, th) = (self.width, self.height, self.theme);
        let modal = self.modal.as_ref().unwrap();
        let quick = matches!(modal, Modal::Quick);
        let shade = E::column()
            .size(w as f32, h as f32)
            .bg(th.scrim())
            .align_items(Align::CENTER)
            .justify_content(if quick {
                Justify::FLEX_START
            } else {
                Justify::CENTER
            });
        let shade = f.link(shade, "shade", A::Cancel);
        let panel = if quick {
            self.quick_panel(f)
        } else {
            self.confirm_panel(f, modal)
        };
        let panel = f.link(self.animate(panel), "card", A::Block);
        let layout = self.layout(f, shade.child(panel));
        f.ime = None;
        f.mount(self, layout.root);
    }

    fn quick_panel(&self, f: &mut Frame) -> E {
        let th = self.theme;
        let items = self.results();
        let capacity = if self.width <= COMPACT { 4 } else { 7 };
        let space = self.height as f32 * 0.83
            - 2. * (QUICK_PAD + chrome::hairline(self.output_scale))
            - 16.
            - self.field_h()
            - self.button_h();
        let n = capacity.min((space / self.button_h()).floor().max(1.) as usize);
        let start = (self.index + 1)
            .saturating_sub(n)
            .min(items.len().saturating_sub(n));
        let mut panel = chrome::panel(&th, QUICK_PAD, self.output_scale)
            .width_fraction(0.94)
            .max_w(QUICK_MAX)
            .margin(36f32.min(self.height as f32 * 0.07), 0., 0., 0.)
            .max_height_fraction(0.83)
            .gap(8.)
            .child(
                self.field(f, Focus::Field)
                    .independent_width()
                    .w_full()
                    .flex_grow(0.)
                    .flex_shrink(0.)
                    .h(self.field_h()),
            );
        let mut results = E::column().min_h(0.).clip();
        if items.is_empty() {
            results = results.child(
                line(t(K::NoMatchesShort), ui(self.unit()), th.editor_secondary())
                    .h(self.button_h()),
            );
        }
        for (i, p) in items.into_iter().enumerate().skip(start).take(n) {
            let relative = p.strip_prefix(&self.root).unwrap_or(&p);
            let name = relative.file_name().unwrap_or_default().to_string_lossy();
            let directory = relative
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .map(|path| path.as_os_str())
                .or_else(|| self.root.file_name())
                .unwrap_or_default()
                .to_string_lossy();
            let selected = i == self.index;
            let mark = file_mark(syntax::document_language(Some(&p)), &th);
            let row = self
                .control(
                    f,
                    &format!("result.{i}"),
                    A::File(p.clone()),
                    &relative.to_string_lossy(),
                    selected,
                    false,
                )
                .justify_content(Justify::FLEX_START)
                .gap(12.)
                .independent_width()
                .child(mark)
                .child(
                    line(
                        name,
                        ui(self.unit()),
                        if selected { th.accent } else { th.text_2 },
                    )
                    .flex_1(),
                )
                .child(
                    line(directory, ui(self.unit() * 5. / 6.), th.editor_secondary())
                        .max_w(QUICK_MAX * 0.4),
                );
            results = results.child(row);
        }
        panel = panel.child(results);
        panel.child(
            self.control(f, "browse", A::Open, &t(K::Browse), true, false)
                .independent_width()
                .child(
                    E::image(icon("menu.open", th.accent))
                        .size(16., 16.)
                        .flex_shrink(0.),
                )
                .child(line(t(K::Browse), ui(self.unit()), th.accent).flex_1())
                .child(line(
                    "Ctrl O",
                    TextStyle::new(10.56 * self.scale, 15.84 * self.scale, "JetBrains Mono"),
                    th.editor_secondary(),
                )),
        )
    }

    fn confirm_panel(&self, f: &mut Frame, modal: &Modal) -> E {
        let th = self.theme;
        let jump = matches!(modal, Modal::Jump);
        let close = matches!(modal, Modal::Close(_));
        let (title, msg, accept) = match modal {
            Modal::Close(_) => (
                one(K::CloseQuestion, self.tab().name()),
                t(K::Lose),
                K::Save,
            ),
            Modal::Overwrite(p, _, _) => (t(K::Overwrite), p.display().to_string(), K::Save),
            Modal::Reload(enc) => (
                format!("{}  {}", t(K::Reload), enc.map_or("", |e| e.label())),
                t(K::Lose),
                K::Reload,
            ),
            Modal::Convert(e) => (
                format!("{}  {}", t(K::Convert), e.label()),
                self.tab().name(),
                K::Save,
            ),
            _ => (
                t(K::Jump),
                one(K::Lines, num(self.tab().doc.lines())),
                K::Go,
            ),
        };
        let title_style = ui(self.unit() * 1.36).weight(WEIGHT_LABEL);
        let title = if jump {
            line(title, title_style, th.text)
        } else {
            E::text(title, title_style)
                .text_color(th.text)
                .max_lines(2)
                .min_h(0.)
        };
        let mut panel = chrome::panel(&th, DIALOG_PAD, self.output_scale)
            .width_fraction(DIALOG_PERCENT / 100.)
            .max_w(DIALOG_MAX)
            .max_height_fraction(0.94)
            .child(title);
        if jump {
            panel = panel.child(
                self.field(f, Focus::Field)
                    .independent_width()
                    .w_full()
                    .flex_grow(0.)
                    .flex_shrink(0.)
                    .margin(12., 0., 0., 0.),
            );
        }
        panel = panel.child(
            E::text(msg, ui(self.unit()))
                .text_color(th.text_2)
                .max_lines(3)
                .min_h(0.)
                // .ev-card p and .ev-actions have collapsing block margins.
                .margin(10., 0., 0., 0.),
        );
        let mut actions = chrome::strip(0., 7.)
            .wrap()
            .justify_content(Justify::FLEX_END)
            .flex_shrink(0.)
            .margin(20., 0., 0., 0.);
        for (idx, key, a) in [
            (2, K::Discard, A::Discard),
            (0, K::Cancel, A::Cancel),
            (1, accept, A::Accept),
        ] {
            if idx == 2 && !close {
                continue;
            }
            let label = t(key);
            let color = match idx {
                1 => th.on_accent,
                2 => th.danger,
                _ => th.text_2,
            };
            let mut b = self
                .control(f, &format!("dialog.{idx}"), a, &label, false, false)
                .px(15.)
                .child(line(
                    label,
                    if idx == 1 {
                        ui(self.unit()).weight(WEIGHT_LABEL)
                    } else {
                        ui(self.unit())
                    },
                    color,
                ));
            if !jump && self.index == idx {
                b = b.border(th.focus, 2.);
                b.state.focused = true;
            }
            actions = actions.child(b);
        }
        panel.child(actions)
    }
}
