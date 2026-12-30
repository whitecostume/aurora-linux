//! network-permission.html .network-consent and .network-actions.
use super::*;
use aurora_ui::{
    flex::LayoutOutput,
    widgets::{ButtonVariant, ControlOpts, chrome},
};

#[derive(Default)]
pub(super) struct Buttons {
    pub hover: Option<usize>,
    pub pressed: Option<usize>,
    pub focus: Option<usize>,
}

fn name(mode: ConfirmMode, index: usize) -> &'static str {
    match (mode, index) {
        (_, 0) => "deny",
        (ConfirmMode::Network | ConfirmMode::Screenshot, 2) => "always",
        (ConfirmMode::Camera, _) => "allow",
        _ => "once",
    }
}

pub(super) fn action(mode: ConfirmMode, hit: Option<&HitInfo>) -> Option<usize> {
    let target = hit?.name.as_deref()?;
    (0..mode.permission_actions()?.len()).find(|&i| name(mode, i) == target)
}

pub(super) fn layout(
    text: &TextRenderer,
    theme: Theme,
    buttons: &Buttons,
    app: &str,
    mode: ConfirmMode,
    output_scale: f32,
) -> LayoutOutput {
    let count = mode.permission_actions().expect("permission card").len();
    let width = NETWORK_WIDTH as i32;
    let height = NETWORK_HEIGHT as i32;

    let labels = if mode == ConfirmMode::Screenshot {
        use picker_l10n::{Key, t};
        [
            t(Key::PickerPermTitle),
            t(Key::PickerPermScreenshotHeading),
            t(Key::PickerPermScreenshotRequest),
            t(Key::PickerPermScreenshotNote),
            t(Key::PickerPermDeny),
            t(Key::PickerPermOnce),
            t(Key::PickerPermAlways),
        ]
    } else if mode == ConfirmMode::Camera {
        camera_labels()
    } else {
        network_labels()
    };
    let body = TextStyle::new(12.0, 18.0, "Inter");
    let app_style = body.weight(WEIGHT_LABEL);
    let btn_style = TextStyle::new(12.0, 18.0, "Inter").weight(WEIGHT_LABEL);

    let mut btn_row = Element::row()
        .w_full()
        .justify_content(LayoutJustify::END)
        .gap(NETWORK_BUTTON_GAP as f32);
    for (index, label) in labels[labels.len() - count..].iter().enumerate() {
        let (fill, foreground) = if index + 1 == count {
            (theme.accent, theme.on_accent)
        } else {
            (theme.card(), theme.text)
        };
        let variant = if index + 1 == count {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Secondary
        };
        let hovered = buttons.hover == Some(index);
        let opts = ControlOpts::named(name(mode, index))
            .focused(buttons.focus == Some(index))
            .hovered(hovered)
            .pressed(buttons.pressed == Some(index) && hovered);
        let b = chrome::control(
            &theme,
            opts,
            variant,
            label.clone(),
            NETWORK_BUTTON_H as f32,
            0.,
        )
        .w(NETWORK_BUTTON_W as f32)
        .radius(8.)
        .bg(if hovered && index + 1 != count {
            theme.studio_card(true)
        } else {
            fill
        })
        .child(
            Element::label(
                SceneLabel::new(label.clone(), btn_style)
                    .color(foreground)
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            )
            .h_full(),
        );
        btn_row = btn_row.child(b);
    }

    let root = Element::column()
        .size(width as f32, height as f32)
        .bg(theme.surface)
        .padding(22.0, NETWORK_INSET as f32, 20.0, NETWORK_INSET as f32)
        .child(
            Element::text(
                labels[1].clone(),
                TextStyle::new(18.0, 24.0, "Inter").weight(WEIGHT_TITLE),
            )
            .h(24.0)
            .text_color(theme.text)
            .single_line(),
        )
        .child(
            Element::row()
                .w_full()
                .margin(9.0, 0.0, 0.0, 0.0)
                .child(
                    Element::text(app, app_style)
                        .max_w(200.)
                        .min_w(0.)
                        .text_color(theme.text)
                        .single_line(),
                )
                .child(
                    Element::text(format!(" {}", labels[2]), body)
                        .text_color(theme.text_2)
                        .single_line()
                        .flex_1()
                        .min_w(0.0),
                ),
        )
        .child(
            Element::text(labels[3].clone(), body)
                .margin(9.0, 0.0, 0.0, 0.0)
                .text_color(theme.text_2)
                .max_lines(2),
        )
        .child(Element::spacer())
        .child(btn_row);

    layout_at_scale(
        root,
        width,
        height,
        Some(text),
        &mut IdGen::new(1),
        output_scale,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permission_geometry_matches_studio_at_all_scales() {
        let text = TextRenderer::new();
        for scale in [1., 1.25, 1.5, 2.] {
            for mode in [
                ConfirmMode::Screenshot,
                ConfirmMode::Network,
                ConfirmMode::Camera,
            ] {
                let output = layout(
                    &text,
                    Theme::from(&Settings::default()),
                    &Buttons::default(),
                    &"a".repeat(200),
                    mode,
                    scale,
                );
                let actions = mode.permission_actions().unwrap();
                for i in 0..actions.len() {
                    let r = output.rect(name(mode, i)).unwrap();
                    assert_eq!(
                        (r.left, r.top, r.width(), r.height()),
                        (328 - 104 * (actions.len() - 1 - i) as i32, 142, 96, 32)
                    );
                }
                if mode == ConfirmMode::Screenshot {
                    assert_eq!(actions, [11, 0, 10]);
                    assert!(output.rect("always").is_some());
                }
            }
        }
    }
}
