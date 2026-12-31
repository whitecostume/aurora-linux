use super::*;

fn notice(at: u64, title: &str) -> Notice {
    Notice {
        app: "Aurora".to_string(),
        title: title.to_string(),
        body: String::new(),
        at,
        read: false,
    }
}

#[test]
fn the_history_is_capped_at_the_designs_hundred() {
    let mut history = History::default();
    for index in 0..(HISTORY_LIMIT + 20) {
        history.push(notice(index as u64, &format!("n{index}")));
    }
    assert_eq!(history.notices.len(), HISTORY_LIMIT);
    // The newest survived and the oldest were dropped.
    assert_eq!(history.notices.last().unwrap().title, "n119");
    assert_eq!(history.notices.first().unwrap().title, "n20");
}

#[test]
fn unread_counts_only_unread_and_clearing_read_state_works() {
    let mut history = History::default();
    history.push(notice(1, "a"));
    history.push(notice(2, "b"));
    assert_eq!(history.unread(), 2);
    history.mark_all_read();
    assert_eq!(history.unread(), 0);
    history.push(notice(3, "c"));
    assert_eq!(history.unread(), 1, "a new notice is unread again");
    history.clear();
    assert!(history.notices.is_empty());
    assert_eq!(history.unread(), 0);
}

#[test]
fn today_and_earlier_split_on_24_hours() {
    let now = 1_000_000u64;
    let day = 24 * 60 * 60;
    let mut history = History::default();
    history.push(notice(now - 3 * day, "old"));
    history.push(notice(now - day - 1, "yesterday"));
    history.push(notice(now - 60, "recent"));
    let today: Vec<&str> = history
        .today(now)
        .iter()
        .map(|n| n.title.as_str())
        .collect();
    let earlier: Vec<&str> = history
        .earlier(now)
        .iter()
        .map(|n| n.title.as_str())
        .collect();
    assert_eq!(today, ["recent"]);
    assert_eq!(earlier, ["yesterday", "old"], "newest first");
}

#[test]
fn a_time_stamp_shows_a_clock_for_today_and_a_date_otherwise() {
    let now = 1_700_000_000u64;
    let recent = notice(now - 60, "r");
    let stamp = recent.stamp(now);
    assert_eq!(stamp.len(), 5, "HH:MM: {stamp}");
    assert_eq!(stamp.as_bytes()[2], b':');

    let old = notice(now - 3 * 24 * 60 * 60, "o");
    let stamp = old.stamp(now);
    assert_eq!(stamp.len(), 5, "MM-DD: {stamp}");
    assert_eq!(stamp.as_bytes()[2], b'-');
}

#[test]
fn the_civil_date_conversion_matches_known_dates() {
    // Pinned against dates a person can check: day 0 is the Unix epoch,
    // and 2024 and 2026 are leap and non-leap respectively.
    assert_eq!(civil_from_days(0), (1, 1), "1970-01-01");
    assert_eq!(civil_from_days(59), (3, 1), "1970-03-01");
    assert_eq!(civil_from_days(365), (1, 1), "1971-01-01");
    // 2024-02-29: 19 782 days after the epoch.
    assert_eq!(civil_from_days(19_782), (2, 29), "2024 is a leap year");
    // 2026-12-05: the day this was written (checked against `date -d`).
    assert_eq!(civil_from_days(20_792), (12, 5));
    // A date before the epoch still comes out sane.
    let (month, day) = civil_from_days(-1);
    assert_eq!((month, day), (12, 31), "1969-12-31");
}

#[test]
fn a_corrupt_file_loads_as_an_empty_history() {
    // `load` reads the real path, so only the parse path is exercised
    // here; a bad document must not panic.
    let parsed: Result<History, _> = serde_json::from_str("{not json");
    assert!(parsed.is_err());
    let empty: History = serde_json::from_str("{}").unwrap();
    assert!(empty.notices.is_empty());
}

#[test]
fn the_history_round_trips_through_json() {
    let mut history = History::default();
    history.push(notice(1_700_000_000, "Title"));
    let text = serde_json::to_string(&history).unwrap();
    let back: History = serde_json::from_str(&text).unwrap();
    assert_eq!(back, history);
    // A file written before `read`/`body` existed still loads.
    let old = r#"{"notices":[{"app":"A","title":"T","at":5}]}"#;
    let loaded: History = serde_json::from_str(old).unwrap();
    assert_eq!(loaded.notices[0].title, "T");
    assert!(!loaded.notices[0].read);
    assert!(loaded.notices[0].body.is_empty());
}
