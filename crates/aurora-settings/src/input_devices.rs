//! settings.html .setting-slider, .row and .key-test share one tree with
//! settings-accessibility.css .setting-range so hits follow the painted controls.
use crate::{
    Action, KeyInput, Keysym, Settings, Tab, TextInput, TextStyle, TextWeight, WEIGHT_BODY,
    WEIGHT_LABEL, WEIGHT_TITLE,
    reflow::Paint,
    tr::{self, Key},
};
use aurora_common::theme::Theme;
use aurora_i18n::{format_fixed_current, format_int_current};
use aurora_ui::{
    flex::{Element as E, LayoutAlignItems, LayoutJustify, LayoutOutput, layout_with_ids},
    scene::IdGen,
};

#[derive(Clone, Copy, PartialEq, Debug, Eq, Hash)]
pub(crate) enum Slider {
    Dock,
    Speed,
    Wheel,
    Delay,
    Rate,
}
impl Slider {
    pub fn name(self) -> &'static str {
        match self {
            Self::Dock => "dock-size",
            Self::Speed => "speed",
            Self::Wheel => "wheel",
            Self::Delay => "delay",
            Self::Rate => "rate",
        }
    }
    pub fn keyboard(self) -> bool {
        matches!(self, Self::Delay | Self::Rate)
    }
    pub fn max(self) -> i32 {
        match self {
            Self::Dock => 4,
            Self::Speed => 20,
            Self::Wheel => 25,
            Self::Delay => 16,
            Self::Rate => 10,
        }
    }
    pub fn step(self, s: &Settings) -> i32 {
        match self {
            Self::Dock => (i32::from(s.dock.percent()) - 80) / 10,
            Self::Speed => s.pointer.speed_step(),
            Self::Wheel => (s.pointer.wheel_multiplier() * 10.).round() as i32 - 5,
            Self::Delay => (s.keyboard.normalized().repeat_delay - 200) / 50,
            Self::Rate => (s.keyboard.normalized().repeat_rate - 10) / 5,
        }
    }
    pub fn set(self, s: &mut Settings, step: i32) {
        let step = step.clamp(0, self.max());
        match self {
            Self::Dock => s.dock.size = (80 + step * 10) as u16,
            Self::Speed => s.pointer.set_speed_step(step),
            Self::Wheel => s.pointer.scroll_speed = f64::from(step + 5) / 10.,
            Self::Delay => s.keyboard.repeat_delay = 200 + step * 50,
            Self::Rate => s.keyboard.repeat_rate = 10 + step * 5,
        }
    }
    fn label(self, s: &Settings) -> (Key, String) {
        let number = |n: i32| format_int_current(i64::from(n));
        match self {
            Self::Dock => (
                Key::DockSize,
                format!("{}%", number(s.dock.percent().into())),
            ),
            Self::Speed => (Key::PointerSpeed, format!("{}%", number(self.step(s) * 5))),
            Self::Wheel => (
                Key::WheelSpeed,
                format!("{}×", format_fixed_current(s.pointer.wheel_multiplier(), 1)),
            ),
            Self::Delay => (
                Key::RepeatDelay,
                format!("{} ms", number(s.keyboard.normalized().repeat_delay)),
            ),
            Self::Rate => (
                Key::RepeatRate,
                format!(
                    "{} {}",
                    number(s.keyboard.normalized().repeat_rate),
                    tr::t(Key::RepeatPerSecond)
                ),
            ),
        }
    }
}

/// Kept outside Settings so neither the text nor the counters reach disk.
#[derive(Default)]
pub(crate) struct Typing {
    input: TextInput,
    presses: i64,
}
impl Typing {
    pub fn dump_counts(&self) {
        eprintln!(
            "settings-typing chars={} presses={}",
            self.input.len(),
            self.presses
        );
    }

    pub fn key(&mut self, event: KeyInput) {
        use aurora_text::Movement;
        let m = event.modifiers;
        if m.ctrl || m.alt || m.logo {
            return;
        }
        let input = &mut self.input;
        match event.keysym {
            Keysym::BackSpace => {
                input.backspace();
            }
            Keysym::Delete => {
                input.delete_forward();
            }
            Keysym::Left => input.move_caret(Movement::Left, m.shift),
            Keysym::Right => input.move_caret(Movement::Right, m.shift),
            Keysym::Home => input.move_caret(Movement::Home, m.shift),
            Keysym::End => input.move_caret(Movement::End, m.shift),
            _ => {
                let Some(t) = event
                    .utf8
                    .as_deref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
                else {
                    return;
                };
                input.insert_str(t);
            }
        }
        self.presses += 1;
    }
}

type Controls = Vec<(&'static str, Action)>;
struct View<'a> {
    t: &'a Theme,
    scale: f32,
    focus: Option<&'a Action>,
    controls: Controls,
}
fn row() -> E {
    E::row().align_items(LayoutAlignItems::CENTER)
}
fn pair(left: E, right: E) -> E {
    row()
        .gap(8.)
        .justify_content(LayoutJustify::SPACE_BETWEEN)
        .children([left, right.flex_shrink(0.)])
}
impl View<'_> {
    fn label(&self, text: String, size: f32, line: f32, weight: TextWeight, color: [u8; 4]) -> E {
        let style = TextStyle::new(size * self.scale, line * self.scale, "Inter").weight(weight);
        E::text(text, style)
            .text_color(color)
            .single_line()
            .vertical_center()
            .h(line * self.scale)
    }
    fn hint(&self, text: String) -> E {
        self.label(text, 8.5, 12., WEIGHT_BODY, self.t.text_3)
    }
    fn title(&self, key: Key) -> E {
        self.label(tr::t(key), 10.5, 14., WEIGHT_LABEL, self.t.text)
    }
    fn control(&mut self, name: &'static str, action: Action, e: E) -> E {
        let focused = self.focus == Some(&action);
        self.controls.push((name, action));
        let e = e.name(name);
        if focused {
            e.border(self.t.focus, 1.)
        } else {
            e
        }
    }
    fn card(&self, name: &str, title: Key, hint: Option<Key>, body: E, keyboard: bool) -> E {
        let z = self.scale;
        let heading = self.label(tr::t(title), 11.5, 16., WEIGHT_TITLE, self.t.text);
        let header = if let Some(key) = hint {
            pair(heading, self.hint(tr::t(key)))
        } else {
            heading
        };
        E::column()
            .name(name)
            .px(17. * z)
            .py(if keyboard || z > 1. { 15. * z } else { 12. })
            .gap(8. * z)
            .radius(14. * z)
            .bg(self.t.card())
            .border(self.t.hairline, 1.)
            .children([header, body])
    }
    fn range(&mut self, slider: Slider, s: &Settings) -> E {
        let z = self.scale;
        let (key, value) = slider.label(s);
        let header = pair(self.title(key), self.hint(value.clone()));
        let fraction = slider.step(s) as f32 / slider.max() as f32;
        // .slider .track::after is centred on the percentage of the full
        // track. The reflow input keeps the thumb inside its hit area and
        // uses a separate background inset of 9 unscaled pixels per side.
        let size = 12. * z;
        let height = if z > 1. { 28. * z } else { 26. };
        let rail = if z > 1. {
            std::array::from_fn(|i| {
                ((4 * u16::from(self.t.text_2[i]) + u16::from(self.t.surface[i]) + 2) / 5) as u8
            })
        } else {
            Theme::RANGE_TRACK
        };
        let pad = if z > 1. { 9. } else { 0. };
        let bar = row()
            .absolute()
            .inset_all(0.)
            .w_full()
            .h_full()
            .px(pad)
            .children(
                [
                    (fraction, self.t.accent, "fill"),
                    (1. - fraction, rail, "rail"),
                ]
                .map(|(ratio, color, suffix)| {
                    E::box_()
                        .name(format!("{}-{suffix}", slider.name()))
                        .h(4. * z)
                        .radius(2. * z)
                        .flex_grow(ratio)
                        .bg(color)
                }),
            );
        let thumb = E::box_()
            .size(size, size)
            .radius(size / 2.)
            .bg(Theme::CONTROL_THUMB);
        let thumb = if z > 1. {
            thumb.border(self.t.text_2, 1.)
        } else {
            thumb.margin(0., -size / 2., 0., -size / 2.)
        };
        let track = row()
            .relative()
            .flex_1()
            .h(height)
            .radius(6. * z)
            .children([
                bar,
                E::box_().flex_grow(fraction),
                thumb,
                E::box_().flex_grow(1. - fraction),
            ]);
        let track = if slider == Slider::Dock {
            track.flex_grow(0.).min_w(156.)
        } else {
            track
        };
        let track = self.control(slider.name(), Action::Range(slider), track);
        if slider == Slider::Dock {
            return row().gap(8. * z).children([
                track.flex_shrink(0.).w(156.),
                E::text(value, TextStyle::new(10. * z, 14. * z, "JetBrains Mono"))
                    .text_color(self.t.text_2)
                    .single_line()
                    .w(38. * z),
            ]);
        }
        let value = row()
            .min_w(if slider.keyboard() {
                64. * z
            } else if z > 1. {
                32. * z
            } else {
                28.
            })
            .justify_content(LayoutJustify::END)
            .child(self.label(
                value,
                8.5,
                12.,
                WEIGHT_BODY,
                if z > 1. { self.t.text_2 } else { self.t.text_3 },
            ));
        E::column().children([header, row().gap(8. * z).children([track, value])])
    }
    fn setting(&self, title: Key, detail: Key, control: E) -> E {
        let z = self.scale;
        let labels = E::column()
            .flex_1()
            .gap(2. * z)
            .children([self.title(title), self.hint(tr::t(detail))]);
        row()
            .relative()
            .min_h(if z > 1. { 44. * z } else { 47.5 })
            .py(if z > 1. { 6. * z } else { 9. })
            .gap(12. * z)
            .children([
                E::box_()
                    .absolute()
                    .inset(Some(0.), Some(0.), None, Some(0.))
                    .h(1.)
                    .bg(self.t.hairline),
                labels,
                control.flex_shrink(0.),
            ])
    }
    fn toggle(
        &mut self,
        paint: &mut Paint<'_>,
        name: &'static str,
        action: Action,
        on: bool,
        title: Key,
        detail: Key,
    ) -> E {
        let z = self.scale;
        let progress = paint.switches.position(action.clone(), on);
        // .sw is replaced with .appearance-toggle for larger text.
        let (base, thumb, travel) = if z > 1. {
            (
                row()
                    .size(36. * z, 34f32.max(26. * z))
                    .px(4. * z + 1.)
                    .radius(18.)
                    .border(if on { self.t.focus } else { self.t.hairline }, 1.)
                    .bg(if on {
                        self.t.accent
                    } else {
                        self.t.card_hover()
                    }),
                if on { self.t.on_accent } else { self.t.text_2 },
                16. * z - 2.,
            )
        } else {
            (
                row().size(28., 16.).px(2.).radius(9.).bg(if on {
                    self.t.accent
                } else {
                    Theme::SWITCH_OFF
                }),
                Theme::CONTROL_THUMB,
                12.,
            )
        };
        let toggle = base.child(
            E::box_()
                .size(12. * z, 12. * z)
                .radius(6. * z)
                .bg(thumb)
                .translate(travel * progress, 0.),
        );
        let control = self.control(name, action, toggle);
        self.setting(title, detail, control)
    }
    // dock-v2.css #page .dock-preferences, .seg button, input and output.
    fn dock(&mut self, s: &Settings, paint: &mut Paint<'_>) -> E {
        use aurora_common::settings::DockPosition::*;
        let z = self.scale;
        let mut seg = row()
            .wrap()
            .radius(7.)
            .bg(self.t.card_overlay())
            .p(2.)
            .gap(1.);
        for (position, key, id) in [
            (Left, Key::DockLeft, "dock-left"),
            (Bottom, Key::DockBottom, "dock-bottom"),
            (Right, Key::DockRight, "dock-right"),
        ] {
            let on = s.dock.position == position;
            let label = self.label(
                tr::t(key),
                10.5,
                14.,
                if on {
                    WEIGHT_LABEL
                } else {
                    aurora_text::WEIGHT_MEDIUM
                },
                if on { self.t.focus } else { self.t.text_2 },
            );
            let mut button = row()
                .justify_content(LayoutJustify::CENTER)
                .min_w(52. * z)
                .px(8. * z)
                .h(26. * z)
                .radius(5.)
                .child(label);
            if on {
                button = button.bg(self.t.card_hover());
            }
            seg = seg.child(self.control(id, Action::DockPosition(position), button));
        }
        let range = self.range(Slider::Dock, s);
        let on = s.dock.hide_on_maximize;
        let action = Action::ToggleDockAutoHide;
        let progress = paint.switches.position(action.clone(), on);
        let switch = row()
            .size(36. * z, 34f32.max(26. * z))
            .px(4. * z + 1.)
            .radius(18.)
            .border(if on { self.t.focus } else { self.t.hairline }, 1.)
            .bg(if on {
                self.t.accent
            } else {
                self.t.card_hover()
            })
            .child(
                E::box_()
                    .size(12. * z, 12. * z)
                    .radius(6. * z)
                    .bg(if on { self.t.on_accent } else { self.t.text_2 })
                    .translate((16. * z - 2.) * progress, 0.),
            );
        let switch = self.control("dock", action, switch);
        let topbar_on = s.hide_topbar_on_maximize;
        let topbar_action = Action::ToggleTopbarAutoHide;
        let topbar_progress = paint.switches.position(topbar_action.clone(), topbar_on);
        let topbar_switch = row()
            .size(36. * z, 34f32.max(26. * z))
            .px(4. * z + 1.)
            .radius(18.)
            .border(
                if topbar_on {
                    self.t.focus
                } else {
                    self.t.hairline
                },
                1.,
            )
            .bg(if topbar_on {
                self.t.accent
            } else {
                self.t.card_hover()
            })
            .child(
                E::box_()
                    .size(12. * z, 12. * z)
                    .radius(6. * z)
                    .bg(if topbar_on {
                        self.t.on_accent
                    } else {
                        self.t.text_2
                    })
                    .translate((16. * z - 2.) * topbar_progress, 0.),
            );
        let topbar_switch = self.control("topbar", topbar_action, topbar_switch);
        let detail = match s.dock.position {
            Left => Key::HideDockOnMaximizeDetail,
            Bottom => Key::DockBottomDetail,
            Right => Key::DockRightDetail,
        };
        let line = |key, desc: Option<Key>, control: E| {
            let mut label = E::column().flex_1().min_w(90. * z).gap(2. * z).child(
                E::text(
                    tr::t(key),
                    TextStyle::new(10.5 * z, 14. * z, "Inter").weight(WEIGHT_LABEL),
                )
                .text_color(self.t.text),
            );
            if let Some(d) = desc {
                label = label.child(
                    E::text(tr::t(d), TextStyle::new(8.5 * z, 12. * z, "Inter"))
                        .text_color(self.t.text_3),
                );
            }
            row()
                .wrap()
                .gap_xy(12. * z, 6. * z)
                .min_h(39. * z)
                .py(4. * z)
                .justify_content(LayoutJustify::SPACE_BETWEEN)
                .children([label, control.flex_shrink(0.)])
        };
        let rule = || E::box_().h(1.).bg(self.t.hairline);
        self.card(
            "dock-card",
            Key::DockTitle,
            None,
            E::column().children([
                line(Key::DockPosition, None, seg),
                rule(),
                line(Key::DockSize, None, range),
                rule(),
                line(Key::HideDockOnMaximize, Some(detail), switch),
                rule(),
                line(
                    Key::HideTopbarOnMaximize,
                    Some(Key::HideTopbarOnMaximizeDetail),
                    topbar_switch,
                ),
            ]),
            false,
        )
        .py(11. * z + 1.)
        .px(16. * z + 1.)
    }
    fn pointer(&mut self, s: &Settings, paint: &mut Paint<'_>, status: &str) -> E {
        let z = self.scale;
        let p = &s.pointer;
        let ranges = E::column()
            .gap(10. * z)
            .children([self.range(Slider::Speed, s), self.range(Slider::Wheel, s)]);
        let seg = row().radius(7.).bg(self.t.card_overlay());
        let mut seg = if z > 1. {
            seg.p(3.).gap(3.).border(self.t.hairline, 1.)
        } else {
            seg.p(2.).gap(1.)
        };
        for (name, title, adaptive) in [
            ("adaptive", Key::AccelerationAdaptive, true),
            ("flat", Key::AccelerationFlat, false),
        ] {
            let on = p.acceleration == adaptive;
            let button = row()
                .px(if z > 1. { 8. * z } else { 9. })
                .h(if z > 1. { 34f32.max(26. * z) } else { 23. })
                .min_w(if z > 1. { 54. * z } else { 0. })
                .justify_content(LayoutJustify::CENTER)
                .radius(5. * z)
                .child(self.label(
                    tr::t(title),
                    9.,
                    13.,
                    if z > 1. {
                        aurora_text::WEIGHT_MEDIUM
                    } else {
                        WEIGHT_BODY
                    },
                    if on {
                        self.t.text
                    } else if z > 1. {
                        self.t.text_2
                    } else {
                        self.t.text_3
                    },
                ));
            seg = seg.child(self.control(
                name,
                Action::PointerAcceleration(adaptive),
                if on {
                    let selected = button.bg(self.t.surface);
                    if z > 1. {
                        selected.border(self.t.focus, 1.)
                    } else {
                        selected
                    }
                } else {
                    button
                },
            ));
        }
        let accel = self.setting(
            Key::Acceleration,
            if p.acceleration {
                Key::AccelerationAdaptiveDetail
            } else {
                Key::AccelerationFlatDetail
            },
            seg,
        );
        let mouse = self.toggle(
            paint,
            "mouse-natural-scroll",
            Action::MouseNaturalScroll,
            p.mouse_natural_scroll,
            Key::MouseNaturalScroll,
            Key::MouseScrollDetail,
        );
        let pad = E::column().children([
            self.toggle(
                paint,
                "natural-scroll",
                Action::PointerNaturalScroll,
                p.natural_scroll,
                Key::NaturalScroll,
                Key::NaturalScrollDetail,
            ),
            self.toggle(
                paint,
                "tap-to-click",
                Action::PointerTapToClick,
                p.tap_to_click,
                Key::TapToClick,
                Key::TapToClickDetail,
            ),
            self.toggle(
                paint,
                "touchpad-gestures",
                Action::PointerTouchpadGestures,
                p.touchpad_gestures,
                Key::ThreeFingerSwipe,
                Key::ThreeFingerSwipeDetail,
            ),
            self.toggle(
                paint,
                "natural-gestures",
                Action::PointerNaturalGestures,
                p.natural_gestures,
                Key::NaturalGestures,
                Key::NaturalGesturesDetail,
            ),
        ]);
        let test = E::column()
            .h(60. * z)
            .bg(Theme::TEST_FIELD)
            .radius(9. * z)
            .border(self.t.hairline, 1.)
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .gap(2. * z)
            .children([
                self.label(
                    tr::t(Key::MovePointerHere),
                    10.,
                    14.,
                    aurora_text::WEIGHT_STRONG,
                    self.t.text_2,
                ),
                self.label(
                    tr::t(Key::FeelPointerHere),
                    9.,
                    13.,
                    WEIGHT_BODY,
                    if z > 1. { self.t.text_2 } else { self.t.text_3 },
                ),
            ]);
        let cards = E::column().gap(16. * z).children([
            self.card(
                "mouse",
                Key::BtMouse,
                Some(Key::MouseHint),
                E::column().children([ranges, accel, mouse]),
                false,
            ),
            self.card("touchpad", Key::Touchpad, None, pad, false),
            self.card("test", Key::Test, None, test, false),
        ]);
        if z > 1. && !status.is_empty() {
            E::column().gap(10. * z).children([
                cards,
                self.label(status.to_owned(), 8.5, 13., WEIGHT_BODY, self.t.text_2)
                    .name("pointer-status"),
            ])
        } else {
            cards
        }
    }
    fn keyboard(&mut self, s: &Settings, typing: &Typing, paint: &Paint<'_>, width: i32) -> E {
        let z = self.scale;
        let ranges = E::column()
            .gap(10. * z)
            .children([self.range(Slider::Delay, s), self.range(Slider::Rate, s)]);
        let input = &typing.input;
        let style = TextStyle::new(11. * z, 18.15 * z, "Inter");
        let before: String = input.text().chars().take(input.cursor()).collect();
        let caret = paint.text.measure_styled(&before, style);
        let offset = (caret - (width as f32 - 64. * z)).max(0.);
        let (content, color) = if input.is_empty() {
            (tr::t(Key::TypingPlaceholder), self.t.text_3)
        } else {
            (input.text().to_owned(), self.t.text)
        };
        let mut line = row().relative().clip().h(18.15 * z);
        if let Some((start, end)) = input.selection() {
            let position = |index| {
                let prefix: String = input.text().chars().take(index).collect();
                paint.text.measure_styled(&prefix, style)
            };
            let left = position(start);
            line = line.child(
                E::box_()
                    .absolute()
                    .inset(Some(0.), None, None, Some(left - offset))
                    .size(position(end) - left, 18.15 * z)
                    .bg(self.t.accent_soft),
            );
        }
        line = line.child(
            E::text(content, style)
                .single_line()
                .text_color(color)
                .flex_shrink(0.)
                .translate(-offset, 0.),
        );
        if self.focus == Some(&Action::KeyTest) {
            line = line.child(
                E::box_()
                    .absolute()
                    .inset(Some(0.), None, None, Some(caret - offset))
                    .size(1., 18. * z)
                    .bg(self.t.accent),
            );
        }
        let field = E::column()
            .h(132. * z)
            .bg(Theme::TEST_FIELD)
            .px(14. * z)
            .py(12. * z)
            .radius(9. * z)
            .border(self.t.hairline, 1.)
            .child(line);
        let field = self.control("key-test", Action::KeyTest, field);
        let counts = format!(
            "{} · {}",
            tr::one(
                Key::TypingCharacters,
                format_int_current(input.len() as i64)
            ),
            tr::one(Key::TypingKeys, format_int_current(typing.presses))
        );
        let footer = pair(
            self.hint(tr::t(Key::TypingHint)),
            self.label(counts, 8.5, 12., WEIGHT_LABEL, self.t.text_2),
        );
        let test = E::column().gap(8. * z).children([field, footer]);
        E::column().gap(16. * z).children([
            self.card(
                "repeat",
                Key::KeyRepeat,
                Some(Key::RepeatHint),
                ranges,
                true,
            ),
            self.card(
                "typing",
                Key::TypingTest,
                Some(Key::TypingPrivate),
                test,
                true,
            ),
        ])
    }
}
pub(crate) fn page(
    tab: Tab,
    s: &Settings,
    typing: &Typing,
    pointer_status: &str,
    focus: Option<&Action>,
    paint: &mut Paint<'_>,
    width: i32,
) -> (LayoutOutput, Controls) {
    let mut view = View {
        t: paint.theme,
        scale: paint.scale,
        focus,
        controls: vec![],
    };
    let root = if tab == Tab::Appearance {
        view.dock(s, paint)
    } else if tab == Tab::Keyboard {
        view.keyboard(s, typing, paint, width)
    } else {
        view.pointer(s, paint, pointer_status)
    };
    let output = layout_with_ids(
        root.w_full().h_auto(),
        width,
        2000,
        Some(paint.text),
        &mut IdGen::new(10),
    );
    (output, view.controls)
}
