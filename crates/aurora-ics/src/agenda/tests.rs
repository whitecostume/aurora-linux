use super::*;

#[test]
fn repeats_skip_missing_calendar_dates_and_keep_wall_time() {
    let mut series = CalendarSeries {
        id: 1,
        event: CalendarEvent {
            title: "Meeting".into(),
            date: "2024-02-29".into(),
            start: "09:00".into(),
            end: "10:00".into(),
        },
        zone: "America/New_York".into(),
        repeat: CalendarRepeat::Yearly,
    };
    let date = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
    assert!(!occurs(&series, date(2025, 2, 28)));
    assert!(occurs(&series, date(2028, 2, 29)));
    series.repeat = CalendarRepeat::Monthly;
    assert!(!occurs(&series, date(2025, 2, 28)));
    assert!(occurs(&series, date(2025, 3, 29)));
    series.repeat = CalendarRepeat::Weekly;
    assert!(!occurs(&series, date(2024, 2, 22)));
    let agenda = Agenda {
        series: vec![series],
        legacy: Vec::new(),
        imported: Vec::new(),
    };
    assert_eq!(agenda.on(date(2024, 3, 14))[0].event.start, "09:00");
}
