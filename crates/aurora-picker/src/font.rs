use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    process::Command,
};

use crate::picker_l10n::{self as picker, Key};
use anyhow::{Context, Result, ensure};
use aurora_text::{RasterSurface, TextRenderer, TextStyle, TextWeight, WEIGHT_BODY, WEIGHT_TITLE};
use aurora_ui::{
    flex::{Element, LayoutAlignItems, LayoutJustify, layout_at_scale},
    scene::{CursorHint, IdGen, SceneImage, SceneLabel, SceneNode, TextAlign},
};
use sha2::{Digest, Sha256};

use super::{App, colour};

// desktop-followup.html .font-content, .font-preview, .font-note and .actions.
pub(super) const WIDTH: u32 = 560;
pub(super) const HEIGHT: u32 = 336;
const INSET: i32 = 24;
const PREVIEW_Y: i32 = 90;
const PREVIEW_H: i32 = 136;
const BUTTON_Y: i32 = 278;
const CANCEL_X: i32 = 336;
const INSTALL_X: i32 = 440;
const MAX_BYTES: u64 = 32 * 1024 * 1024;

enum State {
    Ready,
    Installed,
    Invalid,
    Error,
}

pub(super) struct Installer {
    file_name: String,
    font: Option<(TextRenderer, String, Vec<u8>)>,
    state: State,
    focus_cancel: bool,
}

impl Installer {
    pub(super) fn inspect(path: &Path) -> Self {
        let file_name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let font = read_font(path)
            .and_then(|data| {
                let (preview, family) = TextRenderer::preview_font(data.clone())
                    .context("the file does not contain a usable TrueType font")?;
                Ok((preview, family, data))
            })
            .map_err(|error| eprintln!("font installer: {error:#}"))
            .ok();
        let state = if font.is_some() {
            State::Ready
        } else {
            State::Invalid
        };
        Self {
            file_name,
            font,
            state,
            focus_cancel: false,
        }
    }

    pub(super) fn title() -> String {
        picker::t(Key::FontInstaller)
    }

    fn can_install(&self) -> bool {
        matches!(self.state, State::Ready | State::Error)
    }

    pub(super) fn click(&mut self, x: i32, y: i32) -> bool {
        if (BUTTON_Y..BUTTON_Y + super::CONTROL_H).contains(&y) {
            if (CANCEL_X..CANCEL_X + super::BUTTON_W).contains(&x) && self.can_install() {
                return true;
            }
            if (INSTALL_X..INSTALL_X + super::BUTTON_W).contains(&x) {
                return self.activate(false);
            }
        }
        false
    }

    pub(super) fn toggle_focus(&mut self) {
        if self.can_install() {
            self.focus_cancel = !self.focus_cancel;
        }
    }

    pub(super) fn activate(&mut self, keyboard: bool) -> bool {
        if !self.can_install() || (keyboard && self.focus_cancel) {
            return true;
        }
        let result = aurora_common::installed_font_dir()
            .context("no user font directory")
            .and_then(|directory| {
                let (_, _, data) = self.font.as_ref().expect("validated font");
                install_font(data, &directory)?;
                // Fontconfig can discover the new file on its next scan even
                // when an eager cache update fails. The installed file is durable.
                std::thread::spawn(move || {
                    if let Err(error) = Command::new("fc-cache").arg(&directory).status() {
                        eprintln!("font installer: could not update font cache: {error}");
                    }
                });
                Ok(())
            });
        self.state = match result {
            Ok(()) => State::Installed,
            Err(error) => {
                eprintln!("font installer: {error:#}");
                State::Error
            }
        };
        false
    }

    pub(super) fn draw(&mut self, app: &mut App, output_scale: f32) -> SceneNode {
        let theme = app.network_theme;
        let inner_w = WIDTH as i32 - 2 * INSET;
        aurora_text::layout::dump_rect(
            "font.preview",
            aurora_text::layout::Rect::new(
                INSET as f32,
                PREVIEW_Y as f32,
                inner_w as f32,
                PREVIEW_H as f32,
            ),
        );
        let heading = self
            .font
            .as_ref()
            .map(|(_, family, _)| family.clone())
            .unwrap_or_else(|| picker::t(Key::FontInvalid));

        // Specialized drawing: user-supplied uninstalled TTF preview rasterized
        // inside its Flex card viewport via the isolated preview TextRenderer.
        let preview_content = if let Some((preview, family, _)) = self.font.as_mut() {
            let mut specimen = RasterSurface::new_transparent(inner_w, PREVIEW_H);
            let sample_width = (inner_w - 32) as f32;
            preview.draw(
                &mut specimen,
                "Aurora  Aa  0123",
                16,
                28,
                sample_width,
                36.0,
                44.0,
                family,
                TextWeight::NORMAL,
                colour(theme.text),
            );
            preview.draw(
                &mut specimen,
                "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
                16,
                84,
                sample_width,
                18.0,
                24.0,
                family,
                TextWeight::NORMAL,
                colour(theme.text),
            );
            let img = SceneImage::Rgba {
                width: inner_w as u32,
                height: PREVIEW_H as u32,
                pixels: specimen.into_pixels().into(),
            };
            Element::image(img).size(inner_w as f32, PREVIEW_H as f32)
        } else {
            Element::row()
                .w_full()
                .h_full()
                .px(16.0)
                .align_items(LayoutAlignItems::CENTER)
                .child(
                    Element::text(
                        picker::t(Key::FontInvalidPreview),
                        TextStyle::new(13.0, 18.0, "Inter"),
                    )
                    .text_color(theme.text_2)
                    .single_line(),
                )
        };

        let preview_card = Element::box_()
            .name("font.preview")
            .w_full()
            .h(PREVIEW_H as f32)
            .radius(10.0)
            .bg(theme.card())
            .border(theme.glass_border, 1.0)
            .clip()
            .child(preview_content);

        let note = picker::t(match self.state {
            State::Ready => Key::FontReady,
            State::Installed => Key::FontInstalled,
            State::Invalid => Key::FontChooseValid,
            State::Error => Key::FontWriteFailed,
        });
        let ink = if matches!(self.state, State::Invalid | State::Error) {
            theme.danger
        } else {
            theme.text_2
        };

        let btn_style = TextStyle::new(12.0, 18.0, "Inter").weight(aurora_text::WEIGHT_LABEL);
        let mk_btn = |name: &str, label: String, primary: bool, focused: bool| {
            let mut el = Element::row()
                .name(name)
                .size(super::BUTTON_W as f32, super::CONTROL_H as f32)
                .radius(8.0)
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .bg(if primary { theme.accent } else { theme.card() })
                .interactive()
                .cursor(CursorHint::Pointer)
                .child(
                    Element::label(
                        SceneLabel::new(label, btn_style)
                            .color(if primary { theme.on_accent } else { theme.text })
                            .align(TextAlign::Center)
                            .single_line()
                            .vertical_center(),
                    )
                    .h_full(),
                );
            if focused {
                el = el.border(theme.accent, 1.5);
            } else if !primary {
                el = el.border(theme.glass_border, 1.0);
            }
            el
        };

        let actions = if self.can_install() {
            Element::row()
                .w_full()
                .justify_content(LayoutJustify::END)
                .gap(8.0)
                .child(mk_btn(
                    "font.cancel",
                    aurora_i18n::common::files_cancel(),
                    false,
                    self.focus_cancel,
                ))
                .child(mk_btn(
                    "font.install",
                    picker::t(Key::FontInstall),
                    true,
                    false,
                ))
        } else {
            Element::row()
                .w_full()
                .justify_content(LayoutJustify::END)
                .child(mk_btn(
                    "font.close",
                    picker::t(Key::FontClose),
                    false,
                    false,
                ))
        };

        let root = Element::column()
            .size(WIDTH as f32, HEIGHT as f32)
            .bg(theme.surface)
            .p(INSET as f32)
            .child(
                Element::text(
                    heading,
                    TextStyle::new(20.0, 26.0, "Inter").weight(WEIGHT_TITLE),
                )
                .h(26.0)
                .text_color(theme.text)
                .single_line(),
            )
            .child(
                Element::text(
                    format!("{} · TrueType", self.file_name),
                    TextStyle::new(12.0, 18.0, "Inter").weight(WEIGHT_BODY),
                )
                .h(18.0)
                .margin(6.0, 0.0, 16.0, 0.0)
                .text_color(theme.text_2)
                .single_line(),
            )
            .child(preview_card)
            .child(
                Element::text(note, TextStyle::new(12.0, 18.0, "Inter"))
                    .h(18.0)
                    .margin(16.0, 0.0, 0.0, 0.0)
                    .text_color(ink)
                    .single_line(),
            )
            .child(Element::spacer())
            .child(actions);

        layout_at_scale(
            root,
            WIDTH as i32,
            HEIGHT as i32,
            Some(&app.text),
            &mut IdGen::new(1),
            output_scale,
        )
        .root
    }
}

fn read_font(path: &Path) -> Result<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .context("opening selected font")?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= MAX_BYTES,
        "invalid font file size or type"
    );
    let mut data = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 <= MAX_BYTES && data.starts_with(&[0, 1, 0, 0]),
        "invalid TrueType header"
    );
    Ok(data)
}

fn install_font(data: &[u8], directory: &Path) -> Result<()> {
    fs::create_dir_all(directory).context("creating the user font directory")?;
    // A content-derived name makes repeat and concurrent installations
    // idempotent and keeps different families with the same filename apart.
    let target = directory.join(format!("{:x}.ttf", Sha256::digest(data)));
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    temporary.write_all(data)?;
    temporary.as_file().sync_all()?;
    match temporary.persist_noclobber(&target) {
        Ok(_) => Ok(()),
        Err(error)
            if error.error.kind() == ErrorKind::AlreadyExists
                && read_font(&target).is_ok_and(|installed| installed == data) =>
        {
            Ok(())
        }
        Err(error) => Err(error.error).context("installing the font"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installing_the_same_bytes_twice_keeps_one_font() {
        let directory = tempfile::tempdir().unwrap();
        let data = &[0, 1, 0, 0, 4];
        install_font(data, directory.path()).unwrap();
        install_font(data, directory.path()).unwrap();
        let files: Vec<_> = fs::read_dir(directory.path()).unwrap().collect();
        assert_eq!(files.len(), 1);
        assert_eq!(fs::read(files[0].as_ref().unwrap().path()).unwrap(), data);
    }
}
