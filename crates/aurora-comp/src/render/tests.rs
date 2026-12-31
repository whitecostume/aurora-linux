use super::*;

#[test]
fn glass_damage_is_relative_to_the_element_and_includes_the_filter_guard() {
    let panel = Rectangle::new((100, 200).into(), (300, 44).into());
    let sample = sample_extent(panel, effects::Filter::for_layer("aurora-ribbon", 1.));
    let window = Rectangle::new((-50, 150).into(), (900, 500).into());
    let changed =
        |x, y| intersects_sample(window, sample, Rectangle::new((x, y).into(), (1, 1).into()));
    assert!(changed(150, 50));
    assert!(changed(148, 48));
    assert!(changed(451, 95));
    assert!(changed(73, 50));
    assert!(!changed(72, 50));
    assert!(changed(150, 170));
    assert!(!changed(150, 171));
    assert!(!changed(700, 200));
}

#[test]
fn disjoint_regions_preserve_exact_union_without_aabb_bloat() {
    let preview = Rectangle::new((0, 64).into(), (1440, 1736).into());
    let window = Rectangle::new((800, 400).into(), (1400, 900).into());
    let parts = disjoint_regions([preview, window]);
    // Pairwise disjoint.
    for (i, a) in parts.iter().enumerate() {
        for b in &parts[i + 1..] {
            assert!(!a.overlaps(*b), "overlap between {a:?} and {b:?}");
        }
    }
    // Exact area equals |A| + |B| - |A ∩ B|, strictly smaller than AABB merge.
    let area = |r: Region| i64::from(r.size.w) * i64::from(r.size.h);
    let total: i64 = parts.iter().copied().map(area).sum();
    let expected = area(preview) + area(window) - area(preview.intersection(window).unwrap());
    let aabb = area(preview.merge(window));
    assert_eq!(total, expected);
    assert!(total < aabb);
}
