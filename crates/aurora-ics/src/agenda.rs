use aurora_common::settings::{
    CalendarEdit, CalendarEvent, CalendarRepeat, CalendarSeries, data::Calendar,
};
use chrono::{Datelike, NaiveDate};

pub struct Agenda {
    series: Vec<CalendarSeries>,
    legacy: Vec<CalendarEvent>,
    imported: Vec<CalendarEvent>,
}

pub struct Entry<'a> {
    pub event: &'a CalendarEvent,
    pub series: Option<&'a CalendarSeries>,
    pub imported: bool,
}

impl Entry<'_> {
    pub fn edit(&self) -> Option<CalendarEdit> {
        if self.imported {
            None
        } else if let Some(series) = self.series {
            Some(CalendarEdit::Series(series.clone()))
        } else {
            Some(CalendarEdit::Legacy(self.event.clone()))
        }
    }
}

impl Agenda {
    pub fn load() -> Self {
        let settings = Calendar::snapshot();
        Self {
            series: settings.calendar_series,
            legacy: settings.calendar,
            imported: super::load(),
        }
    }

    pub fn on(&self, date: NaiveDate) -> Vec<Entry<'_>> {
        let mut entries: Vec<_> = self
            .series
            .iter()
            .filter_map(|series| {
                occurs(series, date).then_some(Entry {
                    event: &series.event,
                    series: Some(series),
                    imported: false,
                })
            })
            .collect();
        for (events, imported) in [(&self.legacy, false), (&self.imported, true)] {
            entries.extend(
                events
                    .iter()
                    .filter(|event| event_date(event) == Some(date))
                    .map(|event| Entry {
                        event,
                        series: None,
                        imported,
                    }),
            );
        }
        entries.sort_by(|a, b| {
            a.event
                .start
                .cmp(&b.event.start)
                .then_with(|| a.event.title.cmp(&b.event.title))
        });
        entries
    }
}

fn event_date(event: &CalendarEvent) -> Option<NaiveDate> {
    let (year, month, day) = event.day()?;
    NaiveDate::from_ymd_opt(year, month, day)
}

fn occurs(series: &CalendarSeries, date: NaiveDate) -> bool {
    let Some(first) = event_date(&series.event) else {
        return false;
    };
    if date <= first {
        return date == first;
    }
    // Match occurrences by calendar date in the event's own zone. Advancing
    // by elapsed UTC hours would shift a weekly meeting across DST changes.
    match series.repeat {
        CalendarRepeat::None => false,
        CalendarRepeat::Daily => true,
        CalendarRepeat::Weekly => date.weekday() == first.weekday(),
        CalendarRepeat::Monthly => date.day() == first.day(),
        CalendarRepeat::Yearly => date.month() == first.month() && date.day() == first.day(),
    }
}

#[cfg(test)]
mod tests;
