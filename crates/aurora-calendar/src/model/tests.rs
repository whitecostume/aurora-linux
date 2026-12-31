use super::*;

#[test]
fn december_grid_has_six_weeks_spanning_two_years() {
    let days = month_days(NaiveDate::from_ymd_opt(2026, 12, 8).unwrap());
    assert_eq!(days[0].to_string(), "2026-11-30");
    assert_eq!(days[41].to_string(), "2027-01-10");
}
