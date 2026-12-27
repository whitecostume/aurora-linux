//! Only shape the visible Rope slices. The measured caret stops also drive
//! selection, highlights, horizontal scrolling and IME placement.
use super::{
    Action as A, App, AppPointerKind as P, Focus, Modal, PointerInput, Rect, num, syntax,
    view::{Frame, Row, ui},
};
use super::{syntax::Color, view::bounds};
use aurora_scene::{Fill, Label, Node as SceneNode, TextAlign};
use aurora_text::{TextStyle, WEIGHT_STRONG, WEIGHT_TITLE};

impl Frame {
    fn box_(&mut self, r: Rect, c: Color, radius: f32) -> &mut SceneNode {
        let mut n = SceneNode::new(self.ids.next_id(), bounds(r));
        n.fill = Some(Fill::Solid(c));
        n.radius = radius;
        self.nodes.push(n);
        self.nodes.last_mut().unwrap()
    }
    fn label(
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
    fn left(&mut self, r: Rect, text: impl Into<String>, s: TextStyle, c: Color) {
        self.label(r, text, s, c, TextAlign::Left)
    }
}

impl App {
    fn font(&self) -> f32 {
        12.5 * self.scale * self.zoom as f32 / 100.
    }
    pub fn gutter(&self) -> i32 {
        (self.font() * 4.).round() as i32
    }
    fn line_height(&self) -> i32 {
        (self.font() * 1.9).round().max(1.) as i32
    }
    pub fn reveal(&mut self) {
        let rows = self.frame.rows.max(1);
        let cols = self.frame.cols.max(1);
        self.follow_caret = true;
        let tab = self.tab_mut();
        let row = tab.doc.row();
        let col = tab.doc.column();
        let top = tab.top.min(row).max((row + 1).saturating_sub(rows));
        if tab.top != top || row == top && col < tab.wrap_offset {
            tab.wrap_offset = 0
        }
        tab.top = top;
        tab.left = if tab.wrap {
            0
        } else {
            tab.left.min(col).max((col + 1).saturating_sub(cols))
        };
    }
    pub fn content(&mut self, f: &mut Frame) {
        let (first, hits, ime) = (f.nodes.len(), f.hits.len(), f.ime);
        self.paint_rows(f);
        // Re-evaluate only when shaped CJK, a tab, or a wrapped paragraph took
        // more space than predicted. Never snap back while scrolling by hand.
        if std::mem::take(&mut self.follow_caret)
            && !f.visible.iter().any(|r| {
                r.line == self.tab().doc.row()
                    && r.start <= self.tab().doc.caret()
                    && self.tab().doc.caret() < r.start + r.x.len()
            })
        {
            let tab = self.tab_mut();
            let col = tab.doc.column();
            let row = tab.doc.row();
            let mut offset = col.saturating_sub(f.cols / 2);
            if let Some(last) = f.visible.iter().rev().find(|v| v.line == row) {
                offset = col.saturating_sub((last.x.len() - 1) / 2);
            }
            if tab.wrap {
                tab.top = row;
                tab.wrap_offset = if f.visible.iter().any(|r| r.line == row) {
                    offset
                } else {
                    0
                }
            } else {
                tab.left = offset
            }
            f.nodes.truncate(first);
            f.hits.truncate(hits);
            f.visible.clear();
            f.tracks.clear();
            f.ime = ime;
            self.paint_rows(f);
        }
    }
    fn paint_rows(&self, f: &mut Frame) {
        let r = f.source;
        let tab = self.tab();
        let d = &tab.doc;
        let th = self.theme;
        let size = self.font();
        let lh = self.line_height();
        let gutter = self.gutter();
        let style = TextStyle::new(size, size * 1.9, "JetBrains Mono").tabular(true);
        let body = r.x + gutter + 12;
        let width = (r.width - gutter - 30).max(12);
        let mut y = r.y + 16;
        let bottom = r.y + r.height;
        f.rows = ((r.height - 16) / lh).max(1) as usize;
        let advance = self
            .text
            .measure_styled_at_scale("0", style, self.output_scale)
            .max(1.);
        f.cols = (width as f32 / advance).max(1.) as usize;
        f.max_top = d.lines().saturating_sub(f.rows);
        let mut max_left = 0;
        let top = tab.top.min(d.lines() - 1);
        let selection = d.selection();
        let pair = d.brackets();
        f.register("canvas", r, A::Select);
        f.box_(Rect::new(body - 13, r.y, 1, r.height), th.hairline, 0.);
        let mut marks = self.search.hits.partition_point(|v| v.end <= d.start(top));
        for line in top..d.lines() {
            if y + lh > bottom {
                break;
            }
            let start = d.start(line);
            let end = d.end(line);
            let current = line == d.row();
            let length = end - start;
            max_left = max_left.max(length.saturating_sub(f.cols));
            let mut ink = th.accent;
            ink[3] = 17;
            let line_style = TextStyle::new(size * 0.93, lh as f32, "JetBrains Mono").tabular(true);
            f.label(
                Rect::new(r.x, y, gutter - 13, lh),
                num(line + 1),
                if current {
                    line_style.weight(WEIGHT_STRONG)
                } else {
                    line_style
                },
                if current { th.accent } else { th.text_3 },
                TextAlign::Right,
            );
            let mut at = start
                + if tab.wrap {
                    if line == top {
                        tab.wrap_offset.min(length)
                    } else {
                        0
                    }
                } else {
                    tab.left.min(length)
                };
            loop {
                if y + lh > bottom {
                    break;
                }
                if current {
                    f.box_(Rect::new(body - 12, y, width + 30, lh), ink, 0.);
                }
                // Cap shaping even for a single 50 MB line. Map expanded tab stops
                // back to Rope character offsets for clicks and selection.
                let mut display = String::new();
                let mut edges = vec![(0, 0)];
                let mut visual = 0;
                for ch in d.body().slice(at..end.min(at + f.cols * 2 + 8)).chars() {
                    if ch == '\t' {
                        let n = tab.indent - visual % tab.indent;
                        display.push_str(&" ".repeat(n));
                        visual += n
                    } else {
                        display.push(ch);
                        visual += 1
                    }
                    edges.push((visual, display.len()));
                }
                let metrics = self
                    .text
                    .measure_input_at_scale(&display, style, self.output_scale);
                let mut x = vec![body];
                for &(i, _) in edges.iter().skip(1) {
                    let dx = metrics
                        .caret_x
                        .get(i)
                        .copied()
                        .unwrap_or(i as f32 * advance)
                        .round() as i32;
                    if dx > width && x.len() > 1 {
                        break;
                    }
                    x.push(body + dx)
                }
                let count = x.len() - 1;
                let until = at + count;
                if !tab.wrap && until < end {
                    max_left = max_left.max(length.saturating_sub(count))
                }
                let highlight = |f: &mut Frame, a: usize, b: usize, color| {
                    if b > at && a < until {
                        let left = x[a.max(at) - at];
                        let right = x[b.min(until) - at];
                        f.box_(Rect::new(left, y, (right - left).max(1), lh), color, 3.);
                    }
                };
                while marks < self.search.hits.len() && self.search.hits[marks].end <= at {
                    marks += 1
                }
                for (i, hit) in self
                    .search
                    .hits
                    .iter()
                    .enumerate()
                    .skip(marks)
                    .take_while(|(_, v)| v.start < until)
                {
                    let mut color = th.warning;
                    color[3] = if i == self.search.current { 200 } else { 65 };
                    highlight(f, hit.start, hit.end, color)
                }
                if let Some((a, b)) = pair {
                    for i in [a, b] {
                        highlight(f, i, i + 1, th.accent_soft)
                    }
                }
                let mut sel = th.accent;
                sel[3] = 64;
                if !selection.is_empty() {
                    highlight(f, selection.start, selection.end, sel)
                }
                let caret_on_row = self.focus == Focus::Body
                    && self.modal.is_none()
                    && (at..=until).contains(&d.caret());
                let inline_preedit = caret_on_row
                    .then_some(self.ime_preedit.as_ref())
                    .flatten()
                    .filter(|(text, _, _)| !text.is_empty());
                let preedit_info = inline_preedit.map(|(pre_text, pre_begin, pre_end)| {
                    let pre_metrics =
                        self.text
                            .measure_input_at_scale(pre_text, style, self.output_scale);
                    let pre_w = pre_metrics.width.ceil().max(1.) as i32;
                    let pre_caret_dx = if *pre_begin >= 0 && *pre_end >= 0 {
                        let mut clamped = (*pre_begin as usize).min(pre_text.len());
                        while clamped > 0 && !pre_text.is_char_boundary(clamped) {
                            clamped -= 1;
                        }
                        let ch_idx = pre_text[..clamped].chars().count();
                        Some(
                            pre_metrics
                                .caret_x
                                .get(ch_idx)
                                .copied()
                                .unwrap_or(pre_metrics.width)
                                .round() as i32,
                        )
                    } else {
                        None
                    };
                    (d.caret() - at, pre_text.as_str(), pre_w, pre_caret_dx)
                });
                let split_visual = preedit_info.map(|(c, _, _, _)| edges[c].0);
                let shift_w = preedit_info.map_or(0, |(_, _, w, _)| w);
                let mut offset = 0;
                for (run, color) in syntax::tokens(&display[..edges[count].1], tab.lang(), &th) {
                    let run_chars = run.chars().count();
                    let run_end = offset + run_chars;
                    if let Some(split) = split_visual
                        && offset < split
                        && split < run_end
                    {
                        let cut_chars = split - offset;
                        let cut_byte = run
                            .char_indices()
                            .nth(cut_chars)
                            .map_or(run.len(), |(b, _)| b);
                        let dx0 = metrics.caret_x[offset].round() as i32;
                        let dx_mid = metrics.caret_x[split].round() as i32;
                        let dx1 = metrics.caret_x[run_end].round() as i32;
                        f.left(
                            Rect::new(body + dx0, y, dx_mid - dx0 + 4, lh),
                            &run[..cut_byte],
                            style,
                            color,
                        );
                        f.left(
                            Rect::new(body + dx_mid + shift_w, y, dx1 - dx_mid + 4, lh),
                            &run[cut_byte..],
                            style,
                            color,
                        );
                    } else {
                        let dx = metrics.caret_x[offset].round() as i32;
                        let end_x = metrics.caret_x[run_end].round() as i32;
                        let extra = if split_visual.is_some_and(|split| offset >= split) {
                            shift_w
                        } else {
                            0
                        };
                        f.left(
                            Rect::new(body + dx + extra, y, end_x - dx + 4, lh),
                            run,
                            style,
                            color,
                        );
                    }
                    offset = run_end;
                }
                if let Some((caret_col, pre_text, pre_w, pre_caret_dx)) = preedit_info {
                    let cx = x[caret_col];
                    f.left(Rect::new(cx, y, pre_w + 4, lh), pre_text, style, th.text);
                    f.box_(Rect::new(cx, y + lh - 2, pre_w.max(2), 2), th.accent, 0.);
                    // Anchor the candidate bar below the start of the inline preedit.
                    f.ime = Some([cx, y, pre_w.max(1), lh]);
                    if let Some(caret_dx) = pre_caret_dx {
                        f.box_(Rect::new(cx + caret_dx, y + 2, 2, lh - 4), th.accent, 0.);
                    }
                } else if caret_on_row {
                    let cx = x[d.caret() - at];
                    f.ime = Some([cx, y, 1, lh]);
                    if self.blink.elapsed().as_millis() % 1060 < 530 && selection.is_empty() {
                        f.box_(Rect::new(cx, y + 2, 2, lh - 4), th.accent, 0.);
                    }
                }
                f.visible.push(Row {
                    line,
                    start: at,
                    x,
                    y,
                });
                y += lh;
                if !tab.wrap || until == end || until == at {
                    break;
                }
                at = until
            }
        }
        if let Some(last) = f.visible.last() {
            f.max_top = if tab.wrap && last.line + 1 < d.lines() {
                d.lines() - 1
            } else {
                f.max_top
            };
            if !tab.wrap {
                f.max_left = max_left.max(tab.left)
            }
        }
        let mut last_y = None;
        for hit in &self.search.hits {
            let y = r.y
                + ((r.height - 3) as usize * d.body().char_to_line(hit.start) / d.lines()) as i32;
            if Some(y) != last_y {
                f.box_(Rect::new(r.x + r.width - 8, y, 7, 3), th.warning, 1.);
                last_y = Some(y)
            }
        }
        for (vertical, max, value, extent) in [
            (true, f.max_top, top, f.rows),
            (false, f.max_left, tab.left, f.cols),
        ] {
            if max == 0 {
                continue;
            }
            let length = if vertical { r.height } else { r.width - gutter };
            let size = (length as usize * extent / (extent + max))
                .max(24)
                .min(length as usize) as i32;
            let offset = ((length - size) as f64 * value.min(max) as f64 / max as f64) as i32;
            let (track, thumb) = if vertical {
                (
                    Rect::new(r.x + r.width - 9, r.y, 9, r.height),
                    Rect::new(r.x + r.width - 7, r.y + offset, 5, size),
                )
            } else {
                (
                    Rect::new(r.x + gutter, bottom - 9, length, 9),
                    Rect::new(r.x + gutter + offset, bottom - 7, size, 5),
                )
            };
            let mut color = th.text_2;
            color[3] = 95;
            f.box_(thumb, color, 3.);
            f.register(
                if vertical { "vscroll" } else { "hscroll" },
                track,
                A::Scroll(vertical),
            );
            f.tracks.push((track, thumb, vertical))
        }
    }
    pub fn preview(&self, f: &mut Frame, r: Rect) {
        let s = self.scale;
        let th = self.theme;
        let tab = self.tab();
        let d = &tab.doc;
        f.preview = r;
        let pad = if self.width <= super::view::metrics::COMPACT {
            16
        } else {
            32
        };
        let width = r.width - 2 * pad;
        let mut y = r.y
            + if self.width <= super::view::metrics::COMPACT {
                16
            } else {
                26
            };
        for row in tab.top..d.lines() {
            if y >= r.y + r.height {
                break;
            }
            let line: String = d.body().line(row).chars().take(2048).collect();
            let text = line.trim();
            if text.is_empty() {
                y += 9;
                continue;
            }
            let mut size = 13.5 * s;
            let mut color = th.text_2;
            let head = text.starts_with('#');
            let quote = text.starts_with('>');
            let mut left = r.x + pad;
            if head {
                color = th.text;
                size *= if text.starts_with("# ") {
                    1.86
                } else if text.starts_with("## ") {
                    1.28
                } else {
                    1.08
                };
                if row > tab.top {
                    y += 15
                }
            }
            if quote {
                left += 15
            }
            let title = text
                .trim_start_matches(['#', '>'])
                .trim_start()
                .replace("**", "")
                .replace('`', "")
                .replace("- [x] ", "☑  ")
                .replace("- [ ] ", "☐  ");
            let title = if let Some(list) = title.strip_prefix("- ") {
                format!("•  {list}")
            } else {
                title
            };
            let style = if head {
                TextStyle::new(size, size * 1.4, "Inter").weight(WEIGHT_TITLE)
            } else {
                TextStyle::new(size, size * 1.85, "Inter")
            };
            let w = (width - (left - r.x - pad)).max(8);
            let height = (self
                .text
                .layout_at_scale(&title, style, color, w as f32, None, 1.)
                .height()
                .ceil() as i32)
                .min(r.y + r.height - y);
            if height <= 0 {
                break;
            }
            if quote {
                f.box_(Rect::new(left - 15, y, 3, height), th.accent, 0.);
            }
            let node = f.box_(Rect::new(left, y, w, height), [0; 4], 0.);
            node.label = Some(aurora_scene::Label::new(title, style).color(color));
            y += height + if head { 14 } else { 5 };
        }
    }

    fn position(&mut self, x: f64, y: f64, extend: bool) {
        let Some(row) = self
            .frame
            .visible
            .iter()
            .rev()
            .find(|r| r.y <= y as i32)
            .or_else(|| self.frame.visible.first())
        else {
            return;
        };
        let line = row.line;
        self.focus = Focus::Body;
        if x < (self.frame.source.x + self.gutter()) as f64 {
            let doc = &mut self.tab_mut().doc;
            doc.select(doc.start(line)..doc.start(line + 1))
        } else {
            let col = row
                .x
                .windows(2)
                .take_while(|v| x >= f64::from(v[0] + v[1]) / 2.)
                .count();
            let at = row.start + col;
            self.tab_mut().doc.set(at, extend)
        }
    }
    fn drag_to(&mut self, x: f64, y: f64) {
        match self.drag {
            Some(A::Scroll(vertical)) => {
                if let Some((r, thumb, _)) = self.frame.tracks.iter().find(|t| t.2 == vertical) {
                    let (value, len, max) = if vertical {
                        (
                            y - r.y as f64 - thumb.height as f64 / 2.,
                            r.height - thumb.height,
                            self.frame.max_top,
                        )
                    } else {
                        (
                            x - r.x as f64 - thumb.width as f64 / 2.,
                            r.width - thumb.width,
                            self.frame.max_left,
                        )
                    };
                    let at =
                        ((value / len.max(1) as f64).clamp(0., 1.) * max as f64).round() as usize;
                    if vertical {
                        self.tab_mut().wrap_offset = 0;
                        self.tab_mut().top = at
                    } else {
                        self.tab_mut().left = at
                    }
                }
            }
            Some(A::Select) => self.position(x, y, true),
            _ => {}
        }
    }
    fn scroll_rows(&mut self, delta: isize) {
        let tab = self.tab();
        if tab.wrap
            && delta > 0
            && let Some(row) = self.frame.visible.get(delta as usize)
        {
            let (line, offset) = (row.line, row.start - tab.doc.start(row.line));
            if line <= self.frame.max_top || offset > 0 {
                self.tab_mut().top = line;
                self.tab_mut().wrap_offset = offset;
            }
            return;
        }
        if tab.wrap && delta < 0 && tab.wrap_offset > 0 {
            let length = self.frame.visible.first().map_or(1, |r| r.x.len() - 1);
            self.tab_mut().wrap_offset = tab
                .wrap_offset
                .saturating_sub(length * delta.unsigned_abs());
            return;
        }
        let top = tab.top.saturating_add_signed(delta).min(self.frame.max_top);
        self.tab_mut().top = top;
        self.tab_mut().wrap_offset = 0
    }
    pub fn pointer(&mut self, event: PointerInput) {
        let (x, y) = (event.x, event.y);
        let hit = self.frame.hit(x, y);
        match event.kind {
            P::Leave { .. } => {
                self.hover = None;
                self.pressed = None;
            }
            P::Enter { .. } | P::Motion { .. } => {
                self.hover = hit;
                self.drag_to(x, y)
            }
            P::Release { .. } => {
                self.drag = None;
                self.pressed = None;
            }
            P::Axis {
                vertical,
                horizontal,
                ..
            } => {
                let delta = self.scroll.rows(vertical, 3) as isize;
                if let Some(m) = self.menu {
                    self.index = self
                        .index
                        .saturating_add_signed(delta)
                        .min(self.options(m).len().saturating_sub(1))
                } else if matches!(self.modal, Some(Modal::Quick)) {
                    self.index = self
                        .index
                        .saturating_add_signed(delta)
                        .min(self.results().len().saturating_sub(1))
                } else if self.home && self.modal.is_none() {
                    self.home_top =
                        (self.home_top + delta as i32 * 20).clamp(0, self.frame.home_max)
                } else if self.modal.is_some() {
                    // Modal cards own the pointer.
                } else if self.frame.rail.contains(x, y) {
                    self.rail_top = self
                        .rail_top
                        .saturating_add_signed(delta)
                        .min(self.tree.len().saturating_sub(1))
                } else if self.frame.outline.contains(x, y) {
                    self.tab_mut().outline_top = self
                        .tab()
                        .outline_top
                        .saturating_add_signed(delta)
                        .min(self.tab().outline.len().saturating_sub(1))
                } else if matches!(hit, Some(A::Tab(_) | A::Close(_))) && delta != 0 {
                    self.switch(
                        (self.active as isize + delta.signum()).rem_euclid(self.tabs.len() as isize)
                            as usize,
                    )
                } else if self.frame.source.contains(x, y) || self.frame.preview.contains(x, y) {
                    let dx = if event.modifiers.shift {
                        delta
                    } else if horizontal.absolute != 0. || horizontal.discrete != 0 {
                        self.scroll.rows(horizontal, 3) as isize
                    } else {
                        0
                    };
                    if dx != 0 {
                        self.tab_mut().left = self
                            .tab()
                            .left
                            .saturating_add_signed(dx)
                            .min(self.frame.max_left)
                    } else {
                        self.scroll_rows(delta)
                    }
                }
            }
            P::Press { button: 0x110, .. } => {
                self.pressed = event.hit.as_ref().and_then(|h| h.name.clone());
                self.trigger_focus = None;
                self.blink = std::time::Instant::now();
                if self.menu.is_some()
                    && !self.frame.menu.contains(x, y)
                    && !matches!(hit, Some(A::Menu(_)))
                {
                    self.menu = None
                }
                match hit {
                    Some(A::Scroll(v)) => {
                        self.drag = Some(A::Scroll(v));
                        self.drag_to(x, y)
                    }
                    Some(A::Select) => {
                        self.position(x, y, event.modifiers.shift);
                        self.drag = Some(A::Select)
                    }
                    Some(A::Input(field)) => {
                        self.act(A::Input(field));
                        if let Some((r, _)) =
                            self.frame.hits.iter().find(|(_, a)| *a == A::Input(field))
                        {
                            let offset = x - r.x as f64 - 12.;
                            let style = ui(12. * self.scale);
                            if let Some(input) = self.input() {
                                let text = input.text().to_owned();
                                let offset = offset + input.scroll() as f64;
                                let metrics = self.text.measure_input_at_scale(
                                    &text,
                                    style,
                                    self.output_scale,
                                );
                                let col = metrics
                                    .caret_x
                                    .windows(2)
                                    .take_while(|v| offset >= f64::from(v[0] + v[1]) / 2.)
                                    .count();
                                self.input()
                                    .unwrap()
                                    .pointer_press(col, event.modifiers.shift)
                            }
                        }
                    }
                    Some(A::Block) | None => {}
                    Some(a) => self.act(a),
                }
            }
            _ => {}
        }
    }
}
