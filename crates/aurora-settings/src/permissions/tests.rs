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
