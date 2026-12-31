use super::*;
use aurora_apps::Icon;

#[test]
fn login_launches_use_the_normal_sandboxes() {
    let exe = Path::new("/usr/bin/aurora-appd");
    let mut app = AppEntry {
        id: "org.example.Test".into(),
        name: "Test".into(),
        comment: String::new(),
        icon: Icon::None,
        startup_wm_class: None,
        exec: vec!["/usr/bin/test-client".into(), "--login".into()],
        source: AppSource::System {
            desktop_file: "/etc/xdg/autostart/org.example.Test.desktop".into(),
        },
        categories: vec![],
        mime_types: vec![],
        terminal: false,
    };
    let command = launch_command(exe, &app).unwrap();
    assert_eq!(command.get_program(), exe.as_os_str());
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        [
            "run",
            "--id",
            "org.example.Test",
            "--",
            "/usr/bin/test-client",
            "--login"
        ]
    );
    app.source = AppSource::Flatpak {
        app_id: "org.example.Flatpak".into(),
    };
    assert_eq!(
        launch_command(exe, &app)
            .unwrap()
            .get_args()
            .collect::<Vec<_>>(),
        ["flatpak", "--id", "org.example.Flatpak"]
    );
    app.source = AppSource::AppImage {
        path: "/some/image.AppImage".into(),
    };
    assert_eq!(
        launch_command(exe, &app)
            .unwrap()
            .get_args()
            .collect::<Vec<_>>(),
        ["app-image", "--id", "org.example.Test"]
    );
}
