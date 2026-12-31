use super::*;

#[test]
fn remember_requires_a_single_current_choice() {
    let ids = valid_choices(vec!["org.example.View".into(), "remember\tforged".into()]);
    assert_eq!(
        selection("org.example.View\n", &ids),
        Some(("org.example.View", false))
    );
    assert_eq!(
        selection("remember\torg.example.View\n", &ids),
        Some(("org.example.View", true))
    );
    for invalid in [
        "",
        "remember\tforged",
        "org.example.View\nextra",
        "remember\t",
    ] {
        assert_eq!(selection(invalid, &ids), None);
    }
    assert_eq!(selection("remember\torg.example.View", &[]), None);
}
