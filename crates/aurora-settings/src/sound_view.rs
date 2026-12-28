//! Redesigned "Sound" settings page (UF41), composed with `aurora_ui::flex`
//! (`taffy`) and pure GPU `aurora_scene::Node` trees.
//!
//! Geometry and tokens follow `Aurora_Design/aurora-studio/settings.html`
//! selectors `.card`, `.card-h`, `.li`, `.row`, `.slider`, `.switch`, `.seg`,
//! `.badge`, `.button`, and `.empty`.

use aurora_audio::{AppStream, AudioDevice};
use aurora_common::{
    ipc::SoundEvent,
    settings::{SoundSettings, SoundTheme, TextSize},
    theme::Theme,
};
use aurora_scene::{CursorHint, Node as SceneNode, Rect as SceneRect, Semantics};
use aurora_text::{
    TextRenderer, TextStyle, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_MEDIUM, WEIGHT_TITLE,
};
use aurora_ui::{
    flex::{Element, LayoutAlignItems, LayoutJustify, layout_at_scale},
    scene::IdGen,
};

use crate::{
    Action,
    layout::Rect,
    sound::{Control, SoundCard},
    tr,
};

pub(crate) struct SoundData<'a> {
    pub sink: Option<&'a (String, u8, bool)>,
    pub sinks: &'a [AudioDevice],
    pub sources: &'a [AudioDevice],
    pub streams: &'a [AppStream],
    pub active_mic_apps: &'a [String],
    pub cards: &'a [SoundCard],
    pub sound_settings: &'a SoundSettings,
    pub compact: bool,
    pub text_size: TextSize,
    pub output_scale: f32,
}

pub(crate) struct SoundLayout {
    pub node: SceneNode,
    pub controls: Vec<(Rect, Action)>,
    pub height: i32,
    pub dump_rects: Vec<(String, SceneRect)>,
}

fn s(px: f32, factor: f32) -> f32 {
    (px * factor).round()
}

fn text_style(size: f32, line: f32, factor: f32) -> TextStyle {
    TextStyle::new(size * factor, line * factor, "Inter").weight(WEIGHT_BODY)
}

fn tint(rgb: [u8; 3], alpha: u8) -> [u8; 4] {
    [rgb[0], rgb[1], rgb[2], alpha]
}

fn card_box(theme: &Theme, f: f32) -> Element {
    Element::column()
        .w_full()
        .py(s(14.0, f))
        .px(s(16.0, f))
        .gap(s(6.0, f))
        .radius(10.0)
        .bg(theme.card())
        .border(theme.hairline, 1.0)
}

fn card_header(title: String, note: impl Into<String>, theme: &Theme, f: f32) -> Element {
    let note = note.into();
    let mut row = Element::row()
        .w_full()
        .py(s(2.0, f))
        .gap(s(8.0, f))
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::SPACE_BETWEEN)
        .child(
            Element::text(title, text_style(11.0, 15.0, f).weight(WEIGHT_TITLE))
                .text_color(theme.text)
                .single_line(),
        );
    if !note.is_empty() {
        row = row.child(
            Element::text(note, text_style(8.5, 12.0, f))
                .text_color(theme.text_3)
                .single_line(),
        );
    }
    row
}

fn divider(theme: &Theme) -> Element {
    Element::box_().w_full().h(1.0).bg(theme.hairline)
}

fn pill_badge(text: String, bg: [u8; 4], fg: [u8; 4], f: f32) -> Element {
    Element::row()
        .h(s(22.0, f))
        .px(s(8.0, f))
        .radius(6.0)
        .bg(bg)
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::CENTER)
        .flex_shrink(0.0)
        .child(
            Element::text(text, text_style(8.0, 11.0, f).weight(WEIGHT_MEDIUM))
                .text_color(fg)
                .single_line(),
        )
}

fn action_button(
    name: &str,
    label: String,
    primary: bool,
    active: bool,
    theme: &Theme,
    f: f32,
) -> Element {
    let (bg, fg, border) = if primary {
        (theme.accent, theme.on_accent, theme.accent)
    } else if active {
        (
            tint(
                [theme.accent[0], theme.accent[1], theme.accent[2]],
                if theme.dark { 46 } else { 32 },
            ),
            theme.accent,
            tint([theme.accent[0], theme.accent[1], theme.accent[2]], 110),
        )
    } else {
        (theme.card(), theme.text, theme.hairline)
    };
    let mut btn = Element::row()
        .name(name)
        .h(s(26.0, f))
        .px(s(10.0, f))
        .radius(6.0)
        .bg(bg)
        .border(border, 1.0)
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::CENTER)
        .flex_shrink(0.0)
        .child(
            Element::text(label.clone(), text_style(8.5, 12.0, f).weight(WEIGHT_LABEL))
                .text_color(fg)
                .single_line(),
        );
    btn.interactive = true;
    btn.cursor = CursorHint::Pointer;
    btn.semantics = Some(Semantics::new("button", label));
    btn
}

fn toggle_switch(name: &str, on: bool, enabled: bool, theme: &Theme, f: f32) -> Element {
    let w = s(36.0, f);
    let h = s(20.0, f);
    let knob = s(14.0, f);
    let pad = s(3.0, f);
    let bg = if !enabled {
        theme.hairline
    } else if on {
        theme.accent
    } else {
        theme.card()
    };
    let mut sw = Element::row()
        .name(name)
        .size(w, h)
        .px(pad)
        .radius(h * 0.5)
        .bg(bg)
        .border(
            if on && enabled {
                theme.accent
            } else {
                theme.hairline
            },
            1.0,
        )
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(if on {
            LayoutJustify::END
        } else {
            LayoutJustify::START
        })
        .flex_shrink(0.0)
        .child(Element::box_().size(knob, knob).radius(knob * 0.5).bg([
            255,
            255,
            255,
            if enabled { 255 } else { 140 },
        ]));
    sw.interactive = enabled;
    sw.cursor = if enabled {
        CursorHint::Pointer
    } else {
        CursorHint::Default
    };
    sw.semantics = Some(Semantics::new("switch", name));
    sw
}

fn slider_control(
    name: &str,
    percent: u8,
    muted: bool,
    width: f32,
    theme: &Theme,
    f: f32,
) -> Element {
    let pct = percent.min(100);
    let track_h = s(4.0, f).max(4.0);
    let thumb = s(12.0, f);
    let hit_h = s(24.0, f);
    let usable = (width - thumb).max(0.0);
    let fill_w = (usable * f32::from(pct) / 100.0).round();
    let rest_w = (usable - fill_w).max(0.0);
    let accent = if muted { theme.text_3 } else { theme.accent };
    let thumb_border = if theme.dark {
        [0, 0, 0, 80]
    } else {
        [0, 0, 0, 48]
    };

    let mut track_wrap = Element::row()
        .name(name)
        .size(width, hit_h)
        .align_items(LayoutAlignItems::CENTER)
        .flex_shrink(0.0)
        .child(
            Element::box_()
                .size(fill_w, track_h)
                .radius(track_h * 0.5)
                .bg(accent)
                .flex_shrink(0.0),
        )
        .child(
            Element::box_()
                .size(thumb, thumb)
                .radius(thumb * 0.5)
                .bg([255, 255, 255, 255])
                .border(thumb_border, 1.0)
                .flex_shrink(0.0),
        )
        .child(
            Element::box_()
                .size(rest_w, track_h)
                .radius(track_h * 0.5)
                .bg(theme.hairline)
                .flex_shrink(0.0),
        );
    track_wrap.interactive = true;
    track_wrap.cursor = CursorHint::Pointer;
    track_wrap.semantics = Some(Semantics::new("slider", name));

    let readout = if muted {
        tr::t(tr::Key::SoundMute)
    } else {
        format!("{pct}%")
    };

    Element::row()
        .gap(s(8.0, f))
        .align_items(LayoutAlignItems::CENTER)
        .flex_shrink(0.0)
        .child(track_wrap)
        .child(
            Element::text(readout, text_style(8.5, 12.0, f).tabular(true))
                .text_color(theme.text_2)
                .w(s(40.0, f))
                .single_line(),
        )
}

fn label_stack(title: String, detail: String, theme: &Theme, f: f32) -> Element {
    let mut col = Element::column().flex_1().min_w(0.0).gap(s(2.0, f)).child(
        Element::text(title, text_style(9.5, 13.0, f).weight(WEIGHT_LABEL))
            .text_color(theme.text)
            .single_line(),
    );
    if !detail.is_empty() {
        col = col.child(
            Element::text(detail, text_style(8.5, 12.0, f))
                .text_color(theme.text_2)
                .max_lines(2),
        );
    }
    col
}

/// Build the complete GPU scene tree for the redesigned Settings → Sound page.
pub(crate) fn build_sound_page(
    data: &SoundData<'_>,
    theme: &Theme,
    text: &TextRenderer,
    bounds: Rect,
) -> SoundLayout {
    let f = data.text_size.factor();
    let slider_w = if data.compact {
        s(120.0, f)
    } else {
        s(176.0, f)
    };
    let mut named_actions: Vec<(String, Action)> = Vec::new();
    let mut page = Element::column().w_full().gap(s(14.0, f));

    // =========================================================================
    // 1. Output Card (PipeWire output device selector + master volume + test)
    // =========================================================================
    let mut output_card = card_box(theme, f).name("sound.card.output");
    output_card = output_card.child(card_header(tr::t(tr::Key::Output), "PipeWire", theme, f));

    let has_sink = !data.sinks.is_empty() || data.sink.is_some();
    if let Some((name, vol, muted)) = data
        .sinks
        .iter()
        .find(|s| s.is_default)
        .or_else(|| data.sinks.first())
        .map(|s| (s.description.as_str(), s.volume, s.muted))
        .or_else(|| data.sink.map(|(n, v, m)| (n.as_str(), *v, *m)))
    {
        // Master output volume row with interactive slider, Mute and Test.
        let mut right = Element::row()
            .gap(s(6.0, f))
            .align_items(LayoutAlignItems::CENTER)
            .flex_shrink(0.0)
            .child(slider_control(
                "sound.output.slider",
                vol,
                muted,
                slider_w,
                theme,
                f,
            ))
            .child(action_button(
                "sound.output.mute",
                tr::t(if muted {
                    tr::Key::SoundUnmute
                } else {
                    tr::Key::SoundMute
                }),
                false,
                muted,
                theme,
                f,
            ))
            .child(action_button(
                "sound.output.test",
                tr::t(tr::Key::SoundTest),
                false,
                false,
                theme,
                f,
            ));
        if data.compact {
            right = Element::column()
                .gap(s(6.0, f))
                .align_items(LayoutAlignItems::END)
                .child(slider_control(
                    "sound.output.slider",
                    vol,
                    muted,
                    slider_w,
                    theme,
                    f,
                ))
                .child(
                    Element::row()
                        .gap(s(6.0, f))
                        .child(action_button(
                            "sound.output.mute",
                            tr::t(if muted {
                                tr::Key::SoundUnmute
                            } else {
                                tr::Key::SoundMute
                            }),
                            false,
                            muted,
                            theme,
                            f,
                        ))
                        .child(action_button(
                            "sound.output.test",
                            tr::t(tr::Key::SoundTest),
                            false,
                            false,
                            theme,
                            f,
                        )),
                );
        }
        named_actions.push((
            "sound.output.slider".into(),
            Action::Sound(Control::OutputVolumeSlider),
        ));
        named_actions.push((
            "sound.output.mute".into(),
            Action::Sound(Control::OutputMute),
        ));
        named_actions.push((
            "sound.output.test".into(),
            Action::Sound(Control::TestOutput),
        ));

        let vol_detail = if muted {
            tr::one(tr::Key::MutedVolume, vol)
        } else {
            tr::one(tr::Key::SystemOutputVolume, vol)
        };
        output_card = output_card.child(
            Element::row()
                .w_full()
                .py(s(4.0, f))
                .gap(s(12.0, f))
                .align_items(LayoutAlignItems::CENTER)
                .child(label_stack(
                    tr::t(tr::Key::SoundOutputVolume),
                    format!("{name} · {vol_detail}"),
                    theme,
                    f,
                ))
                .child(right),
        );

        // Output device list (Speakers / Headphones / HDMI / Bluetooth / USB).
        if !data.sinks.is_empty() {
            output_card = output_card.child(divider(theme));
            for dev in data.sinks {
                let btn_name = format!("sound.sink.{}", dev.id);
                let control = if dev.is_default {
                    pill_badge(
                        tr::t(tr::Key::DefaultTag),
                        tint([theme.accent[0], theme.accent[1], theme.accent[2]], 34),
                        theme.accent,
                        f,
                    )
                } else {
                    named_actions.push((
                        btn_name.clone(),
                        Action::Sound(Control::SelectOutput(dev.id)),
                    ));
                    action_button(
                        &btn_name,
                        tr::t(tr::Key::SoundSetDefault),
                        false,
                        false,
                        theme,
                        f,
                    )
                };
                output_card = output_card.child(
                    Element::row()
                        .w_full()
                        .py(s(5.0, f))
                        .gap(s(10.0, f))
                        .align_items(LayoutAlignItems::CENTER)
                        .child(label_stack(
                            dev.description.clone(),
                            format!("{} · {}%", dev.name, dev.volume),
                            theme,
                            f,
                        ))
                        .child(control),
                );
            }
        }
    } else {
        // Fallback state when PipeWire is unavailable (headless CI / WSL).
        let (title, detail) = if let Some(first) = data.cards.first() {
            (first.name.clone(), tr::t(tr::Key::PipewirePulseDown))
        } else {
            (
                tr::t(tr::Key::NoAudioDevice),
                tr::t(tr::Key::NoAlsaPipewire),
            )
        };
        output_card = output_card
            .child(
                Element::row()
                    .w_full()
                    .py(s(4.0, f))
                    .gap(s(10.0, f))
                    .align_items(LayoutAlignItems::CENTER)
                    .child(label_stack(title, detail, theme, f))
                    .child(pill_badge(
                        tr::t(tr::Key::Unavailable),
                        theme.card(),
                        theme.text_3,
                        f,
                    )),
            )
            .child(divider(theme))
            .child(label_stack(
                tr::t(tr::Key::NoMixer),
                tr::t(tr::Key::NoMixerDetail),
                theme,
                f,
            ));
    }
    page = page.child(output_card);

    // ALSA hardware fallback card when PipeWire is absent but ALSA cards exist.
    if !has_sink && !data.cards.is_empty() {
        let mut hw_card = card_box(theme, f);
        hw_card = hw_card.child(card_header(tr::t(tr::Key::OtherDevices), "", theme, f));
        for (idx, card) in data.cards.iter().enumerate() {
            if idx > 0 {
                hw_card = hw_card.child(divider(theme));
            }
            hw_card = hw_card.child(label_stack(
                tr::two(tr::Key::AlsaCard, &card.index, &card.name),
                tr::t(tr::Key::AlsaCardDetail),
                theme,
                f,
            ));
        }
        page = page.child(hw_card);
    }

    // =========================================================================
    // 2. Input / Microphone Card (device selector + gain + mute + privacy)
    // =========================================================================
    let mut input_card = card_box(theme, f).name("sound.card.input");
    let mic_note = if data.active_mic_apps.is_empty() {
        tr::t(tr::Key::SoundMicIdle)
    } else {
        tr::one(tr::Key::SoundMicInUse, data.active_mic_apps.join(", "))
    };
    input_card = input_card.child(card_header(tr::t(tr::Key::Input), mic_note, theme, f));

    if let Some(src) = data
        .sources
        .iter()
        .find(|s| s.is_default)
        .or_else(|| data.sources.first())
    {
        let mic_live = !data.active_mic_apps.is_empty();
        named_actions.push((
            "sound.mic.slider".into(),
            Action::Sound(Control::MicVolumeSlider),
        ));
        named_actions.push(("sound.mic.mute".into(), Action::Sound(Control::MicMute)));

        let mut mic_controls = Element::row()
            .gap(s(6.0, f))
            .align_items(LayoutAlignItems::CENTER)
            .flex_shrink(0.0);
        if mic_live && !src.muted {
            let (badge_bg, badge_fg) = if theme.dark {
                ([0xF5, 0x9E, 0x0B, 42], [0xF5, 0x9E, 0x0B, 255])
            } else {
                ([0xF5, 0x9E, 0x0B, 36], [0xB4, 0x53, 0x09, 255])
            };
            mic_controls = mic_controls.child(pill_badge(
                tr::t(tr::Key::SoundActive),
                badge_bg,
                badge_fg,
                f,
            ));
        }
        mic_controls = mic_controls
            .child(slider_control(
                "sound.mic.slider",
                src.volume,
                src.muted,
                slider_w,
                theme,
                f,
            ))
            .child(action_button(
                "sound.mic.mute",
                tr::t(if src.muted {
                    tr::Key::SoundUnmute
                } else {
                    tr::Key::SoundMute
                }),
                false,
                src.muted,
                theme,
                f,
            ));
        input_card = input_card.child(
            Element::row()
                .w_full()
                .py(s(4.0, f))
                .gap(s(10.0, f))
                .align_items(LayoutAlignItems::CENTER)
                .child(label_stack(
                    tr::t(tr::Key::SoundMicGain),
                    src.description.clone(),
                    theme,
                    f,
                ))
                .child(mic_controls),
        );

        if data.sources.len() > 1 {
            input_card = input_card.child(divider(theme));
            for dev in data.sources {
                let btn_name = format!("sound.src.{}", dev.id);
                let control = if dev.is_default {
                    pill_badge(
                        tr::t(tr::Key::DefaultTag),
                        tint([theme.accent[0], theme.accent[1], theme.accent[2]], 34),
                        theme.accent,
                        f,
                    )
                } else {
                    named_actions.push((
                        btn_name.clone(),
                        Action::Sound(Control::SelectInput(dev.id)),
                    ));
                    action_button(
                        &btn_name,
                        tr::t(tr::Key::SoundSetDefault),
                        false,
                        false,
                        theme,
                        f,
                    )
                };
                input_card = input_card.child(
                    Element::row()
                        .w_full()
                        .py(s(5.0, f))
                        .gap(s(10.0, f))
                        .align_items(LayoutAlignItems::CENTER)
                        .child(label_stack(
                            dev.description.clone(),
                            dev.name.clone(),
                            theme,
                            f,
                        ))
                        .child(control),
                );
            }
        }
    } else {
        input_card = input_card.child(
            Element::row()
                .w_full()
                .py(s(4.0, f))
                .gap(s(10.0, f))
                .align_items(LayoutAlignItems::CENTER)
                .child(label_stack(
                    tr::t(tr::Key::BuiltInMicrophone),
                    tr::t(tr::Key::MicrophoneDetail),
                    theme,
                    f,
                ))
                .child(pill_badge(
                    tr::t(tr::Key::Unavailable),
                    theme.card(),
                    theme.text_3,
                    f,
                )),
        );
    }
    page = page.child(input_card);

    // =========================================================================
    // 3. Per-Application Volume Mixer Card
    // =========================================================================
    let mut apps_card = card_box(theme, f).name("sound.card.apps");
    apps_card = apps_card.child(card_header(
        tr::t(tr::Key::SoundAppsTitle),
        tr::t(tr::Key::SoundAppsNote),
        theme,
        f,
    ));
    if data.streams.is_empty() {
        apps_card = apps_card.child(
            Element::column()
                .w_full()
                .py(s(12.0, f))
                .px(s(14.0, f))
                .gap(s(3.0, f))
                .radius(8.0)
                .border(theme.hairline, 1.0)
                .align_items(LayoutAlignItems::CENTER)
                .child(
                    Element::text(
                        tr::t(tr::Key::SoundAppsEmpty),
                        text_style(9.5, 13.0, f).weight(WEIGHT_LABEL),
                    )
                    .text_color(theme.text)
                    .single_line(),
                )
                .child(
                    Element::text(
                        tr::t(tr::Key::SoundAppsEmptyDetail),
                        text_style(8.5, 12.0, f),
                    )
                    .text_color(theme.text_2)
                    .max_lines(2),
                ),
        );
    } else {
        for (idx, stream) in data.streams.iter().enumerate() {
            if idx > 0 {
                apps_card = apps_card.child(divider(theme));
            }
            let slider_name = format!("sound.stream.slider.{}", stream.id);
            let mute_name = format!("sound.stream.mute.{}", stream.id);
            named_actions.push((
                slider_name.clone(),
                Action::Sound(Control::StreamVolumeSlider(stream.id)),
            ));
            named_actions.push((
                mute_name.clone(),
                Action::Sound(Control::StreamMute(stream.id)),
            ));
            apps_card = apps_card.child(
                Element::row()
                    .w_full()
                    .py(s(4.0, f))
                    .gap(s(10.0, f))
                    .align_items(LayoutAlignItems::CENTER)
                    .child(label_stack(
                        stream.app_name.clone(),
                        stream.media_name.clone(),
                        theme,
                        f,
                    ))
                    .child(
                        Element::row()
                            .gap(s(6.0, f))
                            .align_items(LayoutAlignItems::CENTER)
                            .flex_shrink(0.0)
                            .child(slider_control(
                                &slider_name,
                                stream.volume,
                                stream.muted,
                                if data.compact {
                                    s(100.0, f)
                                } else {
                                    s(144.0, f)
                                },
                                theme,
                                f,
                            ))
                            .child(action_button(
                                &mute_name,
                                tr::t(if stream.muted {
                                    tr::Key::SoundUnmute
                                } else {
                                    tr::Key::SoundMute
                                }),
                                false,
                                stream.muted,
                                theme,
                                f,
                            )),
                    ),
            );
        }
    }
    page = page.child(apps_card);

    // =========================================================================
    // 4. System Sounds Card (UF38/UF40 theme, effects volume, category toggles + preview)
    // =========================================================================
    let snd = data.sound_settings;
    let mut fx_card = card_box(theme, f).name("sound.card.effects");
    fx_card = fx_card.child(card_header(
        tr::t(tr::Key::SoundEffectsTitle),
        "XDG Sound Theme",
        theme,
        f,
    ));

    // Master switch
    named_actions.push((
        "sound.fx.enabled".into(),
        Action::Sound(Control::ToggleEnabled),
    ));
    fx_card = fx_card.child(
        Element::row()
            .w_full()
            .py(s(4.0, f))
            .gap(s(10.0, f))
            .align_items(LayoutAlignItems::CENTER)
            .child(label_stack(
                tr::t(tr::Key::SoundEffectsEnabled),
                tr::t(tr::Key::SoundEffectsEnabledDetail),
                theme,
                f,
            ))
            .child(toggle_switch(
                "sound.fx.enabled",
                snd.enabled,
                true,
                theme,
                f,
            )),
    );

    // Sound theme segmented selector (Aurora / Minimal / Silent)
    let mut seg = Element::row()
        .gap(s(4.0, f))
        .align_items(LayoutAlignItems::CENTER)
        .flex_shrink(0.0);
    for (theme_opt, label_key, id) in [
        (SoundTheme::Aurora, tr::Key::SoundThemeAurora, "aurora"),
        (SoundTheme::Minimal, tr::Key::SoundThemeMinimal, "minimal"),
        (SoundTheme::Silent, tr::Key::SoundThemeSilent, "silent"),
    ] {
        let name = format!("sound.fx.theme.{id}");
        named_actions.push((name.clone(), Action::Sound(Control::SetTheme(theme_opt))));
        seg = seg.child(action_button(
            &name,
            tr::t(label_key),
            snd.theme == theme_opt,
            false,
            theme,
            f,
        ));
    }
    fx_card = fx_card.child(divider(theme)).child(
        Element::row()
            .w_full()
            .py(s(4.0, f))
            .gap(s(10.0, f))
            .align_items(LayoutAlignItems::CENTER)
            .child(label_stack(
                tr::t(tr::Key::SoundEffectsTheme),
                tr::t(tr::Key::SoundEffectsThemeDetail),
                theme,
                f,
            ))
            .child(seg),
    );

    // Independent effects volume slider
    named_actions.push((
        "sound.fx.volume".into(),
        Action::Sound(Control::EffectsVolumeSlider),
    ));
    fx_card = fx_card.child(divider(theme)).child(
        Element::row()
            .w_full()
            .py(s(4.0, f))
            .gap(s(10.0, f))
            .align_items(LayoutAlignItems::CENTER)
            .child(label_stack(
                tr::t(tr::Key::SoundEffectsVolume),
                tr::t(tr::Key::SoundEffectsVolumeDetail),
                theme,
                f,
            ))
            .child(slider_control(
                "sound.fx.volume",
                snd.clamped_volume(),
                !snd.enabled || snd.theme == SoundTheme::Silent,
                slider_w,
                theme,
                f,
            )),
    );

    // Category switches + live preview buttons
    let categories = [
        (
            "startup",
            tr::Key::SoundCatStartup,
            tr::Key::SoundCatStartupDetail,
            snd.startup,
            Control::ToggleStartup,
            SoundEvent::DesktopLogin,
        ),
        (
            "shutdown",
            tr::Key::SoundCatShutdown,
            tr::Key::SoundCatShutdownDetail,
            snd.shutdown,
            Control::ToggleShutdown,
            SoundEvent::DesktopLogout,
        ),
        (
            "interaction",
            tr::Key::SoundCatInteraction,
            tr::Key::SoundCatInteractionDetail,
            snd.interaction,
            Control::ToggleInteraction,
            SoundEvent::ButtonClick,
        ),
        (
            "notifications",
            tr::Key::SoundCatNotifications,
            tr::Key::SoundCatNotificationsDetail,
            snd.notifications,
            Control::ToggleNotifications,
            SoundEvent::Notification,
        ),
        (
            "system",
            tr::Key::SoundCatSystem,
            tr::Key::SoundCatSystemDetail,
            snd.system_events,
            Control::ToggleSystemEvents,
            SoundEvent::DeviceAdded,
        ),
        (
            "animations",
            tr::Key::SoundCatAnimations,
            tr::Key::SoundCatAnimationsDetail,
            snd.rich_animations,
            Control::ToggleRichAnimations,
            SoundEvent::WindowAnimation,
        ),
    ];

    let switches_active = snd.enabled && snd.theme != SoundTheme::Silent;
    for (id, title_k, detail_k, checked, toggle_ctl, preview_ev) in categories {
        let preview_name = format!("sound.fx.preview.{id}");
        let toggle_name = format!("sound.fx.toggle.{id}");
        named_actions.push((
            preview_name.clone(),
            Action::Sound(Control::Preview(preview_ev)),
        ));
        named_actions.push((toggle_name.clone(), Action::Sound(toggle_ctl)));
        fx_card = fx_card.child(divider(theme)).child(
            Element::row()
                .w_full()
                .py(s(4.0, f))
                .gap(s(10.0, f))
                .align_items(LayoutAlignItems::CENTER)
                .child(label_stack(tr::t(title_k), tr::t(detail_k), theme, f))
                .child(
                    Element::row()
                        .gap(s(8.0, f))
                        .align_items(LayoutAlignItems::CENTER)
                        .flex_shrink(0.0)
                        .child(action_button(
                            &preview_name,
                            tr::t(tr::Key::SoundPreview),
                            false,
                            false,
                            theme,
                            f,
                        ))
                        .child(toggle_switch(
                            &toggle_name,
                            checked,
                            switches_active,
                            theme,
                            f,
                        )),
                ),
        );
    }
    page = page.child(fx_card);

    // Policy note footer
    page = page.child(
        Element::text(tr::t(tr::Key::AudioPolicyNote), text_style(8.5, 13.0, f))
            .text_color(theme.text_3)
            .max_lines(2),
    );

    let mut ids = IdGen(1);
    let laid = layout_at_scale(
        page,
        bounds.width,
        0,
        Some(text),
        &mut ids,
        data.output_scale,
    );

    let mut controls = Vec::with_capacity(named_actions.len());
    let mut dump_rects = Vec::new();
    for (name, action) in named_actions {
        if let Some(r) = laid.rect(&name) {
            let abs = Rect {
                x: bounds.x + r.left,
                y: bounds.y + r.top,
                width: r.width(),
                height: r.height(),
            };
            dump_rects.push((name, SceneRect::xywh(abs.x, abs.y, abs.width, abs.height)));
            controls.push((abs, action));
        }
    }
    for card_id in [
        "sound.card.output",
        "sound.card.input",
        "sound.card.apps",
        "sound.card.effects",
    ] {
        if let Some(r) = laid.rect(card_id) {
            dump_rects.push((
                card_id.to_owned(),
                SceneRect::xywh(bounds.x + r.left, bounds.y + r.top, r.width(), r.height()),
            ));
        }
    }

    let mut root = laid.root;
    let total_h = root.bounds.height();
    root.bounds = SceneRect::xywh(bounds.x, bounds.y, bounds.width, total_h);

    SoundLayout {
        node: root,
        controls,
        height: total_h,
        dump_rects,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_audio::DeviceKind;

    #[test]
    fn sound_page_builds_all_cards_and_controls_across_sizes_and_scales() {
        let text = TextRenderer::new();
        let sinks = vec![
            AudioDevice {
                id: 10,
                name: "alsa_output.speakers".into(),
                description: "Built-in Speakers".into(),
                kind: DeviceKind::Speakers,
                is_default: true,
                volume: 62,
                muted: false,
            },
            AudioDevice {
                id: 11,
                name: "bluez_output.buds".into(),
                description: "Aurora Buds".into(),
                kind: DeviceKind::Bluetooth,
                is_default: false,
                volume: 80,
                muted: false,
            },
        ];
        let sources = vec![AudioDevice {
            id: 20,
            name: "alsa_input.mic".into(),
            description: "Internal Microphone".into(),
            kind: DeviceKind::Microphone,
            is_default: true,
            volume: 75,
            muted: false,
        }];
        let streams = vec![AppStream {
            id: 30,
            app_name: "Chromium".into(),
            media_name: "Aurora Demo".into(),
            binary: "chrome".into(),
            volume: 50,
            muted: false,
            running: true,
        }];
        let active_mic = vec!["OBS Studio".to_string()];
        let sound_settings = SoundSettings::default();

        for (width, compact, text_size, scale) in [
            (780, false, TextSize::Normal, 1.0),
            (780, false, TextSize::Large, 1.25),
            (780, false, TextSize::Larger, 1.5),
            (520, true, TextSize::Large, 2.0),
        ] {
            let theme = Theme::from(&aurora_common::settings::Settings::default());
            let data = SoundData {
                sink: None,
                sinks: &sinks,
                sources: &sources,
                streams: &streams,
                active_mic_apps: &active_mic,
                cards: &[],
                sound_settings: &sound_settings,
                compact,
                text_size,
                output_scale: scale,
            };
            let layout = build_sound_page(
                &data,
                &theme,
                &text,
                Rect {
                    x: 24,
                    y: 80,
                    width,
                    height: 0,
                },
            );
            assert!(layout.height > 400);
            assert!(layout.controls.len() >= 18);
            for (rect, _) in &layout.controls {
                assert!(rect.width > 0 && rect.height > 0);
                assert!(
                    rect.x >= 24 && rect.x + rect.width <= 24 + width + 2,
                    "control overflowed bounds at width={width}: {rect:?}"
                );
            }
        }
    }
}
