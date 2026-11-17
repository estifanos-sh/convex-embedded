//! `Temporal` for the shim (`globals/temporal.ts`), computed with `temporal_rs` 0.2.6, the release
//! Convex's V8 links through `temporal_capi`, over ICU4C's `zoneinfo64` time zone data as V8
//! reads it. The shim implements V8's object model and argument reading
//! (`src/objects/js-temporal-objects.cc`); each native computes what V8 asks `temporal_capi`
//! for, and a `temporal_rs` error reaches the application as V8 words it,
//! `"Temporal error: <message>"`.

mod held;
mod ops;
mod record;

use icu::zones::Provider;
use temporal_rs::error::ErrorKind;
use temporal_rs::fields::{DateTimeFields, YearMonthCalendarFields, ZonedDateTimeFields};
use temporal_rs::options::RelativeTo;
use temporal_rs::options::{OffsetDisambiguation, Overflow};
use temporal_rs::parsed_intermediates::{ParsedDate, ParsedDateTime, ParsedZonedDateTime};
use temporal_rs::partial::{
    PartialDate, PartialDateTime, PartialDuration, PartialYearMonth, PartialZonedDateTime,
};
use temporal_rs::{
    Duration, Instant, PlainDate, PlainDateTime, PlainMonthDay, PlainTime, PlainYearMonth,
    TemporalError, TimeZone, ZonedDateTime,
};

use self::held::{Held, held, wrap};
use self::record::{Record, calendar_of, range};
use crate::engine::state;
use crate::native::{Call, Fault};
use crate::sys::{JSClassID, JSContext, JSValue};

pub(crate) use self::ops::{call, iso};

/// What the `Temporal` natives keep for the engine's life: the class of the objects that own a
/// `temporal_rs` value.
#[derive(Default)]
pub(crate) struct State {
    pub(super) class: JSClassID,
}

/// The time zone provider, which reads `zoneinfo64.res` through the pack at the first call that
/// needs it.
pub(crate) fn provider<'a>(ctx: *mut JSContext) -> Result<&'a Provider, Fault> {
    state(ctx)
        .natives
        .intl
        .zone
        .provider()
        .map_err(super::fault)
}

/// A `temporal_rs` error as V8's `ExtractRustResult` throws it.
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn fault(error: TemporalError) -> Fault {
    let kind = error.kind();
    let message = error.into_message();
    match kind {
        ErrorKind::Type => Fault::Type(format!("Temporal error: {message}")),
        ErrorKind::Range => Fault::Range(format!("Temporal error: {message}")),
        ErrorKind::Syntax => Fault::Syntax(format!("Temporal error: {message}")),
        _ => Fault::Error(format!("Temporal error: Internal error: {message}.")),
    }
}

fn ns(text: &str) -> Result<i128, Fault> {
    text.parse::<i128>()
        .map_err(|_| range("Nanoseconds out of range."))
}

/// `temporalMake(kind, record)`: a value built from fields the shim converted: a constructor's
/// arguments, or a property bag's fields with its options.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per kind of value a record builds"
)]
pub(crate) fn make(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let kind = call.text(0)?;
    let value = call.value(1)?;
    let record = Record::of(&value);
    let num = |name: &str| record.number(name).unwrap_or(0.0);
    let held = match kind.str() {
        "Instant" => Held::Instant(
            Instant::try_new(ns(record.text("ns").unwrap_or_default())?).map_err(fault)?,
        ),
        "Milliseconds" => {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "an integral i64 the shim checked"
            )]
            let ms = num("ms") as i64;
            Held::Instant(Instant::from_epoch_milliseconds(ms).map_err(fault)?)
        }
        "ZonedDateTime" => {
            let time_zone = TimeZone::try_from_identifier_str_with_provider(
                record.text("timeZone").unwrap_or_default(),
                provider(call.ctx)?,
            )
            .map_err(fault)?;
            Held::Zoned(
                ZonedDateTime::try_new_with_provider(
                    ns(record.text("ns").unwrap_or_default())?,
                    time_zone,
                    record.calendar()?,
                    provider(call.ctx)?,
                )
                .map_err(fault)?,
            )
        }
        "PlainDate" => Held::Date(
            PlainDate::try_new(
                int(num("year")),
                byte(num("month")),
                byte(num("day")),
                record.calendar()?,
            )
            .map_err(fault)?,
        ),
        "PlainTime" => Held::Time(
            PlainTime::try_new(
                byte(num("hour")),
                byte(num("minute")),
                byte(num("second")),
                short(num("millisecond")),
                short(num("microsecond")),
                short(num("nanosecond")),
            )
            .map_err(fault)?,
        ),
        "PlainDateTime" => Held::DateTime(
            PlainDateTime::try_new(
                int(num("year")),
                byte(num("month")),
                byte(num("day")),
                byte(num("hour")),
                byte(num("minute")),
                byte(num("second")),
                short(num("millisecond")),
                short(num("microsecond")),
                short(num("nanosecond")),
                record.calendar()?,
            )
            .map_err(fault)?,
        ),
        "PlainYearMonth" => Held::YearMonth(
            PlainYearMonth::new_with_overflow(
                int(num("year")),
                byte(num("month")),
                Some(byte(num("day"))),
                record.calendar()?,
                Overflow::Reject,
            )
            .map_err(fault)?,
        ),
        "PlainMonthDay" => Held::MonthDay(
            PlainMonthDay::new_with_overflow(
                byte(num("month")),
                byte(num("day")),
                record.calendar()?,
                Overflow::Reject,
                Some(int(num("year"))),
            )
            .map_err(fault)?,
        ),
        "Duration" => Held::Duration(duration(&record, false)?),
        "PartialDuration" => Held::Duration(duration(&record, true)?),
        "DatePartial" => {
            let overflow = record.overflow();
            let partial = PartialDate {
                calendar_fields: record.date(overflow)?,
                calendar: record.calendar()?,
            };
            Held::Date(PlainDate::from_partial(partial, Some(overflow)).map_err(fault)?)
        }
        "MonthDayPartial" => {
            let overflow = record.overflow();
            let partial = PartialDate {
                calendar_fields: record.date(overflow)?,
                calendar: record.calendar()?,
            };
            Held::MonthDay(PlainMonthDay::from_partial(partial, Some(overflow)).map_err(fault)?)
        }
        "YearMonthPartial" => {
            let overflow = record.overflow();
            let fields = record.date(overflow)?;
            let partial = PartialYearMonth {
                calendar_fields: YearMonthCalendarFields {
                    year: fields.year,
                    month: fields.month,
                    month_code: fields.month_code,
                    era: fields.era,
                    era_year: fields.era_year,
                },
                calendar: record.calendar()?,
            };
            Held::YearMonth(PlainYearMonth::from_partial(partial, Some(overflow)).map_err(fault)?)
        }
        "TimePartial" => {
            let overflow = record.overflow();
            Held::Time(
                PlainTime::from_partial(record.time(overflow)?, Some(overflow)).map_err(fault)?,
            )
        }
        "DateTimePartial" => {
            let overflow = record.overflow();
            let partial = PartialDateTime {
                fields: DateTimeFields {
                    calendar_fields: record.date(overflow)?,
                    time: record.time(overflow)?,
                },
                calendar: record.calendar()?,
            };
            Held::DateTime(PlainDateTime::from_partial(partial, Some(overflow)).map_err(fault)?)
        }
        "ZonedPartial" => {
            let overflow = record.overflow();
            let partial = PartialZonedDateTime {
                fields: ZonedDateTimeFields {
                    calendar_fields: record.date(overflow)?,
                    time: record.time(overflow)?,
                    offset: record.offset()?,
                },
                timezone: record.time_zone("timeZone", call.ctx)?,
                calendar: record.calendar()?,
            };
            Held::Zoned(
                ZonedDateTime::from_partial_with_provider(
                    partial,
                    Some(overflow),
                    Some(record.disambiguation()),
                    Some(record.offset_option(OffsetDisambiguation::Reject)),
                    provider(call.ctx)?,
                )
                .map_err(fault)?,
            )
        }
        "RelativePartial" => {
            let overflow = Overflow::Constrain;
            let calendar = record.calendar()?;
            let calendar_fields = record.date(overflow)?;
            let time = record.time(overflow)?;
            match record.time_zone("timeZone", call.ctx)? {
                None => Held::Date(
                    PlainDate::from_partial(
                        PartialDate {
                            calendar_fields,
                            calendar,
                        },
                        Some(overflow),
                    )
                    .map_err(fault)?,
                ),
                Some(time_zone) => Held::Zoned(
                    ZonedDateTime::from_partial_with_provider(
                        PartialZonedDateTime {
                            fields: ZonedDateTimeFields {
                                calendar_fields,
                                time,
                                offset: record.offset()?,
                            },
                            timezone: Some(time_zone),
                            calendar,
                        },
                        Some(overflow),
                        Some(temporal_rs::options::Disambiguation::Compatible),
                        Some(OffsetDisambiguation::Reject),
                        provider(call.ctx)?,
                    )
                    .map_err(fault)?,
                ),
            }
        }
        _ => return Err(Fault::kind("no such Temporal kind")),
    };
    wrap(call, held)
}

fn duration(record: &Record<'_>, partial: bool) -> Result<Duration, Fault> {
    let long = |name: &str| {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "an integral i64 the shim checked"
        )]
        record.number(name).map(|value| value as i64)
    };
    let wide = |name: &str| {
        #[expect(clippy::cast_possible_truncation, reason = "a finite integral double")]
        record.number(name).map(|value| value as i128)
    };
    if partial {
        return Duration::from_partial_duration(PartialDuration {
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
        })
        .map_err(fault);
    }
    Duration::new(
        long("years").unwrap_or_default(),
        long("months").unwrap_or_default(),
        long("weeks").unwrap_or_default(),
        long("days").unwrap_or_default(),
        long("hours").unwrap_or_default(),
        long("minutes").unwrap_or_default(),
        long("seconds").unwrap_or_default(),
        long("milliseconds").unwrap_or_default(),
        wide("microseconds").unwrap_or_default(),
        wide("nanoseconds").unwrap_or_default(),
    )
    .map_err(fault)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a field the shim checked fits, as V8 casts it"
)]
fn int(value: f64) -> i32 {
    value as i32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a field the shim checked fits, as V8 casts it"
)]
fn byte(value: f64) -> u8 {
    value as u8
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a field the shim checked fits, as V8 casts it"
)]
fn short(value: f64) -> u16 {
    value as u16
}

/// `temporalParse(kind, text, options)`: `text` parsed as the kind. A date kind or
/// `ZonedDateTime` with `null` options only parses (V8 reads its options between parsing and
/// building), answering `undefined`; `TimeZone`, `Offset` and `Calendar` answer the identifier.
pub(crate) fn parse(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let kind = call.text(0)?;
    let source = call.text(1)?;
    let text = source.str();
    let bytes = text.as_bytes();
    let check = !call.arg(2).is_object();
    let value = call.value(2).unwrap_or(value::Value::Null);
    let record = Record::of(&value);
    let held = match kind.str() {
        "Instant" => Held::Instant(Instant::from_utf8(bytes).map_err(fault)?),
        "Duration" => Held::Duration(Duration::from_utf8(bytes).map_err(fault)?),
        "PlainTime" => Held::Time(PlainTime::from_utf8(bytes).map_err(fault)?),
        "PlainDate" => {
            let parsed = ParsedDate::from_utf8(bytes).map_err(fault)?;
            if check {
                return Ok(JSValue::UNDEFINED);
            }
            Held::Date(PlainDate::from_parsed(parsed).map_err(fault)?)
        }
        "PlainDateTime" => {
            let parsed = ParsedDateTime::from_utf8(bytes).map_err(fault)?;
            if check {
                return Ok(JSValue::UNDEFINED);
            }
            Held::DateTime(PlainDateTime::from_parsed(parsed).map_err(fault)?)
        }
        "PlainYearMonth" => {
            let parsed = ParsedDate::year_month_from_utf8(bytes).map_err(fault)?;
            if check {
                return Ok(JSValue::UNDEFINED);
            }
            Held::YearMonth(PlainYearMonth::from_parsed(parsed).map_err(fault)?)
        }
        "PlainMonthDay" => {
            let parsed = ParsedDate::month_day_from_utf8(bytes).map_err(fault)?;
            if check {
                return Ok(JSValue::UNDEFINED);
            }
            Held::MonthDay(PlainMonthDay::from_parsed(parsed).map_err(fault)?)
        }
        "ZonedDateTime" => {
            let parsed = ParsedZonedDateTime::from_utf8_with_provider(bytes, provider(call.ctx)?)
                .map_err(fault)?;
            if check {
                return Ok(JSValue::UNDEFINED);
            }
            Held::Zoned(
                ZonedDateTime::from_parsed_with_provider(
                    parsed,
                    record.disambiguation(),
                    record.offset_option(OffsetDisambiguation::Reject),
                    provider(call.ctx)?,
                )
                .map_err(fault)?,
            )
        }
        "RelativeTo" => {
            match RelativeTo::try_from_str_with_provider(text, provider(call.ctx)?)
                .map_err(fault)?
            {
                RelativeTo::PlainDate(date) => Held::Date(date),
                RelativeTo::ZonedDateTime(zoned) => Held::Zoned(zoned),
            }
        }
        "TimeZone" => {
            let zone =
                TimeZone::try_from_str_with_provider(text, provider(call.ctx)?).map_err(fault)?;
            let id = zone
                .identifier_with_provider(provider(call.ctx)?)
                .unwrap_or_default();
            return Ok(call.string(&id));
        }
        "TimeZoneIdentifier" => {
            let zone = TimeZone::try_from_identifier_str_with_provider(text, provider(call.ctx)?)
                .map_err(fault)?;
            let id = zone
                .identifier_with_provider(provider(call.ctx)?)
                .unwrap_or_default();
            return Ok(call.string(&id));
        }
        "Offset" => {
            temporal_rs::UtcOffset::from_utf8(bytes).map_err(fault)?;
            return Ok(call.string(text));
        }
        "Calendar" => {
            let found = match temporal_rs::parsers::parse_allowed_calendar_formats(bytes) {
                Some([]) => Some(temporal_rs::Calendar::ISO),
                Some(inner) => std::str::from_utf8(inner).ok().and_then(calendar_of),
                None => calendar_of(text),
            };
            let id = found.map_or_default(|calendar| calendar.identifier());
            return Ok(call.string(id));
        }
        "CalendarName" => {
            let id = calendar_of(&text.to_ascii_lowercase())
                .map_or_default(|calendar| calendar.identifier());
            return Ok(call.string(id));
        }
        _ => return Err(Fault::kind("no such Temporal kind")),
    };
    wrap(call, held)
}

/// `temporalGet(value, field)`: one of the value's fields as V8's getters answer it.
pub(crate) fn get(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let field = call.text(1)?;
    let value = held(call, 0)?;
    ops::field(call, value, field.str())
}
