use super::*;
use aurora_common::{settings::Settings, theme::Theme};

#[test]
fn row_and_column_flexbox_computes_exact_rects_and_names() {
    let root = Element::column()
        .size(400.0, 200.0)
        .p(16.0)
        .gap(8.0)
        .bg([20, 20, 20, 255])
        .child(Element::box_().h(32.0).w_full().name("header"))
        .child(
            Element::row()
                .w_full()
                .flex_1()
                .gap(12.0)
                .child(Element::box_().w(100.0).h_full().name("sidebar"))
                .child(Element::box_().flex_1().h_full().name("content")),
        );

    let out = layout_to_scene(root, 400, 200, None);
    assert_eq!(out.rect("header"), Some(SceneRect::xywh(16, 16, 368, 32)));
    // Remaining height = 200 - 32 (padding) - 32 (header) - 8 (gap) = 128
    assert_eq!(out.rect("sidebar"), Some(SceneRect::xywh(16, 56, 100, 128)));
    // Remaining width = 368 - 100 - 12 = 256
    assert_eq!(
        out.rect("content"),
        Some(SceneRect::xywh(128, 56, 256, 128))
    );

    let snap = out.root.snapshot(&Theme::from(&Settings::default()));
    assert!(snap.layout_json().is_ok());
}

#[test]
fn css_grid_distributes_fractional_columns_and_rows() {
    let mut grid = Element::grid_fr(7, 2).size(700.0, 200.0).gap(0.0);
    for i in 0..14 {
        grid = grid.child(Element::box_().name(format!("cell.{i}")));
    }
    let out = layout_to_scene(grid, 700, 200, None);
    assert_eq!(out.rect("cell.0"), Some(SceneRect::xywh(0, 0, 100, 100)));
    assert_eq!(out.rect("cell.6"), Some(SceneRect::xywh(600, 0, 100, 100)));
    assert_eq!(
        out.rect("cell.13"),
        Some(SceneRect::xywh(600, 100, 100, 100))
    );
}

#[test]
fn text_elements_measure_and_participate_in_layout() {
    let style = TextStyle::new(14.0, 20.0, "Inter");
    let root = Element::column()
        .w(240.0)
        .h(120.0)
        .p(12.0)
        .gap(6.0)
        .child(
            Element::text("Hello Aurora", style)
                .single_line()
                .name("title"),
        )
        .child(
            Element::text("Second line", style)
                .single_line()
                .name("sub"),
        );
    let out = layout_to_scene(root, 240, 120, None);
    let title = out.rect("title").expect("title rect");
    let sub = out.rect("sub").expect("sub rect");
    assert_eq!(title.left, 12);
    assert_eq!(title.top, 12);
    assert_eq!(title.height(), 20);
    assert_eq!(sub.top, title.bottom + 6);
}
