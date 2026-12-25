//! .ev-notice, .ev-pop and .ev-card share the frame's input map.
use super::*;
impl App {
    pub(super) fn notice(&self, f: &mut Frame, r: Rect, external: bool) {
        let th = self.theme;
        let s = 12. * self.scale;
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
        f.box_(r, th.card(), 0.);
        let mut right = r.x + r.width - 16;
        for (i, (a, label)) in buttons.into_iter().enumerate() {
            if self.home && a == A::SaveAs {
                continue;
            }
            let width = (self.measure(&label, s) + 20).min(r.width / 4);
            right -= width;
            f.button(
                self,
                &format!("notice.{i}"),
                Rect::new(right, r.y + 8, width, 30),
                a,
                label,
                s,
                false,
            );
            right -= 7
        }
        f.left(
            Rect::new(r.x + 16, r.y, right - r.x - 16, r.height),
            msg,
            ui(s),
            if self.error.is_some() {
                th.danger
            } else {
                th.warning
            },
        )
    }
    fn card(&self, f: &mut Frame, r: Rect) {
        let th = self.theme;
        let mut glass = th.glass_strong;
        // The scene backend has no CSS backdrop blur. Keep text underneath legible only outside the card.
        glass[3] = glass[3].max(249);
        let node = f.box_(r, glass, 13.);
        node.name = Some("editor.card".into());
        node.stroke = Some(Stroke::new(th.glass_border, 1.));
        f.register("card", r, A::Block);
    }
    fn animate(&self, f: &mut Frame, first: usize, r: Rect) {
        if self.theme.reduce_motion {
            return;
        }
        let progress = (self.appear.elapsed().as_secs_f32() / 0.16).min(1.);
        let k = 1. - (1. - progress).powi(3);
        let mut group = SceneNode::new(f.ids.next_id(), bounds(r)).with_opacity(k);
        group.transform = Some(aurora_scene::NodeTransform {
            scale_x: 0.985 + 0.015 * k,
            scale_y: 0.985 + 0.015 * k,
            ..Default::default()
        });
        group.children = f.nodes.split_off(first);
        for node in &mut group.children {
            let b = node.bounds;
            node.bounds = R::xywh(b.left - r.x, b.top - r.y, b.width(), b.height())
        }
        f.nodes.push(group)
    }
    pub(super) fn popup(&self, f: &mut Frame, m: Menu) {
        let first = f.nodes.len();
        let th = self.theme;
        let s = self.scale;
        let h = self.button_h();
        let items = self.options(m);
        let title = m.title();
        let head = if title.is_empty() {
            0
        } else {
            (16.38 * s).round() as i32 + 12
        };
        let anchor = f
            .hits
            .iter()
            .find(|(_, a)| *a == A::Menu(m.anchor()))
            .or_else(|| f.hits.iter().find(|(_, a)| *a == A::Menu(Menu::More)))
            .expect("the more menu is always present")
            .0;
        let down = anchor.y < self.height / 2;
        let available = if down {
            self.height - anchor.y - anchor.height - 13
        } else {
            anchor.y - 14
        };
        let n = (((available - head - 14) / h).max(1) as usize).min(items.len());
        let width = (items
            .iter()
            .map(|i| self.measure(&i.0, 12. * s))
            .max()
            .unwrap_or(0)
            .max(self.measure(&title, 11. * s))
            + 58)
            .clamp(212, 480.min(self.width - 16));
        let height = head + 14 + n as i32 * h;
        let x = (anchor.x + anchor.width - width).max(8);
        let y = if down {
            anchor.y + anchor.height + 5
        } else {
            anchor.y - height - 6
        };
        let r = Rect::new(x, y, width, height);
        self.card(f, r);
        f.menu = r;
        if head > 0 {
            f.left(
                Rect::new(x + 17, y + 7, width - 34, head),
                title,
                ui(10.92 * s).weight(WEIGHT_LABEL),
                th.text_3,
            )
        }
        let start = (self.index + 1).saturating_sub(n).min(items.len() - n);
        for (i, (label, a, on)) in items.into_iter().enumerate().skip(start).take(n) {
            let ry = y + 7 + head + (i - start) as i32 * h;
            let row = Rect::new(x + 7, ry, width - 14, h);
            if on || i == self.index || f.hover.as_ref() == Some(&a) {
                f.box_(row, if on { th.accent_soft } else { th.card_hover() }, 7.);
            }
            f.left(
                Rect::new(x + 17, ry, width - 50, h),
                label,
                ui(12. * s),
                if on { th.accent } else { th.text_2 },
            );
            if on || matches!(a, A::Menu(_)) {
                f.left(
                    Rect::new(x + width - 30, ry, 19, h),
                    if on { "✓" } else { "›" },
                    ui(14.),
                    th.text_2,
                )
            }
            f.register(&format!("option.{m:?}.{i}"), row, a)
        }
        self.animate(f, first, r)
    }

    pub(super) fn dialog(&mut self, f: &mut Frame) {
        let (w, h, s, th) = (self.width, self.height, self.scale, self.theme);
        let full = Rect::new(0, 0, w, h);
        f.box_(full, th.scrim(), 0.);
        f.register("shade", full, A::Cancel);
        f.ime = None;
        let first = f.nodes.len();
        let bh = self.button_h();
        let fh = self.field_h();
        let modal = self.modal.as_ref().unwrap();
        if matches!(modal, Modal::Quick) {
            let items = self.results();
            let n = items
                .len()
                .clamp(1, if w <= 940 { 4 } else { 7 })
                .min(((h - 100 - fh - bh) / bh).max(1) as usize);
            let width = 510.min(w - 32);
            let x = (w - width) / 2;
            let y = 36;
            let r = Rect::new(x, y, width, 46 + fh + (n as i32 + 1) * bh);
            self.card(f, r);
            f.input(
                self,
                Rect::new(x + 15, y + 15, width - 30, fh),
                Focus::Field,
                K::Quick,
            );
            let top = y + 23 + fh;
            if items.is_empty() {
                f.left(
                    Rect::new(x + 22, top, width - 44, bh),
                    t(K::NoMatchesShort),
                    ui(12. * s),
                    th.text_3,
                )
            }
            let start = (self.index + 1).saturating_sub(n);
            for (i, p) in items.into_iter().enumerate().skip(start).take(n) {
                let label = p
                    .strip_prefix(&self.root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .into_owned();
                let row = Rect::new(x + 15, top + (i - start) as i32 * bh, width - 30, bh);
                f.button(
                    self,
                    &format!("result.{i}"),
                    row,
                    A::File(p),
                    label,
                    12. * s,
                    i == self.index,
                )
            }
            f.button(
                self,
                "browse",
                Rect::new(x + 15, top + n as i32 * bh + 8, width - 30, bh),
                A::Open,
                format!("{}     Ctrl O", t(K::Browse)),
                12. * s,
                true,
            );
            self.animate(f, first, r);
            return;
        }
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
        let width = 428.min(w - 32);
        let height = 104 + bh + (s * 42.) as i32 + if jump { fh + 12 } else { 0 };
        let x = (w - width) / 2;
        let y = (h - height) / 2;
        let r = Rect::new(x, y, width, height);
        self.card(f, r);
        let title_h = (s * 42.) as i32;
        let n = f.box_(Rect::new(x + 22, y + 16, width - 44, title_h), [0; 4], 0.);
        n.label = Some(
            Label::new(
                title,
                TextStyle::new(16.32 * s, 21. * s, "Inter").weight(WEIGHT_LABEL),
            )
            .color(th.text)
            .max_lines(2)
            .vertical_center(),
        );
        if jump {
            f.input(
                self,
                Rect::new(x + 22, y + title_h + 24, width - 44, fh),
                Focus::Field,
                K::Jump,
            )
        }
        f.left(
            Rect::new(x + 22, y + height - bh - 76, width - 44, 40),
            msg,
            ui(12. * s),
            th.text_2,
        );
        let mut right = x + width - 22;
        for (idx, key, a) in [
            (1, accept, A::Accept),
            (0, K::Cancel, A::Cancel),
            (2, K::Discard, A::Discard),
        ] {
            if idx == 2 && !close {
                break;
            }
            let label = t(key);
            let bw =
                (self.measure(&label, 12. * s) + 30).min((width - 58) / if close { 3 } else { 2 });
            right -= bw;
            let r = Rect::new(right, y + height - 22 - bh, bw, bh);
            f.button(self, &format!("dialog.{idx}"), r, a, label, 12. * s, false);
            let node = f.nodes.last_mut().unwrap();
            if idx == 1 {
                node.fill = Some(Fill::Solid(th.accent));
                node.label.as_mut().unwrap().color = Some(th.on_accent)
            }
            if idx == 2 {
                node.label.as_mut().unwrap().color = Some(th.danger)
            }
            if !jump && self.index == idx {
                node.stroke = Some(Stroke::new(th.focus, 2.))
            }
            right -= 7
        }
        self.animate(f, first, r)
    }
}
