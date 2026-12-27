//! docs/spec/runtime/globals.yaml, Temporal

use std::str::FromStr;

use temporal_rs::fields::{
    CalendarFields, DateTimeFields, YearMonthCalendarFields, ZonedDateTimeFields,
};
use temporal_rs::options::{
    DifferenceSettings, Overflow, RoundingIncrement, RoundingMode, RoundingOptions,
    ToStringRoundingOptions,
};
use temporal_rs::parsers::Precision;
use temporal_rs::partial::{PartialDate, PartialDuration, PartialTime};
use temporal_rs::{
    Calendar, Duration, MonthCode, TemporalError, TimeZone, TinyAsciiStr, UtcOffset,
};

use super::provider;
use crate::native::{Call, Fault};
use crate::value::{Context, Lent, Text};

/// docs/spec/runtime/globals.yaml, Temporal
#[derive(Clone, Copy)]
pub(super) struct Record<'a, 'c> {
    call: &'a Call<'c>,
    base: usize,
    names: &'static [&'static str],
}

impl<'a, 'c> Record<'a, 'c> {
    pub(super) fn read(
        call: &'a Call<'c>,
        base: usize,
        names: &'static [&'static str],
    ) -> Option<Self> {
        (base..base + names.len())
            .map(|at| call.arg(at))
            .filter(|value| value.is_string())
            .all(|value| {
                value
                    .text()
                    .is_some_and(|text| std::str::from_utf8(text.bytes()).is_ok())
            })
            .then_some(Self { call, base, names })
    }

    pub(super) fn empty(call: &'a Call<'c>) -> Self {
        Self {
            call,
            base: 0,
            names: &[],
        }
    }

    fn arg(&self, name: &str) -> Option<Lent<'c>> {
        let at = self.names.iter().position(|&held| held == name)?;
        Some(self.call.arg(self.base + at))
    }

    pub(super) fn number(&self, name: &str) -> Option<f64> {
        let value = self.arg(name)?;
        value.is_number().then(|| value.to_number().ok()).flatten()
    }

    pub(super) fn text(&self, name: &str) -> Option<Text<'c>> {
        let value = self.arg(name)?;
        value.is_string().then(|| value.text()).flatten()
    }

    pub(super) fn parsed<T: FromStr>(&self, name: &str) -> Option<T> {
        self.text(name)?.str().parse().ok()
    }

    pub(super) fn option<T: FromStr + Default>(&self, name: &str) -> T {
        self.parsed(name).unwrap_or_default()
    }

    pub(super) fn nanoseconds(&self) -> Result<i128, Fault> {
        self.text("ns")
            .and_then(|text| text.str().parse().ok())
            .ok_or_else(|| range("Nanoseconds out of range."))
    }

    pub(super) fn units(&self) -> PartialDuration {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "an integral i64 the shim checked"
        )]
        let long = |name| self.number(name).map(|value| value as i64);
        #[expect(clippy::cast_possible_truncation, reason = "a finite integral double")]
        let wide = |name| self.number(name).map(|value| value as i128);
        PartialDuration {
            years: long("years"),
            months: long("months"),
            weeks: long("weeks"),
            days: long("days"),
            hours: long("hours"),
            minutes: long("minutes"),
            seconds: long("seconds"),
            milliseconds: long("milliseconds"),
            microseconds: wide("microseconds"),
            nanoseconds: wide("nanoseconds"),
        }
    }

    pub(super) fn duration(&self) -> Result<Duration, Fault> {
        let units = self.units();
        Ok(Duration::new(
            units.years.unwrap_or_default(),
            units.months.unwrap_or_default(),
            units.weeks.unwrap_or_default(),
            units.days.unwrap_or_default(),
            units.hours.unwrap_or_default(),
            units.minutes.unwrap_or_default(),
            units.seconds.unwrap_or_default(),
            units.milliseconds.unwrap_or_default(),
            units.microseconds.unwrap_or_default(),
            units.nanoseconds.unwrap_or_default(),
        )?)
    }

    /// docs/spec/runtime/globals.yaml, Temporal
    pub(super) fn calendar(&self) -> Result<Calendar, Fault> {
        match self.text("calendar") {
            Some(id) => calendar_of(id.str()).ok_or_else(|| range("Invalid calendar string")),
            None => Ok(Calendar::default()),
        }
    }

    pub(super) fn time_zone(&self, ctx: &Context) -> Result<Option<TimeZone>, Fault> {
        self.text("timeZone")
            .map(|id| {
                TimeZone::try_from_str_with_provider(id.str(), provider(ctx)?).map_err(Fault::from)
            })
            .transpose()
    }

    pub(super) fn required_time_zone(&self, ctx: &Context) -> Result<TimeZone, Fault> {
        self.time_zone(ctx)?
            .ok_or_else(|| range("Must specify time zone."))
    }

    fn rounding_mode(&self) -> Option<RoundingMode> {
        self.parsed("roundingMode")
    }

    fn increment(&self) -> Result<Option<RoundingIncrement>, Fault> {
        self.number("roundingIncrement")
            .map(|increment| {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "an integer in [1, 1e9] the shim checked"
                )]
                let increment = increment as u32;
                RoundingIncrement::try_new(increment).map_err(Fault::from)
            })
            .transpose()
    }

    pub(super) fn difference(&self) -> Result<DifferenceSettings, Fault> {
        let mut settings = DifferenceSettings::default();
        settings.largest_unit = self.parsed("largestUnit");
        settings.smallest_unit = self.parsed("smallestUnit");
        settings.rounding_mode = self.rounding_mode();
        settings.increment = self.increment()?;
        Ok(settings)
    }

    pub(super) fn rounding(&self) -> Result<RoundingOptions, Fault> {
        let mut options = RoundingOptions::default();
        options.largest_unit = self.parsed("largestUnit");
        options.smallest_unit = self.parsed("smallestUnit");
        options.rounding_mode = self.rounding_mode();
        options.increment = self.increment()?;
        Ok(options)
    }

    /// docs/spec/runtime/globals.yaml, Temporal
    pub(super) fn to_string_options(self) -> ToStringRoundingOptions {
        let precision = match self.number("fractionalSecondDigits") {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a digit count in [0, 9] the shim checked"
            )]
            Some(digits) => Precision::Digit(digits as u8),
            None => Precision::Auto,
        };
        ToStringRoundingOptions {
            precision,
            smallest_unit: self.parsed("smallestUnit"),
            rounding_mode: self.rounding_mode(),
        }
    }

    /// docs/spec/runtime/globals.yaml, Temporal
    pub(super) fn date(&self, overflow: Overflow) -> Result<CalendarFields, Fault> {
        let constrain = overflow == Overflow::Constrain;
        let month_code = self
            .text("monthCode")
            .map(|code| MonthCode::try_from_utf8(code.str().as_bytes()))
            .transpose()?;
        let era = self
            .text("era")
            .map(|era| {
                TinyAsciiStr::<19>::try_from_utf8(era.str().as_bytes()).map_err(|_| {
                    Fault::from(TemporalError::range().with_message("Invalid era code."))
                })
            })
            .transpose()?;
        Ok(CalendarFields {
            year: self.ranged("year", constrain, &INTEGER, int32)?,
            month: self.ranged("month", constrain, &SMALL, small)?,
            month_code,
            day: self.ranged("day", constrain, &SMALL, small)?,
            era,
            era_year: self.ranged("eraYear", constrain, &INTEGER, int32)?,
        })
    }

    fn ranged<T>(
        &self,
        name: &str,
        constrain: bool,
        bounds: &Bounds,
        cast: fn(f64) -> T,
    ) -> Result<Option<T>, Fault> {
        self.number(name)
            .map(|value| bounds.check(value, constrain).map(cast))
            .transpose()
    }

    /// docs/spec/runtime/globals.yaml, Temporal
    pub(super) fn time(&self, overflow: Overflow) -> Result<PartialTime, Fault> {
        let constrain = overflow == Overflow::Constrain;
        Ok(PartialTime {
            hour: self.ranged("hour", constrain, &HOUR, small)?,
            minute: self.ranged("minute", constrain, &SIXTY, small)?,
            second: self.ranged("second", constrain, &SIXTY, small)?,
            millisecond: self.ranged("millisecond", constrain, &THOUSAND, short)?,
            microsecond: self.ranged("microsecond", constrain, &THOUSAND, short)?,
            nanosecond: self.ranged("nanosecond", constrain, &THOUSAND, short)?,
        })
    }

    pub(super) fn offset(&self) -> Result<Option<UtcOffset>, Fault> {
        self.text("offset")
            .map(|offset| UtcOffset::from_utf8(offset.str().as_bytes()).map_err(Fault::from))
            .transpose()
    }

    pub(super) fn partial_date(&self, overflow: Overflow) -> Result<PartialDate, Fault> {
        Ok(PartialDate {
            calendar_fields: self.date(overflow)?,
            calendar: self.calendar()?,
        })
    }

    pub(super) fn year_month(&self, overflow: Overflow) -> Result<YearMonthCalendarFields, Fault> {
        let fields = self.date(overflow)?;
        Ok(YearMonthCalendarFields {
            year: fields.year,
            month: fields.month,
            month_code: fields.month_code,
            era: fields.era,
            era_year: fields.era_year,
        })
    }

    pub(super) fn date_time(&self, overflow: Overflow) -> Result<DateTimeFields, Fault> {
        Ok(DateTimeFields {
            calendar_fields: self.date(overflow)?,
            time: self.time(overflow)?,
        })
    }

    pub(super) fn zoned(&self, overflow: Overflow) -> Result<ZonedDateTimeFields, Fault> {
        Ok(ZonedDateTimeFields {
            calendar_fields: self.date(overflow)?,
            time: self.time(overflow)?,
            offset: self.offset()?,
        })
    }
}

/// docs/spec/runtime/globals.yaml, Temporal
pub(super) fn calendar_of(id: &str) -> Option<Calendar> {
    Calendar::try_from_utf8(id.as_bytes())
        .ok()
        .filter(|calendar| {
            calendar.identifier() != "islamic-rgsa" && !id.eq_ignore_ascii_case("islamic")
        })
}

/// docs/spec/runtime/globals.yaml, Temporal
struct Bounds {
    ranges: [(f64, f64); 2],
    refusal: &'static str,
}

impl Bounds {
    const fn time(max: f64) -> Self {
        Self {
            ranges: [(0.0, max); 2],
            refusal: "Invalid time provided",
        }
    }

    fn check(&self, value: f64, constrain: bool) -> Result<f64, Fault> {
        let (min, max) = self.ranges[usize::from(constrain)];
        if !constrain && !(min..=max).contains(&value) {
            return Err(range(self.refusal));
        }
        Ok(value.clamp(min, max))
    }
}

/// docs/spec/runtime/globals.yaml, Temporal
const INTEGER: Bounds = Bounds {
    ranges: [(i32::MIN as f64, i32::MAX as f64); 2],
    refusal: "Integer out of range.",
};

/// docs/spec/runtime/globals.yaml, Temporal
const SMALL: Bounds = Bounds {
    ranges: [(0.0, 255.0), (0.0, 127.0)],
    refusal: "Integer out of range.",
};

const HOUR: Bounds = Bounds::time(23.0);
const SIXTY: Bounds = Bounds::time(59.0);
const THOUSAND: Bounds = Bounds::time(999.0);

#[expect(
    clippy::cast_possible_truncation,
    reason = "an integral value, bounded or cast as V8 casts it"
)]
fn int32(value: f64) -> i32 {
    value as i32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "an integral value, bounded or cast as V8 casts it"
)]
fn small(value: f64) -> u8 {
    value as u8
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "an integral value, bounded or cast as V8 casts it"
)]
fn short(value: f64) -> u16 {
    value as u16
}

/// docs/spec/runtime/globals.yaml, Temporal
#[cold]
#[optimize(size)]
#[inline(never)]
fn range(text: &str) -> Fault {
    Fault::Range(format!("Temporal error: {text}"))
}
