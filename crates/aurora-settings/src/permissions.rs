//! Application list and scoped permission detail. Reuse settings.html .card,
//! .row and .sw plus the settings-v2 .subview-back control. All hit targets
//! come from the same Flex solution as the displayed rows.
use super::{
    Action, AppId, SandboxApp, SandboxSummary,
    power_profile::IconCache,
    tr::{self, Key as K},
};
use aurora_common::theme::Theme;
use aurora_text::{TextRenderer, TextStyle, WEIGHT_LABEL, WEIGHT_TITLE};
use aurora_ui::{
    flex::{
        Element as E, LayoutAlignItems as Align, LayoutJustify as Justify, LayoutOutput,
        layout_at_scale,
    },
    scene::{IdGen, SceneImage},
    widgets::{self, ButtonVariant, ControlOpts, chrome},
};

#[derive(Default)]
pub(super) struct View {
    pub selected: Option<AppId>,
    pub hover: Option<Action>,
    pub pressed: Option<Action>,
    pub launches: Vec<String>,
}

impl View {
    pub fn refresh(&mut self, summary: &SandboxSummary) {
        if let Some(id) = &self.selected {
            if summary.apps.iter().any(|app| app.id == *id) {
                self.launches = super::load_recent_launches(id);
            } else {
                *self = Self::default();
            }
        }
    }
}

pub(super) struct Page<'a> {
    pub apps: &'a [SandboxApp],
    pub view: &'a View,
    pub icons: &'a mut IconCache,
    pub theme: &'a Theme,
    pub text: &'a TextRenderer,
    pub scale: f32,
    pub output_scale: f32,
    pub focus: Option<&'a Action>,
}

impl Page<'_> {
    fn label(&self, text: impl Into<String>, size: f32, line: f32, muted: bool) -> E {
        let style = TextStyle::new(size * self.scale, line * self.scale, "Inter");
        E::text(
            text.into(),
            if muted {
                style
            } else {
                style.weight(WEIGHT_LABEL)
            },
        )
        .text_color(if muted {
            self.theme.text_3
        } else {
            self.theme.text
        })
        .min_w(0.)
    }

    fn icon(&mut self, app: &SandboxApp, edge: f32) -> E {
        let side = edge * self.scale;
        let pixels = (side * self.output_scale).ceil() as u32;
        let icon = app
            .icon
            .as_ref()
            .and_then(|path| self.icons.get(path, pixels));
        let tile = if let Some(icon) = icon {
            E::image(SceneImage::Rgba {
                width: icon.width,
                height: icon.height,
                pixels: icon.pixels.as_slice().into(),
            })
        } else {
            let initial = app
                .name
                .rsplit('.')
                .next()
                .unwrap_or(&app.name)
                .chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string();
            E::row()
                .radius(side * 0.28)
                .bg(self.theme.accent_soft)
                .align_items(Align::CENTER)
                .justify_content(Justify::CENTER)
                .child(
                    self.label(initial, edge * 0.45, edge * 0.65, false)
                        .text_color(self.theme.accent)
                        .single_line(),
                )
        };
        tile.size(side, side).clip().flex_shrink(0.)
    }

    fn card(&self) -> E {
        E::column()
            .w_full()
            .padding(
                6. * self.scale,
                8. * self.scale,
                6. * self.scale,
                8. * self.scale,
            )
            .radius(14.)
            .bg(self.theme.card())
            .border(self.theme.hairline, 1.)
            .flex_shrink(0.)
    }

    fn opts(&self, name: &str, action: &Action) -> ControlOpts {
        ControlOpts::named(name)
            .focused(self.focus == Some(action))
            .hovered(self.view.hover.as_ref() == Some(action))
            .pressed(
                self.view.pressed.as_ref() == Some(action)
                    && self.view.hover.as_ref() == Some(action),
            )
    }

    fn identity(&mut self, app: &SandboxApp, large: bool, distinguish: bool) -> E {
        let mut copy = E::column().flex_1().min_w(0.).gap(2. * self.scale).child(
            self.label(
                &app.name,
                if large { 16. } else { 12. },
                if large { 23. } else { 18. },
                false,
            )
            .max_lines(2),
        );
        if (large || distinguish) && app.name != app.id.as_str() {
            copy = copy.child(self.label(app.id.to_string(), 10., 15., true).max_lines(2));
        }
        E::row()
            .flex_1()
            .min_w(0.)
            .gap(12. * self.scale)
            .align_items(Align::CENTER)
            .child(self.icon(app, if large { 42. } else { 32. }))
            .child(copy)
    }

    fn divider(&self) -> E {
        E::box_()
            .h(1.)
            .margin(0., 10., 0., 10.)
            .bg(self.theme.hairline)
    }

    fn list(&mut self, controls: &mut Vec<(String, Action)>) -> E {
        let mut card = self.card();
        if self.apps.is_empty() {
            return card.child(
                E::column()
                    .p(16.)
                    .gap(4.)
                    .child(self.label(tr::t(K::NoAppSpaces), 13., 20., false))
                    .child(self.label(tr::t(K::NoAppSpacesDetail), 11., 17., true)),
            );
        }
        for (index, app) in self.apps.iter().enumerate() {
            if index > 0 {
                card = card.child(self.divider());
            }
            let action = Action::PermissionOpen(app.id.clone());
            let name = format!("open-{index}");
            let row = chrome::control(
                self.theme,
                self.opts(&name, &action),
                ButtonVariant::Ghost,
                &app.name,
                56. * self.scale,
                10. * self.scale,
            )
            .h_auto()
            .min_h(56. * self.scale)
            .padding(
                9. * self.scale,
                10. * self.scale,
                9. * self.scale,
                10. * self.scale,
            )
            .child(
                self.identity(
                    app,
                    false,
                    index
                        .checked_sub(1)
                        .and_then(|i| self.apps.get(i))
                        .is_some_and(|a| a.name == app.name)
                        || self.apps.get(index + 1).is_some_and(|a| a.name == app.name),
                ),
            )
            .child(self.label("›", 20., 24., true).single_line());
            card = card.child(row);
            controls.push((name, action));
        }
        card
    }

    fn detail(&mut self, app: &SandboxApp, controls: &mut Vec<(String, Action)>) -> E {
        let back = Action::PermissionBack;
        let label = tr::t(K::AccountBack);
        let button = chrome::control(
            self.theme,
            self.opts("back", &back),
            ButtonVariant::Secondary,
            &label,
            26. * self.scale,
            10. * self.scale,
        )
        .align_self(Align::CENTER)
        .child(
            self.label(format!("‹ {label}"), 11., 16., false)
                .single_line(),
        );
        controls.push(("back".into(), back));
        let header = E::row()
            .align_items(Align::CENTER)
            .gap(16. * self.scale)
            .child(button)
            .child(self.identity(app, true, false));
        let mut card = self.card();
        let mut options = vec![(
            "network",
            Action::AppNetwork(app.id.clone()),
            app.network,
            tr::t(K::PermissionNetwork),
            tr::one(
                if app.network {
                    K::NetworkPolicyOn
                } else {
                    K::NetworkPolicyOff
                },
                app.memory_mb,
            ),
        )];
        if let Some(access) = &app.screenshot {
            options.push((
                "screenshot",
                Action::AppScreenshot(app.id.clone()),
                access.enabled,
                tr::t(K::PermissionScreen),
                tr::t(if access.enabled {
                    K::ScreenshotPolicyOn
                } else {
                    K::ScreenshotPolicyOff
                }),
            ));
        }
        for (index, (name, action, enabled, title, description)) in options.into_iter().enumerate()
        {
            if index > 0 {
                card = card.child(self.divider());
            }
            let desc = E::column()
                .min_w(0.)
                .flex_1()
                .gap(self.scale)
                .child(self.label(&title, 11.5, 17., false))
                .child(self.label(description, 10., 15., true));
            let toggle = widgets::switch(
                self.theme,
                enabled,
                title,
                self.scale,
                self.opts(&format!("{name}-toggle"), &action),
            )
            .flex_shrink(0.);
            card = card.child(
                E::row()
                    .name(name)
                    .interactive()
                    .cursor(aurora_ui::scene::CursorHint::Pointer)
                    .bg(if self.view.pressed.as_ref() == Some(&action) {
                        self.theme.accent_soft
                    } else if self.view.hover.as_ref() == Some(&action) {
                        self.theme.card_hover()
                    } else {
                        [0; 4]
                    })
                    .radius(7.)
                    .align_items(Align::CENTER)
                    .gap(12. * self.scale)
                    .padding(
                        10. * self.scale,
                        10. * self.scale,
                        10. * self.scale,
                        10. * self.scale,
                    )
                    .child(desc)
                    .child(toggle),
            );
            controls.push((name.into(), action));
        }
        let mut page = E::column().gap(16. * self.scale).child(header).child(card);
        if !self.view.launches.is_empty() {
            let mut activity = self.card().padding(14., 16., 14., 16.).gap(8.).child(
                E::text(
                    tr::t(K::RecentLaunches),
                    TextStyle::new(12. * self.scale, 18. * self.scale, "Inter")
                        .weight(WEIGHT_TITLE),
                )
                .text_color(self.theme.text),
            );
            for program in &self.view.launches {
                activity = activity.child(self.label(program, 10., 15., true).max_lines(2));
            }
            page = page.child(activity);
        }
        page
    }

    pub fn layout(mut self, width: i32) -> (LayoutOutput, Vec<(String, Action)>) {
        let mut controls = Vec::new();
        let selected = self
            .view
            .selected
            .as_ref()
            .and_then(|id| self.apps.iter().find(|a| a.id == *id));
        let root = if let Some(app) = selected {
            self.detail(app, &mut controls)
        } else {
            self.list(&mut controls)
        };
        let page = layout_at_scale(
            root.w(width as f32).h_auto(),
            width,
            1,
            Some(self.text),
            &mut IdGen::new(1),
            self.output_scale,
        );
        (page, controls)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ScreenshotAccess, Settings};

    fn app(id: &str, screenshot: bool) -> SandboxApp {
        SandboxApp {
            id: AppId::parse(id).unwrap(),
            name: "Same name".into(),
            icon: None,
            network: false,
            memory_mb: 2048,
            screenshot: screenshot.then(|| ScreenshotAccess {
                path: "/example".into(),
                generation: "test".into(),
                enabled: false,
            }),
        }
    }

    #[test]
    fn list_opens_by_id_and_exposes_only_selected_controls() {
        let apps = [app("one", true), app("two", false)];
        let theme = Theme::from(&Settings::default());
        let text = TextRenderer::new();
        for output_scale in [1., 1.25, 1.5, 2.] {
            for (width, scale) in [(828, 1.), (458, 1.5)] {
                let mut icons = IconCache::default();
                let mut render = |selected| {
                    Page {
                        apps: &apps,
                        view: &View {
                            selected,
                            ..View::default()
                        },
                        icons: &mut icons,
                        theme: &theme,
                        text: &text,
                        scale,
                        output_scale,
                        focus: None,
                    }
                    .layout(width)
                };
                let (list, actions) = render(None);
                assert_eq!(actions.len(), 2);
                assert!(!list.rects.contains_key("network"));
                assert!(!list.rects.contains_key("screenshot"));
                assert!(list.rect("open-0").unwrap().bottom < list.rect("open-1").unwrap().top);
                for (index, app) in apps.iter().enumerate() {
                    assert!(actions[index].1 == Action::PermissionOpen(app.id.clone()));
                    let (detail, actions) = render(Some(app.id.clone()));
                    assert_eq!(actions.len(), if index == 0 { 3 } else { 2 });
                    assert!(actions[0].1 == Action::PermissionBack);
                    assert!(actions[1].1 == Action::AppNetwork(app.id.clone()));
                    assert!(!detail.rects.contains_key("open-0"));
                    let row = detail.rect("network").unwrap();
                    assert!(row.top > detail.rect("back").unwrap().bottom);
                    assert!(row.left >= 0 && row.right <= width);
                    if index == 0 {
                        assert!(actions[2].1 == Action::AppScreenshot(app.id.clone()));
                        assert!(detail.rect("screenshot").unwrap().top > row.bottom);
                    } else {
                        assert!(detail.rect("screenshot").is_none());
                    }
                }
            }
        }
    }
}
