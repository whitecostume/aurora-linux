use super::*;
use chrono::FixedOffset;

/// A document with one event, as a calendar application writes it.
const ONE_EVENT: &str = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Aurora//Calendar//EN\r\n\
BEGIN:VEVENT\r\n\
UID:1@aurora\r\n\
DTSTAMP:20261201T090000Z\r\n\
DTSTART:20261204T160000\r\n\
DTEND:20261204T170000\r\n\
SUMMARY:设计评审\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

#[test]
fn one_event_is_read_with_its_time_range() {
    let events = parse(ONE_EVENT);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].title, "设计评审");
    assert_eq!(events[0].date, "2026-12-04");
    assert_eq!(events[0].start, "16:00");
    assert_eq!(events[0].end, "17:00");
    assert_eq!(events[0].time_label(), "16:00 – 17:00");
}

#[test]
fn a_whole_day_event_has_a_date_and_no_time() {
    let text = "BEGIN:VEVENT\r\n\
DTSTART;VALUE=DATE:20261225\r\n\
SUMMARY:假期\r\n\
END:VEVENT\r\n";
    let events = parse(text);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].date, "2026-12-25");
    assert_eq!(events[0].start, "");
    assert_eq!(events[0].end, "");
    assert_eq!(events[0].time_label(), "");
}

#[test]
fn a_folded_summary_arrives_whole() {
    // The continuation starts with a space, which is folding punctuation,
    // not part of the title. A Rust `\` line continuation eats leading
    // whitespace, so the fixture is concatenated instead of written as one
    // multi-line literal — that is how the first version of this test
    // passed on an unfolded string and proved nothing.
    let text = concat!(
        "BEGIN:VEVENT\r\n",
        "DTSTART:20261204T160000\r\n",
        "SUMMARY:这是一个很长的标题，长到需要\r\n",
        " 折行才能在七十五字节内写完\r\n",
        "END:VEVENT\r\n",
    );
    let events = parse(text);
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].title,
        "这是一个很长的标题，长到需要折行才能在七十五字节内写完"
    );
}

#[test]
fn a_tab_folds_a_line_too() {
    let text = "BEGIN:VEVENT\r\nDTSTART:20261204T160000\r\nSUMMARY:abc\r\n\tdef\r\nEND:VEVENT\r\n";
    assert_eq!(parse(text)[0].title, "abcdef");
}

#[test]
fn text_escapes_are_undone() {
    let text = "BEGIN:VEVENT\r\n\
DTSTART:20261204T160000\r\n\
SUMMARY:预算\\, 评审\\; 第二轮\\n会议室 A\r\n\
END:VEVENT\r\n";
    let events = parse(text);
    assert_eq!(events[0].title, "预算, 评审; 第二轮 会议室 A");
}

#[test]
fn a_utc_time_is_converted_rather_than_taken_literally() {
    // 09:00Z at +02:00 is 11:00 local; the date follows the clock across
    // midnight, which is what makes the conversion worth doing.
    let offset = FixedOffset::east_opt(2 * 3600).unwrap();
    let to_local = |naive: NaiveDateTime| {
        Utc.from_utc_datetime(&naive)
            .with_timezone(&offset)
            .naive_local()
    };
    let morning = "BEGIN:VEVENT\r\n\
DTSTART:20261204T090000Z\r\n\
SUMMARY:晨会\r\n\
END:VEVENT\r\n";
    let events = parse_with(morning, to_local);
    assert_eq!(events[0].date, "2026-12-04");
    assert_eq!(events[0].start, "11:00");

    let late = "BEGIN:VEVENT\r\n\
DTSTART:20261204T230000Z\r\n\
SUMMARY:夜班\r\n\
END:VEVENT\r\n";
    let events = parse_with(late, to_local);
    assert_eq!(events[0].date, "2026-12-05", "the date crosses midnight");
    assert_eq!(events[0].start, "01:00");
}

#[test]
fn several_events_across_several_files_are_sorted() {
    let a = "BEGIN:VEVENT\r\nDTSTART:20261210T090000\r\nSUMMARY:后\r\nEND:VEVENT\r\n";
    let b = "BEGIN:VEVENT\r\nDTSTART:20261204T160000\r\nSUMMARY:前\r\nEND:VEVENT\r\n";
    let mut events = parse(a);
    events.extend(parse(b));
    sort(&mut events);
    assert_eq!(events[0].title, "前");
    assert_eq!(events[1].title, "后");
}

#[test]
fn a_broken_event_does_not_take_its_neighbours_down() {
    let text = "BEGIN:VEVENT\r\n\
DTSTART:20261204T160000\r\n\
SUMMARY:好的\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
DTSTART:2026-12-04\r\n\
SUMMARY:坏日期\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
DTSTART:20261204T180000\r\n\
END:VEVENT\r\n";
    let events = parse(text);
    assert_eq!(events.len(), 1, "only the well-formed event survives");
    assert_eq!(events[0].title, "好的");
}

#[test]
fn an_impossible_date_is_rejected() {
    // 30 February is not a date; the flyout must not show it on 2 March.
    assert!(parse_stamp("20260230").is_none());
    assert!(parse_stamp("20261301").is_none());
    assert!(parse_stamp("20261204T250000").is_none());
    assert!(parse_stamp("20261204T166000").is_none());
    assert!(parse_stamp("").is_none());
    assert!(parse_stamp("202612").is_none());
}

#[test]
fn a_multi_day_event_shows_only_its_start_day() {
    let text = "BEGIN:VEVENT\r\n\
DTSTART;VALUE=DATE:20261220\r\n\
DTEND;VALUE=DATE:20261227\r\n\
SUMMARY:休假\r\n\
END:VEVENT\r\n";
    let events = parse(text);
    // A week-long event is one row on its first day, not a time that reads
    // as if it ended at midnight on the day it began.
    assert_eq!(events[0].date, "2026-12-20");
    assert_eq!(events[0].start, "");
    assert_eq!(events[0].end, "");
}

#[test]
fn a_recurring_event_keeps_its_first_occurrence() {
    // Expansion is out of scope; the event must not vanish entirely.
    let text = "BEGIN:VEVENT\r\n\
DTSTART:20261204T090000\r\n\
RRULE:FREQ=WEEKLY;COUNT=10\r\n\
SUMMARY:周会\r\n\
END:VEVENT\r\n";
    let events = parse(text);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].date, "2026-12-04");
}

#[test]
fn a_directory_of_files_loads_and_a_missing_one_is_empty() {
    let dir = env::temp_dir().join(format!("aurora-ics-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("work.ics"), ONE_EVENT).unwrap();
    fs::write(
        dir.join("home.ics"),
        "BEGIN:VEVENT\r\nDTSTART:20261201T080000\r\nSUMMARY:早餐\r\nEND:VEVENT\r\n",
    )
    .unwrap();
    // A non-.ics file and an unreadable one are ignored rather than fatal.
    fs::write(dir.join("notes.txt"), "not a calendar").unwrap();
    let events = load_dir(&dir);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].date, "2026-12-01", "sorted across files");
    assert_eq!(events[1].date, "2026-12-04");
    let _ = fs::remove_dir_all(&dir);

    assert!(load_dir(Path::new("/definitely/not/a/calendar")).is_empty());
}
