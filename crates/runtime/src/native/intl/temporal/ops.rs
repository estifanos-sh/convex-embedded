//! The `Temporal` operations on a value: its getters, and its methods as V8 calls them on
//! `temporal_capi`.

use core::cmp::Ordering;

use temporal_rs::fields::{DateTimeFields, YearMonthCalendarFields, ZonedDateTimeFields};
use temporal_rs::options::{OffsetDisambiguation, Overflow, RelativeTo, Unit};
use temporal_rs::provider::TransitionDirection;
use temporal_rs::{Calendar, Duration, PlainDate, PlainTime, TimeZone};

use super::held::{Held, held, wrap};
use super::record::{Record, calendar_of, range};
use super::{fault, provider};
use crate::native::{Call, Fault};
use crate::sys::{JSContext, JSValue};

fn num(value: impl Into<f64>) -> JSValue {
    JSValue::number(value.into())
}

#[expect(clippy::cast_precision_loss, reason = "V8 answers these as doubles")]
fn wide(value: i64) -> JSValue {
    JSValue::number(value as f64)
}

#[expect(clippy::cast_precision_loss, reason = "V8 answers these as doubles")]
fn huge(value: i128) -> JSValue {
    JSValue::number(value as f64)
}

fn optional<T: Into<f64>>(value: Option<T>) -> JSValue {
    value.map_or(JSValue::UNDEFINED, num)
}

/// The fields the date-bearing values share, by name.
macro_rules! calendar_field {
    ($call:expr, $value:expr, $field:expr) => {
        match $field {
            "calendarId" => $call.string($value.calendar().identifier()),
            "era" => match $value.era() {
                Some(era) if !era.is_empty() => $call.string(era.as_str()),
                _ => JSValue::UNDEFINED,
            },
            "eraYear" => optional($value.era_year()),
            "year" => num($value.year()),
            "month" => num($value.month()),
            "monthCode" => $call.string($value.month_code().as_str()),
            "daysInMonth" => num($value.days_in_month()),
            "daysInYear" => num($value.days_in_year()),
            "monthsInYear" => num($value.months_in_year()),
            "inLeapYear" => Call::boolean_value($value.in_leap_year()),
            _ => return Err(unknown()),
        }
    };
}

macro_rules! date_field {
    ($call:expr, $value:expr, $field:expr) => {
        match $field {
            "day" => num($value.day()),
            "dayOfWeek" => num($value.day_of_week()),
            "dayOfYear" => num($value.day_of_year()),
            "weekOfYear" => optional($value.week_of_year()),
            "yearOfWeek" => optional($value.year_of_week()),
            "daysInWeek" => num($value.days_in_week()),
            other => calendar_field!($call, $value, other),
        }
    };
}

macro_rules! time_field {
    ($value:expr, $field:expr) => {
        match $field {
            "hour" => Some(num($value.hour())),
            "minute" => Some(num($value.minute())),
            "second" => Some(num($value.second())),
            "millisecond" => Some(num($value.millisecond())),
            "microsecond" => Some(num($value.microsecond())),
            "nanosecond" => Some(num($value.nanosecond())),
            _ => None,
        }
    };
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unknown() -> Fault {
    Fault::kind("no such Temporal field")
}

/// A value's field.
pub(crate) fn field(call: &mut Call<'_>, value: &Held, field: &str) -> Result<JSValue, Fault> {
    Ok(match value {
        Held::Instant(instant) => match field {
            "epochMilliseconds" => wide(instant.epoch_milliseconds()),
            "epochNanoseconds" => call.string(&instant.epoch_nanoseconds().as_i128().to_string()),
            _ => return Err(unknown()),
        },
        Held::Zoned(zoned) => match field {
            "timeZoneId" => {
                let id = zoned
                    .time_zone()
                    .identifier_with_provider(provider(call.ctx)?)
                    .unwrap_or_default();
                call.string(&id)
            }
            "epochMilliseconds" => wide(zoned.epoch_milliseconds()),
            "epochNanoseconds" => call.string(&zoned.epoch_nanoseconds().as_i128().to_string()),
            "hoursInDay" => num(zoned
                .hours_in_day_with_provider(provider(call.ctx)?)
                .map_err(fault)?),
            "offsetNanoseconds" => wide(zoned.offset_nanoseconds()),
            "offset" => call.string(&zoned.offset()),
            other => match time_field!(zoned, other) {
                Some(out) => out,
                None => date_field!(call, zoned, other),
            },
        },
        Held::Date(date) => date_field!(call, date, field),
        Held::DateTime(date) => match time_field!(date, field) {
            Some(out) => out,
            None => date_field!(call, date, field),
        },
        Held::Time(time) => time_field!(time, field).ok_or_else(unknown)?,
        Held::YearMonth(month) => calendar_field!(call, month, field),
        Held::MonthDay(day) => match field {
            "calendarId" => call.string(day.calendar().identifier()),
            "monthCode" => call.string(day.month_code().as_str()),
            "day" => num(day.day()),
            _ => return Err(unknown()),
        },
        Held::Duration(duration) => match field {
            "years" => wide(duration.years()),
            "months" => wide(duration.months()),
            "weeks" => wide(duration.weeks()),
            "days" => wide(duration.days()),
            "hours" => wide(duration.hours()),
            "minutes" => wide(duration.minutes()),
            "seconds" => wide(duration.seconds()),
            "milliseconds" => wide(duration.milliseconds()),
            "microseconds" => huge(duration.microseconds()),
            "nanoseconds" => huge(duration.nanoseconds()),
            "sign" => num(f64::from(duration.sign() as i8)),
            "blank" => Call::boolean_value(duration.is_zero()),
            _ => return Err(unknown()),
        },
    })
}

fn order(ordering: Ordering) -> JSValue {
    num(match ordering {
        Ordering::Less => -1.0,
        Ordering::Equal => 0.0,
        Ordering::Greater => 1.0,
    })
}

fn duration_of<'a>(call: &mut Call<'a>, at: usize) -> Result<&'a Duration, Fault> {
    match held(call, at)? {
        Held::Duration(duration) => Ok(duration),
        _ => Err(Fault::kind("not a Temporal.Duration")),
    }
}

fn time_of<'a>(call: &mut Call<'a>, at: usize) -> Result<Option<&'a PlainTime>, Fault> {
    if call.arg(at).is_undefined() {
        return Ok(None);
    }
    match held(call, at)? {
        Held::Time(time) => Ok(Some(time)),
        _ => Err(Fault::kind("not a Temporal.PlainTime")),
    }
}

fn relative_of(call: &mut Call<'_>, at: usize) -> Result<Option<RelativeTo>, Fault> {
    if call.arg(at).is_undefined() {
        return Ok(None);
    }
    Ok(match held(call, at)? {
        Held::Date(date) => Some(RelativeTo::PlainDate(date.clone())),
        Held::Zoned(zoned) => Some(RelativeTo::ZonedDateTime(zoned.clone())),
        _ => None,
    })
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn mismatched() -> Fault {
    Fault::range("Mismatched calendars.")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unsupported() -> Fault {
    Fault::kind("no such Temporal operation")
}

fn calendar(record: &Record<'_>) -> Result<Calendar, Fault> {
    let id = record.text("calendar").unwrap_or("iso8601");
    calendar_of(id).ok_or_else(|| range("Invalid calendar string"))
}

fn time_zone(record: &Record<'_>, ctx: *mut JSContext) -> Result<TimeZone, Fault> {
    record
        .time_zone("timeZone", ctx)?
        .ok_or_else(|| range("Must specify time zone."))
}

/// `temporalCall(op, value, other, relativeTo, record)`: the operation `op` on the value.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per operation of each Temporal class"
)]
pub(crate) fn call(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let op = call.text(0)?;
    let value = held(call, 1)?;
    let record_value = call.value(4).unwrap_or(value::Value::Null);
    let record = Record::of(&record_value);
    let op = op.str();
    let out = match value {
        Held::Instant(instant) => match op {
            "add" => Held::Instant(instant.add(duration_of(call, 2)?).map_err(fault)?),
            "subtract" => Held::Instant(instant.subtract(duration_of(call, 2)?).map_err(fault)?),
            "until" | "since" => {
                let Held::Instant(other) = held(call, 2)? else {
                    return Err(unsupported());
                };
                let settings = record.difference()?;
                let out = if op == "until" {
                    instant.until(other, settings)
                } else {
                    instant.since(other, settings)
                };
                Held::Duration(out.map_err(fault)?)
            }
            "round" => Held::Instant(instant.round(record.rounding()?).map_err(fault)?),
            "compare" | "equals" => {
                let Held::Instant(other) = held(call, 2)? else {
                    return Err(unsupported());
                };
                let ordering = instant
                    .epoch_nanoseconds()
                    .as_i128()
                    .cmp(&other.epoch_nanoseconds().as_i128());
                return Ok(if op == "compare" {
                    order(ordering)
                } else {
                    Call::boolean_value(ordering == Ordering::Equal)
                });
            }
            "toString" => {
                let zone = record.time_zone("timeZone", call.ctx)?;
                let text = instant
                    .to_ixdtf_string_with_provider(
                        zone,
                        record.to_string_options(),
                        provider(call.ctx)?,
                    )
                    .map_err(fault)?;
                return Ok(call.string(&text));
            }
            "toZonedDateTimeISO" => Held::Zoned(
                instant
                    .to_zoned_date_time_iso_with_provider(
                        time_zone(&record, call.ctx)?,
                        provider(call.ctx)?,
                    )
                    .map_err(fault)?,
            ),
            "toInstant" => Held::Instant(*instant),
            _ => return Err(unsupported()),
        },
        Held::Zoned(zoned) => match op {
            "add" | "subtract" => {
                let duration = duration_of(call, 2)?;
                let overflow = Some(record.overflow());
                let out = if op == "add" {
                    zoned.add_with_provider(duration, overflow, provider(call.ctx)?)
                } else {
                    zoned.subtract_with_provider(duration, overflow, provider(call.ctx)?)
                };
                Held::Zoned(out.map_err(fault)?)
            }
            "until" | "since" => {
                let Held::Zoned(other) = held(call, 2)? else {
                    return Err(unsupported());
                };
                if zoned.calendar() != other.calendar() {
                    return Err(mismatched());
                }
                let settings = record.difference()?;
                let out = if op == "until" {
                    zoned.until_with_provider(other, settings, provider(call.ctx)?)
                } else {
                    zoned.since_with_provider(other, settings, provider(call.ctx)?)
                };
                Held::Duration(out.map_err(fault)?)
            }
            "round" => Held::Zoned(
                zoned
                    .round_with_provider(record.rounding()?, provider(call.ctx)?)
                    .map_err(fault)?,
            ),
            "compare" => {
                let Held::Zoned(other) = held(call, 2)? else {
                    return Err(unsupported());
                };
                return Ok(order(zoned.compare_instant(other)));
            }
            "equals" => {
                let Held::Zoned(other) = held(call, 2)? else {
                    return Err(unsupported());
                };
                return Ok(Call::boolean_value(
                    zoned
                        .equals_with_provider(other, provider(call.ctx)?)
                        .map_err(fault)?,
                ));
            }
            "with" => {
                let overflow = record.overflow();
                let fields = ZonedDateTimeFields {
                    calendar_fields: record.date(overflow)?,
                    time: record.time(overflow)?,
                    offset: record.offset()?,
                };
                Held::Zoned(
                    zoned
                        .with_with_provider(
                            fields,
                            Some(record.disambiguation()),
                            Some(record.offset_option(OffsetDisambiguation::Prefer)),
                            Some(overflow),
                            provider(call.ctx)?,
                        )
                        .map_err(fault)?,
                )
            }
            "withCalendar" => Held::Zoned(zoned.with_calendar(calendar(&record)?)),
            "withTimeZone" => Held::Zoned(
                zoned
                    .with_time_zone_with_provider(
                        time_zone(&record, call.ctx)?,
                        provider(call.ctx)?,
                    )
                    .map_err(fault)?,
            ),
            "withPlainTime" => {
                let time = time_of(call, 2)?.copied();
                Held::Zoned(
                    zoned
                        .with_plain_time_and_provider(time, provider(call.ctx)?)
                        .map_err(fault)?,
                )
            }
            "toString" => {
                let options = record.to_string_options();
                let text = zoned
                    .to_ixdtf_string_with_provider(
                        record.display_offset(),
                        record.display_time_zone(),
                        record.display_calendar(),
                        options,
                        provider(call.ctx)?,
                    )
                    .map_err(fault)?;
                return Ok(call.string(&text));
            }
            "startOfDay" => Held::Zoned(
                zoned
                    .start_of_day_with_provider(provider(call.ctx)?)
                    .map_err(fault)?,
            ),
            "transition" => {
                let direction = if record.text("direction") == Some("previous") {
                    TransitionDirection::Previous
                } else {
                    TransitionDirection::Next
                };
                match zoned
                    .get_time_zone_transition_with_provider(direction, provider(call.ctx)?)
                    .map_err(fault)?
                {
                    Some(next) => Held::Zoned(next),
                    None => return Ok(JSValue::NULL),
                }
            }
            "toInstant" => Held::Instant(zoned.to_instant()),
            "toPlainDate" => Held::Date(zoned.to_plain_date()),
            "toPlainTime" => Held::Time(zoned.to_plain_time()),
            "toPlainDateTime" => Held::DateTime(zoned.to_plain_date_time()),
            "toZonedDateTime" => Held::Zoned(zoned.clone()),
            _ => return Err(unsupported()),
        },
        Held::Date(date) => match op {
            "add" | "subtract" => {
                let duration = duration_of(call, 2)?;
                let overflow = Some(record.overflow());
                let out = if op == "add" {
                    date.add(duration, overflow)
                } else {
                    date.subtract(duration, overflow)
                };
                Held::Date(out.map_err(fault)?)
            }
            "until" | "since" => {
                let Held::Date(other) = held(call, 2)? else {
                    return Err(unsupported());
                };
                if date.calendar() != other.calendar() {
                    return Err(mismatched());
                }
                let settings = record.difference()?;
                let out = if op == "until" {
                    date.until(other, settings)
                } else {
                    date.since(other, settings)
                };
                Held::Duration(out.map_err(fault)?)
            }
            "compare" | "equals" => {
                let Held::Date(other) = held(call, 2)? else {
                    return Err(unsupported());
                };
                return Ok(if op == "compare" {
                    order(date.compare_iso(other))
                } else {
                    Call::boolean_value(date == other)
                });
            }
            "with" => {
                let overflow = record.overflow();
                Held::Date(
                    date.with(record.date(overflow)?, Some(overflow))
                        .map_err(fault)?,
                )
            }
            "withCalendar" => Held::Date(date.with_calendar(calendar(&record)?)),
            "toPlainDateTime" => {
                let time = time_of(call, 2)?.copied();
                Held::DateTime(date.to_plain_date_time(time).map_err(fault)?)
            }
            "toPlainYearMonth" => Held::YearMonth(date.to_plain_year_month().map_err(fault)?),
            "toPlainMonthDay" => Held::MonthDay(date.to_plain_month_day().map_err(fault)?),
            "toZonedDateTime" => {
                let time = time_of(call, 2)?.copied();
                Held::Zoned(
                    date.to_zoned_date_time_with_provider(
                        time_zone(&record, call.ctx)?,
                        time,
                        provider(call.ctx)?,
                    )
                    .map_err(fault)?,
                )
            }
            "toString" => return Ok(call.string(&date.to_ixdtf_string(record.display_calendar()))),
            "toPlainDate" => Held::Date(date.clone()),
            _ => return Err(unsupported()),
        },
        Held::Time(time) => match op {
            "add" => Held::Time(time.add(duration_of(call, 2)?).map_err(fault)?),
            "subtract" => Held::Time(time.subtract(duration_of(call, 2)?).map_err(fault)?),
            "until" | "since" => {
                let Held::Time(other) = held(call, 2)? else {
                    return Err(unsupported());
                };
                let settings = record.difference()?;
                let out = if op == "until" {
                    time.until(other, settings)
                } else {
                    time.since(other, settings)
                };
                Held::Duration(out.map_err(fault)?)
            }
            "round" => Held::Time(time.round(record.rounding()?).map_err(fault)?),
            "compare" | "equals" => {
                let Held::Time(other) = held(call, 2)? else {
                    return Err(unsupported());
                };
                return Ok(if op == "compare" {
                    order(time.cmp(other))
                } else {
                    Call::boolean_value(time == other)
                });
            }
            "with" => {
                let overflow = record.overflow();
                Held::Time(
                    time.with(record.time(overflow)?, Some(overflow))
                        .map_err(fault)?,
                )
            }
            "toString" => {
                let text = time
                    .to_ixdtf_string(record.to_string_options())
                    .map_err(fault)?;
                return Ok(call.string(&text));
            }
            "toPlainTime" => Held::Time(*time),
            _ => return Err(unsupported()),
        },
        Held::DateTime(date) => match op {
            "add" | "subtract" => {
                let duration = duration_of(call, 2)?;
                let overflow = Some(record.overflow());
                let out = if op == "add" {
                    date.add(duration, overflow)
                } else {
                    date.subtract(duration, overflow)
                };
                Held::DateTime(out.map_err(fault)?)
            }
            "until" | "since" => {
                let Held::DateTime(other) = held(call, 2)? else {
                    return Err(unsupported());
                };
                if date.calendar() != other.calendar() {
                    return Err(mismatched());
                }
                let settings = record.difference()?;
                let out = if op == "until" {
                    date.until(other, settings)
                } else {
                    date.since(other, settings)
                };
                Held::Duration(out.map_err(fault)?)
            }
            "round" => Held::DateTime(date.round(record.rounding()?).map_err(fault)?),
            "compare" | "equals" => {
                let Held::DateTime(other) = held(call, 2)? else {
                    return Err(unsupported());
                };
                return Ok(if op == "compare" {
                    order(date.compare_iso(other))
                } else {
                    Call::boolean_value(date == other)
                });
            }
            "with" => {
                let overflow = record.overflow();
                let fields = DateTimeFields {
                    calendar_fields: record.date(overflow)?,
                    time: record.time(overflow)?,
                };
                Held::DateTime(date.with(fields, Some(overflow)).map_err(fault)?)
            }
            "withCalendar" => Held::DateTime(date.with_calendar(calendar(&record)?)),
            "withPlainTime" => {
                let time = time_of(call, 2)?.copied();
                Held::DateTime(date.with_time(time).map_err(fault)?)
            }
            "toZonedDateTime" => Held::Zoned(
                date.to_zoned_date_time_with_provider(
                    time_zone(&record, call.ctx)?,
                    record.disambiguation(),
                    provider(call.ctx)?,
                )
                .map_err(fault)?,
            ),
            "toPlainDate" => Held::Date(date.to_plain_date()),
            "toPlainTime" => Held::Time(date.to_plain_time()),
            "toPlainDateTime" => Held::DateTime(date.clone()),
            "toString" => {
                let text = date
                    .to_ixdtf_string(record.to_string_options(), record.display_calendar())
                    .map_err(fault)?;
                return Ok(call.string(&text));
            }
            _ => return Err(unsupported()),
        },
        Held::YearMonth(month) => match op {
            "add" | "subtract" => {
                let duration = duration_of(call, 2)?;
                let overflow = record.overflow();
                let out = if op == "add" {
                    month.add(duration, overflow)
                } else {
                    month.subtract(duration, overflow)
                };
                Held::YearMonth(out.map_err(fault)?)
            }
            "until" | "since" => {
                let Held::YearMonth(other) = held(call, 2)? else {
                    return Err(unsupported());
                };
                if month.calendar() != other.calendar() {
                    return Err(mismatched());
                }
                let settings = record.difference()?;
                let out = if op == "until" {
                    month.until(other, settings)
                } else {
                    month.since(other, settings)
                };
                Held::Duration(out.map_err(fault)?)
            }
            "compare" | "equals" => {
                let Held::YearMonth(other) = held(call, 2)? else {
                    return Err(unsupported());
                };
                return Ok(if op == "compare" {
                    order(month.compare_iso(other))
                } else {
                    Call::boolean_value(month == other)
                });
            }
            "with" => {
                let overflow = record.overflow();
                let fields = record.date(overflow)?;
                let fields = YearMonthCalendarFields {
                    year: fields.year,
                    month: fields.month,
                    month_code: fields.month_code,
                    era: fields.era,
                    era_year: fields.era_year,
                };
                Held::YearMonth(month.with(fields, Some(overflow)).map_err(fault)?)
            }
            "toPlainDate" => Held::Date(
                month
                    .to_plain_date(Some(record.date(Overflow::Constrain)?))
                    .map_err(fault)?,
            ),
            "toString" => return Ok(call.string(&month.to_ixdtf_string(record.display_calendar()))),
            _ => return Err(unsupported()),
        },
        Held::MonthDay(day) => match op {
            "equals" => {
                let Held::MonthDay(other) = held(call, 2)? else {
                    return Err(unsupported());
                };
                return Ok(Call::boolean_value(day == other));
            }
            "with" => {
                let overflow = record.overflow();
                Held::MonthDay(
                    day.with(record.date(overflow)?, Some(overflow))
                        .map_err(fault)?,
                )
            }
            "toPlainDate" => Held::Date(
                day.to_plain_date(Some(record.date(Overflow::Constrain)?))
                    .map_err(fault)?,
            ),
            "toString" => return Ok(call.string(&day.to_ixdtf_string(record.display_calendar()))),
            _ => return Err(unsupported()),
        },
        Held::Duration(duration) => match op {
            "add" => Held::Duration(duration.add(duration_of(call, 2)?).map_err(fault)?),
            "subtract" => Held::Duration(duration.subtract(duration_of(call, 2)?).map_err(fault)?),
            "negated" => Held::Duration(duration.negated()),
            "abs" => Held::Duration(duration.abs()),
            "round" => {
                let relative = relative_of(call, 3)?;
                Held::Duration(
                    duration
                        .round_with_provider(record.rounding()?, relative, provider(call.ctx)?)
                        .map_err(fault)?,
                )
            }
            "total" => {
                let relative = relative_of(call, 3)?;
                let unit = record.unit("unit").unwrap_or(Unit::Nanosecond);
                let total = duration
                    .total_with_provider(unit, relative, provider(call.ctx)?)
                    .map_err(fault)?;
                return Ok(num(total.as_inner()));
            }
            "compare" => {
                let other = duration_of(call, 2)?;
                let relative = relative_of(call, 3)?;
                return Ok(order(
                    duration
                        .compare_with_provider(other, relative, provider(call.ctx)?)
                        .map_err(fault)?,
                ));
            }
            "toString" => {
                let text = duration
                    .as_temporal_string(record.to_string_options())
                    .map_err(fault)?;
                return Ok(call.string(&text));
            }
            _ => return Err(unsupported()),
        },
    };
    wrap(call, out)
}

/// `temporalIso(value)`: the value's ISO fields, `[year, month, day, hour, minute, second,
/// millisecond, microsecond, nanosecond]`, and for an instant or a zoned value its epoch
/// milliseconds, for `Intl.DateTimeFormat`.
pub(crate) fn iso(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let value = held(call, 0)?;
    let (date, time, epoch) = match value {
        Held::Instant(instant) => (None, None, Some(instant.epoch_milliseconds())),
        Held::Zoned(zoned) => (
            Some(zoned.to_plain_date_time().to_plain_date()),
            Some(zoned.to_plain_time()),
            Some(zoned.epoch_milliseconds()),
        ),
        Held::Date(date) => (Some(date.clone()), None, None),
        Held::DateTime(date) => (Some(date.to_plain_date()), Some(date.to_plain_time()), None),
        Held::Time(time) => (None, Some(*time), None),
        Held::YearMonth(month) => (
            Some(iso_date(&month.to_ixdtf_string(
                temporal_rs::options::DisplayCalendar::Always,
            ))?),
            None,
            None,
        ),
        Held::MonthDay(day) => (
            Some(iso_date(&day.to_ixdtf_string(
                temporal_rs::options::DisplayCalendar::Always,
            ))?),
            None,
            None,
        ),
        Held::Duration(_) => return Err(unsupported()),
    };
    let (year, month, day) = match &date {
        Some(date) => {
            let iso = date.to_plain_date_time(None).map_err(fault)?;
            (
                f64::from(iso.iso_year()),
                f64::from(iso.iso_month()),
                f64::from(iso.iso_day()),
            )
        }
        None => (1970.0, 1.0, 1.0),
    };
    let time = time.unwrap_or_default();
    let mut values = vec![
        num(year),
        num(month),
        num(day),
        num(time.hour()),
        num(time.minute()),
        num(time.second()),
        num(time.millisecond()),
        num(time.microsecond()),
        num(time.nanosecond()),
    ];
    if let Some(epoch) = epoch {
        values.push(wide(epoch));
    }
    Ok(call.array(&values))
}

/// The ISO date an IXDTF string with its calendar always shown begins with.
fn iso_date(text: &str) -> Result<PlainDate, Fault> {
    let date = text.split('[').next().unwrap_or_default();
    PlainDate::from_utf8(date.as_bytes()).map_err(fault)
}
