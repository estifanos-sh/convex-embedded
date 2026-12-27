//! docs/spec/runtime/globals.yaml, Temporal

macro_rules! numbered {
    ($($name:ident { $($variant:ident)* })*) => {$(
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub(super) enum $name { $($variant),* }

        impl $name {
            pub(super) const ALL: &[Self] = &[$(Self::$variant),*];
        }
    )*};
}

numbered! {
    Make {
        Instant Milliseconds ZonedDateTime PlainDate PlainTime PlainDateTime PlainYearMonth
        PlainMonthDay Duration PartialDuration DatePartial MonthDayPartial YearMonthPartial
        TimePartial DateTimePartial ZonedPartial RelativePartial
    }
    Parse {
        Instant Duration PlainTime PlainDate PlainDateTime PlainYearMonth PlainMonthDay
        ZonedDateTime RelativeTo TimeZone TimeZoneIdentifier Offset Calendar CalendarName
    }
    Op {
        Add Subtract Until Since Round Compare Equals With WithCalendar WithTimeZone
        WithPlainTime ToString ToInstant ToPlainDate ToPlainTime ToPlainDateTime
        ToPlainYearMonth ToPlainMonthDay ToZonedDateTime ToZonedDateTimeIso StartOfDay
        Transition Negated Abs Total
    }
    Get {
        CalendarId Era EraYear Year Month MonthCode DaysInMonth DaysInYear MonthsInYear
        InLeapYear Day DayOfWeek DayOfYear WeekOfYear YearOfWeek DaysInWeek Hour Minute Second
        Millisecond Microsecond Nanosecond EpochMilliseconds EpochNanoseconds TimeZoneId
        HoursInDay OffsetNanoseconds Offset Years Months Weeks Days Hours Minutes Seconds
        Milliseconds Microseconds Nanoseconds Sign Blank
    }
}

#[rustfmt::skip]
const RECORD: &[&str] = &[
    "calendar", "timeZone", "year", "month", "monthCode", "day", "era", "eraYear", "hour",
    "minute", "second", "millisecond", "microsecond", "nanosecond", "offset", "overflow",
    "disambiguation", "offsetOption", "ns", "ms",
];

#[rustfmt::skip]
const UNITS: &[&str] = &[
    "years", "months", "weeks", "days", "hours", "minutes", "seconds", "milliseconds",
    "microseconds", "nanoseconds",
];

const ROUNDING: &[&str] = &[
    "largestUnit",
    "smallestUnit",
    "roundingMode",
    "roundingIncrement",
    "unit",
];

#[rustfmt::skip]
const TEXT: &[&str] = &[
    "calendarName", "fractionalSecondDigits", "smallestUnit", "roundingMode", "offset",
    "timeZoneName", "timeZone", "direction",
];

pub(super) const ZONING: &[&str] = &["disambiguation", "offsetOption"];

impl Make {
    pub(super) fn names(self) -> &'static [&'static str] {
        match self {
            Self::Duration | Self::PartialDuration => UNITS,
            _ => RECORD,
        }
    }
}

impl Op {
    pub(super) fn names(self) -> &'static [&'static str] {
        match self {
            Self::Until | Self::Since | Self::Round | Self::Total => ROUNDING,
            Self::ToString | Self::Transition => TEXT,
            _ => RECORD,
        }
    }
}
