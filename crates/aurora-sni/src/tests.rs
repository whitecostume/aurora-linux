use super::*;

#[test]
fn validates_strict_sni_item_bus_names() {
    assert!(is_sni_item_bus_name("org.kde.StatusNotifierItem-740462-1"));
    assert!(is_sni_item_bus_name("org.kde.StatusNotifierItem-3-12"));
    assert!(!is_sni_item_bus_name("org.kde.StatusNotifierWatcher"));
    assert!(!is_sni_item_bus_name("org.kde.StatusNotifierItem-"));
    assert!(!is_sni_item_bus_name("org.kde.StatusNotifierItem-123"));
    assert!(!is_sni_item_bus_name("org.kde.StatusNotifierItem-123-abc"));
    assert!(!is_sni_item_bus_name(
        "org.kde.StatusNotifierItem-123-1-extra"
    ));
    assert!(!is_sni_item_bus_name("org.kde.kwalletd5"));
}

#[test]
fn converts_argb32_to_rgba() {
    let converted = argb32_to_rgba(2, 1, &[0xFF, 0x10, 0x20, 0x30, 0x80, 0xAA, 0xBB, 0xCC]);
    assert_eq!(converted.width, 2);
    assert_eq!(converted.height, 1);
    assert_eq!(
        converted.pixels,
        vec![0x10, 0x20, 0x30, 0xFF, 0xAA, 0xBB, 0xCC, 0x80]
    );
}

#[test]
fn strips_gtk_and_qt_mnemonics() {
    assert_eq!(strip_mnemonic("_Quit"), "Quit");
    assert_eq!(strip_mnemonic("Show__Hide"), "Show_Hide");
    assert_eq!(strip_mnemonic("QQ Music"), "QQ Music");
}

#[test]
fn preserves_inline_and_lazy_submenus() {
    let node = |id: i32, lazy: bool, children: Vec<OwnedValue>| {
        let mut props = HashMap::new();
        props.insert(
            "label".to_string(),
            OwnedValue::try_from(Value::from("Status")).unwrap(),
        );
        if lazy {
            props.insert(
                "children-display".to_string(),
                OwnedValue::try_from(Value::from("submenu")).unwrap(),
            );
        }
        OwnedValue::try_from(Value::from((id, props, children))).unwrap()
    };
    let parsed = parse_dbusmenu_children(&[
        node(1, false, vec![node(12, false, vec![])]),
        node(2, true, vec![]),
    ]);
    assert!(parsed[0].submenu && parsed[1].submenu);
    assert_eq!(parsed[0].children[0].id, 12);
    assert!(!parsed[0].children[0].submenu);
    assert!(parsed[1].children.is_empty());
}

#[test]
fn parses_dbusmenu_rows_and_collapses_separators() {
    let make_row = |id: i32, entries: Vec<(&str, Value<'static>)>| -> OwnedValue {
        let map: HashMap<String, OwnedValue> = entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), OwnedValue::try_from(v).unwrap()))
            .collect();
        let empty: Vec<OwnedValue> = Vec::new();
        OwnedValue::try_from(Value::from((id, map, empty))).unwrap()
    };
    let children = vec![
        make_row(1, vec![("type", Value::from("separator"))]),
        make_row(2, vec![("label", Value::from("_About"))]),
        make_row(
            3,
            vec![
                ("label", Value::from("Hidden")),
                ("visible", Value::from(false)),
            ],
        ),
        make_row(4, vec![("type", Value::from("separator"))]),
        make_row(5, vec![("type", Value::from("separator"))]),
        make_row(
            6,
            vec![
                ("label", Value::from("Quit")),
                ("enabled", Value::from(true)),
            ],
        ),
        make_row(7, vec![("type", Value::from("separator"))]),
    ];
    let parsed = parse_dbusmenu_children(&children);
    assert_eq!(parsed.len(), 3);
    assert_eq!(parsed[0].label, "About");
    assert!(parsed[1].is_separator);
    assert_eq!(parsed[2].id, 6);
    assert_eq!(parsed[2].label, "Quit");
}
