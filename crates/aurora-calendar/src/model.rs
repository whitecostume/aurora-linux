use aurora_common::{
    i18n_apps::calendar::Key,
    settings::{CalendarEdit, CalendarEvent, CalendarRepeat, Settings},
};
use aurora_text::{CharFilter, TextInput};
use chrono::{Datelike, Days, NaiveDate, NaiveTime};

pub fn month_days(date: NaiveDate) -> [NaiveDate; 42] {
    let first = date.with_day(1).expect("every month starts on the first");
    let leading = u64::from(first.weekday().num_days_from_monday());
    let start = first - Days::new(leading);
    std::array::from_fn(|index| start + Days::new(index as u64))
}

pub const ZONES: [&str; 4] = ["Asia/Shanghai", "America/New_York", "Europe/London", "UTC"];
pub const REPEATS: [CalendarRepeat; 5] = [
    CalendarRepeat::None,
    CalendarRepeat::Daily,
    CalendarRepeat::Weekly,
    CalendarRepeat::Monthly,
    CalendarRepeat::Yearly,
];

pub fn repeat_label(repeat: CalendarRepeat) -> Key {
    match repeat {
        CalendarRepeat::None => Key::NoRepeat,
        CalendarRepeat::Daily => Key::Daily,
        CalendarRepeat::Weekly => Key::Weekly,
        CalendarRepeat::Monthly => Key::Monthly,
        CalendarRepeat::Yearly => Key::Yearly,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Previous,
    Next,
    Today,
    New,
    Day(NaiveDate),
    Edit(usize),
    Field(Field),
    Choice(usize),
    Cancel,
    Save,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Title,
    Date,
    Mode,
    Start,
    End,
    Zone,
    Repeat,
}

impl Field {
    pub fn label(self) -> Key {
        match self {
            Self::Title => Key::EventTitle,
            Self::Date => Key::Date,
            Self::Mode => Key::Mode,
            Self::Start => Key::Start,
            Self::End => Key::End,
            Self::Zone => Key::Zone,
            Self::Repeat => Key::Repeat,
        }
    }

    pub fn is_time(self) -> bool {
        matches!(self, Self::Start | Self::End | Self::Zone)
    }
}

pub struct Form {
    pub edit: CalendarEdit,
    pub title: TextInput,
    pub date: TextInput,
    pub start: TextInput,
    pub end: TextInput,
    pub all_day: bool,
    pub zone: usize,
    pub repeat: usize,
    pub error: Option<Key>,
    pub return_focus: Control,
    pub choices: Option<(Field, usize)>,
}

impl Form {
    pub fn new(edit: CalendarEdit, selected: NaiveDate, return_focus: Control) -> Self {
        let (event, zone, repeat) = match &edit {
            CalendarEdit::Series(series) => (&series.event, series.zone.as_str(), series.repeat),
            CalendarEdit::Legacy(event) => (event, "", CalendarRepeat::None),
            CalendarEdit::New => {
                return Self::new_event(selected, return_focus, edit);
            }
        };
        let title = input(&event.title, 200, true);
        let date = input(&event.date.replace('-', "/"), 10, false);
        let start = input(&event.start, 5, false);
        let end = input(&event.end, 5, false);
        let all_day = event.start.is_empty();
        let zone = ZONES.iter().position(|item| *item == zone).unwrap_or(0);
        let repeat = REPEATS.iter().position(|item| *item == repeat).unwrap_or(0);
        Self {
            edit,
            title,
            date,
            start,
            end,
            all_day,
            zone,
            repeat,
            error: None,
            return_focus,
            choices: None,
        }
    }

    fn new_event(date: NaiveDate, return_focus: Control, edit: CalendarEdit) -> Self {
        Self {
            edit,
            title: input("", 200, true),
            date: input(&date.format("%Y/%m/%d").to_string(), 10, false),
            start: input("09:00", 5, false),
            end: input("10:00", 5, false),
            all_day: false,
            zone: 0,
            repeat: 0,
            error: None,
            return_focus,
            choices: None,
        }
    }

    pub fn heading(&self) -> Key {
        match &self.edit {
            CalendarEdit::New => Key::New,
            CalendarEdit::Series(series) if series.repeat != CalendarRepeat::None => {
                Key::EditSeriesTitle
            }
            _ => Key::EditEvent,
        }
    }

    pub fn input(&mut self, field: Field) -> Option<&mut TextInput> {
        match field {
            Field::Title => Some(&mut self.title),
            Field::Date => Some(&mut self.date),
            Field::Start if !self.all_day => Some(&mut self.start),
            Field::End if !self.all_day => Some(&mut self.end),
            _ => None,
        }
    }

    pub fn option(&self, field: Field) -> Option<usize> {
        match field {
            Field::Mode => Some(usize::from(self.all_day)),
            Field::Zone if !self.all_day => Some(self.zone),
            Field::Repeat => Some(self.repeat),
            _ => None,
        }
    }

    pub fn select_option(&mut self, field: Field, index: usize) {
        match field {
            Field::Mode => self.all_day = index == 1,
            Field::Zone => self.zone = index,
            Field::Repeat => self.repeat = index,
            _ => {}
        }
        self.choices = None;
    }

    pub fn save(&self) -> Result<NaiveDate, Key> {
        let title = self.title.text().trim();
        if title.is_empty() {
            return Err(Key::MissingTitle);
        }
        let date = NaiveDate::parse_from_str(self.date.text(), "%Y-%m-%d")
            .or_else(|_| NaiveDate::parse_from_str(self.date.text(), "%Y/%m/%d"))
            .ok()
            .filter(|date| (1..=9999).contains(&date.year()))
            .ok_or(Key::MissingDate)?;
        let (start, end, zone) = if self.all_day {
            (String::new(), String::new(), String::new())
        } else {
            let parse = |input: &TextInput| {
                NaiveTime::parse_from_str(input.text(), "%H:%M").map_err(|_| Key::InvalidTimes)
            };
            let (start, end) = (parse(&self.start)?, parse(&self.end)?);
            if start >= end {
                return Err(Key::InvalidTimes);
            }
            (
                start.format("%H:%M").to_string(),
                end.format("%H:%M").to_string(),
                ZONES[self.zone].into(),
            )
        };
        let event = CalendarEvent {
            title: title.into(),
            date: date.to_string(),
            start,
            end,
        };
        Settings::save_calendar_series(&self.edit, event, zone, REPEATS[self.repeat]).map_err(
            |error| {
                eprintln!("calendar save failed: {error}");
                Key::SaveError
            },
        )?;
        Ok(date)
    }
}

fn input(value: &str, limit: usize, title: bool) -> TextInput {
    let mut input = TextInput::new().with_max_chars(limit);
    if !title {
        input = input.with_filter(CharFilter::Graphic);
    }
    input.set_text(value);
    input
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn december_grid_has_six_weeks_spanning_two_years() {
        let days = month_days(NaiveDate::from_ymd_opt(2026, 12, 8).unwrap());
        assert_eq!(days[0].to_string(), "2026-11-30");
        assert_eq!(days[41].to_string(), "2027-01-10");
    }
}
