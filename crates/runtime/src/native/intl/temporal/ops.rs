//! docs/spec/runtime/globals.yaml, Temporal

use core::cmp::Ordering;

use temporal_rs::options::{DisplayCalendar, OffsetDisambiguation, Overflow, RelativeTo, Unit};
use temporal_rs::provider::TransitionDirection;
use temporal_rs::{Duration, PlainDate, PlainTime};

use super::record::Record;
use super::table::{Get, Op};
use super::{Temporal, held, numbered, offset_option, provider, wrap};
use crate::native::{Call, Fault};
use crate::value::{Context, Held};

fn num(ctx: &Context, value: impl Into<f64>) -> Held<'_> {
    ctx.number(value.into())
}

#[expect(clippy::cast_precision_loss, reason = "V8 answers these as doubles")]
fn wide(ctx: &Context, value: i64) -> Held<'_> {
    ctx.number(value as f64)
}

#[expect(clippy::cast_precision_loss, reason = "V8 answers these as doubles")]
fn huge(ctx: &Context, value: i128) -> Held<'_> {
    ctx.number(value as f64)
}

fn optional<T: Into<f64>>(ctx: &Context, value: Option<T>) -> Held<'_> {
    value.map_or_else(|| ctx.undefined(), |value| num(ctx, value))
}

/// docs/spec/runtime/globals.yaml, Temporal
macro_rules! calendar_field {
    ($ctx:expr, $value:expr, $field:expr) => {
        match $field {
            Get::CalendarId => $ctx.string($value.calendar().identifier())?,
            Get::Era => match $value.era() {
                Some(era) if !era.is_empty() => $ctx.string(era.as_str())?,
                _ => $ctx.undefined(),
            },
            Get::EraYear => optional($ctx, $value.era_year()),
            Get::Year => num($ctx, $value.year()),
            Get::Month => num($ctx, $value.month()),
            Get::MonthCode => $ctx.string($value.month_code().as_str())?,
            Get::DaysInMonth => num($ctx, $value.days_in_month()),
            Get::DaysInYear => num($ctx, $value.days_in_year()),
            Get::MonthsInYear => num($ctx, $value.months_in_year()),
            Get::InLeapYear => $ctx.boolean($value.in_leap_year()),
            _ => return Err(unknown()),
        }
    };
}

macro_rules! date_field {
    ($ctx:expr, $value:expr, $field:expr) => {
        match $field {
            Get::Day => num($ctx, $value.day()),
            Get::DayOfWeek => num($ctx, $value.day_of_week()),
            Get::DayOfYear => num($ctx, $value.day_of_year()),
            Get::WeekOfYear => optional($ctx, $value.week_of_year()),
            Get::YearOfWeek => optional($ctx, $value.year_of_week()),
            Get::DaysInWeek => num($ctx, $value.days_in_week()),
            other => calendar_field!($ctx, $value, other),
        }
    };
}

macro_rules! time_field {
    ($ctx:expr, $value:expr, $field:expr) => {
        match $field {
            Get::Hour => Some(num($ctx, $value.hour())),
            Get::Minute => Some(num($ctx, $value.minute())),
            Get::Second => Some(num($ctx, $value.second())),
            Get::Millisecond => Some(num($ctx, $value.millisecond())),
            Get::Microsecond => Some(num($ctx, $value.microsecond())),
            Get::Nanosecond => Some(num($ctx, $value.nanosecond())),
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

/// docs/spec/runtime/globals.yaml, Temporal
pub(super) fn field<'c>(ctx: &'c Context, value: &Temporal, field: Get) -> Result<Held<'c>, Fault> {
    Ok(match value {
        Temporal::Instant(instant) => match field {
            Get::EpochMilliseconds => wide(ctx, instant.epoch_milliseconds()),
            Get::EpochNanoseconds => {
                ctx.string(&instant.epoch_nanoseconds().as_i128().to_string())?
            }
            _ => return Err(unknown()),
        },
        Temporal::Zoned(zoned) => match field {
            Get::TimeZoneId => {
                let id = zoned
                    .time_zone()
                    .identifier_with_provider(provider(ctx)?)
                    .unwrap_or_default();
                ctx.string(&id)?
            }
            Get::EpochMilliseconds => wide(ctx, zoned.epoch_milliseconds()),
            Get::EpochNanoseconds => {
                ctx.string(&zoned.epoch_nanoseconds().as_i128().to_string())?
            }
            Get::HoursInDay => num(ctx, zoned.hours_in_day_with_provider(provider(ctx)?)?),
            Get::OffsetNanoseconds => wide(ctx, zoned.offset_nanoseconds()),
            Get::Offset => ctx.string(&zoned.offset())?,
            other => match time_field!(ctx, zoned, other) {
                Some(out) => out,
                None => date_field!(ctx, zoned, other),
            },
        },
        Temporal::Date(date) => date_field!(ctx, date, field),
        Temporal::DateTime(date) => match time_field!(ctx, date, field) {
            Some(out) => out,
            None => date_field!(ctx, date, field),
        },
        Temporal::Time(time) => time_field!(ctx, time, field).ok_or_else(unknown)?,
        Temporal::YearMonth(month) => calendar_field!(ctx, month, field),
        Temporal::MonthDay(day) => match field {
            Get::CalendarId => ctx.string(day.calendar().identifier())?,
            Get::MonthCode => ctx.string(day.month_code().as_str())?,
            Get::Day => num(ctx, day.day()),
            _ => return Err(unknown()),
        },
        Temporal::Duration(duration) => match field {
            Get::Years => wide(ctx, duration.years()),
            Get::Months => wide(ctx, duration.months()),
            Get::Weeks => wide(ctx, duration.weeks()),
            Get::Days => wide(ctx, duration.days()),
            Get::Hours => wide(ctx, duration.hours()),
            Get::Minutes => wide(ctx, duration.minutes()),
            Get::Seconds => wide(ctx, duration.seconds()),
            Get::Milliseconds => wide(ctx, duration.milliseconds()),
            Get::Microseconds => huge(ctx, duration.microseconds()),
            Get::Nanoseconds => huge(ctx, duration.nanoseconds()),
            Get::Sign => num(ctx, f64::from(duration.sign() as i8)),
            Get::Blank => ctx.boolean(duration.is_zero()),
            _ => return Err(unknown()),
        },
    })
}

fn order(ctx: &Context, ordering: Ordering) -> Held<'_> {
    ctx.number(match ordering {
        Ordering::Less => -1.0,
        Ordering::Equal => 0.0,
        Ordering::Greater => 1.0,
    })
}

fn verdict(ctx: &Context, op: Op, ordering: Ordering, equal: bool) -> Held<'_> {
    if op == Op::Compare {
        order(ctx, ordering)
    } else {
        ctx.boolean(equal)
    }
}

fn duration_of<'v>(object: &'v Held<'_>) -> Result<&'v Duration, Fault> {
    match held(object)? {
        Temporal::Duration(duration) => Ok(duration),
        _ => Err(Fault::kind("not a Temporal.Duration")),
    }
}

fn time_of(object: &Held<'_>) -> Result<Option<PlainTime>, Fault> {
    if object.is_undefined() {
        return Ok(None);
    }
    match held(object)? {
        Temporal::Time(time) => Ok(Some(*time)),
        _ => Err(Fault::kind("not a Temporal.PlainTime")),
    }
}

fn relative_of(object: &Held<'_>) -> Result<Option<RelativeTo>, Fault> {
    if object.is_undefined() {
        return Ok(None);
    }
    Ok(match held(object)? {
        Temporal::Date(date) => Some(RelativeTo::PlainDate(date.clone())),
        Temporal::Zoned(zoned) => Some(RelativeTo::ZonedDateTime(zoned.clone())),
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

macro_rules! peer {
    ($object:expr, $class:ident) => {{
        let Temporal::$class(other) = held($object)? else {
            return Err(unsupported());
        };
        other
    }};
}

macro_rules! calendared {
    ($value:ident, $object:expr, $class:ident) => {{
        let other = peer!($object, $class);
        if $value.calendar() != other.calendar() {
            return Err(mismatched());
        }
        other
    }};
}

macro_rules! shift {
    ($op:ident, $value:ident.$add:ident | $subtract:ident($($argument:expr),+)) => {
        if $op == Op::Add {
            $value.$add($($argument),+)?
        } else {
            $value.$subtract($($argument),+)?
        }
    };
}

macro_rules! differ {
    ($op:ident, $record:ident, $value:ident.$until:ident | $since:ident($other:expr $(, $provider:expr)?)) => {{
        let other = $other;
        let settings = $record.difference()?;
        if $op == Op::Until {
            $value.$until(other, settings $(, $provider)?)?
        } else {
            $value.$since(other, settings $(, $provider)?)?
        }
    }};
}

macro_rules! versus {
    ($ctx:ident, $op:ident, $value:ident.$order:ident($other:expr)) => {{
        let other = $other;
        return Ok(verdict($ctx, $op, $value.$order(other), $value == other));
    }};
}

macro_rules! with {
    ($record:ident.$fields:ident, $value:ident) => {{
        let overflow = $record.option("overflow");
        $value
            .with($record.$fields(overflow)?, Some(overflow))?
            .into()
    }};
}

/// docs/spec/runtime/globals.yaml, Temporal
#[expect(
    clippy::too_many_lines,
    reason = "one arm per operation of each Temporal class"
)]
pub(crate) fn call<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let op = numbered(call, 0, Op::ALL, "no such Temporal operation")?;
    let call: &Call<'c> = call;
    let (object, other, relative) = (call.arg(1), call.arg(2), call.arg(3));
    let value = held(&object)?;
    let record = Record::read(call, 4, op.names()).unwrap_or_else(|| Record::empty(call));
    let ctx = call.ctx;
    let text = |text: &str| -> Result<Held<'c>, Fault> { Ok(ctx.string(text)?) };
    let out: Temporal = match value {
        Temporal::Instant(instant) => match op {
            Op::Add | Op::Subtract => {
                shift!(op, instant.add | subtract(duration_of(&other)?)).into()
            }
            Op::Until | Op::Since => {
                differ!(op, record, instant.until | since(peer!(&other, Instant))).into()
            }
            Op::Round => instant.round(record.rounding()?)?.into(),
            Op::Compare | Op::Equals => {
                let theirs = peer!(&other, Instant).epoch_nanoseconds().as_i128();
                let ours = instant.epoch_nanoseconds().as_i128();
                return Ok(verdict(ctx, op, ours.cmp(&theirs), ours == theirs));
            }
            Op::ToString => {
                return text(&instant.to_ixdtf_string_with_provider(
                    record.time_zone(ctx)?,
                    record.to_string_options(),
                    provider(ctx)?,
                )?);
            }
            Op::ToZonedDateTimeIso => instant
                .to_zoned_date_time_iso_with_provider(
                    record.required_time_zone(ctx)?,
                    provider(ctx)?,
                )?
                .into(),
            _ => return Err(unsupported()),
        },
        Temporal::Zoned(zoned) => match op {
            Op::Add | Op::Subtract => shift!(
                op,
                zoned.add_with_provider
                    | subtract_with_provider(
                        duration_of(&other)?,
                        Some(record.option("overflow")),
                        provider(ctx)?
                    )
            )
            .into(),
            Op::Until | Op::Since => differ!(
                op,
                record,
                zoned.until_with_provider
                    | since_with_provider(calendared!(zoned, &other, Zoned), provider(ctx)?)
            )
            .into(),
            Op::Round => zoned
                .round_with_provider(record.rounding()?, provider(ctx)?)?
                .into(),
            Op::Compare => return Ok(order(ctx, zoned.compare_instant(peer!(&other, Zoned)))),
            Op::Equals => {
                let equal = zoned.equals_with_provider(peer!(&other, Zoned), provider(ctx)?)?;
                return Ok(ctx.boolean(equal));
            }
            Op::With => {
                let overflow = record.option("overflow");
                zoned
                    .with_with_provider(
                        record.zoned(overflow)?,
                        Some(record.option("disambiguation")),
                        Some(offset_option(record, OffsetDisambiguation::Prefer)),
                        Some(overflow),
                        provider(ctx)?,
                    )?
                    .into()
            }
            Op::WithCalendar => zoned.with_calendar(record.calendar()?).into(),
            Op::WithTimeZone => zoned
                .with_time_zone_with_provider(record.required_time_zone(ctx)?, provider(ctx)?)?
                .into(),
            Op::WithPlainTime => zoned
                .with_plain_time_and_provider(time_of(&other)?, provider(ctx)?)?
                .into(),
            Op::ToString => {
                return text(&zoned.to_ixdtf_string_with_provider(
                    record.option("offset"),
                    record.option("timeZoneName"),
                    record.option("calendarName"),
                    record.to_string_options(),
                    provider(ctx)?,
                )?);
            }
            Op::StartOfDay => zoned.start_of_day_with_provider(provider(ctx)?)?.into(),
            Op::Transition => {
                let previous = record
                    .text("direction")
                    .is_some_and(|direction| direction.str() == "previous");
                let direction = if previous {
                    TransitionDirection::Previous
                } else {
                    TransitionDirection::Next
                };
                let next =
                    zoned.get_time_zone_transition_with_provider(direction, provider(ctx)?)?;
                return next.map_or_else(|| Ok(ctx.null()), |next| wrap(ctx, next));
            }
            Op::ToInstant => zoned.to_instant().into(),
            Op::ToPlainDate => zoned.to_plain_date().into(),
            Op::ToPlainTime => zoned.to_plain_time().into(),
            Op::ToPlainDateTime => zoned.to_plain_date_time().into(),
            _ => return Err(unsupported()),
        },
        Temporal::Date(date) => match op {
            Op::Add | Op::Subtract => shift!(
                op,
                date.add | subtract(duration_of(&other)?, Some(record.option("overflow")))
            )
            .into(),
            Op::Until | Op::Since => differ!(
                op,
                record,
                date.until | since(calendared!(date, &other, Date))
            )
            .into(),
            Op::Compare | Op::Equals => {
                versus!(ctx, op, date.compare_iso(peer!(&other, Date)))
            }
            Op::With => with!(record.date, date),
            Op::WithCalendar => date.with_calendar(record.calendar()?).into(),
            Op::ToPlainDateTime => date.to_plain_date_time(time_of(&other)?)?.into(),
            Op::ToPlainYearMonth => date.to_plain_year_month()?.into(),
            Op::ToPlainMonthDay => date.to_plain_month_day()?.into(),
            Op::ToZonedDateTime => {
                let time = time_of(&other)?;
                let zone = record.required_time_zone(ctx)?;
                date.to_zoned_date_time_with_provider(zone, time, provider(ctx)?)?
                    .into()
            }
            Op::ToString => return text(&date.to_ixdtf_string(record.option("calendarName"))),
            _ => return Err(unsupported()),
        },
        Temporal::Time(time) => match op {
            Op::Add | Op::Subtract => shift!(op, time.add | subtract(duration_of(&other)?)).into(),
            Op::Until | Op::Since => {
                differ!(op, record, time.until | since(peer!(&other, Time))).into()
            }
            Op::Round => time.round(record.rounding()?)?.into(),
            Op::Compare | Op::Equals => {
                versus!(ctx, op, time.cmp(peer!(&other, Time)))
            }
            Op::With => with!(record.time, time),
            Op::ToString => return text(&time.to_ixdtf_string(record.to_string_options())?),
            _ => return Err(unsupported()),
        },
        Temporal::DateTime(date) => match op {
            Op::Add | Op::Subtract => shift!(
                op,
                date.add | subtract(duration_of(&other)?, Some(record.option("overflow")))
            )
            .into(),
            Op::Until | Op::Since => differ!(
                op,
                record,
                date.until | since(calendared!(date, &other, DateTime))
            )
            .into(),
            Op::Round => date.round(record.rounding()?)?.into(),
            Op::Compare | Op::Equals => {
                versus!(ctx, op, date.compare_iso(peer!(&other, DateTime)))
            }
            Op::With => with!(record.date_time, date),
            Op::WithCalendar => date.with_calendar(record.calendar()?).into(),
            Op::WithPlainTime => date.with_time(time_of(&other)?)?.into(),
            Op::ToZonedDateTime => {
                let zone = record.required_time_zone(ctx)?;
                let disambiguation = record.option("disambiguation");
                date.to_zoned_date_time_with_provider(zone, disambiguation, provider(ctx)?)?
                    .into()
            }
            Op::ToPlainDate => date.to_plain_date().into(),
            Op::ToPlainTime => date.to_plain_time().into(),
            Op::ToString => {
                let options = record.to_string_options();
                return text(&date.to_ixdtf_string(options, record.option("calendarName"))?);
            }
            _ => return Err(unsupported()),
        },
        Temporal::YearMonth(month) => match op {
            Op::Add | Op::Subtract => shift!(
                op,
                month.add | subtract(duration_of(&other)?, record.option("overflow"))
            )
            .into(),
            Op::Until | Op::Since => differ!(
                op,
                record,
                month.until | since(calendared!(month, &other, YearMonth))
            )
            .into(),
            Op::Compare | Op::Equals => {
                versus!(ctx, op, month.compare_iso(peer!(&other, YearMonth)))
            }
            Op::With => with!(record.year_month, month),
            Op::ToPlainDate => month
                .to_plain_date(Some(record.date(Overflow::Constrain)?))?
                .into(),
            Op::ToString => return text(&month.to_ixdtf_string(record.option("calendarName"))),
            _ => return Err(unsupported()),
        },
        Temporal::MonthDay(day) => match op {
            Op::Equals => return Ok(ctx.boolean(day == peer!(&other, MonthDay))),
            Op::With => with!(record.date, day),
            Op::ToPlainDate => day
                .to_plain_date(Some(record.date(Overflow::Constrain)?))?
                .into(),
            Op::ToString => return text(&day.to_ixdtf_string(record.option("calendarName"))),
            _ => return Err(unsupported()),
        },
        Temporal::Duration(duration) => match op {
            Op::Add | Op::Subtract => {
                shift!(op, duration.add | subtract(duration_of(&other)?)).into()
            }
            Op::Negated => duration.negated().into(),
            Op::Abs => duration.abs().into(),
            Op::Round => {
                let relative = relative_of(&relative)?;
                duration
                    .round_with_provider(record.rounding()?, relative, provider(ctx)?)?
                    .into()
            }
            Op::Total => {
                let relative = relative_of(&relative)?;
                let unit = record.parsed("unit").unwrap_or(Unit::Nanosecond);
                let total = duration.total_with_provider(unit, relative, provider(ctx)?)?;
                return Ok(num(ctx, total.as_inner()));
            }
            Op::Compare => {
                let other = duration_of(&other)?;
                let relative = relative_of(&relative)?;
                let ordering = duration.compare_with_provider(other, relative, provider(ctx)?)?;
                return Ok(order(ctx, ordering));
            }
            Op::ToString => {
                return text(&duration.as_temporal_string(record.to_string_options())?);
            }
            _ => return Err(unsupported()),
        },
    };
    wrap(ctx, out)
}

/// docs/spec/runtime/globals.yaml, Temporal; docs/spec/runtime/intl.yaml, Data
pub(crate) fn iso<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let object = call.arg(0);
    let ctx = call.ctx;
    let (date, time, epoch) = match held(&object)? {
        Temporal::Instant(instant) => (None, None, Some(instant.epoch_milliseconds())),
        Temporal::Zoned(zoned) => (
            Some(zoned.to_plain_date_time().to_plain_date()),
            Some(zoned.to_plain_time()),
            Some(zoned.epoch_milliseconds()),
        ),
        Temporal::Date(date) => (Some(date.clone()), None, None),
        Temporal::DateTime(date) => (Some(date.to_plain_date()), Some(date.to_plain_time()), None),
        Temporal::Time(time) => (None, Some(*time), None),
        Temporal::YearMonth(month) => (
            Some(iso_date(&month.to_ixdtf_string(DisplayCalendar::Always))?),
            None,
            None,
        ),
        Temporal::MonthDay(day) => (
            Some(iso_date(&day.to_ixdtf_string(DisplayCalendar::Always))?),
            None,
            None,
        ),
        Temporal::Duration(_) => return Err(unsupported()),
    };
    let (year, month, day) = match &date {
        Some(date) => {
            let iso = date.to_plain_date_time(None)?;
            (
                f64::from(iso.iso_year()),
                f64::from(iso.iso_month()),
                f64::from(iso.iso_day()),
            )
        }
        None => (1970.0, 1.0, 1.0),
    };
    let time = time.unwrap_or_default();
    let values = [
        ctx.number(year),
        ctx.number(month),
        ctx.number(day),
        num(ctx, time.hour()),
        num(ctx, time.minute()),
        num(ctx, time.second()),
        num(ctx, time.millisecond()),
        num(ctx, time.microsecond()),
        num(ctx, time.nanosecond()),
    ];
    let epoch = epoch.map(|epoch| wide(ctx, epoch));
    Ok(ctx.array(values.into_iter().chain(epoch))?)
}

/// docs/spec/runtime/globals.yaml, Temporal
fn iso_date(text: &str) -> Result<PlainDate, Fault> {
    let date = text.split('[').next().unwrap_or_default();
    Ok(PlainDate::from_utf8(date.as_bytes())?)
}
