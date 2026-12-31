use super::*;

#[test]
fn parses_layout_dump_and_scene_json_targets() {
    let log = "\
layout name=toast.card x=6 y=6 w=336 h=61
layout name=toast.close x=313 y=17 w=18 h=18
layout name=toast.close x=313 y=19 w=18 h=18
";
    assert_eq!(
        find_layout_rect_in_text(log, "toast.close"),
        Some(LayoutRect {
            x: 313,
            y: 19,
            width: 18,
            height: 18,
        })
    );
    let json = r#"[{"id":1,"bounds":{"left":41,"top":288,"right":349,"bottom":292},"visible":{"left":41,"top":288,"right":349,"bottom":292},"interactive":true,"semantics":{"role":"slider","label":"quick.slider.volume","disabled":false}}]"#;
    assert_eq!(
        find_layout_rect_in_text(json, "quick.slider.volume"),
        Some(LayoutRect {
            x: 41,
            y: 288,
            width: 308,
            height: 4,
        })
    );
}

#[test]
fn parses_generic_layout_actions() {
    assert_eq!(
        parse_layout_action("60:hover:toast.card").unwrap(),
        LayoutAction {
            frame: 60,
            target: "toast.card".into(),
            kind: LayoutActionKind::Hover,
        }
    );
    assert_eq!(
        parse_layout_action("60:click:toast.close").unwrap(),
        LayoutAction {
            frame: 60,
            target: "toast.close".into(),
            kind: LayoutActionKind::Click,
        }
    );
    assert_eq!(
        parse_layout_action("70:drag:quick.slider.volume:0.52->0.93").unwrap(),
        LayoutAction {
            frame: 70,
            target: "quick.slider.volume".into(),
            kind: LayoutActionKind::Drag {
                start: 0.52,
                end: 0.93,
            },
        }
    );
}
