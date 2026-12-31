#[test]
fn flathub_rankings_accept_single_and_multiple_categories() {
    let index = flathub_index(
            r#"{"hits":[
                {"app_id":"org.example.Web","name":"Browser","main_categories":"network"},
                {"app_id":"org.example.Notes","name":"Notes","main_categories":["office","utility"]},
                {"app_id":"org.example.OtherArch","name":"Other","arches":["unsupported"]}
            ]}"#,
        )
        .unwrap();
    let catalog = index.catalog().unwrap();
    assert_eq!(catalog.featured, ["org.example.Web", "org.example.Notes"]);
    assert_eq!(
        catalog.get("org.example.Web").unwrap().categories,
        ["network"]
    );
    assert_eq!(
        catalog.get("org.example.Notes").unwrap().categories,
        ["office", "utility"],
    );
    assert!(catalog.get("org.example.OtherArch").is_none());
}
