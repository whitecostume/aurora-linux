use super::*;

#[test]
fn english_japanese_and_portuguese_start_on_sunday() {
    use i18n::Language;
    assert!(week_starts_sunday(Language::En));
    assert!(week_starts_sunday(Language::Ja));
    assert!(week_starts_sunday(Language::PtBr));
    for language in [
        Language::ZhCn,
        Language::It,
        Language::De,
        Language::Fr,
        Language::Es,
        Language::Ru,
    ] {
        assert!(!week_starts_sunday(language), "{language:?}");
    }
}

#[test]
fn the_sunday_first_grid_moves_the_leading_blanks() {
    use i18n::Language;
    // 2026-12-01 is a Tuesday: Monday-first has one blank, Sunday-first
    // has two, and the grid stays a whole number of weeks.
    i18n::set_language(Language::ZhCn);
    let monday = calendar_month_grid(2026, 12, None, &[]);
    assert_eq!(monday.days[0].day, None);
    assert_eq!(monday.days[1].day, Some(1));
    i18n::set_language(Language::En);
    let sunday = calendar_month_grid(2026, 12, None, &[]);
    assert_eq!(sunday.days[0].day, None);
    assert_eq!(sunday.days[1].day, None);
    assert_eq!(sunday.days[2].day, Some(1));
    assert_eq!(sunday.days.len() % 7, 0);
    // 2026-11-01 is a Sunday: it is the first cell, and the six Monday-
    // first blanks move to the end.
    let november = calendar_month_grid(2026, 11, None, &[]);
    assert_eq!(november.days[0].day, Some(1));
    assert_eq!(november.days.len() % 7, 0);
    // A 28-day February starting on Monday has no trailing blank in a
    // Monday-first grid; rebuilding must not drop a day.
    let february = calendar_month_grid(2027, 2, None, &[]);
    assert_eq!(february.days[0].day, None, "Sunday is blank");
    assert_eq!(february.days[1].day, Some(1), "Monday is the 1st");
    assert_eq!(february.days.len(), 35);
    assert_eq!(
        february.days.iter().filter(|day| day.day.is_some()).count(),
        28
    );
    i18n::set_language(Language::ZhCn);
}
