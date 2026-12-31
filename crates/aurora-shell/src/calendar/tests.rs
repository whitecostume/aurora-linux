use super::*;

#[test]
fn the_designs_panel_size_is_324_by_14() {
    // `.cal { width:324px; padding:14px }`.
    assert_eq!(WIDTH, 324);
    assert_eq!(PAD, 14);
    // Two events — the design's own screenshot — is the reference height.
    let rows = month_grid(2026, 12, None, &[]).days.len() as i32 / 7;
    assert_eq!(rows, 5);
    let layout = Layout::new(1.0, rows, 2, 13, 900);
    assert_eq!(layout.grid_y, 60);
    assert_eq!(layout.event_height, 85);
    assert_eq!(layout.height, 329);
}

#[test]
fn a_month_begins_on_its_own_weekday() {
    // 2026-12-01 is a Tuesday: one blank before it in a Monday-first grid.
    let december = month_grid(2026, 12, None, &[]);
    assert_eq!(december.days[0].day, None);
    assert_eq!(december.days[1].day, Some(1));
    assert_eq!(weekday(2026, 12, 1), 1, "Tuesday is index 1");
    // 2026-06-01 is a Monday: no blank at all.
    let june = month_grid(2026, 6, None, &[]);
    assert_eq!(june.days[0].day, Some(1));
    assert_eq!(weekday(2026, 6, 1), 0);
    // 2026-03-01 is a Sunday: six blanks.
    let march = month_grid(2026, 3, None, &[]);
    assert_eq!(march.days[6].day, Some(1));
    assert_eq!(weekday(2026, 3, 1), 6);
}

#[test]
fn every_grid_is_a_whole_number_of_weeks() {
    // The panel's height is computed from the row count, so a ragged grid
    // would make the panel too short and clip the last week.
    for year in 2024..=2028 {
        for month in 1..=12 {
            let grid = month_grid(year, month, None, &[]);
            assert_eq!(grid.days.len() % 7, 0, "{year}-{month} is not whole weeks");
            let filled = grid.days.iter().filter(|day| day.day.is_some()).count();
            assert_eq!(filled as u32, days_in_month(year, month));
        }
    }
}

#[test]
fn february_follows_the_gregorian_leap_rule() {
    assert!(is_leap(2024));
    assert!(!is_leap(2025));
    assert!(!is_leap(2100), "a century that is not a multiple of 400");
    assert!(is_leap(2000));
    assert_eq!(days_in_month(2024, 2), 29);
    assert_eq!(days_in_month(2025, 2), 28);
    assert_eq!(days_in_month(2100, 2), 28);
}

#[test]
fn the_selected_day_and_event_dots_are_facts_not_decorations() {
    let grid = month_grid(2026, 12, Some((2026, 12, 4)), &[4, 9, 16, 24]);
    let marked: Vec<u32> = grid
        .days
        .iter()
        .filter(|day| day.has_event)
        .filter_map(|day| day.day)
        .collect();
    assert_eq!(marked, [4, 9, 16, 24]);
    let today: Vec<u32> = grid
        .days
        .iter()
        .filter(|day| day.today)
        .filter_map(|day| day.day)
        .collect();
    assert_eq!(today, [4]);
    // A month that is not the current one has no today cell, even when the
    // same day number exists.
    let other = month_grid(2026, 11, Some((2026, 12, 4)), &[]);
    assert!(!other.days.iter().any(|day| day.today));
}

#[test]
fn stepping_a_month_carries_the_year_both_ways() {
    assert_eq!(step(2026, 12, 1), (2027, 1));
    assert_eq!(step(2026, 1, -1), (2025, 12));
    assert_eq!(step(2026, 6, 0), (2026, 6));
    // Twelve steps is exactly a year, which catches a month-13 that only
    // carries when the step is one.
    assert_eq!(step(2026, 3, 12), (2027, 3));
    assert_eq!(step(2026, 3, -12), (2025, 3));
}

#[test]
fn the_panel_hangs_from_the_clock_and_stays_on_the_output() {
    // The design's calendar sits under the clock (`right:190px`), not under
    // the tray at the far right. At 1440 that is x = 926..1250.
    let clock = crate::chrome::ribbon_layout(1440, 4, 0, 32, 156, 10).clock;
    let (x, y) = panel_origin(1440);
    assert_eq!(x, 926);
    assert_eq!(x + WIDTH, 1250);
    // The calendar uses its own CSS right inset, independent of .c-right.
    assert_eq!(clock.x + clock.width, 1227.);
    assert_eq!(y, 38);
    // The clock above it stays readable: the panel starts below it.
    assert!(f64::from(y) > clock.y + clock.height);
    // The tray to the right stays uncovered.
    assert!(x + WIDTH < 1400);
    // On a narrow output the panel is pulled in rather than overhanging.
    let (x, _) = panel_origin(450);
    assert!(x >= 8);
    assert!(x + WIDTH <= 450 - 8);
}
