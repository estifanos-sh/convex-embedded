//! docs/spec/runtime/globals.yaml, Temporal

mod ops;
mod record;
mod table;

use icu::zones::Provider;
use temporal_rs::error::ErrorKind;
use temporal_rs::fields::ZonedDateTimeFields;
use temporal_rs::options::{Disambiguation, OffsetDisambiguation, Overflow, RelativeTo};
use temporal_rs::parsed_intermediates::{ParsedDate, ParsedDateTime, ParsedZonedDateTime};
use temporal_rs::partial::{PartialDate, PartialDateTime, PartialYearMonth, PartialZonedDateTime};
use temporal_rs::{
    Duration, Instant, PlainDate, PlainDateTime, PlainMonthDay, PlainTime, PlainYearMonth,
    TemporalError, TimeZone, ZonedDateTime,
};

use self::record::{Record, calendar_of};
use self::table::{Get, Make, Parse, ZONING};
use crate::native::{Call, Fault};
use crate::value::{Class, Context, Held, Text};

pub(crate) use self::ops::{call, iso};

macro_rules! classes {
    ($($class:ident($value:ty))*) => {
        /// docs/spec/runtime/engine.yaml, Held
        enum Temporal {
            $($class($value)),*
        }

        $(impl From<$value> for Temporal {
            fn from(value: $value) -> Self {
                Self::$class(value)
            }
        })*
    };
}

classes! {
    Instant(Instant) Zoned(ZonedDateTime) Date(PlainDate) Time(PlainTime)
    DateTime(PlainDateTime) YearMonth(PlainYearMonth) MonthDay(PlainMonthDay) Duration(Duration)
}

/// docs/spec/runtime/engine.yaml, Held
#[derive(Default)]
pub(crate) struct State {
    class: Class<Temporal>,
}

/// docs/spec/runtime/engine.yaml, Held
fn wrap(ctx: &Context, value: impl Into<Temporal>) -> Result<Held<'_>, Fault> {
    ctx.state()
        .natives
        .temporal
        .class
        .wrap(ctx, c"TemporalValue", value.into())
}

/// docs/spec/runtime/engine.yaml, Held
fn held<'v>(object: &'v Held<'_>) -> Result<&'v Temporal, Fault> {
    object
        .ctx()
        .state()
        .natives
        .temporal
        .class
        .held(object)
        .ok_or_else(|| Fault::kind("not a Temporal value"))
}

fn numbered<T: Copy>(call: &Call<'_>, at: usize, all: &[T], refusal: &str) -> Result<T, Fault> {
    call.arg(at)
        .int32()
        .and_then(|number| usize::try_from(number).ok())
        .and_then(|number| all.get(number).copied())
        .ok_or_else(|| Fault::kind(refusal))
}

/// docs/spec/runtime/globals.yaml, Temporal; docs/spec/runtime/intl.yaml, Untouched
fn provider<'a>(ctx: &Context) -> Result<&'a Provider, Fault> {
    ctx.state()
        .natives
        .intl
        .zone
        .provider()
        .map_err(super::fault)
}

/// docs/spec/runtime/globals.yaml, Temporal
impl From<TemporalError> for Fault {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn from(error: TemporalError) -> Self {
        let kind = error.kind();
        let message = error.into_message();
        match kind {
            ErrorKind::Type => Self::Type(format!("Temporal error: {message}")),
            ErrorKind::Range => Self::Range(format!("Temporal error: {message}")),
            ErrorKind::Syntax => Self::Syntax(format!("Temporal error: {message}")),
            _ => Self::Error(format!("Temporal error: Internal error: {message}.")),
        }
    }
}

/// docs/spec/runtime/globals.yaml, Temporal
#[expect(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "one arm per kind of value a record builds, its fields checked by the shim and cast \
              as V8 casts them"
)]
pub(crate) fn make<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let kind = numbered(call, 0, Make::ALL, "no such Temporal kind")?;
    let record = Record::read(call, 1, kind.names())
        .ok_or_else(|| Fault::kind("a record the engine cannot read"))?;
    let ctx = call.ctx;
    let overflow: Overflow = record.option("overflow");
    let whole = |name| record.number(name).unwrap_or(0.0);
    let value: Temporal = match kind {
        Make::Instant => Instant::try_new(record.nanoseconds()?)?.into(),
        Make::Milliseconds => Instant::from_epoch_milliseconds(whole("ms") as i64)?.into(),
        Make::ZonedDateTime => {
            let time_zone = TimeZone::try_from_identifier_str_with_provider(
                record.text("timeZone").as_ref().map_or_default(Text::str),
                provider(ctx)?,
            )?;
            ZonedDateTime::try_new_with_provider(
                record.nanoseconds()?,
                time_zone,
                record.calendar()?,
                provider(ctx)?,
            )?
            .into()
        }
        Make::PlainDate => PlainDate::try_new(
            whole("year") as i32,
            whole("month") as u8,
            whole("day") as u8,
            record.calendar()?,
        )?
        .into(),
        Make::PlainTime => PlainTime::try_new(
            whole("hour") as u8,
            whole("minute") as u8,
            whole("second") as u8,
            whole("millisecond") as u16,
            whole("microsecond") as u16,
            whole("nanosecond") as u16,
        )?
        .into(),
        Make::PlainDateTime => PlainDateTime::try_new(
            whole("year") as i32,
            whole("month") as u8,
            whole("day") as u8,
            whole("hour") as u8,
            whole("minute") as u8,
            whole("second") as u8,
            whole("millisecond") as u16,
            whole("microsecond") as u16,
            whole("nanosecond") as u16,
            record.calendar()?,
        )?
        .into(),
        Make::PlainYearMonth => PlainYearMonth::new_with_overflow(
            whole("year") as i32,
            whole("month") as u8,
            Some(whole("day") as u8),
            record.calendar()?,
            Overflow::Reject,
        )?
        .into(),
        Make::PlainMonthDay => PlainMonthDay::new_with_overflow(
            whole("month") as u8,
            whole("day") as u8,
            record.calendar()?,
            Overflow::Reject,
            Some(whole("year") as i32),
        )?
        .into(),
        Make::Duration => record.duration()?.into(),
        Make::PartialDuration => Duration::from_partial_duration(record.units())?.into(),
        Make::DatePartial => {
            PlainDate::from_partial(record.partial_date(overflow)?, Some(overflow))?.into()
        }
        Make::MonthDayPartial => {
            PlainMonthDay::from_partial(record.partial_date(overflow)?, Some(overflow))?.into()
        }
        Make::YearMonthPartial => {
            let partial = PartialYearMonth {
                calendar_fields: record.year_month(overflow)?,
                calendar: record.calendar()?,
            };
            PlainYearMonth::from_partial(partial, Some(overflow))?.into()
        }
        Make::TimePartial => {
            PlainTime::from_partial(record.time(overflow)?, Some(overflow))?.into()
        }
        Make::DateTimePartial => {
            let partial = PartialDateTime {
                fields: record.date_time(overflow)?,
                calendar: record.calendar()?,
            };
            PlainDateTime::from_partial(partial, Some(overflow))?.into()
        }
        Make::ZonedPartial => {
            let partial = PartialZonedDateTime {
                fields: record.zoned(overflow)?,
                timezone: record.time_zone(ctx)?,
                calendar: record.calendar()?,
            };
            ZonedDateTime::from_partial_with_provider(
                partial,
                Some(overflow),
                Some(record.option("disambiguation")),
                Some(offset_option(record, OffsetDisambiguation::Reject)),
                provider(ctx)?,
            )?
            .into()
        }
        Make::RelativePartial => {
            let calendar = record.calendar()?;
            let calendar_fields = record.date(Overflow::Constrain)?;
            let time = record.time(Overflow::Constrain)?;
            match record.time_zone(ctx)? {
                None => {
                    let partial = PartialDate {
                        calendar_fields,
                        calendar,
                    };
                    PlainDate::from_partial(partial, Some(Overflow::Constrain))?.into()
                }
                Some(time_zone) => {
                    let partial = PartialZonedDateTime {
                        fields: ZonedDateTimeFields {
                            calendar_fields,
                            time,
                            offset: record.offset()?,
                        },
                        timezone: Some(time_zone),
                        calendar,
                    };
                    ZonedDateTime::from_partial_with_provider(
                        partial,
                        Some(Overflow::Constrain),
                        Some(Disambiguation::Compatible),
                        Some(OffsetDisambiguation::Reject),
                        provider(ctx)?,
                    )?
                    .into()
                }
            }
        }
    };
    wrap(ctx, value)
}

fn offset_option(record: Record<'_, '_>, fallback: OffsetDisambiguation) -> OffsetDisambiguation {
    record.parsed("offsetOption").unwrap_or(fallback)
}

macro_rules! plain {
    ($ctx:ident, $check:ident, $parsed:expr => $class:ident) => {{
        let parsed = $parsed?;
        if $check {
            return Ok($ctx.undefined());
        }
        $class::from_parsed(parsed)?.into()
    }};
}

/// docs/spec/runtime/globals.yaml, Temporal
pub(crate) fn parse<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let kind = numbered(call, 0, Parse::ALL, "no such Temporal kind")?;
    let call: &Call<'c> = call;
    let source = call.text(1)?;
    let text = source.str();
    let bytes = text.as_bytes();
    let check = !call.arg(2).is_string();
    let record = Record::read(call, 2, ZONING).unwrap_or_else(|| Record::empty(call));
    let ctx = call.ctx;
    let value: Temporal = match kind {
        Parse::Instant => Instant::from_utf8(bytes)?.into(),
        Parse::Duration => Duration::from_utf8(bytes)?.into(),
        Parse::PlainTime => PlainTime::from_utf8(bytes)?.into(),
        Parse::PlainDate => plain!(ctx, check, ParsedDate::from_utf8(bytes) => PlainDate),
        Parse::PlainDateTime => {
            plain!(ctx, check, ParsedDateTime::from_utf8(bytes) => PlainDateTime)
        }
        Parse::PlainYearMonth => {
            plain!(ctx, check, ParsedDate::year_month_from_utf8(bytes) => PlainYearMonth)
        }
        Parse::PlainMonthDay => {
            plain!(ctx, check, ParsedDate::month_day_from_utf8(bytes) => PlainMonthDay)
        }
        Parse::ZonedDateTime => {
            let parsed = ParsedZonedDateTime::from_utf8_with_provider(bytes, provider(ctx)?)?;
            if check {
                return Ok(ctx.undefined());
            }
            ZonedDateTime::from_parsed_with_provider(
                parsed,
                record.option("disambiguation"),
                offset_option(record, OffsetDisambiguation::Reject),
                provider(ctx)?,
            )?
            .into()
        }
        Parse::RelativeTo => match RelativeTo::try_from_str_with_provider(text, provider(ctx)?)? {
            RelativeTo::PlainDate(date) => date.into(),
            RelativeTo::ZonedDateTime(zoned) => zoned.into(),
        },
        Parse::TimeZone | Parse::TimeZoneIdentifier => {
            let provider = provider(ctx)?;
            let zone = if kind == Parse::TimeZone {
                TimeZone::try_from_str_with_provider(text, provider)
            } else {
                TimeZone::try_from_identifier_str_with_provider(text, provider)
            }?;
            let id = zone.identifier_with_provider(provider).unwrap_or_default();
            return Ok(ctx.string(&id)?);
        }
        Parse::Offset => {
            temporal_rs::UtcOffset::from_utf8(bytes)?;
            return Ok(ctx.string(text)?);
        }
        Parse::Calendar => {
            let found = match temporal_rs::parsers::parse_allowed_calendar_formats(bytes) {
                Some([]) => Some(temporal_rs::Calendar::ISO),
                Some(inner) => std::str::from_utf8(inner).ok().and_then(calendar_of),
                None => calendar_of(text),
            };
            let id = found.map_or_default(|calendar| calendar.identifier());
            return Ok(ctx.string(id)?);
        }
        Parse::CalendarName => {
            let id = calendar_of(&text.to_ascii_lowercase())
                .map_or_default(|calendar| calendar.identifier());
            return Ok(ctx.string(id)?);
        }
    };
    wrap(ctx, value)
}

/// docs/spec/runtime/globals.yaml, Temporal
pub(crate) fn get<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let field = numbered(call, 1, Get::ALL, "no such Temporal field")?;
    let object = call.arg(0);
    ops::field(call.ctx, held(&object)?, field)
}
