use super::*;

pub(super) struct Press {
    start: (i32, i32),
    pub serial: u32,
    pub at: (i32, i32),
    pub item: Option<usize>,
    old: BTreeSet<usize>,
    extra: bool,
    pub moved: bool,
}
impl Press {
    pub fn delta(&self) -> (i32, i32) {
        (self.at.0 - self.start.0, self.at.1 - self.start.1)
    }
    pub fn area(&self) -> Rect {
        let ((x, y), (a, b)) = (self.start, self.at);
        Rect::new(x.min(a), y.min(b), x.max(a), y.max(b))
    }
}

impl Desktop {
    pub(super) fn hit(&self, (x, y): (i32, i32)) -> Option<usize> {
        self.cells.keys().rev().find_map(|&i| {
            let r = self.rect(i);
            (x >= r.left && x < r.right && y >= r.top && y < r.bottom).then_some(i)
        })
    }
    pub(crate) fn cancel(&mut self) {
        self.touch_id = None;
        self.outside = false;
        if let Some(p) = self.press.take() {
            self.selected = p.old;
        }
        self.clicked = None;
        self.dirty = true;
    }
    pub(super) fn motion(&mut self, at: (i32, i32)) {
        let hovered = self.hit(at);
        if self.hover != hovered {
            self.hover = hovered;
            self.dirty = true;
        }
        let Some(p) = self.press.as_mut() else {
            return;
        };
        p.at = at;
        let (dx, dy) = p.delta();
        if !p.moved && (dx as f64).hypot(dy as f64) < 4. {
            return;
        }
        p.moved = true;
        self.clicked = None;
        self.dirty = true;
        if p.item.is_none() {
            let area = p.area();
            self.selected.clear();
            if p.extra {
                self.selected.clone_from(&p.old);
            }
            for &i in self.cells.keys() {
                let r = self.rect(i);
                if r.left < area.right
                    && r.right > area.left
                    && r.top < area.bottom
                    && r.bottom > area.top
                {
                    self.selected.insert(i);
                }
            }
        }
    }
    pub(crate) fn pointer(
        &mut self,
        event: &PointerEvent,
        modifiers: Modifiers,
    ) -> Option<PathBuf> {
        let at = (
            event.position.0.floor() as i32,
            event.position.1.floor() as i32,
        );
        match event.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => self.motion(at),
            PointerEventKind::Leave { .. } => {
                self.dirty |= self.hover.take().is_some();
                if self.press.is_some() {
                    self.cancel();
                }
            }
            PointerEventKind::Press {
                button: 0x110,
                serial,
                ..
            } => {
                let item = self.hit(at);
                let extra = modifiers.ctrl || modifiers.shift;
                self.press = Some(Press {
                    serial,
                    start: at,
                    at,
                    item,
                    old: self.selected.clone(),
                    extra,
                    moved: false,
                });
                self.focus = None;
                if let Some(i) = item {
                    if extra {
                        if !self.selected.insert(i) {
                            self.selected.remove(&i);
                        }
                    } else if !self.selected.contains(&i) {
                        self.selected = BTreeSet::from([i]);
                    }
                } else if !extra {
                    self.selected.clear();
                }
                self.dirty = true;
            }
            PointerEventKind::Release {
                button: 0x110,
                time,
                ..
            } => {
                self.motion(at);
                let p = self.press.take()?;
                self.dirty = true;
                let last = self.clicked.take();
                let i = p.item?;
                if p.moved {
                    if self.selected.contains(&i) && self.layout.free {
                        let (mut dx, mut dy) = p.delta();
                        let [left, top, right, bottom] = self.grid.bounds;
                        for &idx in &self.selected {
                            let r = self.rect(idx);
                            dx = dx.clamp(left - r.left, right - r.right);
                            dy = dy.clamp(top - r.top, bottom - r.bottom);
                        }
                        for &idx in &self.selected {
                            let cell = self.cells[&idx];
                            let r = self.rect(idx);
                            let base = self.grid.slots[&cell];
                            let key = &self.files[idx].key;
                            self.layout.cells.insert(key.clone(), cell);
                            self.layout.offsets.insert(
                                key.clone(),
                                [r.left + dx - base.left, r.top + dy - base.top],
                            );
                        }
                        self.persist();
                        self.hover = self.hit(at);
                    } else if self.selected.contains(&i)
                        && let Some(dest) =
                            self.grid
                                .destination(&self.cells, &self.selected, i, p.delta())
                    {
                        for (idx, cell) in dest {
                            self.layout.cells.insert(self.files[idx].key.clone(), cell);
                        }
                        self.cells = self.grid.assign(&self.files, &self.layout);
                        self.persist();
                        self.hover = self.hit(at);
                    }
                } else if !p.extra && self.hit(at) == Some(i) {
                    self.selected = BTreeSet::from([i]);
                    if last.is_some_and(|(idx, t)| idx == i && time.wrapping_sub(t) <= 400) {
                        return Some(self.files[i].item.path.clone());
                    }
                    self.clicked = Some((i, time));
                }
            }
            _ => (),
        }
        None
    }

    pub(crate) fn key(&mut self, sym: Keysym, modifiers: Modifiers) -> Vec<PathBuf> {
        self.dirty = true;
        if sym == Keysym::Escape {
            if self.press.is_some() {
                self.cancel();
            } else {
                self.selected.clear();
                self.focus = None;
            }
        } else if self.press.is_none() {
            match sym {
                Keysym::a | Keysym::A if modifiers.ctrl => {
                    self.selected = self.cells.keys().copied().collect()
                }
                Keysym::Return | Keysym::KP_Enter => {
                    return self
                        .selected
                        .iter()
                        .map(|&i| self.files[i].item.path.clone())
                        .collect();
                }
                Keysym::Up | Keysym::Down | Keysym::Right | Keysym::Left => {
                    let start = self.focus.or_else(|| self.selected.first().copied());
                    let horizontal = if self.layout.align_left { 1 } else { -1 };
                    let (dx, dy) = match sym {
                        Keysym::Up => (0, -1),
                        Keysym::Down => (0, 1),
                        Keysym::Left => (-horizontal, 0),
                        _ => (horizontal, 0),
                    };
                    let next = if let Some(cell) = start.and_then(|i| self.cells.get(&i)) {
                        let target = [
                            cell[0].saturating_add_signed(dx),
                            cell[1].saturating_add_signed(dy),
                        ];
                        self.cells
                            .iter()
                            .find_map(|(&i, c)| (*c == target).then_some(i))
                    } else {
                        self.cells.keys().next().copied()
                    };
                    if let Some(i) = next {
                        self.focus = Some(i);
                        if !modifiers.shift {
                            self.selected.clear();
                        }
                        self.selected.insert(i);
                    }
                }
                _ => (),
            }
        }
        Vec::new()
    }
}
