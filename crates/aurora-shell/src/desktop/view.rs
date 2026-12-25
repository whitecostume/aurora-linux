use super::*;
use aurora_scene::Label;
use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};

pub(super) fn anchored(rect: Rect) -> E {
    E::column()
        .absolute()
        .inset(Some(rect.top as f32), None, None, Some(rect.left as f32))
        .size(rect.width() as f32, rect.height() as f32)
}

pub(super) fn art_image(image: &Image, photo: bool) -> E {
    if photo {
        // desktop-v2.css .desk-art.photo img includes a 3px white mat.
        E::image(image.clone())
            .size(54., 42.)
            .radius(5.)
            .border([255; 4], 3.)
    } else {
        E::image(image.clone()).size(56., 56.)
    }
}

impl Desktop {
    pub(super) fn draw(
        &mut self,
        settings: &Settings,
        fonts: &aurora_text::TextRenderer,
        icons: &[(&str, Option<Image>)],
    ) -> Result<()> {
        let (w, h) = self.size;
        let theme = Theme::from(settings);
        let scale = settings.text_size.factor();
        if std::mem::take(&mut self.reflow) {
            self.cancel();
            self.grid = Grid::new(self.size, settings, self.layout.align_left);
            self.cells = self.grid.assign(&self.files, &self.layout);
            self.selected.retain(|i| self.cells.contains_key(i));
            self.focus = self.focus.filter(|i| self.cells.contains_key(i));
            for &i in self.cells.keys() {
                let file = &self.files[i];
                if file.regular && file.icon() == "photos" && !self.thumbs.contains_key(&i) {
                    let _ = self.requests.send(Preview {
                        generation: self.generation,
                        index: i,
                        path: file.item.path.clone(),
                    });
                }
            }
        }
        let debug = cfg!(debug_assertions) && env::var_os("AURORA_LAYOUT_DUMP").is_some();
        let mut root = E::box_().size(w as f32, h as f32).clip();
        let drag = self.press.as_ref().filter(|p| p.moved && !self.outside);
        if let Some(at) = self.drop_at
            && let Some(cell) = self.grid.nearest_vacant(at, self.cells.values().copied())
        {
            let mut tint = theme.accent;
            tint[3] = 43;
            let slot = anchored(self.grid.slots[&cell])
                .radius(14.)
                .dashed_border(theme.accent, 2.);
            root = root.child(if settings.opaque_panels() {
                slot
            } else {
                slot.bg(tint)
            });
        }
        if let Some(p) = drag
            && let Some(i) = p.item
            && self.selected.contains(&i)
            && !self.layout.free
            && let Some(dest) = self
                .grid
                .destination(&self.cells, &self.selected, i, p.delta())
        {
            let mut tint = theme.accent;
            tint[3] = 43;
            let mut slot = anchored(self.grid.slots[&dest[&i]])
                .radius(14.)
                .dashed_border(theme.accent, 2.);
            if !settings.opaque_panels() {
                slot = slot.bg(tint);
            }
            root = root.child(slot);
        }
        for &i in self.cells.keys() {
            let file = &self.files[i];
            let r = self.rect(i);
            let selected = self.selected.contains(&i);
            // desktop-v2.css .desk-file, .desk-art and .desk-caption.
            let mut tile = anchored(r)
                .align_items(LayoutAlignItems::CENTER)
                .padding(4., 0., 0., 0.)
                .gap(4.)
                .interactive()
                .name(format!("desktop.{i}"));
            if let Some(p) = drag
                && p.item.is_some()
                && selected
            {
                let (dx, dy) = p.delta();
                tile = tile.translate(dx as f32, dy as f32);
            }
            let mut art = E::row()
                .size(64., 64.)
                .radius(14.)
                .flex_shrink(0.)
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER);
            if selected {
                let mut tint = theme.accent;
                tint[3] = 71;
                art = if settings.opaque_panels() {
                    art.bg(theme.surface).border(theme.accent, 2.)
                } else {
                    art.bg(tint).border([255, 255, 255, 117], 1.)
                };
            } else if self.hover == Some(i) {
                art = art.bg([255, 255, 255, 32]).border([255, 255, 255, 40], 1.);
            }
            if self.focused && self.focus == Some(i) {
                art = art.border(theme.focus, 2.);
            }
            let icon = file.icon();
            let fallback = icons
                .iter()
                .find(|(key, _)| *key == icon)
                .and_then(|(_, img)| img.as_ref());
            if let Some(image) = self.thumbs.get(&i).or(fallback) {
                let mut img = art_image(image, self.thumbs.contains_key(&i));
                if !settings.reduce_motion
                    && self
                        .press
                        .as_ref()
                        .is_some_and(|p| !p.moved && p.item == Some(i))
                {
                    img = img.scale(0.94);
                }
                art = art.child(img);
            }
            let mut style = TextStyle::new(12. * scale, 16. * scale, "Inter").weight(WEIGHT_LABEL);
            // Center each line independently within the measured caption.
            style.center_lines = true;
            if !selected {
                style.shadows = &[(1., 3., 255), (0., 5., 153)];
            }
            let label = Label::new(&file.item.name, style)
                .max_lines(2)
                .color(if selected { theme.on_accent } else { [255; 4] });
            let mut caption = E::column()
                .px(5.)
                .py(2.)
                .max_w(r.width() as f32)
                .radius(5.)
                .child(E::label(label).max_w((r.width() - 10) as f32));
            if selected {
                caption = caption.bg(theme.accent);
            }
            if self.popup.as_ref().is_some_and(|p| p.editing(i)) {
                root = root.child(tile.child(art));
            } else {
                root = root.child(tile.child(art).child(caption));
            }
        }
        if let Some(p) = drag
            && p.item.is_none()
        {
            let mut tint = theme.accent;
            tint[3] = 43;
            let area = anchored(p.area()).radius(9.);
            root = root.child(if settings.opaque_panels() {
                area.border(theme.accent, 2.)
            } else {
                area.border(theme.accent, 1.).bg(tint)
            });
        }
        let layout = layout_to_scene(root, w, h, Some(fonts));
        let report = self.scene.present_node(
            self.layer.wl_surface(),
            &layout.root,
            &theme,
            Some(fonts),
            w,
            h,
        )?;
        if debug && report.presented {
            eprintln!(
                "desktop-layout size={w}x{h} scale={} files={} visible={} selected={} rows={} damage={:?} backend={:?}",
                report.scale_120,
                self.files.len(),
                self.cells.len(),
                self.selected.len(),
                self.grid.order.iter().filter(|c| c[0] == 0).count(),
                report.damage_rects,
                self.scene.active_backend()
            );
            for &i in self.cells.keys() {
                if let Some(r) = layout.rect(&format!("desktop.{i}")) {
                    eprintln!(
                        "desktop-tile i={i} x={} y={} w={} h={}",
                        r.left,
                        r.top,
                        r.width(),
                        r.height()
                    );
                }
            }
        }
        self.dirty = false;
        Ok(())
    }
}
