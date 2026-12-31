//! A light, read-only iCalendar reader.
//!
//! The plan's decision (Q14 / §4.10) is a small calendar that reads local
//! `.ics` files and nothing else: no CalDAV, no alarms, no recurrence
//! expansion. That is what this crate is — enough of RFC 5545 to show
//! `VEVENT`s on the ribbon's flyout, and nothing more.
//!
//! What it handles:
//!
//! - folded lines (a continuation begins with a space or a tab),
//! - `SUMMARY` with the RFC's `\\`, `\;`, `\,` and `\n` escapes,
//! - `DTSTART`/`DTEND` as `DATE` (`20261204`) or `DATE-TIME`
//!   (`20261204T160000`, optionally `Z` for UTC),
//! - several `VEVENT`s per file and several files per directory.
//!
//! What it deliberately does not handle, because each needs machinery the
//! session does not have yet:
//!
//! - `RRULE`: a weekly stand-up would otherwise appear once, on the day it
//!   started, which is a wrong answer rather than a missing one. Events with
//!   an `RRULE` are kept as their first occurrence and the limitation is
//!   noted in the plan — the flyout is a glance at today, not an agenda.
//! - `VTODO`, `VJOURNAL`, `VALARM`: not calendar entries.
//! - `TZID`: a named zone needs the system tz database and a DST rule. The
//!   wall-clock time as written is used instead, which is what a local-first
//!   calendar written by the same machine means in practice.
//!
//! A malformed event is skipped, not guessed at: an `.ics` with one broken
//! `VEVENT` still shows its other events.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use aurora_common::settings::CalendarEvent;
use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc};

mod agenda;
pub use agenda::{Agenda, Entry};

/// The directory the plan names: `$XDG_DATA_HOME/aurora/calendar`.
pub fn calendar_dir() -> Option<PathBuf> {
    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))?;
    Some(base.join("aurora").join("calendar"))
}

/// Every event in every `.ics` file under [`calendar_dir`], sorted.
///
/// A missing directory is an empty calendar rather than an error: a fresh
/// account has no calendar until something writes one.
pub fn load() -> Vec<CalendarEvent> {
    calendar_dir().map(|dir| load_dir(&dir)).unwrap_or_default()
}

/// Every event in the `.ics` files directly inside `dir`, sorted by date and
/// start time.
///
/// Files are read in name order so two events at the same minute keep a stable
/// order between runs, which is what makes the flyout's list predictable.
pub fn load_dir(dir: &Path) -> Vec<CalendarEvent> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = read
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("ics"))
        })
        .collect();
    paths.sort();
    let mut events: Vec<CalendarEvent> = Vec::new();
    for path in paths {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        events.extend(parse(&text));
    }
    sort(&mut events);
    events
}

/// Parse one iCalendar document.
pub fn parse(text: &str) -> Vec<CalendarEvent> {
    parse_with(text, |naive| {
        Utc.from_utc_datetime(&naive)
            .with_timezone(&Local)
            .naive_local()
    })
}

/// [`parse`], with UTC-to-local conversion supplied by the caller.
///
/// The closure exists so a test can pin the conversion to a fixed offset: the
/// host's zone is not part of what this crate promises, but "a `Z` time is
/// converted rather than taken literally" is.
fn parse_with<F>(text: &str, to_local: F) -> Vec<CalendarEvent>
where
    F: Fn(NaiveDateTime) -> NaiveDateTime,
{
    let mut events = Vec::new();
    let mut current: Option<Builder> = None;
    for line in unfold(text) {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        // `BEGIN`/`END` carry no value, so they are matched on the whole line
        // rather than split at a colon.
        let upper = line.to_ascii_uppercase();
        if upper == "BEGIN:VEVENT" {
            current = Some(Builder::default());
            continue;
        }
        if upper == "END:VEVENT" {
            if let Some(builder) = current.take()
                && let Some(event) = builder.finish(&to_local)
            {
                events.push(event);
            }
            continue;
        }
        let Some(builder) = current.as_mut() else {
            continue;
        };
        let Some((head, value)) = line.split_once(':') else {
            continue;
        };
        // `DTSTART;VALUE=DATE:20261204`: the property name is everything before
        // the first `;`, the parameters are ignored apart from being skipped.
        let name = head
            .split_once(';')
            .map(|(name, _)| name)
            .unwrap_or(head)
            .to_ascii_uppercase();
        match name.as_str() {
            "SUMMARY" => builder.summary = Some(unescape(value)),
            "DTSTART" => builder.start = parse_stamp(value),
            "DTEND" => builder.end = parse_stamp(value),
            // A recurring event keeps its first occurrence; the plan records
            // that expansion is not implemented rather than silently dropping
            // the event.
            "RRULE" => builder.recurs = true,
            _ => {}
        }
    }
    sort(&mut events);
    events
}

/// One `VEVENT`'s fields, before the date arithmetic.
#[derive(Default)]
struct Builder {
    summary: Option<String>,
    start: Option<Stamp>,
    end: Option<Stamp>,
    recurs: bool,
}

impl Builder {
    /// Turn the fields into the flyout's event, or `None` when there is not
    /// enough to put on a day.
    fn finish<F>(&self, to_local: &F) -> Option<CalendarEvent>
    where
        F: Fn(NaiveDateTime) -> NaiveDateTime,
    {
        let start = self.start?;
        let summary = self.summary.as_deref()?.trim();
        if summary.is_empty() {
            return None;
        }
        let (date, time) = localise(start, to_local)?;
        let date_label = format!("{}-{:02}-{:02}", date.0, date.1, date.2);
        let start_label = time
            .map(|(hour, minute)| format!("{hour:02}:{minute:02}"))
            .unwrap_or_default();
        // An end on a later day is a multi-day event; its time alone would read
        // as if it ended on the start date, so only a same-day end is shown.
        let end_label = self
            .end
            .and_then(|end| localise(end, to_local))
            .filter(|(end_date, _)| *end_date == date)
            .and_then(|(_, end_time)| end_time)
            .map(|(hour, minute)| format!("{hour:02}:{minute:02}"))
            .unwrap_or_default();
        let _ = self.recurs;
        Some(CalendarEvent {
            title: summary.to_string(),
            date: date_label,
            start: start_label,
            end: end_label,
        })
    }
}

/// A `DATE` or `DATE-TIME` value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    year: i32,
    month: u32,
    day: u32,
    /// `None` for a whole-day value.
    hour: Option<(u32, u32)>,
    utc: bool,
}

/// Parse `20261204`, `20261204T160000`, `20261204T160000Z`, or the
/// second-less `20261204T1600` some producers write.
fn parse_stamp(value: &str) -> Option<Stamp> {
    let value = value.trim();
    if value.len() < 8 {
        return None;
    }
    let (date, rest) = value.split_at(8);
    let year = date.get(0..4)?.parse::<i32>().ok()?;
    let month = date.get(4..6)?.parse::<u32>().ok()?;
    let day = date.get(6..8)?.parse::<u32>().ok()?;
    // Validate through the calendar type rather than by range: 2026-02-30 is
    // not a date, and a hand-written file should not put an event on 2 March.
    NaiveDate::from_ymd_opt(year, month, day)?;
    if rest.is_empty() {
        return Some(Stamp {
            year,
            month,
            day,
            hour: None,
            utc: false,
        });
    }
    let rest = rest.strip_prefix('T')?;
    let (clock, utc) = match rest.strip_suffix('Z') {
        Some(clock) => (clock, true),
        None => (rest, false),
    };
    if clock.len() < 4 {
        return None;
    }
    let hour = clock.get(0..2)?.parse::<u32>().ok()?;
    let minute = clock.get(2..4)?.parse::<u32>().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some(Stamp {
        year,
        month,
        day,
        hour: Some((hour, minute)),
        utc,
    })
}

/// A calendar date, as year/month/day.
type Date = (i32, u32, u32);
/// An hour and a minute on the 24-hour clock.
type Clock = (u32, u32);

/// A stamp resolved to a local calendar date and wall-clock time.
fn localise<F>(stamp: Stamp, to_local: &F) -> Option<(Date, Option<Clock>)>
where
    F: Fn(NaiveDateTime) -> NaiveDateTime,
{
    let date = NaiveDate::from_ymd_opt(stamp.year, stamp.month, stamp.day)?;
    let Some((hour, minute)) = stamp.hour else {
        return Some(((date.year(), date.month(), date.day()), None));
    };
    if stamp.utc {
        let naive = date.and_hms_opt(hour, minute, 0)?;
        let local = to_local(naive);
        return Some((
            (local.year(), local.month(), local.day()),
            Some((local.hour(), local.minute())),
        ));
    }
    Some((
        (date.year(), date.month(), date.day()),
        Some((hour, minute)),
    ))
}

/// Undo RFC 5545 line folding.
///
/// A long property is split across lines, each continuation beginning with one
/// space or tab. Without this a `SUMMARY` over 75 bytes arrives truncated,
/// which is the defect a naive `lines()` reader has.
fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        match raw.as_bytes().first() {
            Some(b' ' | b'\t') if !lines.is_empty() => {
                // The continuation's leading whitespace is part of the folding,
                // not of the value.
                if let Some(last) = lines.last_mut() {
                    last.push_str(&raw[1..]);
                }
            }
            _ => lines.push(raw.to_string()),
        }
    }
    lines
}

/// Undo the escapes RFC 5545 allows in a text property.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(character) = chars.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push(' '),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out.trim().to_string()
}

fn sort(events: &mut [CalendarEvent]) {
    events.sort_by(|a, b| {
        a.date
            .cmp(&b.date)
            .then_with(|| a.start.cmp(&b.start))
            .then_with(|| a.title.cmp(&b.title))
    });
}

#[cfg(test)]
mod tests;
