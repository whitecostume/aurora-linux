//! Open, Save As and Find prompt input and rendering.

use super::view::{FIND_HEIGHT, PADDING, RAIL, TOOLBAR};
use super::{App, KeyInput, Keysym, Path, PathBuf, SceneNode, TextSize, editor, env};
use aurora_text::{
    RasterSurface, TextColor, TextInput, TextStyle, WEIGHT_BODY, WEIGHT_TITLE, draw_text_input,
};

/// What the path prompt is for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PromptKind {
    Open,
    SaveAs,
    Find,
}

pub(super) struct Prompt {
    pub(super) kind: PromptKind,
    pub(super) input: TextInput,
}

impl App {
    pub(super) fn prompt_key(&mut self, event: &KeyInput) {
        let Some(prompt) = self.prompt.as_mut() else {
            return;
        };
        let shift = event.modifiers.shift;
        let ctrl = event.modifiers.ctrl;
        match event.keysym {
            Keysym::Escape => {
                self.prompt = None;
            }
            Keysym::Return | Keysym::KP_Enter => self.submit_prompt(),
            Keysym::BackSpace => {
                prompt.input.backspace();
            }
            Keysym::Left => {
                prompt.input.move_caret(aurora_text::Movement::Left, shift);
            }
            Keysym::Right => {
                prompt.input.move_caret(aurora_text::Movement::Right, shift);
            }
            Keysym::a if ctrl => {
                prompt.input.select_all();
            }
            _ => {
                if let Some(text) = event.utf8.as_deref()
                    && !text.is_empty()
                    && text.chars().all(|character| !character.is_control())
                {
                    prompt.input.insert_str(text);
                }
            }
        }
    }

    pub(super) fn open_prompt(&mut self, kind: PromptKind, initial: &str) {
        let mut input = TextInput::new().with_max_chars(4096);
        input.set_text(initial);
        self.prompt = Some(Prompt { kind, input });
        self.needs_redraw = true;
    }

    /// Submit the current prompt.
    pub(super) fn submit_prompt(&mut self) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        let value = prompt.input.text().to_string();
        match prompt.kind {
            PromptKind::Open => {
                let path = expand_path(&value, &self.default_directory());
                if let Err(err) = self.open_file(&path) {
                    eprintln!("open failed: {err}");
                }
            }
            PromptKind::SaveAs => {
                let path = expand_path(&value, &self.default_directory());
                self.save_as(&path);
            }
            PromptKind::Find => self.find(value),
        }
        self.needs_redraw = true;
    }

    /// The find bar's input field plus its label.
    pub(super) fn draw_prompt(
        &mut self,
        mut canvas: RasterSurface,
        width: i32,
        y: i32,
        label: &str,
        feedback: &mut aurora_ui::Feedback,
    ) -> SceneNode {
        let height = self.height.max(1) as i32;
        let palette = self.palette;
        if self.text_size != TextSize::Normal {
            let field_height = self.chrome_px(26);
            let find_height = self.chrome_px(FIND_HEIGHT);
            let field_y = y + (find_height - field_height) / 2;
            let field_x = RAIL + PADDING;
            let label_style = self.chrome_style(10.0, 14.0, "Inter");
            let label_width = (self.text.measure_styled(label, label_style).ceil() as i32 + 2)
                .min((width - field_x).max(1) / 3);
            let label_x = width - PADDING - label_width;
            let field = aurora_text::InputRect::new(
                field_x,
                field_y,
                (label_x - 12 - field_x).max(1),
                field_height,
            );
            let mut style = input_style(palette.accent, palette.text, palette.secondary);
            style.font_size = 11.0 * self.text_size.factor();
            style.line_height = 16.0 * self.text_size.factor();
            style.radius = 7.0;
            style.padding = 8.0;
            let Some(prompt) = &mut self.prompt else {
                return self.commit(canvas, width, height, feedback);
            };
            let caret = draw_text_input(
                &mut canvas,
                &mut self.text,
                &mut prompt.input,
                field,
                &style,
                true,
                &editor::t(editor::Key::SearchPlaceholder),
            );
            for pad in [3, 4] {
                canvas.stroke_rounded_rect(
                    (field.x - pad) as f32,
                    (field.y - pad) as f32,
                    (field.width + 2 * pad) as f32,
                    (field.height + 2 * pad) as f32,
                    (6 + pad) as f32,
                    palette.accent,
                );
            }
            self.text.draw_styled(
                &mut canvas,
                label,
                label_x,
                y + (find_height - label_style.line_height.ceil() as i32) / 2,
                label_width.max(1) as f32,
                label_style,
                palette.secondary,
            );
            self.ime_cursor(caret, field_y, field_height);
            return self.commit(canvas, width, height, feedback);
        }
        let label_x = PADDING;
        // The label's container follows the translation ("Aucune
        // correspondance" is three times "查找") instead of clipping it or
        // wrapping the 40 px find bar; the input keeps the remaining width.
        let label_style = TextStyle::new(9.5, 14.0, "Inter").weight(WEIGHT_BODY);
        let label_width = self.text.measure_styled(label, label_style).ceil() as i32;
        self.text.draw_styled(
            &mut canvas,
            label,
            label_x,
            y + 12,
            (label_width + 4) as f32,
            label_style,
            palette.secondary,
        );
        let style = input_style(palette.accent, palette.text, palette.secondary);
        let field_x = (label_x + label_width + 12).max(96);
        let field_width = (width - field_x - PADDING).max(40);
        let Some(prompt) = self.prompt.as_mut() else {
            return self.commit(canvas, width, height, feedback);
        };
        let caret = draw_text_input(
            &mut canvas,
            &mut self.text,
            &mut prompt.input,
            aurora_text::InputRect::new(field_x, y + 6, field_width, 28),
            &style,
            true,
            &editor::t(editor::Key::SearchPlaceholder),
        );
        self.ime_cursor(caret, y + 6, 28);
        self.commit(canvas, width, height, feedback)
    }

    pub(super) fn draw_path_prompt(&mut self, canvas: &mut RasterSurface, width: i32, height: i32) {
        // prototype.html .app-size-card uses scaled field and text metrics.
        let palette = self.palette;
        let large = self.text_size != TextSize::Normal;
        let scale = self.text_size.factor();
        let field_offset = if large {
            16 + self.chrome_px(18) + 12
        } else {
            52
        };
        let field_height = self.chrome_px(34);
        let hint_offset = if large {
            field_offset + field_height + 12
        } else {
            100
        };
        let hint_style = self.chrome_style(9.5, 13.0, "Inter").weight(WEIGHT_BODY);
        let title_style = self.chrome_style(13.0, 18.0, "Inter").weight(WEIGHT_TITLE);
        let toolbar = self.chrome_px(TOOLBAR);
        canvas.fill_rect(
            0,
            toolbar,
            width,
            height - toolbar,
            TextColor::rgba(0, 0, 0, 140),
        );
        let card_width = (width - 120).clamp(320, if large { 520 } else { 620 });
        let card_height = if large {
            hint_offset + self.chrome_px(14) + 16
        } else {
            150
        };
        let x = (width - card_width) / 2;
        let y = (height - card_height) / 2;
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            card_width as f32,
            card_height as f32,
            14.0,
            palette.card,
        );
        let Some(prompt) = self.prompt.as_mut() else {
            return;
        };
        let title = editor::t(match prompt.kind {
            PromptKind::Open => editor::Key::OpenFile,
            PromptKind::SaveAs => editor::Key::SaveAs,
            PromptKind::Find => editor::Key::Find,
        });
        self.text.draw_styled(
            canvas,
            &title,
            x + 20,
            y + 18,
            (card_width - 40) as f32,
            title_style,
            palette.text,
        );
        let mut style = input_style(palette.accent, palette.text, palette.secondary);
        style.font_size *= scale;
        style.line_height *= scale;
        let field =
            aurora_text::InputRect::new(x + 20, y + field_offset, card_width - 40, field_height);
        let caret = draw_text_input(
            canvas,
            &mut self.text,
            &mut prompt.input,
            field,
            &style,
            true,
            &editor::t(editor::Key::PathPlaceholder),
        );
        self.ime_cursor(caret, field.y, field.height);
        if large {
            for margin in [3, 4] {
                canvas.stroke_rounded_rect(
                    (field.x - margin) as f32,
                    (field.y - margin) as f32,
                    (field.width + 2 * margin) as f32,
                    (field.height + 2 * margin) as f32,
                    (9 + margin) as f32,
                    palette.accent,
                );
            }
            if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                eprintln!("editor-path-prompt field_height={field_height}");
            }
        }
        let hint = editor::t(editor::Key::ConfirmHint);
        self.text.draw_styled(
            canvas,
            &hint,
            x + 20,
            y + hint_offset,
            (card_width - 40) as f32,
            hint_style,
            palette.secondary,
        );
    }
}

fn input_style(
    accent: TextColor,
    text: TextColor,
    secondary: TextColor,
) -> aurora_text::InputStyle<'static> {
    aurora_text::InputStyle {
        font_size: 13.0,
        line_height: 18.0,
        family: "Inter",
        text,
        placeholder: secondary,
        background: TextColor::rgba(255, 255, 255, 14),
        border: TextColor::rgba(255, 255, 255, 26),
        accent,
        radius: 9.0,
        padding: 12.0,
    }
}

/// Expand `~` and resolve a relative path against `base`.
fn expand_path(value: &str, base: &Path) -> PathBuf {
    let value = value.trim();
    if let Some(rest) = value.strip_prefix("~/")
        && let Some(home) = env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    let path = PathBuf::from(value);
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}
